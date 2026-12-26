use super::*;

fn prompt(text: &str) -> Prompt {
    Prompt::from(text.to_owned())
}

#[test]
fn a_stop_not_from_the_user_takes_back_the_steer_in_flight() {
    let mut backlog = Backlog::default();
    backlog.push(prompt("queued"), false);
    backlog.push(prompt("steer"), true);
    backlog.begin_steer(prompt("sent"), None);

    backlog.cancel(false);

    assert_eq!(backlog.waiting(), 0);
    assert!(backlog.take_steering().unwrap().dropped);
}

#[test]
fn a_stop_from_the_user_keeps_the_steers() {
    let mut backlog = Backlog::default();
    backlog.push(prompt("queued"), false);
    backlog.push(prompt("steer"), true);
    backlog.begin_steer(prompt("sent"), None);

    backlog.cancel(true);

    assert_eq!(backlog.messages(), ["sent", "steer"]);
    assert!(!backlog.take_steering().unwrap().dropped);
}

#[test]
fn steers_behind_one_being_taken_back_survive_the_end_of_the_session() {
    let mut backlog = Backlog::default();
    backlog.push(prompt("queued"), false);
    backlog.push(prompt("newer"), true);
    backlog.begin_steer(prompt("sent"), None);
    let (done, _asked) = oneshot::channel();
    let steer = backlog.steering_mut().unwrap();
    steer.dropped = true;
    steer.taking_back = Some(TakingBack {
        behind: [prompt("behind")].into(),
        done,
    });

    // Another app cannot take back the same ones meanwhile.
    let (second, mut refused) = oneshot::channel();
    backlog.take_back(&["behind".to_owned()], second).unwrap();
    assert!(refused.try_recv().unwrap().is_err());

    let kept: Vec<String> = backlog.drain().map(|prompt| prompt.text).collect();

    assert_eq!(kept, ["behind", "newer", "queued"]);
}

#[test]
fn steers_given_back_after_the_user_was_told_it_failed_wait_again() {
    let mut backlog = Backlog::default();
    backlog.begin_steer(prompt("sent"), None);
    let mut steer = backlog.take_steering().unwrap();
    let (done, asked) = oneshot::channel();
    steer.dropped = true;
    steer.taking_back = Some(TakingBack {
        behind: [prompt("behind")].into(),
        done,
    });
    drop(asked);

    backlog.taken_back(&mut steer);

    assert!(!steer.dropped);
    assert_eq!(backlog.messages(), ["behind"]);
}

#[test]
fn what_waits_is_listed_steering_first_then_steers_then_queue() {
    let mut backlog = Backlog::default();
    backlog.push(prompt("queued"), false);
    backlog.push(prompt("steer"), true);
    backlog.begin_steer(prompt("sent"), None);

    assert_eq!(backlog.messages(), ["sent", "steer", "queued"]);
}

#[test]
fn a_steer_the_agent_has_not_taken_goes_on_with_the_session() {
    let mut backlog = Backlog::default();
    backlog.push(prompt("queued"), false);
    backlog.push(prompt("steer"), true);
    backlog.begin_steer(prompt("sent"), None);

    let kept: Vec<Prompt> = backlog.drain().collect();

    assert_eq!(kept, [prompt("sent"), prompt("steer"), prompt("queued")]);
}
