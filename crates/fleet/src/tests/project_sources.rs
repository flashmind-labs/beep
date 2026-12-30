use super::*;

const OLD: &str = "https://github.com/example/project";
const NEW: &str = "https://forge.example.com/team/project";

fn on_disk(first: &str, second: &str) -> CheckoutSources {
    let a = iroh::SecretKey::generate().public();
    let b = iroh::SecretKey::generate().public();
    [
        ((a, "/srv/first".into()), first.to_owned()),
        ((b, "/srv/second".into()), second.to_owned()),
    ]
    .into()
}

#[test]
fn an_edited_origin_switches_the_source_and_stale_checkouts_do_not_switch_it_back() {
    let before = on_disk(OLD, OLD);
    let mut edited = before.clone();
    *edited.values_mut().next().unwrap() = NEW.to_owned();
    assert_eq!(next_source(OLD, &before, &edited, 2), Some(NEW));
    assert_eq!(next_source(NEW, &edited, &edited, 2), None);
    assert_eq!(next_source(NEW, &CheckoutSources::new(), &edited, 2), None);
}
