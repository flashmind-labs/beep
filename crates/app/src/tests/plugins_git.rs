use super::*;

#[test]
fn local_paths_other_transports_and_options_are_refused() {
    for text in [
        "",
        "   ",
        "-oProxyCommand=x",
        "--upload-pack=touch /tmp/x",
        "file:///tmp/repo",
        "file://localhost/tmp/repo",
        "/tmp/repo",
        "./repo",
        "../repo",
        "~/repo",
        "C:\\repo",
        "ext::sh -c touch% /tmp/x",
        "git://host.example.test/owner/repo",
        "http://host.example.test/owner/repo",
        "https://user:secret@host.example.test/owner/repo",
        "https://host.example.test",
        "https://host.example.test/owner/repo?x=1",
        "owner/repo extra",
        "a/b/c",
        "owner/-repo",
        "owner/../repo",
        "-x@host:owner/repo",
        "git@host:",
    ] {
        assert_eq!(
            RepoUrl::parse(text),
            Err(InvalidInput::Repository),
            "{text:?} should be refused"
        );
    }
}

#[test]
fn refs_are_plain_names() {
    for text in [
        "main",
        "v1.2.3",
        "feature/cat-2",
        "0123456789abcdef0123456789abcdef01234567",
    ] {
        assert_eq!(GitRef::parse(text).unwrap().as_str(), text);
    }
    for text in [
        "",
        "-x",
        "--upload-pack=x",
        "a..b",
        "a b",
        "/main",
        "main/",
        "main.lock",
        "a//b",
        "a:b",
        "a~1",
        "a^",
        "a?b",
        "a*b",
        "a[b",
        "a\\b",
        "a@{1}",
        ".hidden",
    ] {
        assert_eq!(
            GitRef::parse(text),
            Err(InvalidInput::Reference),
            "{text:?}"
        );
    }
    assert!(GitRef::parse(&"a".repeat(201)).is_err());
}

#[test]
fn a_folder_stays_inside_the_repository() {
    assert_eq!(
        Subfolder::parse("plugins/cat").unwrap().path(),
        Path::new("plugins/cat")
    );
    assert_eq!(
        Subfolder::parse("./plugins/cat/").unwrap().path(),
        Path::new("plugins/cat")
    );
    for text in ["", ".", "/etc", "../x", "a/../../b", "a/../b", "a\\b"] {
        assert_eq!(
            Subfolder::parse(text),
            Err(InvalidInput::Folder),
            "{text:?}"
        );
    }
}
