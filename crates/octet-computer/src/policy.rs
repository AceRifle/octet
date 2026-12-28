//! Permanent exclusion blocklist, Sentinel high-privilege app classifier, and
//! window coordinate normalization.

use crate::{Rect, WindowInfo};
use anyhow::{bail, Result};

const OCTET_APPS: &[&str] = &["octet", "octet-desktop", "octet_desktop"];

const PASSWORD_MANAGERS: &[&str] = &[
    "1password",
    "1password 7",
    "1password 8",
    "1password-browser-support",
    "bitwarden",
    "bitwarden-desktop",
    "keepass",
    "keepassxc",
    "dashlane",
    "lastpass",
    "enpass",
    "enpass-desktop",
    "nordpass",
    "roboform",
    "keeper",
    "keeperpasswordmanager",
    "protonpass",
    "proton pass",
    "keychain access",
    "credential manager",
    "windows security",
    "seahorse",
    "gnome-keyring",
    "gnome-keyring-daemon",
];

const OS_SECURITY_PROMPTS: &[&str] = &[
    "consent",
    "logonui",
    "securityagent",
    "authhost",
    "polkit",
    "polkit-gnome-authentication-agent-1",
    "polkit-kde-authentication-agent-1",
    "pkexec",
    "gksudo",
    "uac",
    "credentialuibroker",
    "lockapp",
    "screensaverengine",
];

const SENTINEL_TERMINALS: &[&str] = &[
    "cmd",
    "powershell",
    "pwsh",
    "windowsterminal",
    "windows terminal",
    "wt",
    "terminal",
    "iterm",
    "iterm2",
    "warp",
    "kitty",
    "alacritty",
    "wezterm",
    "wezterm-gui",
    "gnome-terminal",
    "gnome-terminal-server",
    "konsole",
    "xterm",
    "xfce4-terminal",
    "foot",
    "tilix",
];

const SENTINEL_ADMIN: &[&str] = &[
    "regedit",
    "mmc",
    "taskmgr",
    "control",
    "systemsettings",
    "system preferences",
    "system settings",
    "disk utility",
    "gparted",
    "msconfig",
    "services",
    "compmgmt",
    "diskmgmt",
    "eventvwr",
    "gpedit",
    "secpol",
    "perfmon",
    "resmon",
    "activity monitor",
];

const SENTINEL_FILE_MANAGERS: &[&str] =
    &["explorer", "file explorer", "finder", "nautilus", "dolphin", "thunar", "nemo", "pcmanfm", "caja"];

/// Normalize a single app name or executable path into a canonical lowercase
/// identifier without directory prefixes or `.exe` / `.app` suffixes.
fn normalize_token(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return String::new();
    }
    // Split on both Windows and POSIX path separators so paths normalize
    // identically regardless of host OS.
    let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed).trim();
    let mut lower = base.to_ascii_lowercase();
    loop {
        if let Some(stripped) = lower.strip_suffix(".exe") {
            lower = stripped.to_string();
        } else if let Some(stripped) = lower.strip_suffix(".app") {
            lower = stripped.to_string();
        } else {
            break;
        }
    }
    lower.trim().to_string()
}

/// Canonical lowercase app identifier for allowlists and blocklists.
///
/// Prefers `app` when non-empty, falling back to the filename stem of `exe`,
/// stripping path separators and `.exe` / `.app` extensions.
pub fn normalize_app_name(app: &str, exe: &str) -> String {
    let from_app = normalize_token(app);
    if !from_app.is_empty() {
        from_app
    } else {
        normalize_token(exe)
    }
}

fn matches_any(candidates: &[String], list: &[&str]) -> bool {
    candidates.iter().any(|c| !c.is_empty() && list.contains(&c.as_str()))
}

/// Check whether an app name / executable path is permanently excluded
/// (independent of any specific window PID or title).
pub fn is_app_permanently_excluded(
    app: &str,
    exe: &str,
    extra_excluded_apps: &[String],
) -> Option<&'static str> {
    let candidates = [normalize_token(app), normalize_token(exe)];

    if matches_any(&candidates, OCTET_APPS) {
        return Some("Octet cannot control its own windows.");
    }
    if matches_any(&candidates, PASSWORD_MANAGERS) {
        return Some("Password managers and credential vaults are permanently excluded.");
    }
    if matches_any(&candidates, OS_SECURITY_PROMPTS) {
        return Some("System security and elevation prompts are permanently excluded.");
    }

    for extra in extra_excluded_apps {
        let norm = normalize_token(extra);
        if !norm.is_empty() && candidates.iter().any(|c| c == &norm) {
            return Some("This app is excluded in Computer Use settings.");
        }
    }
    None
}

/// Determine whether a desktop window is permanently excluded from Computer Use.
///
/// Always excludes:
/// - Any window belonging to Octet itself (`own_pids`, current PID, or Octet app names)
/// - Password managers and credential vaults
/// - OS elevation, lock, and authentication prompts
/// - User-configured `extra_excluded_apps`
pub fn is_permanently_excluded(
    window: &WindowInfo,
    own_pids: &[u32],
    extra_excluded_apps: &[String],
) -> Option<&'static str> {
    if window.pid != 0 && (window.pid == std::process::id() || own_pids.contains(&window.pid)) {
        return Some("Octet cannot control its own windows.");
    }

    if let Some(reason) = is_app_permanently_excluded(&window.app, &window.exe, extra_excluded_apps) {
        return Some(reason);
    }

    // Some OS credential / UAC dialogs run under generic host binaries and are
    // identified by their exact system title.
    let title = window.title.trim().to_ascii_lowercase();
    if title == "windows security" || title == "credential manager" || title == "keychain access" {
        return Some("Password managers and credential vaults are permanently excluded.");
    }
    if title == "user account control" {
        return Some("System security and elevation prompts are permanently excluded.");
    }

    None
}

/// Classify high-privilege apps (terminals, system admin tools, file managers)
/// and return a plain-language Sentinel warning when applicable.
pub fn sentinel_warning(app: &str, exe: &str) -> Option<&'static str> {
    let candidates = [normalize_token(app), normalize_token(exe)];

    if matches_any(&candidates, SENTINEL_TERMINALS) {
        return Some(
            "This is a terminal or command shell. Actions here can run arbitrary commands on your computer.",
        );
    }
    if matches_any(&candidates, SENTINEL_ADMIN) {
        return Some(
            "This is a system settings or administration tool. Actions here can change how your computer is configured.",
        );
    }
    if matches_any(&candidates, SENTINEL_FILE_MANAGERS) {
        return Some(
            "This is a file manager. Actions here can move, rename, or delete files anywhere on your computer.",
        );
    }

    None
}

/// Validate image-local coordinates `(x, y)` against `0..img_w` and `0..img_h`
/// and map them strictly inside the target window's screen `bounds`.
///
/// Out-of-bounds coordinates are rejected so a click can never escape the
/// approved window.
pub fn scale_coordinates(x: i32, y: i32, img_w: u32, img_h: u32, bounds: &Rect) -> Result<(i32, i32)> {
    if img_w == 0 || img_h == 0 {
        bail!("captured image has empty dimensions ({img_w}x{img_h})");
    }
    if bounds.width == 0 || bounds.height == 0 {
        bail!("target window has empty bounds ({}x{})", bounds.width, bounds.height);
    }
    if x < 0 || y < 0 || (x as u32) >= img_w || (y as u32) >= img_h {
        bail!("coordinates ({x}, {y}) are outside the captured window image ({img_w}x{img_h})");
    }

    let rel_x = ((x as i64) * (bounds.width as i64) / (img_w as i64)).clamp(0, (bounds.width as i64) - 1);
    let rel_y = ((y as i64) * (bounds.height as i64) / (img_h as i64)).clamp(0, (bounds.height as i64) - 1);

    let screen_x = (bounds.x as i64)
        .checked_add(rel_x)
        .and_then(|v| i32::try_from(v).ok())
        .ok_or_else(|| anyhow::anyhow!("mapped x coordinate overflowed i32"))?;
    let screen_y = (bounds.y as i64)
        .checked_add(rel_y)
        .and_then(|v| i32::try_from(v).ok())
        .ok_or_else(|| anyhow::anyhow!("mapped y coordinate overflowed i32"))?;

    Ok((screen_x, screen_y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_window(app: &str, exe: &str, title: &str, pid: u32) -> WindowInfo {
        WindowInfo {
            id: "w1".to_string(),
            app: app.to_string(),
            exe: exe.to_string(),
            title: title.to_string(),
            pid,
            bounds: Rect { x: 100, y: 200, width: 800, height: 600 },
            focused: false,
            minimized: false,
            virtual_desktop: false,
            scale_milli: 1000,
        }
    }

    #[test]
    fn normalizes_app_names_and_paths() {
        assert_eq!(normalize_app_name("Calculator.exe", ""), "calculator");
        assert_eq!(normalize_app_name("", r"C:\Program Files\1Password\1Password.exe"), "1password");
        assert_eq!(normalize_app_name("Safari.app", "/Applications/Safari.app"), "safari");
        assert_eq!(normalize_app_name("  Notepad  ", "notepad.exe"), "notepad");
    }

    #[test]
    fn permanently_excludes_octet_and_own_pids() {
        let own = sample_window("Calculator", "calc.exe", "Calculator", std::process::id());
        assert!(is_permanently_excluded(&own, &[], &[]).is_some());

        let tracked = sample_window("Calculator", "calc.exe", "Calculator", 4242);
        assert!(is_permanently_excluded(&tracked, &[4242], &[]).is_some());

        for (app, exe) in [
            ("octet", "octet.exe"),
            ("Octet", "octet-desktop.exe"),
            ("octet-desktop", "/Applications/Octet.app"),
        ] {
            let w = sample_window(app, exe, "Octet", 9999);
            assert!(is_permanently_excluded(&w, &[], &[]).is_some(), "expected exclusion for {app}/{exe}");
        }
    }

    #[test]
    fn permanently_excludes_password_managers_and_security_prompts() {
        for (app, exe, title) in [
            ("1Password", "1Password.exe", "1Password"),
            ("Bitwarden", "Bitwarden.exe", "Bitwarden"),
            ("KeePassXC", "keepassxc", "KeePassXC"),
            ("Dashlane", "Dashlane.app", "Dashlane"),
            ("LastPass", "lastpass.exe", "LastPass"),
            ("Enpass", "enpass", "Enpass"),
            ("ProtonPass", "protonpass.exe", "Proton Pass"),
            ("Keychain Access", "Keychain Access.app", "Keychain Access"),
            ("Windows Security", "CredentialUIBroker.exe", "Windows Security"),
            ("Seahorse", "seahorse", "Passwords and Keys"),
            ("consent", r"C:\Windows\System32\consent.exe", "User Account Control"),
            ("LogonUI", "LogonUI.exe", "Windows Logon"),
            ("SecurityAgent", "SecurityAgent", "SecurityAgent"),
            ("AuthHost", "authhost", "Authentication"),
            ("polkit", "polkit-gnome-authentication-agent-1", "Authenticate"),
            ("pkexec", "pkexec", "Authenticate"),
            ("gksudo", "gksudo", "Password"),
        ] {
            let w = sample_window(app, exe, title, 9999);
            assert!(is_permanently_excluded(&w, &[], &[]).is_some(), "expected exclusion for {app}/{exe}");
        }
    }

    #[test]
    fn respects_extra_excluded_apps_case_insensitively() {
        let w = sample_window("BankApp", r"C:\Apps\BankApp.exe", "My Bank", 9999);
        assert!(is_permanently_excluded(&w, &[], &[]).is_none());
        assert!(is_permanently_excluded(&w, &[], &["bankapp.exe".to_string()]).is_some());
        assert!(is_permanently_excluded(&w, &[], &["BANKAPP".to_string()]).is_some());
    }

    #[test]
    fn sentinel_warns_on_terminals_admin_tools_and_file_managers() {
        for (app, exe) in [
            ("cmd", "cmd.exe"),
            ("PowerShell", "powershell.exe"),
            ("pwsh", "pwsh"),
            ("Windows Terminal", "wt.exe"),
            ("Terminal", "Terminal.app"),
            ("iTerm2", "iTerm2.app"),
            ("Alacritty", "alacritty"),
            ("regedit", "regedit.exe"),
            ("Task Manager", "taskmgr.exe"),
            ("System Settings", "SystemSettings.exe"),
            ("Disk Utility", "Disk Utility.app"),
            ("gparted", "gparted"),
            ("Explorer", "explorer.exe"),
            ("Finder", "Finder.app"),
            ("Nautilus", "nautilus"),
            ("Dolphin", "dolphin"),
            ("Thunar", "thunar"),
        ] {
            assert!(sentinel_warning(app, exe).is_some(), "expected sentinel warning for {app}/{exe}");
        }

        assert!(sentinel_warning("Calculator", "calc.exe").is_none());
        assert!(sentinel_warning("Canvas Studio", "canvas-studio.exe").is_none());
    }

    #[test]
    fn scale_coordinates_maps_in_bounds_and_rejects_out_of_bounds() {
        let bounds = Rect { x: 100, y: 200, width: 1600, height: 1000 };
        assert_eq!(scale_coordinates(0, 0, 800, 500, &bounds).unwrap(), (100, 200));
        assert_eq!(scale_coordinates(400, 250, 800, 500, &bounds).unwrap(), (900, 700));
        let (sx, sy) = scale_coordinates(799, 499, 800, 500, &bounds).unwrap();
        assert!((100..1700).contains(&sx));
        assert!((200..1200).contains(&sy));

        // Out-of-bounds rejections (must never escape approved window).
        assert!(scale_coordinates(-1, 0, 800, 500, &bounds).is_err());
        assert!(scale_coordinates(0, -1, 800, 500, &bounds).is_err());
        assert!(scale_coordinates(800, 100, 800, 500, &bounds).is_err());
        assert!(scale_coordinates(100, 500, 800, 500, &bounds).is_err());
        assert!(scale_coordinates(0, 0, 0, 500, &bounds).is_err());
        assert!(scale_coordinates(0, 0, 800, 500, &Rect { x: 0, y: 0, width: 0, height: 100 }).is_err());
    }
}
