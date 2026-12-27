use serde_json::json;

use super::*;

fn add(subscriptions: &mut Subscriptions, id: u32, name: &str) -> Result<(), TopicError> {
    subscriptions.add(id, &json!({ "name": name, "key": "s" }).to_string())
}

#[test]
fn session_topics_need_the_permission() {
    let mut without = Subscriptions::new(&[Permission::UiAdd]);
    let mut with = Subscriptions::new(&[Permission::SessionsRead]);

    for name in ["agents", "agent", "session.turn"] {
        assert!(matches!(
            add(&mut without, 1, name),
            Err(TopicError::Denied {
                permission: Permission::SessionsRead,
                ..
            })
        ));
        assert_eq!(add(&mut with, 1, name), Ok(()));
    }
}
