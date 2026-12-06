//! Installing the app, and keeping the installation sound.
//!
//! The file people download (`Octet-Setup.exe`) is the app itself, with the
//! matching `octet` program packed inside. Opened from anywhere else than its
//! installed place, it copies itself there, unpacks `octet`, adds a Start
//! menu entry and opens the installed copy:
//!
//! ```text
//! ~/.octet/app/Octet.exe              the app, one fixed place
//! ~/.octet/versions/<v>/octet.exe     the program inside it, side by side
//! ~/.octet/bin/octet.exe              the `octet` command for terminals
//! ```
//!
//! An update is the same thing done by the new version's file, run with
//! `__setup` while everything keeps working.

use std::path::Path;

use anyhow::{bail, Context, Result};
use octet_core::paths::Paths;
use octet_core::proc::{binary_name, current_version};
use octet_update::install;

/// The `octet` program this app was released with. Empty in a development
/// build, which uses the `octet` built beside it instead.
static CLI: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/octet-cli.bin"));

pub enum Start {
    /// This is the installed app (or a development build): open the window.
    Stay,
    /// The installed app was opened instead; this copy is done.
    HandedOver,
}

/// Called every time the app is opened.
pub fn on_start(paths: &Paths) -> Result<Start> {
    if CLI.is_empty() {
        return Ok(Start::Stay);
    }
    let me = std::env::current_exe().context("cannot find the running program")?;
    #[cfg(target_os = "macos")]
    if app_bundle_of(&me).is_some() {
        paths.ensure().with_context(|| format!("cannot create {}", paths.root().display()))?;
        let first_time = !paths.bin_dir().join(binary_name()).is_file();
        install::clear_leftovers(paths);
        repair(paths)?;
        if first_time && octet_update::uninstall::is_usual_home(paths) {
            let _ = install::add_to_path(&paths.bin_dir());
        }
        return Ok(Start::Stay);
    }
    if same_file(&me, &paths.app_exe()) {
        install::clear_leftovers(paths);
        repair(paths)?;
        return Ok(Start::Stay);
    }
    // Opened from a download. An older download never replaces a newer
    // installation; it just opens what is there.
    let newer_installed = install::desktop_installed(paths)
        && current_version(paths).is_some_and(|installed| octet_update::is_newer(&installed, VERSION));
    let mut installed = std::process::Command::new(paths.app_exe());
    if !newer_installed {
        install(paths)?;
        installed.arg(crate::FRESH);
    }
    installed.spawn().with_context(|| format!("cannot open {}", paths.app_exe().display()))?;
    Ok(Start::HandedOver)
}

#[cfg(target_os = "macos")]
fn app_bundle_of(exe: &Path) -> Option<std::path::PathBuf> {
    let macos_dir = exe.parent()?;
    if macos_dir.file_name().and_then(|n| n.to_str()) != Some("MacOS") {
        return None;
    }
    let contents = macos_dir.parent()?;
    if contents.file_name().and_then(|n| n.to_str()) != Some("Contents") {
        return None;
    }
    let bundle = contents.parent()?;
    (bundle.extension().and_then(|e| e.to_str()) == Some("app")).then(|| bundle.to_path_buf())
}

#[cfg(target_os = "macos")]
fn install_macos_bundle(paths: &Paths, source_bundle: &Path) -> Result<()> {
    let dest_bundle = paths.app_dir().join("Octet.app");
    if same_file(source_bundle, &dest_bundle) {
        return Ok(());
    }
    std::fs::create_dir_all(paths.app_dir())?;
    let staging = paths.app_dir().join(format!("Octet.app.new-{}", octet_core::new_id()));
    let status = std::process::Command::new("/bin/cp")
        .args(["-R"])
        .arg(source_bundle)
        .arg(&staging)
        .status()
        .context("cannot copy Octet.app bundle")?;
    if !status.success() {
        let _ = std::fs::remove_dir_all(&staging);
        bail!("cannot copy Octet.app bundle ({status})");
    }
    let aside = paths.app_dir().join(format!("Octet.app.old-{}", octet_core::new_id()));
    if dest_bundle.exists() {
        let _ = std::fs::rename(&dest_bundle, &aside);
    }
    if let Err(err) = std::fs::rename(&staging, &dest_bundle) {
        let _ = std::fs::rename(&aside, &dest_bundle);
        let _ = std::fs::remove_dir_all(&staging);
        return Err(err).with_context(|| format!("cannot install {}", dest_bundle.display()));
    }
    let _ = std::fs::remove_dir_all(&aside);
    Ok(())
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Put this app and its `octet` program in their installed places.
pub fn install(paths: &Paths) -> Result<()> {
    if CLI.is_empty() {
        bail!("this is a development build of Octet: there is nothing to install");
    }
    paths.ensure().with_context(|| format!("cannot create {}", paths.root().display()))?;
    let first_time = !install::desktop_installed(paths);
    unpack_cli(paths)?;
    let me = std::env::current_exe().context("cannot find the running program")?;
    #[cfg(target_os = "macos")]
    if let Some(bundle) = app_bundle_of(&me) {
        install_macos_bundle(paths, &bundle)?;
        if first_time && octet_update::uninstall::is_usual_home(paths) {
            let _ = install::add_to_path(&paths.bin_dir());
        }
        return Ok(());
    }
    install::install_desktop(paths, &me)?;
    add_shortcuts(paths, first_time);
    Ok(())
}

/// The installed app makes sure its `octet` program is still there (a
/// cleaning tool or an interrupted update may have removed it).
fn repair(paths: &Paths) -> Result<()> {
    let program = paths.version_dir(VERSION).join(binary_name());
    let behind = current_version(paths).is_none_or(|current| octet_update::is_newer(VERSION, &current));
    if behind || !program.is_file() {
        let current = current_version(paths);
        unpack_cli(paths)?;
        // Unpacking makes this version current; a newer one stays current.
        if let Some(current) = current.filter(|current| octet_update::is_newer(current, VERSION)) {
            if paths.version_dir(&current).join(binary_name()).is_file() {
                install::set_current(paths, &current)?;
            }
        }
    }
    Ok(())
}

fn unpack_cli(paths: &Paths) -> Result<()> {
    let program = paths.version_dir(VERSION).join(binary_name());
    // Already there (the same version installed again): leave the file
    // alone, threads may be running from it.
    if std::fs::read(&program).is_ok_and(|have| have == CLI) {
        install::set_current(paths, VERSION)?;
        return install::ensure_launcher(paths, &program);
    }
    std::fs::create_dir_all(paths.versions_dir())?;
    let staging = paths.versions_dir().join(format!("unpack-{}.tmp", octet_core::new_id()));
    let result = std::fs::write(&staging, CLI)
        .with_context(|| format!("cannot write {}", staging.display()))
        .and_then(|_| install::install_unchecked(paths, VERSION, &staging));
    let _ = std::fs::remove_file(&staging);
    result.map(|_| ())
}

/// A Start menu entry (and, the first time, a desktop shortcut and the
/// `octet` command for terminals). Nothing waits for it and nothing depends
/// on it: the app works without.
fn add_shortcuts(paths: &Paths, first_time: bool) {
    // A home folder of its own means a test or a portable copy, which leaves
    // this person's Start menu and PATH alone — unless told where to put a
    // shortcut, which is how the tests look at it.
    let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    let usual = octet_update::uninstall::is_usual_home(paths);
    // Windows' list of installed apps gets its entry (with the way to
    // remove Octet again) under the same rule.
    let listed = usual || set("OCTET_UNINSTALL_KEY");
    if !usual && !set("OCTET_SHORTCUT_DIR") && !listed {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let script = format!(
            "if ($env:OCTET_LISTED -eq '1') {{ {} }}; \
             if (-not $env:OCTET_SHORTCUT_DIR -and $env:OCTET_USUAL -ne '1') {{ exit }}; \
             $shell = New-Object -ComObject WScript.Shell; \
             function Add-Shortcut($folder) {{ \
               $link = $shell.CreateShortcut((Join-Path $folder 'Octet.lnk')); \
               $link.TargetPath = $env:OCTET_APP_EXE; \
               $link.WorkingDirectory = $env:USERPROFILE; \
               $link.Description = 'Octet'; \
               $link.Save() }}; \
             if ($env:OCTET_SHORTCUT_DIR) {{ Add-Shortcut $env:OCTET_SHORTCUT_DIR; exit }}; \
             Add-Shortcut ([Environment]::GetFolderPath('Programs')); \
             if ($env:OCTET_FIRST_TIME -eq '1') {{ \
               Add-Shortcut ([Environment]::GetFolderPath('Desktop')); \
               {} }}",
            octet_update::uninstall::REGISTER_SCRIPT,
            install::ADD_TO_PATH_SCRIPT
        );
        let mut command = std::process::Command::new("powershell");
        command
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .env("OCTET_APP_EXE", paths.app_exe())
            .env("OCTET_BIN_DIR", paths.bin_dir())
            .env("OCTET_FIRST_TIME", if first_time { "1" } else { "0" })
            .env("OCTET_LISTED", if listed { "1" } else { "0" })
            .env("OCTET_USUAL", if usual { "1" } else { "0" })
            .creation_flags(CREATE_NO_WINDOW);
        for (name, value) in octet_update::uninstall::register_env(paths, VERSION) {
            command.env(name, value);
        }
        let _ = command.spawn();
    }
    #[cfg(not(windows))]
    let _ = (first_time, listed);
}

// ───────────────────────── removing Octet ─────────────────────────

/// Start removing Octet from this computer, without a window: the `octet`
/// program does it (`octet uninstall`). It stops everything first, this
/// app's window included, which closes when the engine says so.
pub fn start_uninstall(paths: &Paths, everything: bool) -> Result<()> {
    let octet = octet_core::proc::current_binary(paths);
    let mut args = vec!["uninstall", "--yes"];
    if everything {
        args.push("--everything");
    }
    let home = paths.root().to_string_lossy().into_owned();
    // (Not in Octet's own folder, which is about to go.)
    let log = std::env::temp_dir().join("octet-uninstall.log");
    octet_core::proc::spawn_detached(&octet, &args, &[("OCTET_HOME", &home)], &log)
        .with_context(|| format!("cannot start {}", octet.display()))?;
    Ok(())
}

/// "Uninstall" was chosen for Octet in Windows' list of installed apps:
/// ask in two small windows (whether, and whether the chats go too), then
/// have the `octet` program remove it and say how it went.
pub fn uninstall_asked(paths: &Paths) {
    const OK_CANCEL: u32 = 0x1;
    const YES_NO_CANCEL: u32 = 0x3;
    const QUESTION: u32 = 0x20;
    const WARNING: u32 = 0x30;
    const INFORMATION: u32 = 0x40;
    const SECOND_BUTTON: u32 = 0x100;
    const OK: i32 = 1;
    const YES: i32 = 6;
    const NO: i32 = 7;

    let sure = message(
        "Remove Octet from this computer?\n\nThreads that are working are stopped.",
        OK_CANCEL | WARNING,
    );
    if sure != OK {
        return;
    }
    let everything = match message(
        "Also delete your chats, accounts, stored keys and settings?\n\n\
         Yes: everything goes, including the threads' own copies of your projects (what was not \
         committed there is lost).\n\
         No: they are kept for when you install Octet again.",
        YES_NO_CANCEL | QUESTION | SECOND_BUTTON,
    ) {
        YES => true,
        NO => false,
        _ => return,
    };
    let octet = octet_core::proc::current_binary(paths);
    let mut command = std::process::Command::new(&octet);
    command.args(["uninstall", "--yes"]).env("OCTET_HOME", paths.root());
    if everything {
        command.arg("--everything");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    match command.output() {
        Ok(output) if output.status.success() => {
            let said = String::from_utf8_lossy(&output.stdout);
            let last =
                said.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("Octet has been removed.");
            message(last, INFORMATION);
        }
        Ok(output) => fatal(&format!(
            "Octet could not be removed.\n\n{}",
            String::from_utf8_lossy(&output.stderr).trim()
        )),
        Err(err) => fatal(&format!("Octet could not be removed: {} did not start ({err}).", octet.display())),
    }
}

/// Show a small window with a text and buttons; answers with the button.
fn message(text: &str, kind: u32) -> i32 {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(
                owner: *mut core::ffi::c_void,
                text: *const u16,
                caption: *const u16,
                kind: u32,
            ) -> i32;
        }
        let wide =
            |text: &str| -> Vec<u16> { std::ffi::OsStr::new(text).encode_wide().chain(Some(0)).collect() };
        let (text, caption) = (wide(text), wide("Octet"));
        // SAFETY: both strings are NUL-terminated and outlive the call.
        unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), kind) }
    }
    #[cfg(not(windows))]
    {
        let _ = kind;
        eprintln!("octet: {text}");
        0
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Wait (a few seconds at most) for another copy of the app to close.
pub fn wait_for_exit(pid: u32) {
    #[cfg(windows)]
    {
        const SYNCHRONIZE: u32 = 0x0010_0000;
        #[link(name = "kernel32")]
        extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut core::ffi::c_void;
            fn WaitForSingleObject(handle: *mut core::ffi::c_void, millis: u32) -> u32;
            fn CloseHandle(handle: *mut core::ffi::c_void) -> i32;
        }
        // SAFETY: plain Win32 calls on a handle this function opens and
        // closes itself; a process that is already gone yields no handle.
        unsafe {
            let handle = OpenProcess(SYNCHRONIZE, 0, pid);
            if !handle.is_null() {
                WaitForSingleObject(handle, 5_000);
                CloseHandle(handle);
            }
        }
    }
    #[cfg(not(windows))]
    {
        for _ in 0..50 {
            if !octet_core::proc::is_alive(pid) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

/// Tell the user about a problem that keeps the app from opening at all.
pub fn fatal(message: &str) {
    const ERROR: u32 = 0x10;
    if cfg!(windows) {
        eprintln!("octet: {message}");
    }
    self::message(message, ERROR);
}
