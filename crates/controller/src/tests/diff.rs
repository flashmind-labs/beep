use super::{DiffLineKind, parse_unified_diff};

#[test]
fn parses_unified_diff_line_numbers_and_counts() {
    let raw = "\
diff --git a/src/main.rs b/src/main.rs
index 1111111..2222222 100644
--- a/src/main.rs
+++ b/src/main.rs
@@ -10,3 +10,4 @@ fn main() {
 let a = 1;
-let b = 2;
+let b = 3;
+let c = 4;
";
    let diff = parse_unified_diff(raw, Some("native-gpui".into()));
    assert_eq!(diff.branch.as_deref(), Some("native-gpui"));
    assert_eq!(diff.files.len(), 1);
    assert_eq!(diff.total_additions, 2);
    assert_eq!(diff.total_deletions, 1);
    let file = &diff.files[0];
    assert_eq!(file.path, "src/main.rs");
    assert_eq!(file.lines.len(), 5);
    assert_eq!(file.lines[1].kind, DiffLineKind::Context);
    assert_eq!(file.lines[1].old_line, Some(10));
    assert_eq!(file.lines[1].new_line, Some(10));
    assert_eq!(file.lines[2].kind, DiffLineKind::Removed);
    assert_eq!(file.lines[2].old_line, Some(11));
    assert_eq!(file.lines[3].kind, DiffLineKind::Added);
    assert_eq!(file.lines[3].new_line, Some(11));
    assert_eq!(file.lines[4].new_line, Some(12));
}
