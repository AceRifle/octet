//! `octet computer status | on | off | mode | remote | windows | stop | sandbox`:
//! per-machine desktop Computer Use controls, readiness diagnostics, emergency
//! stop, and optional sandboxed desktop lifecycle. Everything talks to the
//! engine over the standard client protocol.

use std::path::PathBuf;

use anyhow::{bail, Result};
use clap::Subcommand;
use octet_core::paths::Paths;
use octet_core::proto::{
    ComputerControlAction, ComputerMode, ComputerSandboxAction, ComputerStatus, ComputerWindow,
};

use crate::common::{find_thread, short_id};
use crate::reach;

#[derive(Subcommand)]
pub enum ComputerAction {
    /// Show whether Computer Use is on, OS readiness, active control, and sandbox status.
    Status {
        /// Print it as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Switch Computer Use on for this computer.
    On,
    /// Switch Computer Use off for this computer.
    Off,
    /// Choose the default isolation mode: scoped, virtual-desktop, or sandbox.
    Mode {
        /// scoped, virtual-desktop, or sandbox.
        mode: String,
    },
    /// Allow or disallow controlling Computer Use from your other devices through Connect.
    Remote {
        /// on or off.
        state: String,
    },
    /// List visible non-excluded desktop windows on this computer.
    Windows {
        /// Include windows running inside Octet's isolated virtual desktop.
        #[arg(long)]
        virtual_desktop: bool,
        /// Print them as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Emergency stop: immediately halt AI desktop control and stop any active sandbox.
    Stop {
        /// Thread id or title to stop (defaults to whichever thread currently holds control).
        #[arg(long)]
        thread: Option<String>,
    },
    /// Start, stop, or inspect an optional sandboxed desktop backend.
    Sandbox {
        #[command(subcommand)]
        action: Option<SandboxAction>,
    },
}

#[derive(Subcommand)]
pub enum SandboxAction {
    /// Start a sandboxed desktop backend (virtual_desktop, windows_sandbox, or docker_desktop).
    Start {
        /// Backend name: virtual_desktop, windows_sandbox, or docker_desktop.
        #[arg(default_value = "virtual_desktop")]
        backend: String,
        /// Optional project folder to map into the sandbox.
        #[arg(long)]
        project: Option<PathBuf>,
        /// Allow outbound network access inside the sandbox (off by default).
        #[arg(long)]
        network: bool,
        /// Map the project folder read-only inside the sandbox.
        #[arg(long)]
        read_only: bool,
    },
    /// Stop the running sandboxed desktop backend.
    Stop,
    /// Show sandbox status.
    Status {
        /// Print it as JSON.
        #[arg(long)]
        json: bool,
    },
}

/// Enabling Computer Use or allowing remote desktop control requires sitting at
/// that machine. Checking status, listing windows, stopping control, or turning
/// it off can be done over `--on <machine>`.
pub fn here_only(action: &ComputerAction) -> Option<&'static str> {
    match action {
        ComputerAction::On => Some("computer on"),
        ComputerAction::Remote { state } => {
            if parse_on_off(state).is_some_and(|on| !on) {
                None
            } else {
                Some("computer remote")
            }
        }
        ComputerAction::Status { .. }
        | ComputerAction::Off
        | ComputerAction::Mode { .. }
        | ComputerAction::Windows { .. }
        | ComputerAction::Stop { .. }
        | ComputerAction::Sandbox { .. } => None,
    }
}

pub(crate) fn parse_on_off(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "on" | "yes" | "true" | "1" => Some(true),
        "off" | "no" | "false" | "0" => Some(false),
        _ => None,
    }
}

pub(crate) fn parse_mode(raw: &str) -> Result<ComputerMode> {
    match raw.trim().to_ascii_lowercase().replace('_', "-").as_str() {
        "scoped" => Ok(ComputerMode::Scoped),
        "virtual-desktop" | "virtual" => Ok(ComputerMode::VirtualDesktop),
        "sandbox" => Ok(ComputerMode::Sandbox),
        other => bail!(
            "`{other}` is not a valid Computer Use mode. Choose one of: scoped, virtual-desktop, sandbox."
        ),
    }
}

pub(crate) fn mode_name(mode: ComputerMode) -> &'static str {
    match mode {
        ComputerMode::Scoped => "scoped",
        ComputerMode::VirtualDesktop => "virtual-desktop",
        ComputerMode::Sandbox => "sandbox",
    }
}

pub(crate) fn mode_summary(mode: ComputerMode) -> &'static str {
    match mode {
        ComputerMode::Scoped => "scoped (per-app approval on your desktop)",
        ComputerMode::VirtualDesktop => "virtual-desktop (isolated virtual desktop)",
        ComputerMode::Sandbox => "sandbox (sandboxed desktop backend)",
    }
}

fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

fn ready_word(ready: bool, unavailable: &'static str) -> &'static str {
    if ready {
        "ready"
    } else {
        unavailable
    }
}

/// Format `ComputerStatus` in plain language for `octet computer status`.
pub(crate) fn described(status: &ComputerStatus) -> String {
    let mut text = String::new();
    let line = |text: &mut String, s: &str| {
        text.push_str(s);
        text.push('\n');
    };

    if status.enabled {
        line(&mut text, "Computer Use: on");
    } else {
        line(&mut text, "Computer Use: off (turn it on with: octet computer on)");
    }
    line(&mut text, &format!("Default mode: {}", mode_summary(status.mode)));
    line(&mut text, &format!("Remote control (Octet Connect): {}", on_off(status.remote_allowed)));

    let os = if status.os.trim().is_empty() { "unknown" } else { status.os.trim() };
    line(&mut text, "");
    line(&mut text, &format!("Platform readiness ({os}):"));
    line(&mut text, &format!("  Accessibility:   {}", ready_word(status.accessibility_ready, "not ready")));
    line(&mut text, &format!("  Screen capture:  {}", ready_word(status.screen_capture_ready, "not ready")));
    line(&mut text, &format!("  Input control:   {}", ready_word(status.input_ready, "not ready")));
    line(
        &mut text,
        &format!("  Virtual desktop: {}", ready_word(status.virtual_desktop_ready, "not available")),
    );

    if status.sandbox_backends.is_empty() {
        line(&mut text, "  Sandbox backends: none");
    } else {
        line(&mut text, &format!("  Sandbox backends: {}", status.sandbox_backends.join(", ")));
    }
    if !status.missing_tools.is_empty() {
        line(&mut text, &format!("  Missing tools: {}", status.missing_tools.join(", ")));
    }
    if let Some(hint) = status.permissions_hint.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        line(&mut text, &format!("  Permissions: {hint}"));
    }

    line(&mut text, "");
    match (&status.active_thread, &status.active_app) {
        (Some(thread), Some(app)) => {
            line(&mut text, &format!("Active control: thread {} ({app})", short_id(thread)));
            line(&mut text, "  Emergency stop: octet computer stop");
        }
        (Some(thread), None) => {
            line(&mut text, &format!("Active control: thread {}", short_id(thread)));
            line(&mut text, "  Emergency stop: octet computer stop");
        }
        (None, _) => {
            line(&mut text, "Active control: none");
        }
    }

    text.push_str(&described_sandbox(status));
    text
}

/// Format only the sandbox portion of `ComputerStatus`.
pub(crate) fn described_sandbox(status: &ComputerStatus) -> String {
    let mut text = String::new();
    if status.sandbox_active {
        let backend = status.sandbox_backend.as_deref().unwrap_or("sandbox");
        match status.sandbox_display.as_deref().filter(|d| !d.trim().is_empty()) {
            Some(display) => text.push_str(&format!("Sandbox: active ({backend}, display {display})\n")),
            None => text.push_str(&format!("Sandbox: active ({backend})\n")),
        }
    } else {
        text.push_str("Sandbox: stopped\n");
    }
    if !status.sandbox_note.trim().is_empty() {
        text.push_str(&format!("  {}\n", status.sandbox_note.trim()));
    }
    text
}

/// Format visible non-excluded desktop windows for `octet computer windows`.
pub(crate) fn described_windows(windows: &[ComputerWindow]) -> String {
    if windows.is_empty() {
        return "No visible desktop windows found.\n".to_string();
    }
    let mut text = String::new();
    for w in windows {
        let mut flags = Vec::new();
        if w.focused {
            flags.push("focused");
        }
        if w.minimized {
            flags.push("minimized");
        }
        if w.virtual_desktop {
            flags.push("virtual desktop");
        }
        if w.approved {
            flags.push("approved");
        }
        if w.sentinel.is_some() {
            flags.push("high-privilege");
        }
        let flag_str = if flags.is_empty() { String::new() } else { format!(" [{}]", flags.join(", ")) };
        text.push_str(&format!(
            "{}  {}  \"{}\"  ({}x{} at {}, {}){flag_str}\n",
            w.id, w.app, w.title, w.bounds.width, w.bounds.height, w.bounds.x, w.bounds.y
        ));
        if let Some(warning) = &w.sentinel {
            text.push_str(&format!("  Warning: {warning}\n"));
        }
    }
    text
}

/// Resolve an optional project path argument for `sandbox start`.
fn resolve_project_arg(project: Option<PathBuf>) -> Result<Option<PathBuf>> {
    let Some(path) = project else { return Ok(None) };
    if path.is_absolute() {
        return Ok(Some(path));
    }
    match reach::machine() {
        Some(name) => bail!("`{}` is not the whole path of a folder on {name}.", path.display()),
        None => Ok(Some(std::env::current_dir()?.join(path))),
    }
}

pub async fn run(paths: &Paths, action: ComputerAction) -> Result<()> {
    let (client, _) = reach::connect(paths).await?;
    match action {
        ComputerAction::Status { json } => {
            let status = client.computer_status().await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&status)?);
            } else {
                print!("{}", described(&status));
            }
            Ok(())
        }
        ComputerAction::On => {
            let mut settings = client.settings().await?;
            settings.computer_use = true;
            client.set_settings(settings).await?;
            println!(
                "Computer Use is now on for this computer. Octet still asks before touching each app. \
                 Stop anytime with Escape or `octet computer stop`."
            );
            Ok(())
        }
        ComputerAction::Off => {
            let mut settings = client.settings().await?;
            settings.computer_use = false;
            client.set_settings(settings).await?;
            println!("Computer Use is now off for this computer.");
            Ok(())
        }
        ComputerAction::Mode { mode } => {
            let parsed = parse_mode(&mode)?;
            let mut settings = client.settings().await?;
            settings.computer_use_mode = parsed;
            client.set_settings(settings).await?;
            println!("Computer Use default mode is now {}.", mode_summary(parsed));
            Ok(())
        }
        ComputerAction::Remote { state } => {
            let Some(on) = parse_on_off(&state) else {
                bail!("`{}` is neither on nor off.", state.trim());
            };
            let mut settings = client.settings().await?;
            settings.computer_use_remote = on;
            client.set_settings(settings).await?;
            if on {
                println!("Remote Computer Use control (via Octet Connect) is now on for this computer.");
            } else {
                println!("Remote Computer Use control (via Octet Connect) is now off for this computer.");
            }
            Ok(())
        }
        ComputerAction::Windows { virtual_desktop, json } => {
            let windows = client.computer_windows(None, virtual_desktop).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&windows)?);
            } else {
                print!("{}", described_windows(&windows));
            }
            Ok(())
        }
        ComputerAction::Stop { thread } => {
            let status = client.computer_status().await?;
            let target_thread = match thread {
                Some(wanted) => {
                    let all = client.threads(true).await?;
                    Some(find_thread(&all, &wanted)?.meta.id.clone())
                }
                None => status.active_thread.clone(),
            };
            let mut stopped_thread = None;
            if let Some(tid) = target_thread {
                client.computer_control(&tid, ComputerControlAction::EmergencyStop).await?;
                stopped_thread = Some(tid);
            }
            let mut stopped_sandbox = false;
            if status.sandbox_active && status.enabled {
                client.computer_sandbox(ComputerSandboxAction::Stop).await?;
                stopped_sandbox = true;
            }
            match (stopped_thread, stopped_sandbox) {
                (Some(tid), true) => {
                    println!(
                        "Stopped desktop control for thread {} and shut down the active sandbox.",
                        short_id(&tid)
                    );
                }
                (Some(tid), false) => {
                    println!("Stopped desktop control for thread {}.", short_id(&tid));
                }
                (None, true) => {
                    println!("Stopped the active desktop sandbox.");
                }
                (None, false) => {
                    println!("No active desktop control session or sandbox was running.");
                }
            }
            Ok(())
        }
        ComputerAction::Sandbox { action } => match action.unwrap_or(SandboxAction::Status { json: false }) {
            SandboxAction::Status { json } => {
                let status = client.computer_sandbox(ComputerSandboxAction::Status).await?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&status)?);
                } else {
                    print!("{}", described_sandbox(&status));
                }
                Ok(())
            }
            SandboxAction::Start { backend, project, network, read_only } => {
                let project_dir = resolve_project_arg(project)?;
                let status = client
                    .computer_sandbox(ComputerSandboxAction::Start {
                        backend,
                        project_dir,
                        network,
                        read_only_project: read_only,
                    })
                    .await?;
                print!("{}", described_sandbox(&status));
                Ok(())
            }
            SandboxAction::Stop => {
                let status = client.computer_sandbox(ComputerSandboxAction::Stop).await?;
                print!("{}", described_sandbox(&status));
                Ok(())
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use octet_core::proto::ComputerRect;

    use super::*;

    #[test]
    fn status_text_describes_off_ready_active_and_sandbox_states() {
        let off = ComputerStatus {
            enabled: false,
            remote_allowed: false,
            mode: ComputerMode::Scoped,
            os: "linux".into(),
            accessibility_ready: false,
            screen_capture_ready: true,
            input_ready: false,
            virtual_desktop_ready: false,
            sandbox_backends: vec!["docker_desktop".into()],
            missing_tools: vec!["xdotool".into(), "at-spi2-core".into()],
            permissions_hint: Some("Enable Accessibility in System Settings.".into()),
            active_thread: None,
            active_app: None,
            sandbox_active: false,
            sandbox_backend: None,
            sandbox_display: None,
            sandbox_note: "No sandbox is running.".into(),
        };
        let text = described(&off);
        assert!(text.contains("Computer Use: off (turn it on with: octet computer on)"), "{text}");
        assert!(text.contains("Default mode: scoped"), "{text}");
        assert!(text.contains("Remote control (Octet Connect): off"), "{text}");
        assert!(text.contains("Platform readiness (linux):"), "{text}");
        assert!(text.contains("Accessibility:   not ready"), "{text}");
        assert!(text.contains("Screen capture:  ready"), "{text}");
        assert!(text.contains("Input control:   not ready"), "{text}");
        assert!(text.contains("Virtual desktop: not available"), "{text}");
        assert!(text.contains("Sandbox backends: docker_desktop"), "{text}");
        assert!(text.contains("Missing tools: xdotool, at-spi2-core"), "{text}");
        assert!(text.contains("Permissions: Enable Accessibility in System Settings."), "{text}");
        assert!(text.contains("Active control: none"), "{text}");
        assert!(text.contains("Sandbox: stopped"), "{text}");

        let active = ComputerStatus {
            enabled: true,
            remote_allowed: true,
            mode: ComputerMode::VirtualDesktop,
            os: "windows".into(),
            accessibility_ready: true,
            screen_capture_ready: true,
            input_ready: true,
            virtual_desktop_ready: true,
            sandbox_backends: vec!["virtual_desktop".into(), "windows_sandbox".into()],
            missing_tools: Vec::new(),
            permissions_hint: None,
            active_thread: Some("thread-12345678".into()),
            active_app: Some("calculator".into()),
            sandbox_active: true,
            sandbox_backend: Some("virtual_desktop".into()),
            sandbox_display: Some("FakeDesktop-1".into()),
            sandbox_note: "Fake isolated virtual desktop started.".into(),
        };
        let text = described(&active);
        assert!(text.contains("Computer Use: on\n"), "{text}");
        assert!(text.contains("Default mode: virtual-desktop"), "{text}");
        assert!(text.contains("Remote control (Octet Connect): on"), "{text}");
        assert!(text.contains("Active control: thread 12345678 (calculator)"), "{text}");
        assert!(text.contains("Emergency stop: octet computer stop"), "{text}");
        assert!(text.contains("Sandbox: active (virtual_desktop, display FakeDesktop-1)"), "{text}");
        assert!(!text.contains("Missing tools:"), "{text}");
    }

    #[test]
    fn mode_and_on_off_parsing() {
        assert_eq!(parse_mode("scoped").unwrap(), ComputerMode::Scoped);
        assert_eq!(parse_mode("virtual-desktop").unwrap(), ComputerMode::VirtualDesktop);
        assert_eq!(parse_mode("virtual_desktop").unwrap(), ComputerMode::VirtualDesktop);
        assert_eq!(parse_mode("sandbox").unwrap(), ComputerMode::Sandbox);
        assert!(parse_mode("bogus").is_err());

        assert_eq!(mode_name(ComputerMode::Scoped), "scoped");
        assert_eq!(mode_name(ComputerMode::VirtualDesktop), "virtual-desktop");
        assert_eq!(mode_name(ComputerMode::Sandbox), "sandbox");

        assert_eq!(parse_on_off("on"), Some(true));
        assert_eq!(parse_on_off("OFF"), Some(false));
        assert_eq!(parse_on_off("maybe"), None);
    }

    #[test]
    fn here_only_blocks_enabling_remotely_but_allows_stop_and_status() {
        assert_eq!(here_only(&ComputerAction::On), Some("computer on"));
        assert_eq!(here_only(&ComputerAction::Remote { state: "on".into() }), Some("computer remote"));
        assert_eq!(here_only(&ComputerAction::Remote { state: "off".into() }), None);
        assert_eq!(here_only(&ComputerAction::Off), None);
        assert_eq!(here_only(&ComputerAction::Status { json: false }), None);
        assert_eq!(here_only(&ComputerAction::Windows { virtual_desktop: false, json: false }), None);
        assert_eq!(here_only(&ComputerAction::Stop { thread: None }), None);
        assert_eq!(here_only(&ComputerAction::Mode { mode: "scoped".into() }), None);
        assert_eq!(here_only(&ComputerAction::Sandbox { action: None }), None);
    }

    #[test]
    fn windows_text_shows_flags_and_sentinel_warning() {
        assert_eq!(described_windows(&[]), "No visible desktop windows found.\n");
        let wins = vec![
            ComputerWindow {
                id: "win-calc".into(),
                app: "calculator".into(),
                exe: "calc.exe".into(),
                title: "Calculator".into(),
                pid: 1001,
                bounds: ComputerRect { x: 100, y: 100, width: 320, height: 500 },
                focused: true,
                minimized: false,
                virtual_desktop: false,
                approved: true,
                sentinel: None,
            },
            ComputerWindow {
                id: "win-wt".into(),
                app: "wt".into(),
                exe: "wt.exe".into(),
                title: "Windows Terminal".into(),
                pid: 1003,
                bounds: ComputerRect { x: 200, y: 150, width: 900, height: 600 },
                focused: false,
                minimized: false,
                virtual_desktop: true,
                approved: false,
                sentinel: Some("Can run shell commands.".into()),
            },
        ];
        let text = described_windows(&wins);
        assert!(
            text.contains("win-calc  calculator  \"Calculator\"  (320x500 at 100, 100) [focused, approved]"),
            "{text}"
        );
        assert!(
            text.contains(
                "win-wt  wt  \"Windows Terminal\"  (900x600 at 200, 150) [virtual desktop, high-privilege]"
            ),
            "{text}"
        );
        assert!(text.contains("Warning: Can run shell commands."), "{text}");
    }
}
