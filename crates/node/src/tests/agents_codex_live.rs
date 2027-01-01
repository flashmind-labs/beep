use super::*;
use tokio_tungstenite::accept_async;

#[tokio::test]
async fn codex_live_targets_only_the_loaded_idle_thread() {
    let id = "01234567-1234-4567-8901-012345678901";
    for state in ["missing", "active", "idle"] {
        let (client, server) = UnixStream::pair().unwrap();
        let daemon = async {
            let mut server = accept_async(server).await.unwrap();
            let mut methods = vec!["initialize", "initialized", "thread/loaded/list"];
            if state != "missing" {
                methods.push("thread/read");
            }
            if state == "idle" {
                methods.push("turn/start");
            }
            for method in methods {
                let frame = server.next().await.unwrap().unwrap();
                let request: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
                assert_eq!(request["method"], method);
                let result = match method {
                    "initialize" => json!({}),
                    "initialized" => continue,
                    "thread/loaded/list" if state == "missing" => json!({"data":["other"]}),
                    "thread/loaded/list" => json!({"data":["other",id]}),
                    "thread/read" => {
                        assert_eq!(request["params"]["threadId"], id);
                        json!({"thread":{"id":id,"source":"cli","status":{"type":state}}})
                    }
                    "turn/start" => {
                        assert_eq!(
                            request["params"],
                            json!({"threadId":id,"model":"test","effort":"high","serviceTier":"priority","input":[{"type":"text","text":"Same thread"}]})
                        );
                        json!({"turn":{"id":"turn-one"}})
                    }
                    _ => unreachable!(),
                };
                server
                    .send(Message::text(
                        json!({"id":request["id"],"result":result}).to_string(),
                    ))
                    .await
                    .unwrap();
            }
            assert!(!matches!(server.next().await, Some(Ok(Message::Text(_)))));
        };
        let choice = NativeChoice {
            model: Some("test".into()),
            effort: Some("high".into()),
            fast: Some(true),
        };
        let (sent, ()) = tokio::join!(
            exchange(client, id, Action::Send("Same thread", Some(&choice))),
            daemon
        );
        match state {
            "missing" => assert!(!sent.unwrap()),
            "active" => assert!(sent.unwrap_err().to_string().contains("busy")),
            _ => assert!(sent.unwrap()),
        }
    }
}
