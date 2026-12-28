//! An assistant's side of the server, and the owner's consent.

use super::{Answer, At, Browser};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{Method, header};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::{Url, form_urlencoded};

pub const REDIRECT: &str = "http://127.0.0.1/callback";
/// What an assistant on this computer listens at: any port of the registered address.
pub const LISTENING: &str = "http://127.0.0.1:5151/callback";
pub const VERIFIER: &str = "a-verifier-of-forty-three-characters-at-least";

/// A request that sends no `Origin`, as an assistant's does.
pub fn outside(at: &At) -> At {
    At {
        host: at.host.clone(),
        origin: String::new(),
    }
}

/// The parameters of an authorization request by `client`.
pub fn asking(client: &str) -> Value {
    json!({
        "response_type": "code",
        "client_id": client,
        "redirect_uri": LISTENING,
        "code_challenge": URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER)),
        "code_challenge_method": "S256",
        "state": "kept",
        "scope": "beep:read beep:control",
    })
}

/// `asked` with `more` put in it.
pub fn with(asked: &Value, more: Value) -> Value {
    let mut asked = asked.clone();
    for (name, value) in more.as_object().expect("an object") {
        asked[name] = value.clone();
    }

    asked
}

/// A query parameter of the address an answer says to go to.
pub fn returned(answer: &Answer, name: &str) -> Option<String> {
    let location = Url::parse(answer.body["location"].as_str()?).expect("an address");

    location
        .query_pairs()
        .find(|(given, _)| given == name)
        .map(|(_, value)| value.into_owned())
}

pub fn token_of<'a>(answer: &'a Answer, name: &str) -> &'a str {
    assert_eq!(answer.status, 200, "{answer:?}");
    answer.body[name].as_str().expect("a token")
}

impl Browser {
    pub async fn register(&self, at: &At) -> String {
        let body = json!({ "client_name": "Claude", "redirect_uris": [REDIRECT] });
        let answer = self
            .send(
                Method::POST,
                "/oauth/register",
                &outside(at),
                "",
                Some(body),
            )
            .await;
        assert_eq!(answer.status, 201, "{answer:?}");

        answer.body["client_id"].as_str().expect("an id").to_owned()
    }

    /// The owner's answer to `asked`.
    pub async fn consent(&self, at: &At, session: &str, asked: &Value) -> Answer {
        self.send(
            Method::POST,
            "/api/authorize/answer",
            at,
            session,
            Some(asked.clone()),
        )
        .await
    }

    /// A code for `client`, allowed to read.
    pub async fn code(&self, at: &At, session: &str, client: &str) -> String {
        let allow = with(&asking(client), json!({ "allow": true, "access": "read" }));
        let answer = self.consent(at, session, &allow).await;

        returned(&answer, "code").unwrap_or_else(|| panic!("no code: {answer:?}"))
    }

    pub async fn token(&self, at: &At, fields: &[(&str, &str)]) -> Answer {
        let body = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish();
        let response = self
            .client
            .post(format!("http://{}/oauth/token", self.address))
            .header(header::HOST, &at.host)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await
            .expect("an answer");

        Answer {
            status: response.status().as_u16(),
            headers: response.headers().clone(),
            body: response.json().await.expect("JSON"),
        }
    }

    pub async fn exchange(&self, at: &At, client: &str, code: &str) -> Answer {
        self.token(
            at,
            &[
                ("grant_type", "authorization_code"),
                ("client_id", client),
                ("code", code),
                ("redirect_uri", LISTENING),
                ("code_verifier", VERIFIER),
            ],
        )
        .await
    }

    pub async fn refresh(&self, at: &At, client: &str, token: &str) -> Answer {
        self.token(
            at,
            &[
                ("grant_type", "refresh_token"),
                ("client_id", client),
                ("refresh_token", token),
            ],
        )
        .await
    }

    /// The status of a ping to `/mcp`: 200 when the token works.
    pub async fn call_mcp(&self, at: &At, token: &str) -> u16 {
        self.client
            .post(format!("http://{}/mcp", self.address))
            .header(header::HOST, &at.host)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::ACCEPT, "application/json, text/event-stream")
            .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))
            .send()
            .await
            .expect("an answer")
            .status()
            .as_u16()
    }

    /// A new client with a grant to read: its id and the token answer.
    pub async fn assistant(&self, at: &At, session: &str) -> (String, Answer) {
        let client = self.register(at).await;
        let code = self.code(at, session, &client).await;
        let tokens = self.exchange(at, &client, &code).await;

        (client, tokens)
    }
}
