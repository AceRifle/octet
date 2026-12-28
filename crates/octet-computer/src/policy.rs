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
    "kwalletmanager",
    "kwalletd",
];

const OS_SECURITY_PROMPTS: &[&str] = &[
    "consent",
    "logonui",
    "securityagent",
    "authhost",
    "usernotificationcenter",
    "coreservicesuiagent",
    "tccd",
    "universalaccessauthwarn",
    "polkit",
    "polkit-gnome-authentication-agent-1",
    "polkit-kde-authentication-agent-1",
    "polkit-mate-authentication-agent-1",
    "lxpolkit",
    "gcr-prompter",
    "xdg-desktop-portal-gnome",
    "xdg-desktop-portal-gtk",
    "xdg-desktop-portal-kde",
    "xdg-desktop-portal-wlr",
    "pkexec",
    "gksudo",
    "uac",
    "credentialuibroker",
    "lockapp",
    "screensaverengine",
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
    "devmgmt",
    "eventvwr",
    "gpedit",
    "secpol",
    "perfmon",
    "resmon",
    "activity monitor",
];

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

/// Whether a window is an OS security, elevation, or permission prompt
/// (UAC, macOS SecurityAgent/tccd, Linux polkit/portal).
pub fn is_os_security_prompt(app: &str, exe: &str, title: &str) -> bool {
    let candidates = [normalize_token(app), normalize_token(exe)];
    if matches_any(&candidates, OS_SECURITY_PROMPTS) {
        return true;
    }
    let title = title.trim().to_ascii_lowercase();
    title == "user account control"
}

/// Whether a window should be blacked out in whole-screen screenshots
/// (password managers, OS security prompts, and user-excluded apps).
///
/// Octet's own window is NOT masked out of whole-screen captures so the AI can
/// see where Octet sits on screen, while clicks/typing into Octet remain blocked
/// by [`is_permanently_excluded`].
pub fn should_mask_in_screenshot(window: &WindowInfo, extra_excluded_apps: &[String]) -> bool {
    let candidates = [normalize_token(&window.app), normalize_token(&window.exe)];
    if matches_any(&candidates, PASSWORD_MANAGERS) || matches_any(&candidates, OS_SECURITY_PROMPTS) {
        return true;
    }
    for extra in extra_excluded_apps {
        let norm = normalize_token(extra);
        if !norm.is_empty() && candidates.iter().any(|c| c == &norm) {
            return true;
        }
    }
    let title = window.title.trim().to_ascii_lowercase();
    matches!(
        title.as_str(),
        "windows security" | "credential manager" | "keychain access" | "user account control"
    )
}

/// Classify high-privilege system administration tools and return a
/// plain-language warning when applicable.
///
/// Ordinary desktop shells (`explorer`, `Finder`) and non-admin terminals run
/// smoothly without nagging; only system-administration / OS-configuration tools
/// trigger confirmation prompts.
pub fn sentinel_warning(app: &str, exe: &str) -> Option<&'static str> {
    let candidates = [normalize_token(app), normalize_token(exe)];

    if matches_any(&candidates, SENTINEL_ADMIN) {
        return Some(
            "This is a system settings or administration tool. Actions here can change how your computer is configured.",
        );
    }

    None
}

/// Flag destructive or security-sensitive keyboard shortcuts that always ask
/// for confirmation before running.
pub fn dangerous_shortcut_reason(key: &str, modifiers: &[String]) -> Option<&'static str> {
    let k = key.trim().to_ascii_lowercase();
    let mut has_ctrl = false;
    let mut has_alt = false;
    let mut has_shift = false;
    let mut has_meta = false;
    for m in modifiers {
        match m.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => has_ctrl = true,
            "alt" | "option" => has_alt = true,
            "shift" => has_shift = true,
            "win" | "windows" | "super" | "meta" | "cmd" | "command" => has_meta = true,
            _ => {}
        }
    }
    if has_shift && !has_ctrl && !has_alt && !has_meta && matches!(k.as_str(), "delete" | "del") {
        return Some("Shift+Delete permanently deletes items without using the Recycle Bin.");
    }
    if has_ctrl && has_alt && matches!(k.as_str(), "delete" | "del" | "end") {
        return Some("This shortcut opens system security or session controls.");
    }
    if has_meta && !has_alt && !has_shift && !has_ctrl && k == "l" {
        return Some("This shortcut locks the screen.");
    }
    if has_meta && has_ctrl && !has_alt && !has_shift && k == "q" {
        return Some("This shortcut locks the screen.");
    }
    None
}

const BACKOUT_WORDS: &[&str] = &["cancel", "dismiss", "back", "nevermind", "no thanks", "don't", "dont"];

const RISKY_CONTROL_PHRASES: &[(&str, &str)] = &[
    ("run as administrator", "Runs a program with administrator privileges"),
    ("allow this app", "Grants system or admin permission"),
    ("grant permission", "Grants system or account permission"),
    ("grant access", "Grants system or account access"),
    ("empty recycle bin", "Permanently empties the Recycle Bin"),
    ("empty trash", "Permanently empties the Trash"),
    ("factory reset", "Resets device or application data"),
    ("permanently delete", "Permanently deletes data"),
    ("permanently remove", "Permanently removes data"),
    ("delete all", "Deletes multiple items"),
    ("delete account", "Deletes an account"),
    ("uninstall", "Uninstalls an application"),
    ("format", "Formats a drive or volume"),
    ("erase", "Erases data"),
    ("wipe", "Wipes data"),
    ("pay now", "Completes a payment"),
    ("buy now", "Completes a purchase"),
    ("place order", "Places an order"),
    ("complete order", "Completes an order"),
    ("confirm payment", "Confirms a payment"),
    ("checkout", "Proceeds with a purchase"),
    ("purchase", "Completes a purchase"),
    ("transfer funds", "Transfers money"),
    ("send money", "Sends money"),
    ("shut down", "Shuts down the computer"),
    ("shutdown", "Shuts down the computer"),
    ("restart now", "Restarts the computer"),
    ("sign out", "Signs out of an account or session"),
    ("log out", "Logs out of an account or session"),
];

const RISKY_SINGLE_WORD_BUTTONS: &[(&str, &str)] = &[
    ("delete", "Deletes selected item(s)"),
    ("pay", "Completes a payment"),
    ("buy", "Completes a purchase"),
    ("send", "Sends a message or email"),
    ("publish", "Publishes content externally"),
];

/// Inspect a targeted UI control (under a click or with keyboard focus) and
/// return a plain-language reason if acting on it looks irreversible or
/// security-sensitive (Freefall-style floor check).
pub fn risky_control_reason(
    role: Option<&str>,
    name: Option<&str>,
    is_password_field: bool,
) -> Option<String> {
    if is_password_field {
        return Some("The target control is a password or credential field.".to_string());
    }
    let raw_name = name?.trim();
    if raw_name.is_empty() {
        return None;
    }
    let lower = raw_name.to_ascii_lowercase();
    if BACKOUT_WORDS.iter().any(|w| lower == *w || lower.starts_with(&format!("{w} "))) {
        return None;
    }

    let role_lower = role.unwrap_or("").trim().to_ascii_lowercase();
    let clickable_role = role_lower.is_empty()
        || matches!(
            role_lower.as_str(),
            "button" | "menuitem" | "hyperlink" | "link" | "splitbutton" | "checkbox" | "listitem"
        );
    if !clickable_role {
        return None;
    }

    for (phrase, why) in RISKY_CONTROL_PHRASES {
        if contains_word_or_phrase(&lower, phrase) {
            return Some(format!("{why} (\"{raw_name}\")."));
        }
    }
    for (word, why) in RISKY_SINGLE_WORD_BUTTONS {
        if lower == *word || contains_word_or_phrase(&lower, word) {
            // Avoid false positives on harmless navigation tabs like "Sent" or "Payments settings"
            // by matching whole-word stems only on concise action labels (<= 4 words).
            if lower.split_whitespace().count() <= 4 {
                return Some(format!("{why} (\"{raw_name}\")."));
            }
        }
    }
    None
}

fn contains_word_or_phrase(haystack: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let before_ok =
            abs == 0 || !haystack[..abs].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric());
        let after = abs + needle.len();
        let after_ok = after >= haystack.len()
            || !haystack[after..].chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        start = abs + 1;
    }
    false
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
    fn sentinel_warns_only_on_system_admin_tools() {
        for (app, exe) in [
            ("regedit", "regedit.exe"),
            ("Task Manager", "taskmgr.exe"),
            ("System Settings", "SystemSettings.exe"),
            ("Disk Utility", "Disk Utility.app"),
            ("gparted", "gparted"),
            ("Services", "services.msc"),
        ] {
            assert!(sentinel_warning(app, exe).is_some(), "expected sentinel warning for {app}/{exe}");
        }

        // Ordinary desktop shell, file managers, terminals, and regular apps run smoothly.
        for (app, exe) in [
            ("Explorer", "explorer.exe"),
            ("Finder", "Finder.app"),
            ("Windows Terminal", "wt.exe"),
            ("PowerShell", "powershell.exe"),
            ("Calculator", "calc.exe"),
            ("Canvas Studio", "canvas-studio.exe"),
        ] {
            assert!(sentinel_warning(app, exe).is_none(), "did not expect sentinel warning for {app}/{exe}");
        }
    }

    #[test]
    fn flags_dangerous_shortcuts_and_risky_controls() {
        assert!(dangerous_shortcut_reason("Delete", &["shift".into()]).is_some());
        assert!(dangerous_shortcut_reason("l", &["win".into()]).is_some());
        assert!(dangerous_shortcut_reason("Delete", &["ctrl".into(), "alt".into()]).is_some());
        assert!(dangerous_shortcut_reason("c", &["ctrl".into()]).is_none());
        assert!(dangerous_shortcut_reason("Tab", &["alt".into()]).is_none());

        assert!(risky_control_reason(Some("edit"), Some("Password"), true).is_some());
        assert!(risky_control_reason(Some("button"), Some("Delete file"), false).is_some());
        assert!(risky_control_reason(Some("button"), Some("Pay now"), false).is_some());
        assert!(risky_control_reason(Some("button"), Some("Send"), false).is_some());
        assert!(risky_control_reason(Some("menuitem"), Some("Run as administrator"), false).is_some());
        assert!(risky_control_reason(Some("button"), Some("Cancel"), false).is_none());
        assert!(risky_control_reason(Some("button"), Some("Cancel delete"), false).is_none());
        assert!(risky_control_reason(Some("button"), Some("Save"), false).is_none());
        assert!(risky_control_reason(Some("text"), Some("Delete instructions"), false).is_none());
    }

    #[test]
    fn masks_password_managers_and_excluded_apps_but_not_octet_in_screenshots() {
        let octet = sample_window("octet-desktop", "octet-desktop.exe", "Octet", 111);
        assert!(!should_mask_in_screenshot(&octet, &[]));
        let vault = sample_window("1Password", "1Password.exe", "1Password", 222);
        assert!(should_mask_in_screenshot(&vault, &[]));
        let custom = sample_window("BankApp", "bankapp.exe", "Bank", 333);
        assert!(should_mask_in_screenshot(&custom, &["bankapp".to_string()]));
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
