use super::*;
use std::sync::mpsc::sync_channel;

#[test]
fn a_caller_that_waits_hears_that_the_web_cannot_open() {
    let (answer_to, answered) = sync_channel(1);

    let reveal = HostEvent::Reveal {
        view: None,
        path: PathBuf::from("/srv/project"),
        answer: Some(answer_to),
    };
    answer(reveal, None);

    let error = answered
        .try_recv()
        .expect("an answer")
        .expect_err("refused");
    assert!(error.to_string().contains(UNAVAILABLE));
}
