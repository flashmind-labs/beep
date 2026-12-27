use super::file_name;

#[test]
fn file_name_stays_in_its_folder() {
    assert_eq!(file_name("Pass.pdf"), "Pass.pdf");
    assert_eq!(file_name("../../etc/passwd"), "passwd");
    assert_eq!(file_name(".hidden"), "hidden");
    assert_eq!(file_name(".."), "file");
    assert_eq!(file_name(""), "file");
}
