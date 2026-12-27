use super::*;

#[test]
fn only_package_names_are_launched_or_cleared() {
    assert!(package("com.example.app").is_ok());
    assert!(package("com.example; rm -rf /").is_err());
    assert!(package("app").is_err());
}
