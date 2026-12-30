use super::*;

#[test]
fn the_short_folder_is_private() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let base = tempfile::tempdir().expect("a temporary folder");
    let socket = base.path().join("beep-1").join("mcp-0.sock");
    prepare(&socket, Path::new("/srv/node")).expect("made");
    let meta = std::fs::metadata(base.path().join("beep-1")).expect("there");
    assert_eq!(meta.mode() & 0o777, 0o700);
    std::fs::set_permissions(
        base.path().join("beep-1"),
        std::fs::Permissions::from_mode(0o755),
    )
    .expect("opened up");
    assert!(prepare(&socket, Path::new("/srv/node")).is_err());
}
