//! Keeping the engine up on a computer that should take work at any time
//! (the switch `stay-on`), and Octet Connect beside it.
//!
//! With the switch on, the engine no longer leaves when nothing is going on
//! (see `Engine::tick`). On Linux it is, on top of that, started by the
//! system: a service of the user's own (`systemd --user`) that starts when
//! the computer does, is started again when it stops, and with "lingering"
//! switched on keeps running when the user logs out. On Windows nothing is
//! registered here: *Start Octet when I sign in* already exists.
//!
//! The service runs `octet __engine --stay`: the engine, or, while another
//! engine is serving (one a window started), a quiet wait until that one
//! has gone. It is stopped on its own (`KillMode=process`): the threads'
//! workers and the terminals it started keep running when it is replaced.
//!
//! Octet Connect (`octet connect setup`) is a second service of the same
//! kind, `octet-connect.service`, which runs `octet __hub`. Both are
//! written and registered by the same code here.
//!
//! Tests never touch the real place: with `OCTET_AUTOSTART_DIR` set, or
//! `OCTET_AUTOSTART_DRY=1` (a folder `autostart` in Octet's home), the
//! service's file is written into that folder and nothing is registered.

#[cfg(any(target_os = "linux", target_os = "macos", test))]
use std::path::{Path, PathBuf};

use anyhow::Result;
use octet_core::paths::Paths;
#[cfg(any(target_os = "linux", target_os = "macos", test))]
use octet_core::proc;

/// One service of the user's own, as the system knows it. (Each system
/// reads only its own fields.)
#[cfg(any(target_os = "linux", target_os = "macos", test))]
#[allow(dead_code)]
struct Service {
    /// The name of the service, and of its file (Linux systemd).
    unit: &'static str,
    /// The label and file name on macOS (`~/Library/LaunchAgents/<plist_label>.plist`).
    plist_label: &'static str,
    description: &'static str,
    /// What Octet's program is started with.
    args: &'static str,
    /// Only the service's own process is stopped (`KillMode=process` on Linux,
    /// `AbandonProcessGroup` on macOS): what it started keeps running.
    alone: bool,
    /// What it is called in a sentence.
    called: &'static str,
    /// What is said after "the system would not start it with the
    /// computer".
    instead: &'static str,
    /// What to type again once the system keeps the user's services
    /// (after `sudo loginctl enable-linger <name>`).
    again: &'static str,
    /// Whether the file stays when the system would not register it.
    keep_file: bool,
    /// Taken back only when its file was written for this home folder.
    only_own: bool,
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
const ENGINE: Service = Service {
    unit: "octet.service",
    plist_label: "app.octet.engine",
    description: "Octet's engine (keeps threads and automations going)",
    args: "__engine --stay",
    alone: true,
    called: "it",
    instead: " It stays on until the computer is restarted; after that, start it with: octet engine start",
    // (The switch is only acted on when it changes.)
    again: "`octet settings stay-on off`, then `octet settings stay-on on`",
    keep_file: true,
    only_own: false,
};

/// Octet Connect itself (`octet connect setup`), beside the engine's.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
const HUB: Service = Service {
    unit: "octet-connect.service",
    plist_label: "app.octet.connect",
    description: "Octet Connect (lets your own devices reach the threads of your computers)",
    args: "__hub",
    alone: false,
    called: "Connect",
    // (`octet connect setup` then starts it without the system, and says so.)
    instead: "",
    again: "`octet connect setup` again",
    keep_file: false,
    only_own: true,
};

/// What the system was asked to do, for telling the user.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Registered {
    /// Something could not be done: one sentence each, with what to do.
    pub notes: Vec<String>,
    /// The system now starts it and keeps it up.
    pub by_system: bool,
}

/// Register the engine with the system so that it is started with the
/// computer and kept up, or take that back. Taking back what is not there
/// is fine. On systems where there is nothing to register this does
/// nothing.
pub fn set(paths: &Paths, on: bool) -> Result<Registered> {
    #[cfg(target_os = "linux")]
    {
        linux::set(&ENGINE, paths, on)
    }
    #[cfg(target_os = "macos")]
    {
        macos::set(&ENGINE, paths, on)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (paths, on);
        Ok(Registered::default())
    }
}

/// Take the service back because Octet is being removed from the computer.
/// As with the start-up entry, the system's own place is only touched for
/// the usual home folder.
pub fn forget(paths: &Paths) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        if linux::test_folder(paths).is_none() && !octet_update::uninstall::is_usual_home(paths) {
            return Ok(());
        }
        linux::set(&ENGINE, paths, false).map(|_| ())
    }
    #[cfg(target_os = "macos")]
    {
        if test_folder(paths).is_none() && !octet_update::uninstall::is_usual_home(paths) {
            return Ok(());
        }
        macos::set(&ENGINE, paths, false).map(|_| ())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = paths;
        Ok(())
    }
}

/// How Octet Connect is kept running on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectService {
    /// Nothing is registered here: a system without a background service, or a test.
    /// Connect is a background program that `octet connect start` starts.
    NotHere,
    /// The system could keep it, and does not (yet).
    Absent,
    /// The system starts it and keeps it up, for this home folder.
    BySystem,
}

/// Whether the system keeps Connect running for this home folder.
pub fn connect_service(paths: &Paths) -> ConnectService {
    #[cfg(target_os = "linux")]
    {
        match linux::place(paths) {
            Ok(place) => linux::kept(&HUB, &place, paths),
            Err(_) => ConnectService::NotHere,
        }
    }
    #[cfg(target_os = "macos")]
    {
        macos::kept(&HUB, paths)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = paths;
        ConnectService::NotHere
    }
}

/// Register Connect with the system so that it is started with the
/// computer and started again when it stops, or take that back (which also
/// stops it). Only a service that was written for this home folder is
/// taken back. On systems where there is nothing to register this does
/// nothing.
pub fn set_connect_service(paths: &Paths, on: bool) -> Result<Registered> {
    #[cfg(target_os = "linux")]
    {
        linux::set(&HUB, paths, on)
    }
    #[cfg(target_os = "macos")]
    {
        macos::set(&HUB, paths, on)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (paths, on);
        Ok(Registered::default())
    }
}

/// Have the system start or stop Connect, where it keeps it
/// ([`ConnectService::BySystem`]). `Err` with what the system said.
pub fn run_connect_service(start: bool) -> std::result::Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        linux::tool("systemctl", &linux::start_or_stop(&HUB, start))
    }
    #[cfg(target_os = "macos")]
    {
        macos::start_or_stop(&HUB, start)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = start;
        Err("this system does not keep Connect running by itself".to_string())
    }
}

/// In a unit file a `%` is written twice, and a value with blanks goes in
/// double quotes with `"` and `\` escaped.
#[cfg(any(target_os = "linux", test))]
fn quoted(text: &str) -> String {
    let escaped = text.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%");
    format!("\"{escaped}\"")
}

/// The line that tells a service which home folder is Octet's.
#[cfg(any(target_os = "linux", test))]
fn home_line(home: &Path) -> String {
    format!("Environment={}\n", quoted(&format!("OCTET_HOME={}", home.display())))
}

/// The text of a service's file.
#[cfg(any(target_os = "linux", test))]
fn unit(service: &Service, program: &Path, home: Option<&Path>, path: Option<&str>) -> String {
    let mut text = format!(
        "[Unit]\n\
         Description={}\n\n\
         [Service]\n\
         Type=simple\n\
         ExecStart={} {}\n",
        service.description,
        quoted(&program.to_string_lossy()),
        service.args
    );
    // A home folder other than the usual one is not known to the service.
    if let Some(home) = home {
        text.push_str(&home_line(home));
    }
    // The programs of the subscriptions are found on the user's own PATH,
    // which a service does not have by itself.
    if let Some(path) = path.filter(|path| !path.is_empty()) {
        text.push_str(&format!("Environment={}\n", quoted(&format!("PATH={path}"))));
    }
    text.push_str(
        "Restart=always\n\
         RestartSec=2\n",
    );
    if service.alone {
        text.push_str(
            "# Only the engine itself is stopped: the workers of the threads and the\n\
             # terminals it started keep running, and find the next engine.\n\
             KillMode=process\n",
        );
    }
    text.push_str(
        "\n[Install]\n\
         WantedBy=default.target\n",
    );
    text
}

/// The program the service starts: the stable launcher when Octet is
/// installed, so that the service stays right across updates.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn program(paths: &Paths) -> PathBuf {
    let launcher = paths.bin_dir().join(proc::binary_name());
    if launcher.is_file() {
        launcher
    } else {
        proc::current_binary(paths)
    }
}

/// Octet's home folder when it is not the usual one.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn own_home(paths: &Paths) -> Option<&Path> {
    let usual = octet_core::paths::user_home().map(|home| home.join(".octet"));
    (usual.as_deref() != Some(paths.root())).then(|| paths.root())
}

/// A folder to write into instead of the real system service location (tests).
#[cfg(any(target_os = "macos", test))]
fn test_folder(paths: &Paths) -> Option<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    if let Some(dir) = set("OCTET_AUTOSTART_DIR") {
        return Some(PathBuf::from(dir));
    }
    set("OCTET_AUTOSTART_DRY").is_some_and(|value| value != "0").then(|| paths.root().join("autostart"))
}

#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod macos {
    use std::process::{Command, Stdio};

    use anyhow::Context;

    use super::*;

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

    pub(super) fn plist_name(service: &Service) -> String {
        format!("{}.plist", service.plist_label)
    }

    pub(super) fn plist(
        service: &Service,
        program: &Path,
        home: Option<&Path>,
        path: Option<&str>,
    ) -> String {
        let mut args = String::new();
        args.push_str(&format!("    <string>{}</string>\n", xml_escape(&program.to_string_lossy())));
        for word in service.args.split_whitespace() {
            args.push_str(&format!("    <string>{}</string>\n", xml_escape(word)));
        }
        let mut env_entries = String::new();
        if let Some(home) = home {
            env_entries.push_str(&format!(
                "    <key>OCTET_HOME</key>\n    <string>{}</string>\n",
                xml_escape(&home.to_string_lossy())
            ));
        }
        if let Some(path) = path.filter(|value| !value.is_empty()) {
            env_entries
                .push_str(&format!("    <key>PATH</key>\n    <string>{}</string>\n", xml_escape(path)));
        }
        let env_block = if env_entries.is_empty() {
            String::new()
        } else {
            format!("  <key>EnvironmentVariables</key>\n  <dict>\n{env_entries}  </dict>\n")
        };
        let abandon = if service.alone { "  <key>AbandonProcessGroup</key>\n  <true/>\n" } else { "" };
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
             {env_block}\
               <key>RunAtLoad</key>\n\
               <true/>\n\
               <key>KeepAlive</key>\n\
               <true/>\n\
               <key>ThrottleInterval</key>\n\
               <integer>2</integer>\n\
             {abandon}\
             </dict>\n\
             </plist>\n",
            xml_escape(service.plist_label)
        )
    }

    pub(super) fn belongs(text: &str, paths: &Paths) -> bool {
        match own_home(paths) {
            Some(home) => {
                let wanted = format!(
                    "<key>OCTET_HOME</key>\n    <string>{}</string>",
                    xml_escape(&home.to_string_lossy())
                );
                text.contains(&wanted)
            }
            None => !text.contains("<key>OCTET_HOME</key>"),
        }
    }

    fn agents_dir() -> Result<PathBuf> {
        let home = std::env::var_os("HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("cannot find your home folder"))?;
        Ok(home.join("Library").join("LaunchAgents"))
    }

    fn write_or_remove(file: &Path, text: Option<&str>) -> Result<()> {
        match text {
            Some(text) => {
                if let Some(dir) = file.parent() {
                    std::fs::create_dir_all(dir)
                        .with_context(|| format!("cannot create {}", dir.display()))?;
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

    fn domain() -> String {
        #[cfg(unix)]
        {
            extern "C" {
                fn geteuid() -> u32;
            }
            // SAFETY: plain POSIX syscall with no preconditions.
            let uid = unsafe { geteuid() };
            format!("gui/{uid}")
        }
        #[cfg(not(unix))]
        {
            "gui/0".to_string()
        }
    }

    fn launchctl(args: &[&str]) -> std::result::Result<(), String> {
        let output = Command::new("/bin/launchctl")
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|err| format!("launchctl could not be started ({err})"))?;
        if output.status.success() {
            return Ok(());
        }
        let said = String::from_utf8_lossy(&output.stderr);
        let first = said.lines().find(|line| !line.trim().is_empty()).unwrap_or("").trim();
        if first.is_empty() {
            Err(format!("launchctl exited with {}", output.status))
        } else {
            Err(first.to_string())
        }
    }

    pub(super) fn kept(service: &Service, paths: &Paths) -> ConnectService {
        if test_folder(paths).is_some() {
            return ConnectService::NotHere;
        }
        let Ok(dir) = agents_dir() else {
            return ConnectService::NotHere;
        };
        let file = dir.join(plist_name(service));
        match std::fs::read_to_string(&file) {
            Ok(text) if belongs(&text, paths) => ConnectService::BySystem,
            _ => ConnectService::Absent,
        }
    }

    pub(super) fn start_or_stop(service: &Service, start: bool) -> std::result::Result<(), String> {
        let dir = agents_dir().map_err(|err| err.to_string())?;
        let file = dir.join(plist_name(service));
        let path = file.to_string_lossy().into_owned();
        let dom = domain();
        let target = format!("{dom}/{}", service.plist_label);
        if start {
            launchctl(&["bootstrap", &dom, &path]).or_else(|_| launchctl(&["kickstart", "-k", &target]))
        } else {
            launchctl(&["bootout", &target]).or_else(|_| launchctl(&["bootout", &dom, &path]))
        }
    }

    pub(super) fn set(service: &Service, paths: &Paths, on: bool) -> Result<Registered> {
        let text = on
            .then(|| plist(service, &program(paths), own_home(paths), std::env::var("PATH").ok().as_deref()));
        if let Some(dir) = test_folder(paths) {
            write_or_remove(&dir.join(plist_name(service)), text.as_deref())?;
            return Ok(Registered::default());
        }
        let dir = agents_dir()?;
        let file = dir.join(plist_name(service));
        let mut registered = Registered::default();
        let dom = domain();
        let target = format!("{dom}/{}", service.plist_label);
        let path = file.to_string_lossy().into_owned();
        if on {
            write_or_remove(&file, text.as_deref())?;
            let _ = launchctl(&["bootout", &target]);
            if let Err(why) = launchctl(&["bootstrap", &dom, &path]) {
                registered.notes.push(format!(
                    "macOS would not start {} with the computer ({why}).{}",
                    service.called, service.instead
                ));
                if !service.keep_file {
                    write_or_remove(&file, None)?;
                }
                return Ok(registered);
            }
            registered.by_system = true;
        } else {
            match std::fs::read_to_string(&file) {
                Ok(text) if service.only_own && !belongs(&text, paths) => return Ok(registered),
                Ok(_) => {
                    let _ = launchctl(&["bootout", &target]);
                    let _ = launchctl(&["bootout", &dom, &path]);
                }
                Err(_) => {}
            }
            write_or_remove(&file, None)?;
        }
        Ok(registered)
    }
}

#[cfg(any(target_os = "linux", test))]
fn unit_for(service: &Service, paths: &Paths) -> String {
    unit(service, &program(paths), own_home(paths), std::env::var("PATH").ok().as_deref())
}

/// Whether a service's file was written for this home folder.
#[cfg(any(target_os = "linux", test))]
fn belongs(text: &str, paths: &Paths) -> bool {
    match own_home(paths) {
        Some(home) => text.contains(&home_line(home)),
        None => !text.contains("OCTET_HOME="),
    }
}

// (Built for the tests on every system, so that it is at least compiled
// and its files and decisions tried where Linux is not at hand.)
#[cfg(any(target_os = "linux", test))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod linux {
    use std::process::{Command, Stdio};

    use anyhow::Context;

    use super::*;

    /// Where a service's file goes.
    pub(super) enum Place {
        /// A folder of the tests: the file is written and nothing is
        /// registered.
        Folder(PathBuf),
        /// The user's own services (`~/.config/systemd/user`).
        System(PathBuf),
    }

    /// One of the system's own tools, run with these words; `Err` with
    /// what it said.
    pub(super) type Tool<'a> = &'a mut dyn FnMut(&str, &[&str]) -> std::result::Result<(), String>;

    /// A folder to write into instead of the real place (tests).
    pub(super) fn test_folder(paths: &Paths) -> Option<PathBuf> {
        let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        if let Some(dir) = set("OCTET_AUTOSTART_DIR") {
            return Some(PathBuf::from(dir));
        }
        set("OCTET_AUTOSTART_DRY").is_some_and(|value| value != "0").then(|| paths.root().join("autostart"))
    }

    pub(super) fn place(paths: &Paths) -> Result<Place> {
        if let Some(dir) = test_folder(paths) {
            return Ok(Place::Folder(dir));
        }
        let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
        let config = var("XDG_CONFIG_HOME")
            .or_else(|| var("HOME").map(|home| home.join(".config")))
            .ok_or_else(|| anyhow::anyhow!("cannot find your home folder"))?;
        Ok(Place::System(config.join("systemd").join("user")))
    }

    fn write_or_remove(file: &Path, text: Option<&str>) -> Result<()> {
        match text {
            Some(text) => {
                if let Some(dir) = file.parent() {
                    std::fs::create_dir_all(dir)
                        .with_context(|| format!("cannot create {}", dir.display()))?;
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

    /// How the user's own services are reached from here.
    #[derive(Debug, Default, PartialEq, Eq)]
    pub(super) struct Session {
        /// What the system's tools are given besides this process's own
        /// environment (for them alone).
        pub vars: Vec<(&'static str, String)>,
        /// Neither this shell nor the system has a session folder for the
        /// user: the user's services cannot be reached at all.
        pub missing: bool,
    }

    /// `systemctl --user` finds the user's services through the session's
    /// folder (`XDG_RUNTIME_DIR`) and the bus in it. A shell that has no
    /// session of its own (`sudo -iu <name>`, `su - <name>`) has no such
    /// variable, although the system keeps the folder, `/run/user/<uid>`,
    /// for a user it keeps services for ("lingering"): then the tools are
    /// told where it is, and where its bus is.
    ///
    /// `set`: this process's `XDG_RUNTIME_DIR`; `uid`: the user's id;
    /// `there`: whether a path exists.
    pub(super) fn session_for(
        set: Option<&Path>,
        uid: Option<u32>,
        there: &dyn Fn(&Path) -> bool,
    ) -> Session {
        if set.is_some_and(|dir| !dir.as_os_str().is_empty() && there(dir)) {
            return Session::default();
        }
        let Some(dir) = uid.map(|uid| PathBuf::from(format!("/run/user/{uid}"))).filter(|dir| there(dir))
        else {
            return Session { vars: Vec::new(), missing: true };
        };
        let dir = dir.display().to_string();
        // (Written with `/` also where the tests run on Windows.)
        let bus = format!("{dir}/bus");
        let mut vars = vec![("XDG_RUNTIME_DIR", dir)];
        if there(Path::new(&bus)) {
            vars.push(("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={bus}")));
        }
        Session { vars, missing: false }
    }

    /// This process's way to the user's services.
    pub(super) fn session() -> Session {
        let set = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        session_for(set.as_deref(), uid(), &|path| path.exists())
    }

    /// The id of the user this process runs as (the owner of its own entry
    /// in `/proc`). (Built for every unix, so that the lint for Android
    /// reads it too.)
    #[cfg(unix)]
    fn uid() -> Option<u32> {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata("/proc/self").ok().map(|meta| meta.uid())
    }

    #[cfg(not(unix))]
    fn uid() -> Option<u32> {
        None
    }

    /// Run one of the system's own tools; `Err` with what it said.
    pub(super) fn tool(program: &str, args: &[&str]) -> std::result::Result<(), String> {
        let output = Command::new(program).args(args).envs(session().vars).stdin(Stdio::null()).output();
        match output {
            Ok(output) if output.status.success() => Ok(()),
            Ok(output) => {
                let said = String::from_utf8_lossy(&output.stderr);
                Err(said.lines().last().unwrap_or("it failed").trim().to_string())
            }
            Err(err) => Err(format!("`{program}` could not be started ({err})")),
        }
    }

    /// The words that have the system start or stop a service now.
    pub(super) fn start_or_stop(service: &Service, start: bool) -> [&'static str; 3] {
        ["--user", if start { "start" } else { "stop" }, service.unit]
    }

    /// Whether the system keeps this service for this home folder.
    pub(super) fn kept(service: &Service, place: &Place, paths: &Paths) -> ConnectService {
        let Place::System(dir) = place else { return ConnectService::NotHere };
        match std::fs::read_to_string(dir.join(service.unit)) {
            Ok(text) if belongs(&text, paths) => ConnectService::BySystem,
            _ => ConnectService::Absent,
        }
    }

    /// The user the services are the user's own of.
    pub(super) struct Who<'a> {
        /// Their name (empty when this process does not know it).
        pub name: &'a str,
        /// Whether their services cannot be reached from here at all
        /// ([`Session::missing`]).
        pub no_session: bool,
    }

    pub(super) fn set(service: &Service, paths: &Paths, on: bool) -> Result<Registered> {
        let user = std::env::var("USER").or_else(|_| std::env::var("LOGNAME")).unwrap_or_default();
        let who = Who { name: &user, no_session: session().missing };
        apply(service, &place(paths)?, paths, on, &who, &mut tool)
    }

    /// What is said when the system would not start a service with the
    /// computer: what it said, and, where the user's services cannot be
    /// reached (no session, no bus), what to run.
    pub(super) fn not_started(service: &Service, who: &Who, why: &str) -> String {
        let mut said =
            format!("Octet could not ask this system to start {} with the computer ({why}).", service.called);
        if who.no_session || why.contains("Failed to connect to bus") {
            let name = if who.name.is_empty() { "$(whoami)" } else { who.name };
            said.push_str(&format!(
                " Run `sudo loginctl enable-linger {name}` once, then {}.",
                service.again
            ));
        }
        said.push_str(service.instead);
        said
    }

    /// Write the service's file and register it, or take both back.
    pub(super) fn apply(
        service: &Service,
        place: &Place,
        paths: &Paths,
        on: bool,
        who: &Who,
        tool: Tool,
    ) -> Result<Registered> {
        let user = who.name;
        let text = on.then(|| unit_for(service, paths));
        let dir = match place {
            Place::Folder(dir) => {
                write_or_remove(&dir.join(service.unit), text.as_deref())?;
                return Ok(Registered::default());
            }
            Place::System(dir) => dir,
        };
        let file = dir.join(service.unit);
        let mut registered = Registered::default();
        if on {
            write_or_remove(&file, text.as_deref())?;
            let asked = tool("systemctl", &["--user", "daemon-reload"])
                .and_then(|()| tool("systemctl", &["--user", "enable", "--now", service.unit]));
            if let Err(why) = asked {
                registered.notes.push(not_started(service, who, &why));
                if !service.keep_file {
                    write_or_remove(&file, None)?;
                    let _ = tool("systemctl", &["--user", "daemon-reload"]);
                }
                return Ok(registered);
            }
            registered.by_system = true;
            // Without this the user's services stop when they log out.
            if let Err(why) = tool("loginctl", &["enable-linger", user]) {
                registered.notes.push(format!(
                    "Octet could not make this system keep {} running after you log out ({why}). Run this \
                     once: sudo loginctl enable-linger {user}",
                    service.called
                ));
            }
        } else {
            match std::fs::read_to_string(&file) {
                // Another home folder's: not this one's to take back.
                Ok(text) if service.only_own && !belongs(&text, paths) => return Ok(registered),
                // (The engine that is asked this is usually the one a
                // window started; the service's own, waiting, leaves.)
                Ok(_) => {
                    let _ = tool("systemctl", &["--user", "disable", "--now", service.unit]);
                }
                Err(_) => {}
            }
            write_or_remove(&file, None)?;
            let _ = tool("systemctl", &["--user", "daemon-reload"]);
            // Lingering is left as it is: other services of the user's may
            // rely on it.
        }
        Ok(registered)
    }
}

#[cfg(test)]
mod tests {
    use super::linux::Place;
    use super::*;

    fn scratch() -> PathBuf {
        std::env::temp_dir().join(format!("octet-stayon-{}", octet_core::new_id()))
    }

    /// A user whose services can be reached.
    fn ann() -> linux::Who<'static> {
        linux::Who { name: "ann", no_session: false }
    }

    /// Stands in for `systemctl` and `loginctl`: writes down what it was
    /// asked, and refuses every call that has one of the words in `refuse`.
    fn asked<'a>(
        calls: &'a mut Vec<String>,
        refuse: &'a [&'a str],
    ) -> impl FnMut(&str, &[&str]) -> std::result::Result<(), String> + 'a {
        move |program, args| {
            calls.push(format!("{program} {}", args.join(" ")));
            match args.iter().any(|word| refuse.contains(word)) {
                true => Err("not allowed here".to_string()),
                false => Ok(()),
            }
        }
    }

    #[test]
    fn macos_launch_agent_plist_carries_arguments_and_environment() {
        let home = scratch().join("mac & home");
        let paths = Paths::at(&home);
        let text = macos::plist(
            &ENGINE,
            Path::new("/Users/ann/.octet/bin/octet"),
            Some(&home),
            Some("/usr/local/bin:/usr/bin"),
        );
        assert!(text.contains("<string>app.octet.engine</string>"), "{text}");
        assert!(text.contains("<string>__engine</string>"), "{text}");
        assert!(text.contains("<string>--stay</string>"), "{text}");
        assert!(text.contains("<key>AbandonProcessGroup</key>"), "{text}");
        assert!(text.contains("mac &amp; home"), "{text}");
        assert!(macos::belongs(&text, &paths));

        let hub = macos::plist(&HUB, Path::new("/Users/ann/.octet/bin/octet"), None, None);
        assert!(hub.contains("<string>app.octet.connect</string>"), "{hub}");
        assert!(hub.contains("<string>__hub</string>"), "{hub}");
        assert!(!hub.contains("AbandonProcessGroup"), "{hub}");
    }

    #[test]
    fn the_service_starts_the_engine_and_leaves_its_workers_alone() {
        let service = unit(
            &ENGINE,
            Path::new("/home/ann/.octet/bin/octet"),
            None,
            Some("/usr/bin:/home/ann/.local/bin"),
        );
        assert!(
            service.contains("\nExecStart=\"/home/ann/.octet/bin/octet\" __engine --stay\n"),
            "{service}"
        );
        assert!(
            service.contains("\nRestart=always\n") && service.contains("\nKillMode=process\n"),
            "{service}"
        );
        assert!(service.contains("\nEnvironment=\"PATH=/usr/bin:/home/ann/.local/bin\"\n"), "{service}");
        assert!(service.ends_with("[Install]\nWantedBy=default.target\n"), "{service}");
        assert!(!service.contains("OCTET_HOME"), "{service}");
    }

    #[test]
    fn a_home_folder_of_its_own_and_odd_characters_are_written_safely() {
        let service =
            unit(&ENGINE, Path::new("/opt/my octet/50%/octet"), Some(Path::new("/srv/octet \"two\"")), None);
        assert!(service.contains("\nExecStart=\"/opt/my octet/50%%/octet\" __engine --stay\n"), "{service}");
        assert!(service.contains("\nEnvironment=\"OCTET_HOME=/srv/octet \\\"two\\\"\"\n"), "{service}");
        assert!(!service.contains("PATH="), "{service}");
    }

    #[test]
    fn in_a_folder_of_the_tests_the_file_is_written_and_taken_back_and_nothing_registered() {
        let dir = scratch();
        let paths = Paths::at(dir.join("home"));
        let folder = Place::Folder(dir.join("autostart"));
        let mut calls = Vec::new();
        for service in [&ENGINE, &HUB] {
            let file = dir.join("autostart").join(service.unit);
            let on = linux::apply(service, &folder, &paths, true, &ann(), &mut asked(&mut calls, &[]));
            assert_eq!(on.unwrap(), Registered::default());
            let written = std::fs::read_to_string(&file).unwrap();
            assert_eq!(written, unit_for(service, &paths));
            assert!(written.starts_with("[Unit]\n") && written.contains("\n[Service]\n"), "{written}");
            assert_eq!(linux::kept(service, &folder, &paths), ConnectService::NotHere);
            let off = linux::apply(service, &folder, &paths, false, &ann(), &mut asked(&mut calls, &[]));
            assert_eq!(off.unwrap(), Registered::default());
            assert!(!file.exists());
            // Taking back what is not there is fine.
            linux::apply(service, &folder, &paths, false, &ann(), &mut asked(&mut calls, &[])).unwrap();
        }
        assert_eq!(calls, Vec::<String>::new(), "something was asked of the system");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_service_names_this_home_when_it_is_not_the_usual_one() {
        let home = scratch();
        let service = unit_for(&ENGINE, &Paths::at(&home));
        assert!(
            service.contains(&format!("OCTET_HOME={}", home.display()).replace('\\', "\\\\")),
            "{service}"
        );
        assert!(service.contains(" __engine --stay\n"), "{service}");
        assert_eq!(ENGINE.unit, "octet.service");
    }

    #[test]
    fn connect_has_a_service_of_its_own_that_is_started_again_when_it_stops() {
        let service = unit(
            &HUB,
            Path::new("/home/ann/my octet/bin/octet"),
            Some(Path::new("/srv/octet two")),
            Some("/usr/bin:/home/ann/.local/bin"),
        );
        assert!(service.contains("\nExecStart=\"/home/ann/my octet/bin/octet\" __hub\n"), "{service}");
        assert!(service.contains("\nEnvironment=\"OCTET_HOME=/srv/octet two\"\n"), "{service}");
        assert!(service.contains("\nEnvironment=\"PATH=/usr/bin:/home/ann/.local/bin\"\n"), "{service}");
        assert!(service.contains("\nRestart=always\nRestartSec=2\n"), "{service}");
        assert!(service.ends_with("\n[Install]\nWantedBy=default.target\n"), "{service}");
        // Connect starts nothing that would have to outlive it.
        assert!(!service.contains("KillMode"), "{service}");
        assert!(!service.contains("__engine"), "{service}");
        assert_eq!(HUB.unit, "octet-connect.service");
        // In the usual home folder the service is told nothing about it.
        let usual = unit(&HUB, Path::new("/home/ann/.octet/bin/octet"), None, None);
        assert!(!usual.contains("OCTET_HOME") && !usual.contains("PATH="), "{usual}");
        // It is the same program the engine's service starts.
        let paths = Paths::at(scratch());
        let (hub, engine) = (unit_for(&HUB, &paths), unit_for(&ENGINE, &paths));
        let started = |text: &str| {
            let line = text.lines().find(|line| line.starts_with("ExecStart=")).unwrap().to_string();
            line.rsplit_once("\" ").unwrap().0.to_string()
        };
        assert_eq!(started(&hub), started(&engine));
    }

    #[test]
    fn the_system_is_asked_to_keep_connect_and_to_let_go_of_it_again() {
        let dir = scratch();
        let paths = Paths::at(dir.join("home"));
        let system = Place::System(dir.join("systemd").join("user"));
        let file = dir.join("systemd").join("user").join(HUB.unit);
        assert_eq!(linux::kept(&HUB, &system, &paths), ConnectService::Absent);

        let mut calls = Vec::new();
        let on = linux::apply(&HUB, &system, &paths, true, &ann(), &mut asked(&mut calls, &[])).unwrap();
        assert_eq!(on, Registered { notes: Vec::new(), by_system: true });
        assert_eq!(
            calls,
            [
                "systemctl --user daemon-reload",
                "systemctl --user enable --now octet-connect.service",
                "loginctl enable-linger ann"
            ]
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), unit_for(&HUB, &paths));
        assert_eq!(linux::kept(&HUB, &system, &paths), ConnectService::BySystem);
        assert_eq!(linux::start_or_stop(&HUB, true), ["--user", "start", "octet-connect.service"]);
        assert_eq!(linux::start_or_stop(&HUB, false), ["--user", "stop", "octet-connect.service"]);

        // Another home folder: the service is not its own, and stays.
        let other = Paths::at(dir.join("other"));
        assert_eq!(linux::kept(&HUB, &system, &other), ConnectService::Absent);
        calls.clear();
        linux::apply(&HUB, &system, &other, false, &ann(), &mut asked(&mut calls, &[])).unwrap();
        assert!(calls.is_empty() && file.is_file(), "{calls:?}");

        // Its own home folder: stopped, no longer started, and the file gone.
        linux::apply(&HUB, &system, &paths, false, &ann(), &mut asked(&mut calls, &[])).unwrap();
        assert_eq!(
            calls,
            ["systemctl --user disable --now octet-connect.service", "systemctl --user daemon-reload"]
        );
        assert!(!file.exists());
        assert_eq!(linux::kept(&HUB, &system, &paths), ConnectService::Absent);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_the_system_would_not_do_for_connect_is_said_and_nothing_is_left_half_done() {
        let dir = scratch();
        let paths = Paths::at(dir.join("home"));
        let system = Place::System(dir.join("systemd").join("user"));
        let file = dir.join("systemd").join("user").join(HUB.unit);

        // No `systemctl` that works: a sentence, and no file that would
        // say the system keeps it.
        let mut calls = Vec::new();
        let refused =
            linux::apply(&HUB, &system, &paths, true, &ann(), &mut asked(&mut calls, &["enable"])).unwrap();
        assert!(!refused.by_system);
        assert_eq!(
            refused.notes,
            ["Octet could not ask this system to start Connect with the computer (not allowed here)."]
        );
        assert!(!file.exists());
        assert_eq!(linux::kept(&HUB, &system, &paths), ConnectService::Absent);
        assert!(!calls.iter().any(|call| call.starts_with("loginctl")), "{calls:?}");

        // Lingering refused: it is kept, and the sentence says what to run.
        calls.clear();
        let kept =
            linux::apply(&HUB, &system, &paths, true, &ann(), &mut asked(&mut calls, &["enable-linger"]))
                .unwrap();
        assert!(kept.by_system && file.is_file());
        assert_eq!(
            kept.notes,
            ["Octet could not make this system keep Connect running after you log out (not allowed here). \
              Run this once: sudo loginctl enable-linger ann"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_engines_service_is_registered_as_before() {
        let dir = scratch();
        let paths = Paths::at(dir.join("home"));
        let system = Place::System(dir.join("systemd").join("user"));
        let file = dir.join("systemd").join("user").join(ENGINE.unit);
        let mut calls = Vec::new();
        let on = linux::apply(&ENGINE, &system, &paths, true, &ann(), &mut asked(&mut calls, &[])).unwrap();
        assert!(on.by_system && on.notes.is_empty());
        assert_eq!(
            calls,
            [
                "systemctl --user daemon-reload",
                "systemctl --user enable --now octet.service",
                "loginctl enable-linger ann"
            ]
        );
        // What the system would not do: the sentences of stage 0, and the
        // file stays.
        let refused =
            linux::apply(&ENGINE, &system, &paths, true, &ann(), &mut asked(&mut calls, &["enable"]))
                .unwrap();
        assert_eq!(
            refused.notes,
            ["Octet could not ask this system to start it with the computer (not allowed here). It stays on \
              until the computer is restarted; after that, start it with: octet engine start"]
        );
        assert!(file.is_file());
        calls.clear();
        linux::apply(&ENGINE, &system, &paths, false, &ann(), &mut asked(&mut calls, &[])).unwrap();
        assert_eq!(calls, ["systemctl --user disable --now octet.service", "systemctl --user daemon-reload"]);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A shell without a session of its own (`sudo -iu octet`): the tools
    /// are told where the user's session folder and its bus are, when the
    /// system keeps them; otherwise nothing is made up.
    #[test]
    fn a_shell_without_a_session_is_told_where_the_users_services_are() {
        use linux::{session_for, Session};
        let existing =
            |paths: &'static [&'static str]| move |path: &Path| paths.iter().any(|p| Path::new(p) == path);
        let run = Path::new("/run/user/1001");

        // A session of its own (a login, SSH): nothing is added.
        let own = session_for(Some(run), Some(1001), &existing(&["/run/user/1001", "/run/user/1001/bus"]));
        assert_eq!(own, Session::default());

        // `sudo -iu octet` with lingering on: the folder and its bus.
        let lingering = &["/run/user/1001", "/run/user/1001/bus"];
        let filled = Session {
            vars: vec![
                ("XDG_RUNTIME_DIR", "/run/user/1001".to_string()),
                ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1001/bus".to_string()),
            ],
            missing: false,
        };
        assert_eq!(session_for(None, Some(1001), &existing(lingering)), filled);
        // Set, but empty, or naming a folder that is not there: the same.
        assert_eq!(session_for(Some(Path::new("")), Some(1001), &existing(lingering)), filled);
        assert_eq!(session_for(Some(Path::new("/run/user/1000")), Some(1001), &existing(lingering)), filled);

        // The folder without a bus (yet): only the folder.
        let no_bus = session_for(None, Some(1001), &existing(&["/run/user/1001"]));
        assert_eq!(
            no_bus,
            Session { vars: vec![("XDG_RUNTIME_DIR", "/run/user/1001".into())], missing: false }
        );

        // No lingering (no folder), or the id unknown: nothing to tell.
        let missing = Session { vars: Vec::new(), missing: true };
        assert_eq!(session_for(None, Some(1001), &existing(&[])), missing);
        assert_eq!(session_for(None, None, &existing(lingering)), missing);
    }

    /// When the user's services cannot be reached, the sentence says what
    /// to run, with the user's own name; the rest is as before.
    #[test]
    fn what_to_run_is_said_when_the_users_services_cannot_be_reached() {
        let dir = scratch();
        let paths = Paths::at(dir.join("home"));
        let system = Place::System(dir.join("systemd").join("user"));
        let bus = "Failed to connect to bus: No medium found";
        // What `systemctl` says in such a shell, to everything.
        let mut refusing = |_: &str, _: &[&str]| -> std::result::Result<(), String> { Err(bus.to_string()) };
        let octet = linux::Who { name: "octet", no_session: true };

        let hub = linux::apply(&HUB, &system, &paths, true, &octet, &mut refusing).unwrap();
        assert_eq!(
            hub.notes,
            ["Octet could not ask this system to start Connect with the computer (Failed to connect to bus: No \
              medium found). Run `sudo loginctl enable-linger octet` once, then `octet connect setup` again."]
        );
        let engine = linux::apply(&ENGINE, &system, &paths, true, &octet, &mut refusing).unwrap();
        assert_eq!(
            engine.notes,
            ["Octet could not ask this system to start it with the computer (Failed to connect to bus: No medium \
              found). Run `sudo loginctl enable-linger octet` once, then `octet settings stay-on off`, then \
              `octet settings stay-on on`. It stays on until the computer is restarted; after that, start it \
              with: octet engine start"]
        );

        // The system's own words name the bus: the same advice, also when
        // a session folder was found.
        let found = linux::Who { name: "octet", no_session: false };
        let said = linux::not_started(&HUB, &found, bus);
        assert!(
            said.ends_with("Run `sudo loginctl enable-linger octet` once, then `octet connect setup` again.")
        );
        // Not known who this is: the shell finds out.
        let nobody = linux::Who { name: "", no_session: true };
        assert!(linux::not_started(&HUB, &nobody, "no").contains("sudo loginctl enable-linger $(whoami)"));
        // Another refusal, with the services reachable: as before.
        assert_eq!(
            linux::not_started(&HUB, &found, "not allowed here"),
            "Octet could not ask this system to start Connect with the computer (not allowed here)."
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
