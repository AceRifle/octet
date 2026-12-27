//! Isolated sandbox configuration builders (Windows Sandbox `.wsb` and hardened
//! Docker desktop containers) plus host availability probes.

use anyhow::{bail, Result};
use std::path::Path;
use std::process::{Command, Stdio};

/// Escape XML special characters so arbitrary filesystem paths can never inject
/// markup into a Windows Sandbox `.wsb` file.
pub fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn validate_path_str(path: &Path) -> Result<&str> {
    let s = path.to_str().ok_or_else(|| anyhow::anyhow!("project path is not valid UTF-8"))?;
    if s.is_empty() {
        bail!("project path must not be empty");
    }
    if s.chars().any(|c| c == '\0' || c == '\r' || c == '\n') {
        bail!("project path contains unsupported control characters");
    }
    Ok(s)
}

/// Build a hardened Windows Sandbox `.wsb` XML configuration.
///
/// Disables vGPU, audio/video input, printer redirection, and clipboard
/// redirection by default; enables Protected Client; disables networking unless
/// `network` is true; and maps `project_dir` as read-only when
/// `read_only_project` is true.
pub fn build_windows_sandbox_wsb(
    project_dir: Option<&Path>,
    network: bool,
    read_only_project: bool,
) -> Result<String> {
    let networking = if network { "Enable" } else { "Disable" };
    let mut xml = String::new();
    xml.push_str("<Configuration>\n");
    xml.push_str("  <VGpu>Disable</VGpu>\n");
    xml.push_str(&format!("  <Networking>{networking}</Networking>\n"));
    xml.push_str("  <AudioInput>Disable</AudioInput>\n");
    xml.push_str("  <VideoInput>Disable</VideoInput>\n");
    xml.push_str("  <ProtectedClient>Enable</ProtectedClient>\n");
    xml.push_str("  <PrinterRedirection>Disable</PrinterRedirection>\n");
    xml.push_str("  <ClipboardRedirection>Disable</ClipboardRedirection>\n");

    if let Some(dir) = project_dir {
        let escaped = xml_escape(validate_path_str(dir)?);
        let read_only = if read_only_project { "true" } else { "false" };
        xml.push_str("  <MappedFolders>\n");
        xml.push_str("    <MappedFolder>\n");
        xml.push_str(&format!("      <HostFolder>{escaped}</HostFolder>\n"));
        xml.push_str(
            "      <SandboxFolder>C:\\Users\\WDAGUtilityAccount\\Desktop\\project</SandboxFolder>\n",
        );
        xml.push_str(&format!("      <ReadOnly>{read_only}</ReadOnly>\n"));
        xml.push_str("    </MappedFolder>\n");
        xml.push_str("  </MappedFolders>\n");
    }

    xml.push_str("</Configuration>\n");
    Ok(xml)
}

/// Build hardened `docker run` CLI arguments for an isolated desktop container.
///
/// Binds the VNC port strictly to `127.0.0.1` (never exposed on the network),
/// drops all Linux capabilities, forbids privilege escalation, sets memory and
/// PID limits, disables networking unless `network` is true, and optionally
/// mounts `project_dir` read-only at `/workspace`.
pub fn build_docker_desktop_args(
    container_name: &str,
    image: &str,
    vnc_port: u16,
    project_dir: Option<&Path>,
    network: bool,
    read_only_project: bool,
) -> Result<Vec<String>> {
    if container_name.is_empty()
        || !container_name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        bail!("invalid container name: {container_name:?}");
    }
    if image.is_empty() || image.chars().any(char::is_whitespace) {
        bail!("invalid container image: {image:?}");
    }
    if vnc_port == 0 {
        bail!("VNC port must be non-zero");
    }

    let mut args = vec![
        "run".to_string(),
        "-d".to_string(),
        "--rm".to_string(),
        "--name".to_string(),
        container_name.to_string(),
        "--cap-drop=ALL".to_string(),
        "--security-opt=no-new-privileges".to_string(),
        "--memory=2g".to_string(),
        "--pids-limit=256".to_string(),
        "-p".to_string(),
        format!("127.0.0.1:{vnc_port}:5900"),
    ];

    if !network {
        args.push("--network=none".to_string());
    }

    if let Some(dir) = project_dir {
        let dir_str = validate_path_str(dir)?;
        let mode = if read_only_project { "ro" } else { "rw" };
        args.push("-v".to_string());
        args.push(format!("{dir_str}:/workspace:{mode}"));
    }

    args.push(image.to_string());
    Ok(args)
}

/// Probe whether Windows Sandbox (`WindowsSandbox.exe`) is available on this host.
pub fn detect_windows_sandbox() -> bool {
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
        root.join("System32").join("WindowsSandbox.exe").is_file()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Probe whether the `docker` CLI is installed and runnable on this host.
pub fn detect_docker() -> bool {
    let mut cmd = Command::new("docker");
    cmd.arg("--version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.status().is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wsb_escapes_xml_and_applies_hardened_defaults() {
        let weird_dir = Path::new(r#"C:\Users\O'Brien & Co\<proj>"1""#);
        let xml = build_windows_sandbox_wsb(Some(weird_dir), false, true).unwrap();
        assert!(xml.contains("<VGpu>Disable</VGpu>"));
        assert!(xml.contains("<Networking>Disable</Networking>"));
        assert!(xml.contains("<AudioInput>Disable</AudioInput>"));
        assert!(xml.contains("<PrinterRedirection>Disable</PrinterRedirection>"));
        assert!(xml.contains("<ClipboardRedirection>Disable</ClipboardRedirection>"));
        assert!(xml.contains("<ReadOnly>true</ReadOnly>"));
        assert!(xml.contains(r"C:\Users\O&apos;Brien &amp; Co\&lt;proj&gt;&quot;1&quot;"));
        assert!(!xml.contains("<proj>"));

        let net_xml = build_windows_sandbox_wsb(None, true, false).unwrap();
        assert!(net_xml.contains("<Networking>Enable</Networking>"));
        assert!(!net_xml.contains("<MappedFolders>"));
    }

    #[test]
    fn wsb_rejects_control_characters() {
        assert!(build_windows_sandbox_wsb(Some(Path::new("C:\\foo\nbar")), false, true).is_err());
    }

    #[test]
    fn docker_args_are_hardened_and_loopback_only() {
        let args = build_docker_desktop_args(
            "octet-desktop-1",
            "ghcr.io/example/desktop:latest",
            15900,
            Some(Path::new("/work/app")),
            false,
            true,
        )
        .unwrap();

        assert!(args.contains(&"--rm".to_string()));
        assert!(args.contains(&"--cap-drop=ALL".to_string()));
        assert!(args.contains(&"--security-opt=no-new-privileges".to_string()));
        assert!(args.contains(&"--memory=2g".to_string()));
        assert!(args.contains(&"--pids-limit=256".to_string()));
        assert!(args.contains(&"127.0.0.1:15900:5900".to_string()));
        assert!(args.contains(&"--network=none".to_string()));
        assert!(args.contains(&"/work/app:/workspace:ro".to_string()));
        assert_eq!(args.last().map(String::as_str), Some("ghcr.io/example/desktop:latest"));

        let net_args = build_docker_desktop_args("octet-2", "desktop:1", 15901, None, true, false).unwrap();
        assert!(!net_args.contains(&"--network=none".to_string()));
        assert!(!net_args.contains(&"-v".to_string()));

        assert!(build_docker_desktop_args("bad name!", "img", 5900, None, false, true).is_err());
        assert!(build_docker_desktop_args("ok", "img", 0, None, false, true).is_err());
    }
}
