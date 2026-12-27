use super::*;

#[test]
fn only_a_folder_that_holds_just_the_project_is_deleted() {
    let none: Vec<String> = Vec::new();
    assert_eq!(why_kept("/srv/widget", &["/home/user"], &none), None);
    assert_eq!(why_kept(r"\\?\C:\Users\me\widget", &[], &none), None);
    assert!(why_kept("/srv", &[], &none).is_some());
    assert!(why_kept(r"C:\", &[], &none).is_some());
    assert!(why_kept("/home/user/", &["/home/user"], &none).is_some());
    assert!(why_kept(r"C:\Users\Me", &[r"c:\users\me"], &none).is_some());
    let others = vec!["/srv/widget/tools".to_owned()];
    assert!(why_kept("/srv/widget", &[], &others).is_some());
    let others = vec!["/srv".to_owned(), "/srv/widget-old".to_owned()];
    assert!(why_kept("/srv/widget", &[], &others).is_some());
    let others = vec!["/srv/widget-old".to_owned()];
    assert_eq!(why_kept("/srv/widget", &[], &others), None);
}

/// Runs the delete of `folder` after `change` since its mark, and says what it printed.
#[cfg(unix)]
fn delete_after(folder: &std::path::Path, change: impl FnOnce()) -> String {
    let mark = folder.join(".git/beep-0a-mark.tmp");
    std::fs::write(&mark, "").unwrap();
    // Past the clock the file system stamps with.
    std::thread::sleep(std::time::Duration::from_millis(50));
    change();
    let ran = std::process::Command::new("sh")
        .arg("-c")
        .arg(delete_script(&folder.to_string_lossy(), "0a"))
        .output()
        .unwrap();

    String::from_utf8_lossy(&ran.stdout).into_owned()
}

#[cfg(unix)]
#[test]
fn a_file_changed_since_the_mark_keeps_the_folder_and_takes_the_mark() {
    let base = tempfile::TempDir::new().unwrap();
    let folder = base.path().join("a [1]");
    std::fs::create_dir_all(folder.join(".git")).unwrap();

    let said = delete_after(&folder, || {
        std::fs::write(folder.join("new.txt"), "new").unwrap();
    });

    assert!(said.contains("BEEP_RM: changed"), "{said}");
    assert!(folder.join("new.txt").exists());
    assert!(!folder.join(".git/beep-0a-mark.tmp").exists());
}
