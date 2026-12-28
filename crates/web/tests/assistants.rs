//! The OAuth server in front of `/mcp`, from an assistant's side and the owner's.

mod common;

use beep_web::client_document_allowed;
use common::{oauth::*, *};
use reqwest::{Method, header};
use serde_json::{Value, json};
use std::{net::IpAddr, sync::atomic::Ordering};

fn error(answer: &Answer) -> &str {
    assert_eq!(answer.status, 400, "{answer:?}");
    answer.body["error"].as_str().expect("an error")
}

#[tokio::test]
async fn an_assistant_registers_gets_tokens_and_loses_them_when_revoked() {
    let test = server().await;
    let session = test.session().await;
    let at = test.local();
    let origin = &at.origin;

    let unproven = test
        .send(Method::POST, "/mcp", &outside(&at), "", None)
        .await;
    assert_eq!(unproven.status, 401);
    assert_eq!(
        unproven.headers[header::WWW_AUTHENTICATE],
        format!(
            "Bearer resource_metadata=\"{origin}/.well-known/oauth-protected-resource/mcp\", \
             scope=\"beep:read beep:control\""
        )
    );
    let protected = test
        .get("/.well-known/oauth-protected-resource/mcp", "")
        .await
        .body;
    assert_eq!(protected["resource"], format!("{origin}/mcp"));
    assert_eq!(protected["authorization_servers"], json!([origin]));
    let metadata = test
        .get("/.well-known/oauth-authorization-server", "")
        .await
        .body;
    assert_eq!(metadata["issuer"], *origin);
    assert_eq!(metadata["client_id_metadata_document_supported"], true);
    assert_eq!(
        metadata["authorization_response_iss_parameter_supported"],
        true
    );
    assert_eq!(
        metadata["token_endpoint_auth_methods_supported"],
        json!(["none"])
    );
    assert_eq!(test.get("/authorize?x=1", "").await.body, "login.html");

    let client = test.register(&at).await;
    let described = test.post("/api/authorize", &session, asking(&client)).await;
    assert_eq!(
        described.body,
        json!({
            "name": "Claude", "returnsTo": "127.0.0.1:5151", "local": true, "access": "control",
            "code": false
        })
    );
    let allow = with(&asking(&client), json!({ "allow": true, "access": "read" }));
    let answer = test.consent(&at, &session, &allow).await;
    let code = returned(&answer, "code").expect("a code");
    assert_eq!(returned(&answer, "state").as_deref(), Some("kept"));
    assert_eq!(returned(&answer, "iss").as_ref(), Some(origin));
    let tokens = test.exchange(&at, &client, &code).await;
    assert_eq!(tokens.body["scope"], "beep:read");
    assert_eq!(tokens.body["expires_in"], 3600);
    let access = token_of(&tokens, "access_token");
    assert_eq!(test.call_mcp(&at, access).await, 200);

    let listed = test.get("/api/assistants", &session).await.body;
    assert_eq!(listed.as_array().map(Vec::len), Some(1), "{listed}");
    assert_eq!(listed[0]["name"], "Claude");
    assert_eq!(listed[0]["access"], "read");

    let next = test
        .refresh(&at, &client, token_of(&tokens, "refresh_token"))
        .await;
    assert_eq!(test.call_mcp(&at, access).await, 401);
    let access = token_of(&next, "access_token");
    assert_eq!(test.call_mcp(&at, access).await, 200);

    let path = format!("/api/assistants/{}", listed[0]["id"]);
    let revoked = test.send(Method::DELETE, &path, &at, &session, None).await;
    assert_eq!(revoked.status, 204);
    assert_eq!(test.call_mcp(&at, access).await, 401);
    let gone = test
        .refresh(&at, &client, token_of(&next, "refresh_token"))
        .await;
    assert_eq!(error(&gone), "invalid_grant");
    assert_eq!(test.get("/api/assistants", &session).await.body, json!([]));
}

#[tokio::test]
async fn a_code_or_token_works_only_as_it_was_given() {
    let (limits, ahead) = clocked();
    let test = server_limited(None, false, limits).await;
    let session = test.session().await;
    let at = test.local();
    let later = |seconds: u64| ahead.fetch_add(seconds * 1000, Ordering::SeqCst);
    let client = test.register(&at).await;

    // A wrong verifier gets nothing, and spends the code.
    let code = test.code(&at, &session, &client).await;
    let wrong = test
        .token(
            &at,
            &[
                ("grant_type", "authorization_code"),
                ("client_id", &client),
                ("code", &code),
                ("redirect_uri", LISTENING),
                (
                    "code_verifier",
                    "not-the-verifier-that-the-challenge-was-made-of",
                ),
            ],
        )
        .await;
    assert_eq!(error(&wrong), "invalid_grant");
    assert_eq!(
        error(&test.exchange(&at, &client, &code).await),
        "invalid_grant"
    );

    // A second use of a code ends what the first gave.
    let code = test.code(&at, &session, &client).await;
    let tokens = test.exchange(&at, &client, &code).await;
    let access = token_of(&tokens, "access_token");
    assert_eq!(
        error(&test.exchange(&at, &client, &code).await),
        "invalid_grant"
    );
    assert_eq!(test.call_mcp(&at, access).await, 401);

    let code = test.code(&at, &session, &client).await;
    later(61);
    assert_eq!(
        error(&test.exchange(&at, &client, &code).await),
        "invalid_grant"
    );

    // Another resource: asked for, exchanged for, and used on.
    let other = with(
        &asking(&client),
        json!({ "resource": "https://other.example/mcp", "allow": true, "access": "read" }),
    );
    let refused = test.consent(&at, &session, &other).await;
    assert_eq!(refused.status, 400, "{refused:?}");
    assert_eq!(refused.body["location"], Value::Null);
    let code = test.code(&at, &session, &client).await;
    let other = test
        .token(
            &at,
            &[
                ("grant_type", "authorization_code"),
                ("client_id", &client),
                ("code", &code),
                ("redirect_uri", LISTENING),
                ("code_verifier", VERIFIER),
                ("resource", "https://other.example/mcp"),
            ],
        )
        .await;
    assert_eq!(error(&other), "invalid_target");
    let (_, tokens) = test.assistant(&at, &session).await;
    let elsewhere = At {
        host: format!("localhost:{}", test.address.port()),
        origin: String::new(),
    };
    let access = token_of(&tokens, "access_token");
    assert_eq!(test.call_mcp(&elsewhere, access).await, 401);
    assert_eq!(test.call_mcp(&at, access).await, 200);
    later(3601);
    assert_eq!(test.call_mcp(&at, access).await, 401);

    // A lost answer to a refresh is asked for again, once, and the lost pair ends.
    let (client, first) = test.assistant(&at, &session).await;
    let old = token_of(&first, "refresh_token");
    let lost = test.refresh(&at, &client, old).await;
    later(30);
    let again = test.refresh(&at, &client, old).await;
    assert_eq!(
        test.call_mcp(&at, token_of(&lost, "access_token")).await,
        401
    );
    assert_eq!(
        test.call_mcp(&at, token_of(&again, "access_token")).await,
        200
    );
    // A third use, as by another process at the same time, changes nothing while the token
    // is fresh, and ends the grant after.
    assert_eq!(
        error(&test.refresh(&at, &client, old).await),
        "invalid_grant"
    );
    assert_eq!(
        test.call_mcp(&at, token_of(&again, "access_token")).await,
        200
    );
    later(31);
    assert_eq!(
        error(&test.refresh(&at, &client, old).await),
        "invalid_grant"
    );
    assert_eq!(
        test.call_mcp(&at, token_of(&again, "access_token")).await,
        401
    );

    // Past its 60 s the old token ends the grant.
    let (client, first) = test.assistant(&at, &session).await;
    let old = token_of(&first, "refresh_token");
    let next = test.refresh(&at, &client, old).await;
    later(61);
    assert_eq!(
        error(&test.refresh(&at, &client, old).await),
        "invalid_grant"
    );
    assert_eq!(
        test.call_mcp(&at, token_of(&next, "access_token")).await,
        401
    );

    // And so does one whose replacement was used, which is not taken again even while fresh.
    let (client, first) = test.assistant(&at, &session).await;
    let old = token_of(&first, "refresh_token");
    let next = test.refresh(&at, &client, old).await;
    assert_eq!(
        test.call_mcp(&at, token_of(&next, "access_token")).await,
        200
    );
    assert_eq!(
        error(&test.refresh(&at, &client, old).await),
        "invalid_grant"
    );
    assert_eq!(
        test.call_mcp(&at, token_of(&next, "access_token")).await,
        200
    );
    later(61);
    assert_eq!(
        error(&test.refresh(&at, &client, old).await),
        "invalid_grant"
    );
    assert_eq!(
        test.call_mcp(&at, token_of(&next, "access_token")).await,
        401
    );
}

#[tokio::test]
async fn only_the_logged_in_owner_approves() {
    let test = server().await;
    let session = test.session().await;
    let at = test.local();
    let client = test.register(&at).await;
    let allow = with(&asking(&client), json!({ "allow": true, "access": "read" }));
    let paths = ["/api/authorize", "/api/authorize/answer"];

    for path in paths {
        let stranger = test.post(path, "", allow.clone()).await;
        assert_eq!(stranger.status, 401, "{path}");

        // A page an agent made, and another site.
        for origin in ["https://evil.example.com", "null", ""] {
            let foreign = At {
                origin: origin.into(),
                ..test.local()
            };
            let answer = test
                .send(Method::POST, path, &foreign, &session, Some(allow.clone()))
                .await;
            assert_eq!(answer.status, 403, "{origin} {path}");
        }
        let cross = test
            .client
            .post(format!("http://{}{path}", test.address))
            .header(header::HOST, &at.host)
            .header(header::ORIGIN, &at.origin)
            .header(header::COOKIE, &session)
            .header("sec-fetch-site", "cross-site")
            .json(&allow)
            .send()
            .await
            .expect("an answer");
        assert_eq!(cross.status().as_u16(), 403, "{path}");
    }

    // An address the client did not register is shown on the page, never gone to.
    let elsewhere = with(&allow, json!({ "redirect_uri": "https://evil.example/cb" }));
    for path in paths {
        let answer = test.post(path, &session, elsewhere.clone()).await;
        assert_eq!(answer.status, 400, "{path}");
        assert_eq!(answer.body["location"], Value::Null);
    }

    let denied = with(&asking(&client), json!({ "allow": false }));
    let denied = test.consent(&at, &session, &denied).await;
    assert_eq!(returned(&denied, "error").as_deref(), Some("access_denied"));
    assert_eq!(returned(&denied, "state").as_deref(), Some("kept"));
    assert_eq!(returned(&denied, "iss"), Some(at.origin));
}

#[tokio::test]
async fn control_needs_the_password() {
    let (limits, ahead) = clocked();
    let test = server_limited(Some(PUBLIC), false, limits).await;
    let (secret, time, done) = set_up_public(&test).await;
    let session = done.cookie("beep_session");
    let at = public();
    let client = test.register(&at).await;
    let control = with(
        &asking(&client),
        json!({ "allow": true, "access": "control" }),
    );
    let with_login = async |password: &str, time: u64| {
        let code = beep_web::login::code_at(&secret, time).expect("a code");
        let given = with(&control, json!({ "password": password, "code": code }));
        test.consent(&at, &session, &given).await
    };

    let described = test
        .send(
            Method::POST,
            "/api/authorize",
            &at,
            &session,
            Some(asking(&client)),
        )
        .await;
    assert_eq!(described.body["code"], true, "{described:?}");

    // Strangers have the login wait, which holds up no approval.
    let stranger = async || {
        let body = json!({ "password": "not the password", "code": "000000" });
        test.send(Method::POST, "/api/login", &public(), "", Some(body))
            .await
            .status
    };
    for _ in 0..5 {
        assert_eq!(stranger().await, 401);
    }
    assert_eq!(stranger().await, 429);

    let bare = test.consent(&at, &session, &control).await;
    let wrong = with_login("not the password", time + 30).await;
    // The code the setup used is spent.
    let spent = with_login(PASSWORD, time).await;
    for refused in [bare, wrong, spent] {
        assert_eq!(refused.status, 401, "{refused:?}");
    }
    // Five wrong approvals make the session wait, whatever it then gives.
    for _ in 0..2 {
        let wrong = with_login("not the password", time + 30).await;
        assert_eq!(wrong.status, 401, "{wrong:?}");
    }
    let held = with_login(PASSWORD, time + 30).await;
    assert_eq!(held.status, 429, "{held:?}");
    ahead.fetch_add(61_000, Ordering::SeqCst);
    let approved = with_login(PASSWORD, time + 30).await;
    let code = returned(&approved, "code").expect("a code");
    assert_eq!(with_login(PASSWORD, time + 30).await.status, 401);

    let tokens = test.exchange(&at, &client, &code).await;
    assert_eq!(tokens.body["scope"], "beep:read beep:control");

    // The approval cleared no stranger's count: one more wrong login waits at once.
    assert_eq!(stranger().await, 401);
    assert_eq!(stranger().await, 429);
}

#[tokio::test]
async fn a_client_document_is_not_fetched_from_a_private_address() {
    let at = |address: &str| address.parse::<IpAddr>().expect("an address");
    let document = "https://client.example.com/oauth.json";

    for private in [
        "0.1.2.3",
        "10.0.0.1",
        "100.64.0.1",
        "127.0.0.1",
        "169.254.169.254",
        "172.31.0.1",
        "192.168.1.1",
        "224.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "fc00::1",
        "fd12::1",
        "fe80::1",
        "ff02::1",
        "::ffff:93.184.216.34",
        "64:ff9b::7f00:1",
        "2002:7f00:1::",
    ] {
        // One such address among good ones is enough.
        let resolved = [at("93.184.216.34"), at(private)];
        assert!(
            client_document_allowed(document, &resolved).is_err(),
            "{private}"
        );
    }
    assert!(client_document_allowed(document, &[]).is_err());
    let good = [at("93.184.216.34"), at("2606:2800:220:1::1")];
    assert_eq!(client_document_allowed(document, &good), Ok(()));
    for address in [
        "http://client.example.com/oauth.json",
        "https://client.example.com:8443/oauth.json",
        "https://93.184.216.34/oauth.json",
        "https://[2606:2800:220:1::1]/oauth.json",
        "https://user@client.example.com/oauth.json",
        "https://client.example.com/",
        "https://client.example.com/a/../oauth.json",
    ] {
        assert!(
            client_document_allowed(address, &good).is_err(),
            "{address}"
        );
    }

    // The consent page fetches nothing from such a place either.
    let test = server().await;
    let session = test.session().await;
    for client in [
        "https://localhost/client.json",
        "https://127.0.0.1/client.json",
    ] {
        let answer = test.post("/api/authorize", &session, asking(client)).await;
        assert!(error(&answer).contains("address"), "{answer:?}");
    }
}
