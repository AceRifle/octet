//! Taking Octet off the computer again.
//!
//! The reverse of `install`: the program files go, and so do the things
//! installing put elsewhere (the folder on PATH, the shortcuts, the entry
//! in Windows' list of installed apps). What the user made with Octet
//! (chats, accounts, settings, their own skills) goes only when asked.
//!
//! Nothing here stops Octet's processes; whoever calls this has done that.
//!
//! Only names Octet itself gives its files are ever removed. The home
//! folder is never deleted as a whole: should it have been pointed at a
//! folder with other things in it, those stay.

use std::path::{Path, PathBuf};

use octet_core::paths::Paths;

/// What belongs to the program: removed on every uninstall.
const PROGRAM: [&str; 24] = [
    "bin",
    "versions",
    "app",
    "logs",
    "sandbox",
    "terminals",
    "sign-in",
    // Downloaded speech models: they can be fetched again.
    "speech",
    "autostart",
    "update-check.json",
    "engine.sock",
    // The browser Octet downloaded (for each system it is offered for),
    // and what downloading it leaves.
    "browser/chrome-win64",
    "browser/chrome-linux64",
    "browser/chrome-linux-arm64",
    "browser/chrome-mac-arm64",
    "browser/chrome-mac-x64",
    "browser/downloaded.json",
    "browser/download-temp",
    "browser/download.lock",
    // The threads' shared browser profile, the helper's lock, and the
    // pictures the AI took of pages.
    "browser/profile",
    "browser/helper.lock",
    "browser/shots",
    // Octet's copy of Cloudflare's `cloudflared`, its own home folder and
    // what publishing wrote (`octet connect publish`): the uninstall has
    // already unpublished, and it can all be made again.
    "connect/cloudflare",
    // Scratch files of projects being copied between machines.
    "project-send",
];

/// What the user made: removed only when everything is to go.
const DATA: [&str; 21] = [
    "octet.db",
    "octet.db-wal",
    "octet.db-shm",
    "octet.db-journal",
    "threads",
    "worktrees",
    // The empty folders of the threads started without a project, and
    // what their AI wrote there.
    "chats",
    "profiles",
    // The conversations the Codex accounts on this computer share.
    "codex-shared",
    "attachments",
    "skills",
    "agents",
    "commands",
    "house-rules.md",
    "hooks.json",
    "mcp.json",
    "keys",
    "update-token",
    // Octet Connect: who may come in, and what this computer joined.
    "connect",
    // The sign-ins the browser kept for projects, and the files pages
    // downloaded.
    "browser/kept",
    "browser/downloads",
];

/// Folders that hold some of the names above: removed when they are left
/// empty (never with anything still in them).
const HOLDERS: [&str; 1] = ["browser"];

/// The files and folders of Octet's home that an uninstall removes.
pub fn targets(paths: &Paths, everything: bool) -> Vec<PathBuf> {
    let data: &[&str] = if everything { &DATA } else { &[] };
    PROGRAM
        .iter()
        .chain(data)
        .map(|name| paths.root().join(name))
        .filter(|path| path.symlink_metadata().is_ok())
        .collect()
}

/// Whether anything the user made is in Octet's home.
pub fn has_data(paths: &Paths) -> bool {
    DATA.iter().any(|name| paths.root().join(name).symlink_metadata().is_ok())
}

fn remove(path: &Path) -> bool {
    let gone = match path.symlink_metadata() {
        Err(_) => return true,
        // Every link in it (a Codex account's links into the shared
        // conversations) goes as a link first, so that nothing is removed
        // through one, nor later by what removes the rest.
        Ok(meta) if meta.is_dir() => octet_core::folder_link::remove_tree(path),
        Ok(_) => std::fs::remove_file(path),
    };
    gone.is_ok() || path.symlink_metadata().is_err()
}

/// Remove `targets` now. Answers with those that could not be removed
/// (on Windows: a program that is still running, this one included).
pub fn remove_now(targets: &[PathBuf]) -> Vec<PathBuf> {
    targets.iter().filter(|path| !remove(path)).cloned().collect()
}

/// Remove the folders of Octet's own that held what was removed, when
/// nothing is left in them.
pub fn remove_empty_holders(paths: &Paths) {
    // (Each fails, as it should, when anything is still there.)
    for holder in HOLDERS {
        let _ = std::fs::remove_dir(paths.root().join(holder));
    }
}

/// Remove Octet's home folder itself when nothing is left in it (the
/// folders of its own that are left empty first).
pub fn remove_home_if_empty(paths: &Paths) {
    remove_empty_holders(paths);
    // (Fails, as it should, when anything is still there.)
    let _ = std::fs::remove_dir(paths.root());
}

/// Remove what is left once the programs using it have ended: Windows does
/// not let go of a program's file while it runs, and the one doing the
/// removing runs from one of them. A hidden helper of the system's keeps
/// trying for some minutes after this process has gone. `home` is removed at the
/// end when it is empty.
#[cfg(windows)]
pub fn remove_later(left: &[PathBuf], home: Option<&Path>) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    // The paths travel in the environment, never inside the script text.
    const SCRIPT: &str = "$left = $env:OCTET_REMOVE -split [char]10 | Where-Object { $_ }; \
        for ($i = 0; $i -lt 1200; $i++) { \
          $left = @($left | Where-Object { Test-Path -LiteralPath $_ }); \
          if ($left.Count -eq 0) { break }; \
          foreach ($p in $left) { Remove-Item -LiteralPath $p -Recurse -Force -ErrorAction SilentlyContinue }; \
          Start-Sleep -Milliseconds 500 }; \
        if ($env:OCTET_REMOVE_HOME -and (Test-Path -LiteralPath $env:OCTET_REMOVE_HOME) -and \
            -not (Get-ChildItem -LiteralPath $env:OCTET_REMOVE_HOME -Force | Select-Object -First 1)) { \
          Remove-Item -LiteralPath $env:OCTET_REMOVE_HOME -Force -ErrorAction SilentlyContinue }";
    let list: Vec<String> = left.iter().map(|path| path.to_string_lossy().into_owned()).collect();
    let build = |flags: u32| {
        let mut command = std::process::Command::new("powershell");
        command
            .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
            .env("OCTET_REMOVE", list.join("\n"))
            .env("OCTET_REMOVE_HOME", home.map(|home| home.as_os_str()).unwrap_or_default())
            // Not inside a folder that is about to go.
            .current_dir(std::env::temp_dir())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | flags);
        command
    };
    // Outside the starter's job when allowed, so that it outlives it.
    if build(CREATE_BREAKAWAY_FROM_JOB).spawn().is_ok() {
        return Ok(());
    }
    build(0).spawn().map(|_| ())
}

/// PowerShell that takes the folder named by `OCTET_BIN_DIR` out of this
/// user's PATH again. The value is read and written as it is stored, so
/// entries such as `%USERPROFILE%\bin` stay as the user wrote them.
/// `OCTET_PATH_KEY` names another key under the user's own to work on
/// (for trying this out).
#[cfg(windows)]
const REMOVE_FROM_PATH_SCRIPT: &str = "$dir = $env:OCTET_BIN_DIR.TrimEnd('\\'); \
    $name = if ($env:OCTET_PATH_KEY) { $env:OCTET_PATH_KEY } else { 'Environment' }; \
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($name, $true); \
    if ($key) { \
      $path = $key.GetValue('Path', $null, 'DoNotExpandEnvironmentNames'); \
      if ($path) { \
        $kept = @($path -split ';' | Where-Object { $_ -and ($_.TrimEnd('\\') -ne $dir) }); \
        $new = $kept -join ';'; \
        if ($new -ne $path) { $key.SetValue('Path', $new, $key.GetValueKind('Path')) } }; \
      $key.Close() }";

/// PowerShell that removes the shortcuts named `Octet.lnk` from the Start
/// menu and the desktop, when they point at the app named by
/// `OCTET_APP_EXE` (someone else's shortcut of the same name is left
/// alone). With `OCTET_SHORTCUT_DIR` set, only that folder is looked in.
#[cfg(windows)]
const REMOVE_SHORTCUTS_SCRIPT: &str = "$shell = New-Object -ComObject WScript.Shell; \
    $folders = if ($env:OCTET_SHORTCUT_DIR) { @($env:OCTET_SHORTCUT_DIR) } else { \
      @([Environment]::GetFolderPath('Programs'), [Environment]::GetFolderPath('Desktop')) }; \
    foreach ($folder in $folders) { \
      $link = Join-Path $folder 'Octet.lnk'; \
      if (Test-Path -LiteralPath $link) { \
        if ($shell.CreateShortcut($link).TargetPath -eq $env:OCTET_APP_EXE) { \
          Remove-Item -LiteralPath $link -Force -ErrorAction SilentlyContinue } } }";

/// Where Windows keeps a user's own installed apps.
#[cfg(windows)]
const UNINSTALL_KEY: &str = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Octet";

/// PowerShell that puts Octet on Windows' list of installed apps (Settings
/// → Apps), with the command that removes it. `OCTET_UNINSTALL_KEY` names
/// another registry key to write to (for trying this out).
pub const REGISTER_SCRIPT: &str =
    "$key = 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Octet'; \
    if ($env:OCTET_UNINSTALL_KEY) { $key = $env:OCTET_UNINSTALL_KEY }; \
    New-Item -Path $key -Force | Out-Null; \
    Set-ItemProperty -Path $key -Name DisplayName -Value 'Octet'; \
    Set-ItemProperty -Path $key -Name DisplayVersion -Value $env:OCTET_VERSION; \
    Set-ItemProperty -Path $key -Name Publisher -Value 'Octet'; \
    Set-ItemProperty -Path $key -Name DisplayIcon -Value $env:OCTET_ICON; \
    Set-ItemProperty -Path $key -Name InstallLocation -Value $env:OCTET_ROOT; \
    Set-ItemProperty -Path $key -Name UninstallString -Value $env:OCTET_UNINSTALL; \
    Set-ItemProperty -Path $key -Name NoModify -Value 1 -Type DWord; \
    Set-ItemProperty -Path $key -Name NoRepair -Value 1 -Type DWord";

/// The values [`REGISTER_SCRIPT`] reads from its environment: what Windows
/// shows for Octet and the command its "Uninstall" button runs. With the
/// app installed that is the app (which asks in a window); with only the
/// `octet` command, the command (which asks in a terminal).
pub fn register_env(paths: &Paths, version: &str) -> Vec<(&'static str, String)> {
    let shown = |path: PathBuf| path.to_string_lossy().into_owned();
    let app = paths.app_exe();
    let launcher = paths.bin_dir().join(octet_core::proc::binary_name());
    let (icon, command) = if app.is_file() {
        (shown(app.clone()), format!("\"{}\" __uninstall", shown(app)))
    } else {
        (shown(launcher.clone()), format!("\"{}\" uninstall --from-system", shown(launcher)))
    };
    vec![
        ("OCTET_VERSION", version.to_string()),
        ("OCTET_ICON", icon),
        ("OCTET_ROOT", shown(paths.root().to_path_buf())),
        ("OCTET_UNINSTALL", command),
    ]
}

/// Whether Octet's home is the usual one (`~/.octet`). A home folder of
/// its own means a test or a portable copy, which leaves this person's
/// Start menu, PATH and list of installed apps alone.
pub fn is_usual_home(paths: &Paths) -> bool {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let same = |a: &Path, b: &Path| match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    };
    home.is_some_and(|home| same(&PathBuf::from(home).join(".octet"), paths.root()))
}

/// Put Octet on Windows' list of installed apps. Nothing depends on it.
#[cfg(windows)]
pub fn register(paths: &Paths, version: &str) {
    let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if !is_usual_home(paths) && !set("OCTET_UNINSTALL_KEY") {
        return;
    }
    let mut command = powershell(REGISTER_SCRIPT);
    for (name, value) in register_env(paths, version) {
        command.env(name, value);
    }
    let _ = command.status();
}

#[cfg(not(windows))]
pub fn register(_paths: &Paths, _version: &str) {}

#[cfg(windows)]
fn powershell(script: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = std::process::Command::new("powershell");
    command
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    command
}

/// Undo what installing did outside Octet's home: the folder on PATH, the
/// shortcuts, the entry among the installed apps. Each on its own; one
/// that fails does not keep the others from being tried. Only for the
/// usual home (see [`is_usual_home`]), or where a test names the place.
#[cfg(windows)]
pub fn remove_from_system(paths: &Paths) {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let usual = is_usual_home(paths);
    if usual || set("OCTET_PATH_KEY").is_some() {
        let _ = powershell(REMOVE_FROM_PATH_SCRIPT).env("OCTET_BIN_DIR", paths.bin_dir()).status();
    }
    if usual || set("OCTET_SHORTCUT_DIR").is_some() {
        let _ = powershell(REMOVE_SHORTCUTS_SCRIPT).env("OCTET_APP_EXE", paths.app_exe()).status();
    }
    let key = set("OCTET_UNINSTALL_KEY").map(|key| key.to_string_lossy().into_owned());
    if usual || key.is_some() {
        let script = "if (Test-Path -LiteralPath $env:OCTET_KEY) { Remove-Item -LiteralPath $env:OCTET_KEY -Recurse -Force }";
        let _ = powershell(script).env("OCTET_KEY", key.as_deref().unwrap_or(UNINSTALL_KEY)).status();
    }
}

#[cfg(not(windows))]
pub fn remove_from_system(paths: &Paths) {
    if !is_usual_home(paths) {
        return;
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        for name in [".bashrc", ".zshrc", ".profile"] {
            let file = home.join(name);
            let Ok(text) = std::fs::read_to_string(&file) else { continue };
            let cleaned = without_path_lines(&text, &paths.bin_dir());
            if cleaned != text {
                let _ = std::fs::write(&file, cleaned);
            }
        }
    }
}

/// A shell profile without the lines `install::add_to_path` put there for
/// the folder `bin`. Everything else stays exactly as it was.
#[cfg_attr(windows, allow(dead_code))]
fn without_path_lines(profile: &str, bin: &Path) -> String {
    let added = format!("\n# Octet\nexport PATH=\"{}:$PATH\"\n", bin.display());
    let cleaned = profile.replace(&added, "");
    // The same at the very top of a file that was empty before.
    match cleaned.strip_prefix(added.trim_start_matches('\n')) {
        Some(rest) => rest.to_string(),
        None => cleaned,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(name: &str) -> Paths {
        let dir = std::env::temp_dir().join(format!("octet-uninstall-{name}-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        Paths::at(dir)
    }

    fn fill(paths: &Paths) {
        let root = paths.root();
        for dir in [
            "bin",
            "versions/1.0.0",
            "app",
            "logs",
            "speech",
            "threads/t1",
            "profiles/a1",
            "skills/mine",
            "browser/chrome-win64",
            "browser/chrome-linux64",
            "browser/download-temp/unpacked",
            "browser/profile/Default",
            "browser/shots/t1",
            "browser/kept/0123456789abcdef01234567/Default",
            "browser/downloads/t1",
        ] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in [
            "bin/octet",
            "versions/1.0.0/octet",
            "versions/current",
            "speech/fast.bin",
            "octet.db",
            "mcp.json",
            "threads/t1/events.jsonl",
            "browser/chrome-win64/chrome.exe",
            "browser/chrome-linux64/chrome",
            "browser/downloaded.json",
            "browser/download.lock",
            "browser/download-temp/chrome.zip",
            "browser/profile/Default/Cookies",
            "browser/helper.lock",
            "browser/shots/t1/1.png",
            "browser/kept/0123456789abcdef01234567/Default/Cookies",
            "browser/downloads/t1/report.txt",
        ] {
            std::fs::write(root.join(file), "x").unwrap();
        }
        // A Codex account that shares its conversations: a link into the store.
        std::fs::create_dir_all(root.join("codex-shared/sessions/2026")).unwrap();
        std::fs::write(root.join("codex-shared/sessions/2026/rollout.jsonl"), "x").unwrap();
        octet_core::folder_link::make(
            &root.join("codex-shared/sessions"),
            &root.join("profiles/a1/sessions"),
        )
        .unwrap();
        // Something that is not Octet's.
        std::fs::write(root.join("my-notes.txt"), "keep me").unwrap();
    }

    #[test]
    fn the_program_goes_and_what_the_user_made_stays() {
        let paths = home("keep");
        fill(&paths);
        assert!(has_data(&paths));
        let left = remove_now(&targets(&paths, false));
        assert!(left.is_empty(), "{left:?}");
        let root = paths.root();
        for gone in ["bin", "versions", "app", "logs", "speech"] {
            assert!(!root.join(gone).exists(), "{gone}");
        }
        for kept in [
            "octet.db",
            "mcp.json",
            "threads/t1/events.jsonl",
            "profiles/a1",
            "skills/mine",
            "codex-shared/sessions/2026/rollout.jsonl",
            "profiles/a1/sessions/2026/rollout.jsonl",
        ] {
            assert!(root.join(kept).exists(), "{kept}");
        }
        // The browser: what is the program's goes, the person's stays.
        let mut left: Vec<String> = std::fs::read_dir(root.join("browser"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["downloads", "kept"]);
        assert!(root.join("browser/kept/0123456789abcdef01234567/Default/Cookies").is_file());
        assert!(root.join("browser/downloads/t1/report.txt").is_file());
        remove_home_if_empty(&paths);
        assert!(root.is_dir(), "a home with things in it is not removed");
        assert!(root.join("browser").is_dir(), "nor is a folder with the person's things in it");
        let _ = octet_core::folder_link::remove_tree(root);
    }

    #[test]
    fn a_browser_folder_left_empty_goes() {
        let paths = home("browser");
        let root = paths.root();
        std::fs::create_dir_all(root.join("browser/chrome-win64")).unwrap();
        std::fs::write(root.join("browser/helper.lock"), "").unwrap();
        let left = remove_now(&targets(&paths, false));
        assert!(left.is_empty(), "{left:?}");
        assert!(!has_data(&paths));
        remove_empty_holders(&paths);
        assert!(!root.join("browser").exists());
        remove_home_if_empty(&paths);
        assert!(!root.exists());
    }

    #[test]
    fn everything_goes_but_never_what_is_not_octets() {
        let paths = home("all");
        fill(&paths);
        let left = remove_now(&targets(&paths, true));
        assert!(left.is_empty(), "{left:?}");
        let root = paths.root();
        // The browser's folder, empty now, goes too.
        remove_empty_holders(&paths);
        let remaining: Vec<String> = std::fs::read_dir(root)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(remaining, ["my-notes.txt"]);
        assert!(!has_data(&paths));
        remove_home_if_empty(&paths);
        assert!(root.is_dir());
        std::fs::remove_file(root.join("my-notes.txt")).unwrap();
        remove_home_if_empty(&paths);
        assert!(!root.exists(), "an empty home goes too");
    }

    #[test]
    fn the_lines_added_to_a_shell_profile_are_taken_out_again() {
        let bin = Path::new("/home/ann/.octet/bin");
        let ours = "\n# Octet\nexport PATH=\"/home/ann/.octet/bin:$PATH\"\n";
        let before = "export EDITOR=vim\n";
        let after = "alias ll='ls -l'\n";
        assert_eq!(without_path_lines(&format!("{before}{ours}{after}"), bin), format!("{before}{after}"));
        assert_eq!(without_path_lines(&format!("{before}{ours}"), bin), before);
        // A file that held nothing else.
        assert_eq!(without_path_lines(ours, bin), "");
        assert_eq!(without_path_lines(ours.trim_start_matches('\n'), bin), "");
        // Another folder's line, or the user's own, is not touched.
        let other = "\n# Octet\nexport PATH=\"/opt/octet/bin:$PATH\"\n";
        assert_eq!(without_path_lines(other, bin), other);
        assert_eq!(without_path_lines(before, bin), before);
    }

    #[test]
    fn windows_is_told_how_to_remove_octet() {
        let paths = home("register");
        std::fs::create_dir_all(paths.bin_dir()).unwrap();
        let value = |env: &[(&str, String)], name: &str| {
            env.iter().find(|(key, _)| *key == name).map(|(_, value)| value.clone()).unwrap()
        };
        // Only the command is installed: it asks in a terminal.
        let env = register_env(&paths, "1.1.0");
        let launcher = paths.bin_dir().join(octet_core::proc::binary_name());
        assert_eq!(value(&env, "OCTET_VERSION"), "1.1.0");
        assert_eq!(
            value(&env, "OCTET_UNINSTALL"),
            format!("\"{}\" uninstall --from-system", launcher.display())
        );
        // With the app installed, the app asks in a window.
        // (On macOS the program is inside the app's bundle.)
        std::fs::create_dir_all(paths.app_exe().parent().unwrap()).unwrap();
        std::fs::write(paths.app_exe(), "").unwrap();
        let env = register_env(&paths, "1.1.0");
        assert_eq!(value(&env, "OCTET_UNINSTALL"), format!("\"{}\" __uninstall", paths.app_exe().display()));
        assert_eq!(value(&env, "OCTET_ICON"), paths.app_exe().to_string_lossy());
        let _ = std::fs::remove_dir_all(paths.root());
    }
}
