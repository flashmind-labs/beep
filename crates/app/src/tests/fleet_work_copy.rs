use super::*;
use std::os::unix::fs::symlink;
use std::{env, fs, process};

#[test]
fn nothing_outside_the_local_folder_counts_as_inside_it() {
    let dir = env::temp_dir().join(format!("beep-work-copy-{}", process::id()));
    let (root, outside) = (dir.join("widget"), dir.join("outside"));
    fs::create_dir_all(root.join("assets")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    symlink(&outside, root.join("link")).unwrap();
    assert!(stays_inside(&root, &root));
    assert!(stays_inside(&root, &root.join("assets")));
    assert!(!stays_inside(&root, &root.join("link")));
    assert!(!stays_inside(&root, &root.join("missing")));
    assert!(!stays_inside(&root, &root.join("../outside")));
    // What a doubled slash in a session's path would join to.
    assert!(!stays_inside(&root, &root.join(&outside)));
    fs::remove_dir_all(&dir).unwrap();
}
