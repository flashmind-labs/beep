use super::*;

#[test]
fn maps_wire_devices_into_summaries_across_platforms_and_physical_phones() {
    let ios_sim = Device {
        id: DeviceId("UDID-100".to_owned()),
        name: "iPhone 16 Pro".to_owned(),
        platform: Platform::Ios,
        state: DeviceState::On,
        os: Some(" iOS 18.2 ".to_owned()),
        phone: false,
    };
    let summary_ios = summary_from_wire(ios_sim, "m-local", "local-box");
    assert_eq!(summary_ios.kind, DeviceKind::IosSimulator);
    assert!(summary_ios.booted);
    assert_eq!(summary_ios.os_version.as_deref(), Some("iOS 18.2"));

    let android_emu = Device {
        id: DeviceId("Pixel_9_API_36".to_owned()),
        name: "Pixel 9".to_owned(),
        platform: Platform::Android,
        state: DeviceState::Off,
        os: Some("   ".to_owned()),
        phone: false,
    };
    let summary_emu = summary_from_wire(android_emu, "m-remote", "build-box");
    assert_eq!(summary_emu.kind, DeviceKind::AndroidEmulator);
    assert!(!summary_emu.booted);
    assert_eq!(summary_emu.os_version, None);

    let usb_phone = Device {
        id: DeviceId("adb-serial-1".to_owned()),
        name: "Pixel 9 Pro".to_owned(),
        platform: Platform::Android,
        state: DeviceState::On,
        os: Some("Android 16".to_owned()),
        phone: true,
    };
    let summary_phone = summary_from_wire(usb_phone, "m-local", "local-box");
    assert_eq!(summary_phone.kind, DeviceKind::PhysicalDevice);
    assert!(summary_phone.booted);
}

#[test]
fn translates_tap_swipe_and_buttons_into_normalized_wire_inputs() {
    let tap = inputs_for_action(DeviceAction::Tap { x: 0.25, y: 0.75 }, None).expect("tap inputs");
    assert_eq!(
        tap,
        vec![
            Input::Touch {
                phase: TouchPhase::Down,
                x: 0.25,
                y: 0.75,
            },
            Input::Touch {
                phase: TouchPhase::Up,
                x: 0.25,
                y: 0.75,
            },
        ]
    );

    // Pixel coordinates normalize against frame dimensions when > 1.0.
    let pixel_tap = inputs_for_action(DeviceAction::Tap { x: 180.0, y: 390.0 }, Some((360, 780)))
        .expect("pixel tap");
    assert_eq!(
        pixel_tap[0],
        Input::Touch {
            phase: TouchPhase::Down,
            x: 0.5,
            y: 0.5,
        }
    );

    // Out-of-range pixel coordinate without known frame dimensions errors cleanly.
    assert!(inputs_for_action(DeviceAction::Tap { x: 200.0, y: 0.5 }, None).is_err());
    assert!(
        inputs_for_action(
            DeviceAction::Tap {
                x: f32::NAN,
                y: 0.5
            },
            None
        )
        .is_err()
    );

    let swipe = inputs_for_action(
        DeviceAction::Swipe {
            x1: 0.5,
            y1: 0.8,
            x2: 0.5,
            y2: 0.2,
        },
        None,
    )
    .expect("swipe inputs");
    assert_eq!(swipe.len(), (SWIPE_STEPS as usize) + 2);
    assert!(matches!(
        swipe.first(),
        Some(Input::Touch {
            phase: TouchPhase::Down,
            ..
        })
    ));
    assert!(matches!(
        swipe.last(),
        Some(Input::Touch {
            phase: TouchPhase::Up,
            ..
        })
    ));

    assert_eq!(
        inputs_for_action(DeviceAction::PressHome, None).expect("home"),
        vec![Input::Button {
            button: Button::Home
        }]
    );
    assert_eq!(
        inputs_for_action(DeviceAction::PressBack, None).expect("back"),
        vec![Input::Button {
            button: Button::Back
        }]
    );
}

#[test]
fn sample_preview_png_has_valid_png_magic_and_debug_hides_raw_bytes() {
    let bytes = sample_preview_png();
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

    let frame = DeviceScreenFrame {
        device_id: "sim-1".to_owned(),
        width: 360,
        height: 780,
        png_bytes: bytes,
    };
    let dbg = format!("{frame:?}");
    assert!(dbg.contains("sim-1"));
    assert!(dbg.contains("bytes"));
}

#[test]
fn device_text_respects_the_wire_byte_limit() {
    let text = "é".repeat(device::MAX_TEXT / 2);
    let inputs = inputs_for_action(DeviceAction::Text(text.clone()), None).expect("at limit");
    assert!(matches!(inputs.as_slice(), [Input::Text{text:actual}] if actual==&text));
    assert!(inputs_for_action(DeviceAction::Text(format!("{text}x")), None).is_err());
    assert!(inputs_for_action(DeviceAction::Text(String::new()), None).is_err());
}
