//! Finding a browser on this computer.
//!
//! Windows: Microsoft Edge, then Google Chrome, each where its installer puts
//! it (for the whole machine, then for the user), then the one Octet
//! downloaded. Linux: an installed Chrome or Chromium on `PATH`, then the
//! downloaded one; a Chromium that is a Snap package does not count (its
//! confinement keeps it from Octet's profile folder and private pipe, and on
//! Ubuntu `chromium-browser` is often only a script that asks for the Snap).
//! The registry is never read.
//!
//! In a debug build only, `OCTET_BROWSER_BIN` names the browser to use (a
//! name that is not there means "none found"), `OCTET_BROWSER_IGNORE_INSTALLED=1`
//! looks only at the downloaded one, and `OCTET_BROWSER_ARGS` adds flags; a
//! release build has no code that reads any of them.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// What kind of browser was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Edge,
    Chrome,
    Chromium,
    /// The one Octet downloaded into `<home>/browser/`.
    Downloaded,
    /// Named by `OCTET_BROWSER_BIN` (debug builds only).
    Named,
}

impl Kind {
    /// The browser's name for a person.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Edge => "Microsoft Edge",
            Kind::Chrome => "Google Chrome",
            Kind::Chromium => "Chromium",
            Kind::Downloaded => "the browser Octet downloaded",
            Kind::Named => "the browser named by OCTET_BROWSER_BIN",
        }
    }
}

/// A browser that is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub kind: Kind,
    pub path: PathBuf,
}

/// The folder under Octet's home where a downloaded browser lives.
pub fn download_folder(home: &Path) -> PathBuf {
    home.join("browser")
}

/// Where a downloaded browser's program is looked for, inside
/// [`download_folder`]: the folder Google's "Chrome for Testing" archive for
/// this kind of computer unpacks to (`chrome-win64/chrome.exe`,
/// `chrome-linux64/chrome`, `chrome-linux-arm64/chrome`).
fn downloaded(home: &Path) -> Vec<PathBuf> {
    let folder = download_folder(home);
    crate::download::platform()
        .map(|platform| folder.join(crate::download::program_in(platform)))
        .into_iter()
        .collect()
}

/// Whether a program on `PATH` is a Snap package's: it resolves to
/// somewhere under `/snap/`, or it is a script (`#!`) that runs one.
/// `resolved` is the path with its links followed, `head` the start of the
/// file.
fn snap_like(resolved: &Path, head: &[u8]) -> bool {
    if resolved.starts_with("/snap") {
        return true;
    }
    head.starts_with(b"#!") && head.windows(6).any(|window| window == b"/snap/")
}

/// Whether the browser at `path` can be used (on Linux: is no Snap).
fn usable(kind: Kind, path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    if !cfg!(target_os = "linux") || kind == Kind::Downloaded {
        return true;
    }
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut head = vec![0u8; 4096];
    let read = std::fs::File::open(&resolved)
        .and_then(|mut file| std::io::Read::read(&mut file, &mut head))
        .unwrap_or(0);
    head.truncate(read);
    !snap_like(&resolved, &head)
}

/// Whether a debug build was told to look only at the downloaded browser.
/// Always `false` in a release build.
pub fn ignore_installed() -> bool {
    cfg!(debug_assertions)
        && std::env::var_os("OCTET_BROWSER_IGNORE_INSTALLED").is_some_and(|value| value == "1")
}

/// The places looked at, in order, with what each would be. `var` reads an
/// environment variable (handed in so that the rule can be tested).
fn candidates(home: &Path, var: &dyn Fn(&str) -> Option<OsString>) -> Vec<(Kind, PathBuf)> {
    let mut list = Vec::new();
    if cfg!(windows) {
        let roots = |names: &[&str]| -> Vec<PathBuf> {
            names
                .iter()
                .filter_map(|name| var(name))
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .collect()
        };
        let machine = roots(&["ProgramFiles(x86)", "ProgramFiles", "ProgramW6432"]);
        let user = roots(&["LOCALAPPDATA"]);
        for root in machine.iter().chain(&user) {
            list.push((Kind::Edge, root.join(r"Microsoft\Edge\Application\msedge.exe")));
        }
        for root in machine.iter().chain(&user) {
            list.push((Kind::Chrome, root.join(r"Google\Chrome\Application\chrome.exe")));
        }
    } else if cfg!(target_os = "macos") {
        let mut app_roots = vec![PathBuf::from("/Applications")];
        if let Some(home) = var("HOME").filter(|value| !value.is_empty()) {
            app_roots.push(PathBuf::from(home).join("Applications"));
        }
        for (kind, rel) in [
            (Kind::Chrome, "Google Chrome.app/Contents/MacOS/Google Chrome"),
            (Kind::Edge, "Microsoft Edge.app/Contents/MacOS/Microsoft Edge"),
            (Kind::Chromium, "Chromium.app/Contents/MacOS/Chromium"),
        ] {
            for root in &app_roots {
                list.push((kind, root.join(rel)));
            }
        }
        let path = var("PATH").unwrap_or_default();
        for (kind, name) in [(Kind::Chrome, "google-chrome"), (Kind::Chromium, "chromium")] {
            for folder in std::env::split_paths(&path) {
                if !folder.as_os_str().is_empty() {
                    list.push((kind, folder.join(name)));
                }
            }
        }
    } else {
        let path = var("PATH").unwrap_or_default();
        for (kind, name) in [
            (Kind::Chrome, "google-chrome-stable"),
            (Kind::Chrome, "google-chrome"),
            (Kind::Chromium, "chromium"),
            (Kind::Chromium, "chromium-browser"),
        ] {
            for folder in std::env::split_paths(&path) {
                if !folder.as_os_str().is_empty() {
                    list.push((kind, folder.join(name)));
                }
            }
        }
    }
    for path in downloaded(home) {
        list.push((Kind::Downloaded, path));
    }
    let mut seen = std::collections::HashSet::new();
    list.retain(|(_, path)| seen.insert(path.clone()));
    list
}

/// The browser to use, or `None` when there is none. `home` is Octet's home
/// folder (for the downloaded one).
pub fn find(home: &Path) -> Option<Found> {
    #[cfg(debug_assertions)]
    if let Some(named) = std::env::var_os("OCTET_BROWSER_BIN").filter(|value| !value.is_empty()) {
        let path = PathBuf::from(named);
        return path.is_file().then_some(Found { kind: Kind::Named, path });
    }
    let only_downloaded = ignore_installed();
    candidates(home, &|name| std::env::var_os(name))
        .into_iter()
        .filter(|(kind, _)| !only_downloaded || *kind == Kind::Downloaded)
        .find(|(kind, path)| usable(*kind, path))
        .map(|(kind, path)| Found { kind, path })
}

/// An installed browser (Edge, Chrome or Chromium, never the downloaded
/// one), the first that would be used if it were there.
pub fn find_installed(home: &Path) -> Option<Found> {
    if ignore_installed() {
        return None;
    }
    candidates(home, &|name| std::env::var_os(name))
        .into_iter()
        .filter(|(kind, _)| *kind != Kind::Downloaded)
        .find(|(kind, path)| usable(*kind, path))
        .map(|(kind, path)| Found { kind, path })
}

/// The flags of `OCTET_BROWSER_ARGS` (debug builds only; empty otherwise).
pub fn extra_args_from_env() -> Vec<String> {
    #[cfg(debug_assertions)]
    if let Ok(value) = std::env::var("OCTET_BROWSER_ARGS") {
        return split_args(&value);
    }
    Vec::new()
}

/// Split flags at blanks; double quotes keep blanks inside one flag
/// (`"--host-resolver-rules=MAP other.test 127.0.0.1" --mute-audio`).
pub fn split_args(text: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    args.push(std::mem::take(&mut current));
                    any = false;
                }
            }
            c => {
                current.push(c);
                any = true;
            }
        }
    }
    if any {
        args.push(current);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_are_split_at_blanks_outside_quotes() {
        assert_eq!(
            split_args(r#"  --a "--host-resolver-rules=MAP other.test 127.0.0.1"   --b=1 "#),
            ["--a", "--host-resolver-rules=MAP other.test 127.0.0.1", "--b=1"]
        );
        assert!(split_args("   ").is_empty());
        assert_eq!(split_args(r#""""#), [""]);
    }

    #[cfg(windows)]
    #[test]
    fn windows_looks_for_edge_then_chrome_then_the_download() {
        let var = |name: &str| -> Option<OsString> {
            match name {
                "ProgramFiles(x86)" => Some(r"C:\PF86".into()),
                "ProgramFiles" | "ProgramW6432" => Some(r"C:\PF".into()),
                "LOCALAPPDATA" => Some(r"C:\Users\sam\AppData\Local".into()),
                _ => None,
            }
        };
        let list = candidates(Path::new(r"C:\Users\sam\.octet"), &var);
        let shown: Vec<(Kind, String)> =
            list.iter().map(|(kind, path)| (*kind, path.display().to_string())).collect();
        assert_eq!(
            shown,
            [
                (Kind::Edge, r"C:\PF86\Microsoft\Edge\Application\msedge.exe".to_string()),
                (Kind::Edge, r"C:\PF\Microsoft\Edge\Application\msedge.exe".to_string()),
                (Kind::Edge, r"C:\Users\sam\AppData\Local\Microsoft\Edge\Application\msedge.exe".to_string()),
                (Kind::Chrome, r"C:\PF86\Google\Chrome\Application\chrome.exe".to_string()),
                (Kind::Chrome, r"C:\PF\Google\Chrome\Application\chrome.exe".to_string()),
                (
                    Kind::Chrome,
                    r"C:\Users\sam\AppData\Local\Google\Chrome\Application\chrome.exe".to_string()
                ),
                (Kind::Downloaded, r"C:\Users\sam\.octet\browser\chrome-win64\chrome.exe".to_string()),
            ]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_looks_on_the_path_then_at_the_download() {
        let var = |name: &str| -> Option<OsString> { (name == "PATH").then(|| "/usr/bin:/snap/bin".into()) };
        let list = candidates(Path::new("/home/sam/.octet"), &var);
        assert_eq!(list[0], (Kind::Chrome, PathBuf::from("/usr/bin/google-chrome-stable")));
        assert_eq!(list[1], (Kind::Chrome, PathBuf::from("/snap/bin/google-chrome-stable")));
        assert_eq!(list[4], (Kind::Chromium, PathBuf::from("/usr/bin/chromium")));
        let program = if cfg!(target_arch = "aarch64") { "chrome-linux-arm64" } else { "chrome-linux64" };
        assert_eq!(
            list.last().unwrap(),
            &(Kind::Downloaded, PathBuf::from(format!("/home/sam/.octet/browser/{program}/chrome")))
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_looks_in_applications_then_path() {
        let var = |name: &str| -> Option<OsString> {
            match name {
                "HOME" => Some("/Users/sam".into()),
                "PATH" => Some("/opt/homebrew/bin".into()),
                _ => None,
            }
        };
        let list = candidates(Path::new("/Users/sam/.octet"), &var);
        assert_eq!(
            list[0],
            (Kind::Chrome, PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"))
        );
        assert_eq!(
            list[1],
            (
                Kind::Chrome,
                PathBuf::from("/Users/sam/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")
            )
        );
        assert_eq!(
            list[2],
            (Kind::Edge, PathBuf::from("/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"))
        );
    }

    #[test]
    fn a_snap_package_does_not_count_as_a_browser() {
        let script = b"#!/bin/sh\nif ! [ -x /snap/bin/chromium ]; then\n  echo \"Command '$0' requires the chromium snap to be installed.\"\nfi\nexec /snap/bin/chromium \"$@\"\n";
        assert!(snap_like(Path::new("/usr/bin/chromium-browser"), script));
        assert!(snap_like(Path::new("/snap/chromium/3001/usr/lib/chromium-browser/chrome"), b"\x7fELF"));
        // Google's own launcher is a script too, but runs what is in /opt.
        let google = b"#!/bin/bash\nHERE=\"/opt/google/chrome\"\nexec -a \"$0\" \"$HERE/chrome\" \"$@\"\n";
        assert!(!snap_like(Path::new("/opt/google/chrome/google-chrome"), google));
        assert!(!snap_like(Path::new("/usr/lib/chromium/chromium"), b"\x7fELF\x02\x01/snap/"));
        assert!(!snap_like(Path::new("/usr/bin/snapper"), b""));
    }
}
