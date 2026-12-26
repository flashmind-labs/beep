/// Sets `cfg(mobile)` and `cfg(desktop)`, as Tauri's build does for its own crate.
fn main() {
    println!("cargo:rustc-check-cfg=cfg(mobile)");
    println!("cargo:rustc-check-cfg=cfg(desktop)");

    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();

    if matches!(os.as_str(), "ios" | "android") {
        println!("cargo:rustc-cfg=mobile");
    } else {
        println!("cargo:rustc-cfg=desktop");
    }
}
