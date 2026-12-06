fn main() {
    // Tauri is a dependency on Windows, macOS, Android, and iOS (see Cargo.toml);
    // on Linux the crate is empty and there is nothing to prepare.
    let target = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if matches!(target.as_str(), "windows" | "macos" | "android" | "ios") {
        tauri_build::build();
    }
}
