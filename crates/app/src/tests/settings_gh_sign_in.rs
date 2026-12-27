use super::*;

#[test]
fn the_code_and_page_are_read_from_gh() {
    let mut prompt = Prompt::default();
    assert_eq!(
        prompt.read("! First copy your one-time code: AB23-77BA"),
        None
    );
    assert_eq!(
        prompt
            .read("Open this URL to continue in your web browser: https://github.com/login/device"),
        Some(DeviceCode {
            code: "AB23-77BA".into(),
            url: "https://github.com/login/device".into(),
        })
    );
    // Once only, however gh repeats itself.
    assert_eq!(
        prompt.read("! First copy your one-time code: AB23-77BA"),
        None
    );
}

#[test]
fn only_github_pages_open() {
    assert_eq!(
        parse_device_url("Open this URL: https://github.com/login/device.").map(|u| u.to_string()),
        Some("https://github.com/login/device".into())
    );
    assert_eq!(
        parse_device_url("Open https://example.com/login/device"),
        None
    );
    assert_eq!(
        parse_device_url("Open http://github.com/login/device"),
        None
    );
    assert_eq!(parse_device_url("no link here"), None);
}
