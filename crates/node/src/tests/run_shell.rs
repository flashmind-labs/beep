use super::*;

impl Sink for Vec<String> {
    async fn send_text(&mut self, text: String) -> Result<()> {
        self.push(text);
        Ok(())
    }
}

#[cfg(unix)]
async fn run(shell: &mut Shell, command: &str) -> (String, End) {
    let mut sent = Vec::new();
    let mut out = Output::new(&mut sent);
    let end = shell.run(command, &mut out).await.unwrap();
    out.finish().await.unwrap();
    (sent.concat(), end)
}

#[cfg(unix)]
#[tokio::test]
async fn the_shell_keeps_its_folder_and_variables() {
    let mut shell = Shell::start().await.unwrap();
    let (out, end) = run(&mut shell, "cd / && export GREETING=hi && echo 'it''s set'").await;
    assert_eq!(out, "its set\n");
    assert!(matches!(end, End::Finished { exit_code: 0, ref cwd } if cwd == "/"));
    let (out, _) = run(&mut shell, "printf %s \"$GREETING\"; ls -d nowhere").await;
    assert!(out.starts_with("hi"), "{out}");
    assert!(out.contains("nowhere"), "stderr is merged: {out}");
    let (_, end) = run(&mut shell, "cat; false").await;
    assert!(
        matches!(end, End::Finished { exit_code: 1, .. }),
        "stdin is empty"
    );
    let (out, end) = run(&mut shell, "echo 'unclosed").await;
    assert!(
        matches!(end, End::Finished { exit_code, .. } if exit_code != 0),
        "a syntax error fails the command, not the shell: {out}"
    );
    let (_, end) = run(&mut shell, "exit 3").await;
    assert!(
        matches!(end, End::ShellEnded { exit_code: Some(3) }),
        "exit keeps its code"
    );
}

#[test]
fn quotes_in_a_command_survive_eval() {
    let script = sh_script("echo 'a b'", "__m__");
    assert!(script.starts_with("{ eval 'echo '\\''a b'\\'''\n} < /dev/null\n"));
}

#[cfg(unix)]
#[test]
fn parse_direct_accepts_quoted_single_binaries_and_rejects_shell_syntax() {
    let parsed = parse_direct(
        "GH_TOKEN=\"${BEEP_GH_TOKEN_ACME_LABS:-$GH_TOKEN}\" gh issue list -R acme-labs/tool --search 'linked:pr' --jq '[.[].number]' --body \"it's ok\"",
    )
    .unwrap();
    assert_eq!(
        parsed,
        ParsedDirect {
            gh_token_fallback_var: Some("BEEP_GH_TOKEN_ACME_LABS".into()),
            program: "gh".into(),
            args: vec![
                "issue".into(),
                "list".into(),
                "-R".into(),
                "acme-labs/tool".into(),
                "--search".into(),
                "linked:pr".into(),
                "--jq".into(),
                "[.[].number]".into(),
                "--body".into(),
                "it's ok".into(),
            ],
        }
    );

    for shell_only in [
        "",
        "cd /",
        "echo hi",
        "exit 0",
        "FOO=bar env",
        "GH_TOKEN=\"$OTHER\" gh api user",
        "gh pr view 1 2>/dev/null || gh issue view 1",
        "teacli issue get r 1 && teacli issue comment list r 1",
        "ls | head",
        "git -C ~/repo status",
        "git status\ngit diff",
        "gh --body \"$HOME\"",
        "gh 'unclosed",
    ] {
        assert!(
            parse_direct(shell_only).is_none(),
            "expected shell fallback for: {shell_only}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn serve_runs_simple_commands_directly_then_falls_back_to_shell() {
    use beep_proto::{
        SecretText,
        node::{EnvSecret, local_link},
    };

    let _guard = spawn_env::TEST_LOCK.lock().await;
    spawn_env::set_vars(vec![
        EnvSecret {
            name: "GH_TOKEN".into(),
            value: SecretText::new("default-tok"),
        },
        EnvSecret {
            name: "BEEP_GH_TOKEN_ACME".into(),
            value: SecretText::new("acme-tok"),
        },
    ]);

    let link = local_link();
    let server = tokio::spawn(serve(link.node.0, link.node.1));
    let (mut tx, mut rx) = link.caller;

    // 1. Direct command with GH_TOKEN owner fallback runs without bash (`fresh: true`).
    tx.send(&Request::Run {
        command: "GH_TOKEN=\"${BEEP_GH_TOKEN_ACME:-$GH_TOKEN}\" printenv GH_TOKEN".into(),
        timeout_secs: 10,
    })
    .await
    .unwrap();
    let mut output = String::new();
    let done = loop {
        match rx.recv::<Event>().await.unwrap().unwrap() {
            Event::Output { text } => output.push_str(&text),
            done @ Event::Done { .. } => break done,
            _ => {}
        }
    };
    assert_eq!(output, "acme-tok\n");
    assert!(matches!(
        done,
        Event::Done {
            exit_code: Some(0),
            timed_out: false,
            cwd: Some(_),
            fresh: true,
            truncated: false,
        }
    ));

    // 2. Direct command merges stderr into stdout (`ls` on a missing path).
    tx.send(&Request::Run {
        command: "ls -d /definitely-missing-beep-test-path".into(),
        timeout_secs: 10,
    })
    .await
    .unwrap();
    output.clear();
    let done = loop {
        match rx.recv::<Event>().await.unwrap().unwrap() {
            Event::Output { text } => output.push_str(&text),
            done @ Event::Done { .. } => break done,
            _ => {}
        }
    };
    assert!(
        output.contains("definitely-missing-beep-test-path"),
        "{output}"
    );
    assert!(matches!(
        done,
        Event::Done {
            exit_code: Some(code),
            fresh: false,
            ..
        } if code != 0
    ));

    // 3. Compound command seamlessly starts the persistent shell (`fresh: false`).
    tx.send(&Request::Run {
        command: "cd / && pwd".into(),
        timeout_secs: 10,
    })
    .await
    .unwrap();
    output.clear();
    let done = loop {
        match rx.recv::<Event>().await.unwrap().unwrap() {
            Event::Output { text } => output.push_str(&text),
            done @ Event::Done { .. } => break done,
            _ => {}
        }
    };
    assert_eq!(output, "/\n");
    assert!(matches!(
        done,
        Event::Done {
            exit_code: Some(0),
            cwd: Some(ref cwd),
            fresh: false,
            ..
        } if cwd == "/"
    ));

    drop(tx);
    drop(rx);
    server.await.unwrap().unwrap();
    spawn_env::set_vars(Vec::new());
}
