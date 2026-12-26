use super::*;

#[test]
fn turning_one_skill_off_keeps_the_others() {
    let skills: Vec<LibrarySkill> = ["lint", "review"]
        .map(|name| LibrarySkill {
            name: name.to_owned(),
            description: String::new(),
        })
        .into();

    let one = toggle_skill(&Pick::All, "lint", false, &skills);

    assert_eq!(one, Pick::Only(["review".to_owned()].into()));
    assert_eq!(toggle_skill(&one, "review", false, &skills), Pick::None);
    assert!(covers_all(
        &toggle_skill(&one, "lint", true, &skills),
        &skills
    ));
    assert!(!covers_all(&Pick::All, &[]));
}
