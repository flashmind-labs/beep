use super::*;

fn png(name: &str, len: usize) -> Upload {
    let mut data = b"\x89PNG\r\n\x1a\n".to_vec();
    data.resize(len.max(data.len()), 0);
    Upload {
        name: name.into(),
        mime: "image/png".into(),
        data,
    }
}

#[test]
fn the_node_refuses_images_the_server_would() {
    let text = || "look".to_owned();
    let ok = Prompt::with_images(text(), vec![png("a.png", 100)]).unwrap();
    assert_eq!(ok.images.len(), 1);

    let many: Vec<_> = (0..8).map(|i| png(&format!("{i}.png"), 10)).collect();
    let ok = Prompt::with_images(text(), many).unwrap();
    assert_eq!(ok.images.len(), 8);

    let too_much = vec![
        png("one.png", beep_proto::MAX_AGENT_IMAGE),
        png(
            "two.png",
            beep_proto::MAX_AGENT_IMAGES_TOTAL - beep_proto::MAX_AGENT_IMAGE + 1,
        ),
    ];
    let refused = Prompt::with_images(text(), too_much).unwrap_err();
    assert!(refused.starts_with("The images are over"), "{refused}");

    let big = png("big.png", beep_proto::MAX_AGENT_IMAGE + 1);
    let refused = Prompt::with_images(text(), vec![big]).unwrap_err();
    assert!(refused.starts_with("big.png is over"), "{refused}");

    let mut fake = png("fake.png", 10);
    fake.mime = "image/jpeg".into();
    let refused = Prompt::with_images(text(), vec![fake]).unwrap_err();
    assert!(refused.contains("not the image/jpeg"), "{refused}");

    let mut svg = png("x.svg", 10);
    svg.mime = "image/svg+xml".into();
    assert!(Prompt::with_images(text(), vec![svg]).is_err());
}

#[test]
fn steering_requires_advertising_and_a_version_with_the_idle_fallback() {
    for (name, version, supported, expected) in [
        (
            "@agentclientprotocol/codex-acp",
            "2.4.0",
            true,
            Steering::Method,
        ),
        (
            "@agentclientprotocol/codex-acp",
            "2.3.0",
            true,
            Steering::None,
        ),
        (
            "@agentclientprotocol/claude-agent-acp",
            "0.65.0",
            true,
            Steering::Method,
        ),
        (
            "@agentclientprotocol/claude-agent-acp",
            "0.64.0",
            true,
            Steering::None,
        ),
        (
            "@agentclientprotocol/codex-acp",
            "2.4.0",
            false,
            Steering::None,
        ),
        (
            "@agentclientprotocol/codex-acp",
            "2.4.0-beta.1",
            true,
            Steering::None,
        ),
        ("other-agent", "3.0.0", true, Steering::None),
        ("flsh", "0.2.13", true, Steering::None),
        ("flsh", "0.2.14", true, Steering::Method),
        ("flsh", "0.2.14", false, Steering::None),
        ("Antigravity ACP Server", "1.4.12", false, Steering::None),
        ("Antigravity ACP Server", "1.5.0", false, Steering::Prompt),
        ("Antigravity ACP Server", "1.5.20", false, Steering::Prompt),
    ] {
        let initialized = serde_json::from_value(json!({
            "protocolVersion": 1,
            "agentCapabilities": {},
            "agentInfo": {"name": name, "version": version},
            "_meta": {"steering": {"supported": supported}},
        }))
        .unwrap();
        assert_eq!(steering_mode(&initialized), expected, "{name} {version}");
    }
}
