use super::*;
use std::sync::Mutex;
use tokio::io::{AsyncBufReadExt, BufReader, duplex};

/// A backend that answers every call, and a user who answers with `answer`.
struct Fake {
    calls: Mutex<Vec<Request>>,
    asked: Mutex<Vec<String>>,
    answer: &'static str,
    /// The session is a reviewer.
    reviewer: bool,
    /// The session's folder, when it gets the media tools.
    media: Option<std::path::PathBuf>,
    /// The mesh has no other machine.
    alone: bool,
    /// The session is the home assistant.
    assistant: bool,
    /// The session works in a team project.
    team: bool,
}

impl Fake {
    fn new(answer: &'static str) -> Self {
        Self {
            calls: Mutex::default(),
            asked: Mutex::default(),
            answer,
            reviewer: false,
            media: None,
            alone: false,
            assistant: false,
            team: false,
        }
    }
}

impl Backend for Fake {
    async fn call(&self, request: &Request) -> Result<Reply> {
        self.calls.lock().unwrap().push(request.clone());
        Ok(match (request.tool, request.approved) {
            (Tool::RunOn, _) => Reply::Done {
                text: "Exit code 0".into(),
                failed: false,
            },
            (Tool::ListMachines, _) => Reply::Done {
                text: "- build-box: online".into(),
                failed: false,
            },
            _ => Reply::Done {
                text: "build-box is offline.".into(),
                failed: true,
            },
        })
    }

    async fn device(&self, _session: &SessionId, args: Value) -> Called {
        let mut called = Called::ok(format!("{} on build-box: 2 x 4 pixels.", args["device"]));
        called.image = Some(beep_proto::node::device::Frame {
            jpeg: vec![1, 2, 3],
            width: 2,
            height: 4,
        });
        called
    }

    async fn read_transcript(&self, args: Value) -> Result<Reply> {
        Ok(crate::agents::reply::ok(args.to_string()))
    }

    async fn ask(&self, session: &SessionId, question: Asking) -> Result<Answered> {
        assert_eq!(*session, "a3f9c1");
        self.asked.lock().unwrap().push(question.text.clone());
        Ok(question
            .options
            .into_iter()
            .find(|option| option.id == self.answer)
            .map_or_else(|| Answered::Said(self.answer.into()), Answered::Picked))
    }

    fn reviewer(&self, session: &SessionId) -> bool {
        assert_eq!(*session, "a3f9c1");
        self.reviewer
    }

    fn assistant(&self, session: &SessionId) -> bool {
        assert_eq!(*session, "a3f9c1");
        self.assistant
    }

    fn alone(&self) -> bool {
        self.alone
    }

    fn team(&self, session: &SessionId) -> bool {
        assert_eq!(*session, "a3f9c1");
        self.team
    }

    fn media(&self, _session: &SessionId) -> Option<Media> {
        self.media.clone().map(Media::new)
    }
}

/// Sends `messages` to a server over a pipe and gives every line it
/// wrote, by id.
async fn exchange(fake: &Fake, messages: &[Value]) -> Vec<Value> {
    let (client, server) = duplex(64 * 1024);
    let (server_read, server_write) = tokio::io::split(server);
    let (client_read, mut client_write) = tokio::io::split(client);
    let mut input = String::new();

    for message in messages {
        input.push_str(&format!("{message}\n"));
    }

    client_write.write_all(input.as_bytes()).await.unwrap();
    client_write.shutdown().await.unwrap();
    serve(
        fake,
        &SessionId::from("a3f9c1"),
        BufReader::new(server_read),
        server_write,
    )
    .await
    .unwrap();
    let mut out = Vec::new();
    let mut lines = BufReader::new(client_read).lines();

    while let Some(line) = lines.next_line().await.unwrap() {
        out.push(serde_json::from_str::<Value>(&line).unwrap());
    }

    out.sort_by_key(|message| message["id"].as_i64());
    out
}

fn request(id: i64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

#[tokio::test]
async fn only_sessions_in_a_team_project_get_the_team_tools() {
    let ask = || {
        let args =
            json!({ "name": "team_ask", "arguments": { "to": "bob", "text": "Can I take #52?" } });
        [
            request(1, "tools/list", json!({})),
            request(2, "tools/call", args),
        ]
    };
    let listed = |out: &[Value]| -> Vec<String> {
        let tools = out[0]["result"]["tools"].as_array().unwrap();
        tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect()
    };

    let alone = Fake::new("allow");
    let out = exchange(&alone, &ask()).await;
    assert!(
        !listed(&out)
            .iter()
            .any(|name| TEAM.contains(&name.as_str()))
    );
    assert_eq!(out[1]["result"]["isError"], true);
    assert!(alone.calls.lock().unwrap().is_empty());

    let teamed = Fake {
        team: true,
        ..Fake::new("allow")
    };
    let out = exchange(&teamed, &ask()).await;
    let names = listed(&out);
    assert!(names.ends_with(&["team".to_owned(), "team_ask".to_owned()]));
    let calls = teamed.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].tool, Tool::TeamAsk);
}
