use super::*;

#[test]
fn the_path_stays_one_shell_word() {
    let path = FolderPath::Absolute("/srv/it's $(rm -rf ~)".into());
    // The shell reads it back as the one path, running nothing.
    let read = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("printf %s {}", path.shell_word()))
        .output()
        .expect("sh runs");
    assert_eq!(read.stdout, b"/srv/it's $(rm -rf ~)");
    assert_eq!(FolderPath::Home(String::new()).shell_word(), "\"$HOME\"");
    assert_eq!(
        FolderPath::Home("a b".into()).shell_word(),
        "\"$HOME\"/'a b'"
    );
}
