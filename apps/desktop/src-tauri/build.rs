use std::path::PathBuf;

fn main() {
    // A released app carries the matching `octet` program inside it, so one
    // downloaded file sets up everything (see src/setup.rs). The release
    // build says where that program is; a development build carries nothing
    // and uses the `octet` built beside it.
    println!("cargo:rerun-if-env-changed=OCTET_EMBED_CLI");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR is set by cargo")).join("octet-cli.bin");
    match std::env::var_os("OCTET_EMBED_CLI").filter(|path| !path.is_empty()) {
        Some(path) => {
            let path = PathBuf::from(path);
            println!("cargo:rerun-if-changed={}", path.display());
            std::fs::copy(&path, &out)
                .unwrap_or_else(|err| panic!("cannot read OCTET_EMBED_CLI ({}): {err}", path.display()));
        }
        None => std::fs::write(&out, b"").expect("cannot write to OUT_DIR"),
    }
    tauri_build::build();
}
