//! Starting Octet's engine when the user signs in to the computer, so that
//! automations run without a window being opened first.
//!
//! Windows: a value called `Octet` under the user's own `Run` key. macOS: a
//! user LaunchAgent plist (`~/Library/LaunchAgents/app.octet.engine.plist`).
//! Linux: a file in the desktop's autostart folder (`~/.config/autostart`).
//! Each runs `octet engine start`, which starts the engine in the background
//! and leaves; nothing is shown on screen.
//!
//! Tests never touch the real place: with `OCTET_AUTOSTART_DIR` set, or
//! `OCTET_AUTOSTART_DRY=1` (a folder `autostart` in Octet's home), what
//! would be registered is written into that folder as a file instead.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use octet_core::paths::Paths;
use octet_core::proc;

/// The name of the entry, wherever it is kept.
const NAME: &str = "Octet";
/// The file that stands in for the Windows `Run` value in a scratch folder.
const RUN_VALUE_FILE: &str = "octet-run-value.txt";
const DESKTOP_FILE: &str = "octet.desktop";
const LAUNCH_AGENT_LABEL: &str = "app.octet.engine";
const LAUNCH_AGENT_FILE: &str = "app.octet.engine.plist";

/// Where the entry is kept.
#[derive(Debug, PartialEq, Eq)]
enum Place {
    /// A folder to write into instead of the real place (tests).
    Folder(PathBuf),
    /// The place the system looks in when the user signs in.
    System,
}

fn place(paths: &Paths) -> Place {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    if let Some(dir) = set("OCTET_AUTOSTART_DIR") {
        return Place::Folder(PathBuf::from(dir));
    }
    if set("OCTET_AUTOSTART_DRY").is_some_and(|value| value != "0") {
        return Place::Folder(paths.root().join("autostart"));
    }
    Place::System
}

/// Register the engine to start with the computer, or take that back.
/// Taking back something that is not there is fine.
pub fn set(paths: &Paths, on: bool) -> Result<()> {
    let command = command(paths, std::env::var_os("SystemRoot").map(PathBuf::from).as_deref());
    match place(paths) {
        Place::Folder(dir) => {
            let (file, text) = if cfg!(windows) {
                (dir.join(RUN_VALUE_FILE), windows_command_line(&command))
            } else if cfg!(target_os = "macos") {
                (dir.join(LAUNCH_AGENT_FILE), launch_agent_plist(LAUNCH_AGENT_LABEL, &command))
            } else {
                (dir.join(DESKTOP_FILE), desktop_entry(&command))
            };
            write_or_remove(&file, on.then_some(text.as_str()))
        }
        Place::System => system(&command, on),
    }
}

/// Take the entry back because Octet is being removed from the computer.
/// The system's own entry is one per user, whatever folder Octet's home is:
/// it is only touched for the usual home, so that removing a copy kept
/// somewhere else leaves the real installation's entry alone.
pub fn forget(paths: &Paths) -> Result<()> {
    if place(paths) == Place::System && !octet_update::uninstall::is_usual_home(paths) {
        return Ok(());
    }
    set(paths, false)
}

fn write_or_remove(file: &Path, text: Option<&str>) -> Result<()> {
    match text {
        Some(text) => {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
            }
            std::fs::write(file, text).with_context(|| format!("cannot write {}", file.display()))
        }
        None => match std::fs::remove_file(file) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err).with_context(|| format!("cannot remove {}", file.display())),
        },
    }
}

/// The program and arguments that start the engine at sign-in.
///
/// It is the stable launcher (`~/.octet/bin/octet`) when Octet is installed,
/// so the entry stays right across updates. `octet` is a console program:
/// started as it is at sign-in, Windows would open a console window for it.
/// Windows' own console host, asked to run without a window
/// (`conhost.exe --headless`), starts it with nothing on screen.
fn command(paths: &Paths, system_root: Option<&Path>) -> Vec<String> {
    let launcher = paths.bin_dir().join(proc::binary_name());
    let program = if launcher.is_file() { launcher } else { proc::current_binary(paths) };
    let mut command = Vec::new();
    if cfg!(windows) {
        let root = system_root.unwrap_or(Path::new(r"C:\Windows"));
        command.push(root.join("System32").join("conhost.exe").to_string_lossy().into_owned());
        command.push("--headless".to_string());
    }
    command.push(program.to_string_lossy().into_owned());
    command.extend(["engine".to_string(), "start".to_string()]);
    // A home folder other than the usual one is not known at sign-in.
    let usual = octet_core::paths::user_home().map(|home| home.join(".octet"));
    if usual.as_deref() != Some(paths.root()) {
        command.push("--home".to_string());
        command.push(paths.root().to_string_lossy().into_owned());
    }
    command
}

/// The command as one line, the way Windows reads a `Run` value: every part
/// that has a blank in it goes in double quotes. (A Windows path cannot
/// contain a double quote itself.)
fn windows_command_line(command: &[String]) -> String {
    let quoted: Vec<String> =
        command
            .iter()
            .map(|part| {
                if part.is_empty() || part.contains([' ', '\t']) {
                    format!("\"{part}\"")
                } else {
                    part.clone()
                }
            })
            .collect();
    quoted.join(" ")
}

/// The autostart file of a Linux desktop.
fn desktop_entry(command: &[String]) -> String {
    // In `Exec`, a part with anything special in it goes in double quotes,
    // with `"`, `` ` ``, `$` and `\` escaped; `%` is written twice.
    let quoted: Vec<String> = command
        .iter()
        .map(|part| {
            let plain = !part.is_empty()
                && part.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=+,@".contains(c));
            if plain {
                return part.clone();
            }
            let mut out = String::from("\"");
            for c in part.chars() {
                match c {
                    '"' | '`' | '$' | '\\' => {
                        out.push('\\');
                        out.push(c);
                    }
                    '%' => out.push_str("%%"),
                    c => out.push(c),
                }
            }
            out.push('"');
            out
        })
        .collect();
    format!(
        "[Desktop Entry]\nType=Application\nName={NAME}\n\
         Comment=Starts Octet in the background so that automations run\n\
         Exec={}\nTerminal=false\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n",
        quoted.join(" ")
    )
}

#[cfg(windows)]
fn system(command: &[String], on: bool) -> Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    // Windows' own tool for this; it needs no administrator rights for the
    // user's own keys.
    let reg = |args: &[&str]| {
        std::process::Command::new("reg.exe")
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .context("could not run Windows' reg.exe")
    };
    if on {
        let line = windows_command_line(command);
        if !reg(&["add", RUN_KEY, "/v", NAME, "/t", "REG_SZ", "/d", &line, "/f"])?.success() {
            anyhow::bail!("Windows did not accept the start-up entry.");
        }
    } else if reg(&["query", RUN_KEY, "/v", NAME])?.success()
        && !reg(&["delete", RUN_KEY, "/v", NAME, "/f"])?.success()
    {
        anyhow::bail!("Windows did not remove the start-up entry.");
    }
    Ok(())
}

/// Escape text for a macOS XML plist `<string>` element.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// The user LaunchAgent plist on macOS (`~/Library/LaunchAgents`).
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn launch_agent_plist(label: &str, command: &[String]) -> String {
    let mut args = String::new();
    for part in command {
        args.push_str("    <string>");
        args.push_str(&xml_escape(part));
        args.push_str("</string>\n");
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
           <key>Label</key>\n\
           <string>{}</string>\n\
           <key>ProgramArguments</key>\n\
           <array>\n\
         {args}\
           </array>\n\
           <key>RunAtLoad</key>\n\
           <true/>\n\
         </dict>\n\
         </plist>\n",
        xml_escape(label)
    )
}

#[cfg(target_os = "macos")]
fn system(command: &[String], on: bool) -> Result<()> {
    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("cannot find your home folder"))?;
    let file = home.join("Library").join("LaunchAgents").join(LAUNCH_AGENT_FILE);
    write_or_remove(&file, on.then(|| launch_agent_plist(LAUNCH_AGENT_LABEL, command)).as_deref())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn system(command: &[String], on: bool) -> Result<()> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let config = set("XDG_CONFIG_HOME")
        .or_else(|| set("HOME").map(|home| home.join(".config")))
        .ok_or_else(|| anyhow::anyhow!("cannot find your home folder"))?;
    let file = config.join("autostart").join(DESKTOP_FILE);
    write_or_remove(&file, on.then(|| desktop_entry(command)).as_deref())
}

#[cfg(not(any(windows, unix)))]
fn system(_command: &[String], on: bool) -> Result<()> {
    if on {
        anyhow::bail!("Starting with the computer is not available on this system yet.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-autostart-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn macos_launch_agent_plist_escapes_xml_and_lists_command() {
        let cmd =
            vec!["/Users/a & b/.octet/bin/octet".to_string(), "engine".to_string(), "start".to_string()];
        let plist = launch_agent_plist(LAUNCH_AGENT_LABEL, &cmd);
        assert!(plist.contains("<string>app.octet.engine</string>"), "{plist}");
        assert!(plist.contains("<string>/Users/a &amp; b/.octet/bin/octet</string>"), "{plist}");
        assert!(plist.contains("<key>RunAtLoad</key>"), "{plist}");
    }

    #[test]
    fn the_command_starts_the_engine_through_the_installed_launcher() {
        let home = scratch().join("my home");
        let paths = Paths::at(&home);
        std::fs::create_dir_all(paths.bin_dir()).unwrap();
        let launcher = paths.bin_dir().join(proc::binary_name());
        std::fs::write(&launcher, "").unwrap();

        let command = command(&paths, Some(Path::new(r"D:\Win")));
        let launcher = launcher.to_string_lossy().into_owned();
        let home = home.to_string_lossy().into_owned();
        let tail = [launcher.as_str(), "engine", "start", "--home", home.as_str()];
        if cfg!(windows) {
            // No console window: Windows' console host runs it without one.
            assert_eq!(command[..2], [r"D:\Win\System32\conhost.exe", "--headless"]);
            assert_eq!(command[2..], tail);
            let line = windows_command_line(&command);
            assert_eq!(
                line,
                format!(
                    r#"D:\Win\System32\conhost.exe --headless "{launcher}" engine start --home "{home}""#
                )
            );
        } else {
            assert_eq!(command, tail);
        }
    }

    #[test]
    fn a_run_value_quotes_what_has_blanks() {
        let line = windows_command_line(&[
            r"C:\Windows\System32\conhost.exe".into(),
            "--headless".into(),
            r"C:\Users\Ann Lee\.octet\bin\octet.exe".into(),
            "engine".into(),
            "start".into(),
        ]);
        assert_eq!(
            line,
            r#"C:\Windows\System32\conhost.exe --headless "C:\Users\Ann Lee\.octet\bin\octet.exe" engine start"#
        );
    }

    #[test]
    fn a_desktop_file_runs_the_command_without_a_terminal() {
        let entry =
            desktop_entry(&["/home/ann lee/.octet/bin/octet".into(), "engine".into(), "start".into()]);
        assert!(entry.starts_with("[Desktop Entry]\nType=Application\nName=Octet\n"), "{entry}");
        assert!(entry.contains("\nExec=\"/home/ann lee/.octet/bin/octet\" engine start\n"), "{entry}");
        assert!(entry.contains("\nTerminal=false\n"), "{entry}");
        let odd = desktop_entry(&["/opt/50%/a$b".into()]);
        assert!(odd.contains("\nExec=\"/opt/50%%/a\\$b\"\n"), "{odd}");
    }

    #[test]
    fn an_entry_is_written_and_taken_back_in_a_folder_of_the_tests() {
        let dir = scratch();
        let file = dir.join("autostart").join("entry");
        write_or_remove(&file, Some("run me")).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "run me");
        write_or_remove(&file, None).unwrap();
        assert!(!file.exists());
        // Taking back what is not there is fine.
        write_or_remove(&file, None).unwrap();
    }
}
