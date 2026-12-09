use super::*;

fn done(failed: bool) -> Reply {
    Reply::Done {
        text: "text".into(),
        failed,
    }
}

#[test]
fn only_a_desktops_yes_takes_the_offer() {
    assert_eq!(sent(done(false)), Sent::Taken);
    // A conflict or no desktop is a failure, tried again when the mesh changes.
    assert_eq!(sent(done(true)), Sent::Failed);
}
