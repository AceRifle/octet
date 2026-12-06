//! Updating Octet without interrupting running work.
//!
//! - Every release file is signed; [`sign`] verifies it against the public
//!   key compiled into this program before anything is installed.
//! - Versions are installed side by side under `versions/<version>/`
//!   ([`install`]); a small pointer file says which one is current. Nothing
//!   that is running is ever overwritten.
//! - [`release`] talks to GitHub Releases.
//! - [`cloudflared`] fetches Octet's own pinned copy of Cloudflare's
//!   `cloudflared` (for `octet connect publish`).

pub mod cloudflared;
pub mod install;
pub mod release;
pub mod sign;
pub mod uninstall;

/// Public half of the release signing key. The private half exists only as a
/// GitHub Actions secret and in the owner's offline backup.
pub const RELEASE_PUBLIC_KEY: &str = include_str!("release_key.pub");

/// GitHub repository that publishes releases.
pub const DEFAULT_REPO: &str = "AceRifle/octet";

/// Platform name used in release file names.
pub const TARGET: &str = if cfg!(all(windows, target_arch = "x86_64")) {
    "x86_64-pc-windows-msvc"
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    "x86_64-unknown-linux-gnu"
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
    "aarch64-unknown-linux-gnu"
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    "aarch64-apple-darwin"
} else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    "x86_64-apple-darwin"
} else {
    "unsupported"
};

/// Release file holding the desktop app for this platform. On Windows it is
/// `Octet-Setup.exe`; on macOS it is the signed `Octet.app` tarball
/// (`Octet-<target>.tar.gz`, matching the `.dmg` built beside it).
pub const DESKTOP_ASSET: &str = if cfg!(windows) {
    "Octet-Setup.exe"
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    "Octet-aarch64-apple-darwin.tar.gz"
} else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    "Octet-x86_64-apple-darwin.tar.gz"
} else {
    "Octet-Setup.exe"
};

/// The platform name the desktop app's file is signed for.
pub const DESKTOP_TARGET: &str = if cfg!(windows) {
    "desktop-x86_64-pc-windows-msvc"
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    "desktop-aarch64-apple-darwin"
} else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    "desktop-x86_64-apple-darwin"
} else {
    "desktop-x86_64-pc-windows-msvc"
};

/// Name of the release file for a platform, e.g. `octet-x86_64-pc-windows-msvc.exe`.
pub fn asset_name(target: &str) -> String {
    if target.contains("windows") {
        format!("octet-{target}.exe")
    } else {
        format!("octet-{target}")
    }
}

/// `true` when `candidate` is a newer version than `current` (plain
/// `major.minor.patch`, an optional leading `v` is ignored).
pub fn is_newer(candidate: &str, current: &str) -> bool {
    parse_version(candidate) > parse_version(current)
}

fn parse_version(text: &str) -> (u64, u64, u64) {
    let core = text.trim().trim_start_matches('v');
    let core = core.split(['-', '+']).next().unwrap_or(core);
    let mut parts = core.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_ordering() {
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "v0.1.1"));
        assert!(is_newer("0.10.0", "0.9.0"));
    }

    #[test]
    fn asset_names() {
        assert_eq!(asset_name("x86_64-pc-windows-msvc"), "octet-x86_64-pc-windows-msvc.exe");
        assert_eq!(asset_name("x86_64-unknown-linux-gnu"), "octet-x86_64-unknown-linux-gnu");
    }
}
