fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/platform/spaces.m");
        cc::Build::new()
            .file("src/platform/spaces.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("beep_spaces");
    }
}
