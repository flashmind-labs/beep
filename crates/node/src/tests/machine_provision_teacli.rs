use super::*;
use beep_proto::SecretText;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

fn login(url: &str, token: &str) -> ForgejoLogin {
    ForgejoLogin {
        url: url.into(),
        token: SecretText::new(token),
    }
}

#[test]
fn shared_servers_preserve_local_logins_and_later_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("native.ini");
    let user =
        "[global]\ndefault_server = work\n[work]\nurl = https://git.example.com/\ntoken = local\n";
    fs::write(&path, user).unwrap();
    let logins = [
        login("https://git.example.com", "other"),
        login("https://forge.example.net", "shared"),
    ];
    configure(dir.path(), &path, &logins).unwrap();
    configure(dir.path(), &path, &logins).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.starts_with(user));
    assert!(!text.contains("other"));
    assert_eq!(text.matches("token = shared").count(), 1);
    #[cfg(unix)]
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    fs::write(&path, format!("{text}# later\n")).unwrap();
    configure(dir.path(), &path, &[]).unwrap();
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        format!("{user}# later\n")
    );
}
