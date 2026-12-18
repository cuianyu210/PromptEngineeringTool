fn main() {
    // Workspace feature unification can link TaskDialogIndirect from comctl32 v6.
    // A Rust lib-test has no host application's Tauri manifest; without its own
    // activation context Windows loads comctl32 v5 and exits with 0xc0000139.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        let manifest = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("windows/test.manifest");
        println!("cargo:rerun-if-changed={}", manifest.display());
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
    }
    // Crypto is native-only: never generate WebView allow permissions.
    tauri_plugin::Builder::new(&[])
        .android_path("android")
        .build();
}
