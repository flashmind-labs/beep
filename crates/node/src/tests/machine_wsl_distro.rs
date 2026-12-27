use super::*;

#[test]
fn a_name_is_what_wsl_registers() {
    assert!("Ubuntu-24.04".parse::<DistroName>().is_ok());
    assert!("my_distro".parse::<DistroName>().is_ok());
    assert_eq!("".parse::<DistroName>(), Err(NameError::Empty));
    for bad in ["two words", "-d", "a;b", "Ubuntu\n"] {
        assert_eq!(
            bad.parse::<DistroName>(),
            Err(NameError::Invalid(bad.to_owned()))
        );
    }
}
