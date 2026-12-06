//! Desktop notifications.
//!
//! Best effort: a notification that cannot be shown is not an error. Windows
//! shows a toast; Linux uses `notify-send` where a desktop is present (on a
//! server there is none, and the terminal window rings its bell instead).

use std::process::{Command, Stdio};

/// Show a notification without waiting for it.
pub fn show(title: &str, text: &str) {
    // Tests ask for alerts to be written down instead of shown.
    if let Some(file) = std::env::var_os("OCTET_NOTIFY_FILE").filter(|file| !file.is_empty()) {
        use std::io::Write;
        let line = serde_json::json!({ "title": title, "text": text }).to_string();
        if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
            let _ = writeln!(out, "{line}");
        }
        return;
    }
    let mut command = platform_command(title, text);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Ok(mut child) = command.spawn() {
        // Collect it when it is done, so no finished process is left behind.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

#[cfg(windows)]
fn platform_command(title: &str, text: &str) -> Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // Windows only shows toasts from a registered app name, so "Octet" is
    // registered for this user on first use. The words travel through the
    // environment, never through the command line, so nothing in them can be
    // read as a command.
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$key = 'HKCU:\Software\Classes\AppUserModelId\Octet'
if (-not (Test-Path $key)) {
    New-Item -Path $key -Force | Out-Null
    New-ItemProperty -Path $key -Name DisplayName -Value 'Octet' -PropertyType String -Force | Out-Null
}
$title = [System.Security.SecurityElement]::Escape($env:OCTET_TOAST_TITLE)
$text = [System.Security.SecurityElement]::Escape($env:OCTET_TOAST_TEXT)
$xml = New-Object Windows.Data.Xml.Dom.XmlDocument
$xml.LoadXml("<toast><visual><binding template='ToastGeneric'><text>$title</text><text>$text</text></binding></visual></toast>")
$toast = New-Object Windows.UI.Notifications.ToastNotification $xml
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Octet').Show($toast)
"#;
    // Windows PowerShell (not PowerShell 7) is the one that can reach the
    // notification system this way, and it is part of every Windows install.
    let mut command = Command::new("powershell.exe");
    command
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", SCRIPT])
        .env("OCTET_TOAST_TITLE", clip(title, 120))
        .env("OCTET_TOAST_TEXT", clip(text, 300))
        .creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(target_os = "macos")]
fn platform_command(title: &str, text: &str) -> Command {
    // Pass the title and body through the environment so nothing in them can
    // ever be interpreted as AppleScript syntax.
    const SCRIPT: &str = r#"display notification (system attribute "OCTET_TOAST_TEXT") with title (system attribute "OCTET_TOAST_TITLE")"#;
    let mut command = Command::new("/usr/bin/osascript");
    command
        .args(["-e", SCRIPT])
        .env("OCTET_TOAST_TITLE", clip(title, 120))
        .env("OCTET_TOAST_TEXT", clip(text, 300));
    command
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn platform_command(title: &str, text: &str) -> Command {
    let mut command = Command::new("notify-send");
    command.args(["--app-name=Octet", "--", &clip(title, 120), &clip(text, 300)]);
    command
}

fn clip(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or_default();
    if line.chars().count() <= max {
        return line.to_string();
    }
    line.chars().take(max.saturating_sub(1)).collect::<String>() + "…"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_to_one_short_line() {
        assert_eq!(clip("one\ntwo", 10), "one");
        assert_eq!(clip(&"é".repeat(20), 5), "éééé…");
        assert_eq!(clip("", 5), "");
    }
}
