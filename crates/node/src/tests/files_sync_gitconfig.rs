use super::*;

fn keeps_only(config: &str) -> String {
    kept(config.as_bytes())
}

#[test]
fn keys_that_make_git_run_a_program_are_dropped() {
    let hostile = [
        "[core]\n\tfsmonitor = /tmp/payload\n",
        "[core]\n\tsshCommand = /tmp/payload\n",
        "[core]\n\thooksPath = /tmp/hooks\n",
        "[core]\n\teditor = /tmp/payload\n\tpager = /tmp/payload\n",
        "[alias]\n\tx = !/tmp/payload\n",
        "[filter \"lfs\"]\n\tclean = /tmp/payload\n\tsmudge = /tmp/payload\n",
        "[diff \"x\"]\n\ttextconv = /tmp/payload\n",
        "[credential]\n\thelper = !/tmp/payload\n",
        "[include]\n\tpath = /tmp/more\n",
        "[includeIf \"gitdir:/\"]\n\tpath = /tmp/more\n",
        "[url \"/tmp/x\"]\n\tinsteadOf = https://example.com/\n",
        "[remote \"origin\"]\n\tpushurl = ext::sh -c payload\n\tuploadpack = /tmp/payload\n",
        "[extensions]\n\tworktreeConfig = true\n\tobjectformat = sha999\n\trefstorage = /tmp/x\n",
        "[extensions]\n\tpartialClone = origin\n\tcompatobjectformat = sha1\n",
    ];

    for config in hostile {
        assert_eq!(keeps_only(config), "", "{config}");
    }
}

#[test]
fn a_program_cannot_hide_in_a_kept_key() {
    for url in [
        "ext::sh -c payload",
        "EXT::sh -c payload",
        "fd::7",
        "-oProxyCommand=payload",
        "--upload-pack=payload",
        "foo::bar",
    ] {
        let config =
            format!("[remote \"origin\"]\n\turl = {url}\n[branch \"main\"]\n\tremote = {url}\n");
        assert_eq!(keeps_only(&config), "", "{url}");
    }
    for url in [
        "https://example.com/a.git",
        "git@example.com:a/b.git",
        "ssh://host/a.git",
        "/srv/git/a.git",
        "../a.git",
        "C:/work/a.git",
    ] {
        let config = format!("[remote \"origin\"]\n\turl = {url}\n");
        assert!(keeps_only(&config).contains("url ="), "{url}");
    }
    // A core value is one word, so it cannot carry a command.
    assert!(!keeps_only("[core]\n\tfilemode = a; /tmp/payload\n").contains("payload"));
    assert_eq!(keeps_only("[core]\n\tfilemode = a /tmp/payload\n"), "");
    assert_eq!(keeps_only("[core]\n\tfilemode = \"x y\"\n"), "");
}
