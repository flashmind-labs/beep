use super::folder::Folders;
use super::harness::Stored;
use super::*;
use std::path::PathBuf;

const ID: &str = "0b1c2d3e-0000-4000-8000-0123456789ab";

fn move_with(harness: Harness, transcript: &str, file: &str) -> Stored {
    store::rewrite(
        harness,
        transcript.as_bytes(),
        &SessionId::from(ID),
        file,
        &Folders {
            old: PathBuf::from("/srv/laptop/app"),
            new: PathBuf::from("/work/app"),
        },
    )
}

fn text(stored: &Stored) -> &str {
    std::str::from_utf8(&stored.bytes).expect("utf8")
}

#[test]
fn claude_changes_cwd_on_each_line_and_files_under_the_new_slug() {
    let input = concat!(
        "{\"type\":\"user\",\"cwd\":\"/srv/laptop/app\",\"message\":{\"content\":\"cwd is \\\"/srv/laptop/app\\\"\"}}\n",
        "{\"cwd\":\"/srv/laptop/app/sub\",\"type\":\"assistant\", \"n\": 1.50}\n",
        "{\"type\":\"summary\"}\n",
        "{\"cwd\":\"/elsewhere\"}\n",
        "{\"cwd\":\"/srv/laptop/app\",\"type\":\"user\"}",
    );
    let out = move_with(Harness::Claude, input, "x.jsonl");
    let want = concat!(
        "{\"type\":\"user\",\"cwd\":\"/work/app\",\"message\":{\"content\":\"cwd is \\\"/srv/laptop/app\\\"\"}}\n",
        "{\"cwd\":\"/work/app/sub\",\"type\":\"assistant\", \"n\": 1.50}\n",
        "{\"type\":\"summary\"}\n",
        "{\"cwd\":\"/elsewhere\"}\n",
        "{\"cwd\":\"/work/app\",\"type\":\"user\"}",
    );
    assert_eq!(text(&out), want);
    assert_eq!(out.path, PathBuf::from(format!("-work-app/{ID}.jsonl")));
}
