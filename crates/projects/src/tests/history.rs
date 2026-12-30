use super::*;

#[test]
fn rejects_clipped_output_and_non_commit_identifiers() {
    assert!(decode("@@patch 12\nYWJj\n@@end\n").is_err());
    assert!(decode("@@patch 3\nYWJj\n").is_err());
    assert!(CommitId::from_str("--all").is_err());
    assert!(CommitId::from_str("HEAD; echo no").is_err());
    assert!(CommitId::from_str(&"a".repeat(40)).is_ok());
    let files = parse_files("R100\0old name\0new name\0").expect("rename");
    assert_eq!(files[0].old_path.as_deref(), Some("old name"));
}
