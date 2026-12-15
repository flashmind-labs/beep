use super::*;

#[test]
fn a_discovery_file_names_the_avd_and_its_grpc_service() {
    let text = "emulator.build=14788078\n\
        avd.id=Pixel_9_Pro\n\
        port.serial=5554\n\
        avd.name=Pixel_9_Pro\n\
        avd.dir=/path/to/avd/Pixel_9_Pro.avd\n\
        cmdline=\"/path/to/qemu\" \"-avd\" \"Pixel_9_Pro\" \"-no-window\"\n\
        grpc.token=c2VjcmV0+dG9rZW4=\n\
        grpc.port=8554\n";
    let running = parse_discovery(text).expect("parsed");
    assert_eq!(running.avd, "Pixel_9_Pro");
    assert_eq!(running.port, 8554);
    assert_eq!(running.console, Some(5554));
    assert_eq!(running.token.expose_secret(), "c2VjcmV0+dG9rZW4=");
    assert_eq!(
        running.dir,
        Some(PathBuf::from("/path/to/avd/Pixel_9_Pro.avd"))
    );
}

#[test]
fn an_emulator_without_a_grpc_token_is_not_reached() {
    assert!(parse_discovery("avd.name=Pixel_7\ngrpc.port=8554\n").is_none());
}

#[test]
fn an_avd_config_gives_its_name_and_android_release() {
    let text = "avd.ini.displayname=Pixel 9 Pro\nhw.lcd.width=1280\ntarget=android-36\n";
    let config = AvdConfig::parse(text).expect("parsed");
    assert_eq!(config.name.as_deref(), Some("Pixel 9 Pro"));
    assert_eq!(config.os.as_deref(), Some("Android 16"));

    let unnamed = device(
        "Pixel_7".to_owned(),
        DeviceState::Off,
        AvdConfig::parse("target=android-34\n"),
    );
    assert_eq!(unnamed.name, "Pixel 7");
    assert_eq!(unnamed.os.as_deref(), Some("Android 14"));
}

#[test]
fn api_levels_read_as_android_releases() {
    assert_eq!(android_version("36.1").as_deref(), Some("Android 16"));
    assert_eq!(android_version("32").as_deref(), Some("Android 12L"));
    assert_eq!(android_version("28").as_deref(), Some("API 28"));
    assert_eq!(android_version("CANARY"), None);
}

#[test]
fn a_touch_lands_on_a_pixel_of_the_screen() {
    assert_eq!(pixel(1280.0, 1280), 1279);
    assert_eq!(pixel(-3.0, 1280), 0);
    assert_eq!(pixel(639.6, 1280), 640);
}

#[test]
fn native_video_uses_the_active_default_display_and_even_scaled_dimensions() {
    let printed = r#"mOverrideDisplayInfo=DisplayInfo{"Built-in Screen", displayId 0, real 2400 x 1080, rotation 1, state ON}
mOverrideDisplayInfo=DisplayInfo{"External Screen", displayId 2, real 1920 x 1080, rotation 0, state ON}"#;
    assert_eq!(
        video_geometry(printed).expect("geometry"),
        VideoGeometry {
            width: 2400,
            height: 1080,
            turn: Turn::Left,
            display_id: None,
        }
    );
    let foldable = r#"mPhysicalDisplayId=111
mState=OFF
mPhysicalDisplayId=222
mState=DOZE
mOverrideDisplayInfo=DisplayInfo{"Inner", displayId 0, uniqueId "local:111", real 1968 x 2184, rotation 0, state OFF}
mOverrideDisplayInfo=DisplayInfo{"Cover", displayId 1, uniqueId "local:222", real 1080 x 2520, rotation 0, state DOZE}"#;
    assert_eq!(
        video_geometry(foldable).expect("foldable geometry"),
        VideoGeometry {
            width: 1080,
            height: 2520,
            turn: Turn::Upright,
            display_id: Some("222".to_owned()),
        }
    );
    assert_eq!(video_size(2400, 1080, 800).expect("scaled"), (800, 360));
    assert_eq!(video_size(101, 201, 800).expect("native"), (100, 200));
    assert!(video_geometry("no display").is_err());
    assert!(video_size(0, 0, 800).is_err());
}
