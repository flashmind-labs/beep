use super::ending_at;

#[test]
fn a_page_answering_before_ends_exactly_there() {
    // Lined up again, the history ends at 40, but the client asked before 47.
    assert_eq!(ending_at(Some(47), 20, 20), 27);
    // Already ending there, or the newest page: as it is.
    assert_eq!(ending_at(Some(40), 20, 20), 20);
    assert_eq!(ending_at(None, 20, 20), 20);
}
