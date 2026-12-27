//! Where Octet keeps its files.
//!
//! Everything lives under one home directory (`~/.octet`, or `OCTET_HOME`
//! when set, which tests use to stay isolated).

use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Paths {
    root: PathBuf,
}

impl Paths {
    pub fn resolve() -> anyhow::Result<Self> {
        let root = match std::env::var_os("OCTET_HOME") {
            Some(v) if !v.is_empty() => PathBuf::from(v),
            _ => dirs::home_dir()
                .ok_or_else(|| anyhow::anyhow!("cannot find your home directory"))?
                .join(".octet"),
        };
        Ok(Self::at(root))
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn ensure(&self) -> std::io::Result<()> {
        for dir in [self.root.clone(), self.threads_dir(), self.profiles_dir(), self.logs_dir()] {
            std::fs::create_dir_all(dir)?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.root, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    /// Where the one-off runs that write a thread's name or suggest a
    /// commit message keep their few files, one empty folder each, removed
    /// when the run is over.
    pub fn one_answer_dir(&self) -> PathBuf {
        self.root.join("one-answer")
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn db(&self) -> PathBuf {
        self.root.join("octet.db")
    }
    pub fn threads_dir(&self) -> PathBuf {
        self.root.join("threads")
    }
    pub fn thread_dir(&self, thread: &str) -> PathBuf {
        self.threads_dir().join(thread)
    }
    pub fn events_file(&self, thread: &str) -> PathBuf {
        self.thread_dir(thread).join("events.jsonl")
    }
    pub fn queue_file(&self, thread: &str) -> PathBuf {
        self.thread_dir(thread).join("queue.json")
    }
    /// Where threads' own copies of their projects live.
    pub fn worktrees_dir(&self) -> PathBuf {
        self.root.join("worktrees")
    }
    pub fn worktree_dir(&self, thread: &str) -> PathBuf {
        self.worktrees_dir().join(thread)
    }
    /// Where the threads started without a project folder work: one empty
    /// folder of its own each (`ThreadMeta::no_project`).
    pub fn chats_dir(&self) -> PathBuf {
        self.root.join("chats")
    }
    pub fn chat_dir(&self, thread: &str) -> PathBuf {
        self.chats_dir().join(thread)
    }
    pub fn profiles_dir(&self) -> PathBuf {
        self.root.join("profiles")
    }
    pub fn profile_dir(&self, account: &str) -> PathBuf {
        self.profiles_dir().join(account)
    }
    /// The conversations the Codex accounts on this computer share
    /// (`octet_backend::codex_store`). Never under `profiles/`, so that no
    /// account's removal can reach it.
    pub fn codex_shared_dir(&self) -> PathBuf {
        self.root.join("codex-shared")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }
    /// Where a program that is given a folder of its own for temporary
    /// files gets one, a folder for each start (Antigravity's, removed
    /// when it stops).
    pub fn program_temp_dir(&self) -> PathBuf {
        self.root.join("tmp")
    }
    pub fn versions_dir(&self) -> PathBuf {
        self.root.join("versions")
    }
    pub fn version_dir(&self, version: &str) -> PathBuf {
        self.versions_dir().join(version)
    }
    /// Text file naming the installed version new processes should use.
    pub fn current_pointer(&self) -> PathBuf {
        self.versions_dir().join("current")
    }
    pub fn bin_dir(&self) -> PathBuf {
        self.root.join("bin")
    }
    /// Where the desktop app lives. Unlike the versions it has one fixed
    /// place, so shortcuts and taskbar pins keep working across updates.
    pub fn app_dir(&self) -> PathBuf {
        self.root.join("app")
    }
    /// The user's own agents, one file each.
    pub fn agents_dir(&self) -> PathBuf {
        self.root.join("agents")
    }
    /// The user's own skills, one folder each.
    pub fn skills_dir(&self) -> PathBuf {
        self.root.join("skills")
    }
    /// The user's own `/commands`, one file each.
    pub fn commands_dir(&self) -> PathBuf {
        self.root.join("commands")
    }
    /// The user's own house rules, when they replaced the built-in ones.
    pub fn house_rules_file(&self) -> PathBuf {
        self.root.join("house-rules.md")
    }
    /// Commands to run when something happens in a thread.
    pub fn hooks_file(&self) -> PathBuf {
        self.root.join("hooks.json")
    }
    /// The user's own tool servers (see `octet_routing::mcp`). It may hold
    /// secrets, so it is read by whoever needs it and never passed around.
    pub fn mcp_file(&self) -> PathBuf {
        self.root.join("mcp.json")
    }
    /// Cached `tools/list` metadata for stdio tool servers (never holds secrets).
    pub fn mcp_cache_dir(&self) -> PathBuf {
        self.root.join("mcp-cache")
    }
    /// There while the guard against catastrophic commands is off
    /// (`Settings::guard`, `octet_core::guard::is_on`): the engine keeps it
    /// in step with the setting, and whoever checks a command looks at it.
    pub fn guard_off_file(&self) -> PathBuf {
        self.root.join("guard-off")
    }
    /// Where files are kept that were attached to a message without having
    /// a place of their own (a pasted picture): one folder per month.
    pub fn attachments_dir(&self) -> PathBuf {
        self.root.join("attachments")
    }
    /// Where a file sent from another device is put together, piece by
    /// piece, before it moves to its month's folder. Nothing reads it there.
    pub fn attachments_incoming_dir(&self) -> PathBuf {
        self.attachments_dir().join(".incoming")
    }
    /// Where projects copied between the person's computers are held while
    /// they travel (`Request::ProjectTake`).
    pub fn project_send_dir(&self) -> PathBuf {
        self.root.join("project-send")
    }
    /// Where a project sent from another computer arrives, piece by piece,
    /// before it is unpacked (one file per copy, named by its id).
    pub fn project_send_in_dir(&self) -> PathBuf {
        self.project_send_dir().join("in")
    }
    /// Where projects packed on this computer wait to be read and sent to
    /// another computer (`Request::ProjectPack`).
    pub fn project_send_out_dir(&self) -> PathBuf {
        self.project_send_dir().join("out")
    }
    /// The file holding one packed project (`Request::ProjectPack`). The
    /// caller checks that `id` is plain (`octet_core::attachments::is_plain`).
    pub fn project_pack_file(&self, id: &str) -> PathBuf {
        self.project_send_out_dir().join(id)
    }
    /// The speech models downloaded for dictation (see `octet-speech`).
    pub fn speech_dir(&self) -> PathBuf {
        self.root.join("speech")
    }
    /// What Computer Use keeps on this computer (screenshots and scratch data).
    pub fn computer_dir(&self) -> PathBuf {
        self.root.join("computer")
    }
    /// Screenshots captured for a thread's Computer Use session.
    pub fn computer_shots_dir(&self, thread: &str) -> PathBuf {
        self.computer_dir().join("shots").join(thread)
    }
    /// The apps approved for Computer Use in `thread`.
    pub fn computer_allowed_file(&self, thread: &str) -> PathBuf {
        self.thread_dir(thread).join("computer-allowed.json")
    }
    /// What Octet Connect keeps: who may come in (on the hub), and which
    /// Connect this computer joined (see `octet-connect`).
    pub fn connect_dir(&self) -> PathBuf {
        self.root.join("connect")
    }
    /// On the computer Connect runs on: the copies it keeps of every
    /// machine's conversations, one folder per machine and thread.
    pub fn connect_mirror_dir(&self) -> PathBuf {
        self.connect_dir().join("mirror")
    }
    /// On the computer Connect runs on: the set the machines have in
    /// common (settings, skills, …), and the versions kept beside it.
    pub fn connect_shared_dir(&self) -> PathBuf {
        self.connect_dir().join("shared")
    }
    /// On a computer that joined a Connect: what its link last agreed on
    /// with Connect about each shared item (counters and hashes only).
    pub fn connect_shared_file(&self) -> PathBuf {
        self.connect_dir().join("shared.json")
    }
    pub fn app_exe(&self) -> PathBuf {
        if cfg!(windows) {
            self.app_dir().join("Octet.exe")
        } else if cfg!(target_os = "macos") {
            self.app_dir().join("Octet.app").join("Contents").join("MacOS").join("octet-desktop")
        } else {
            self.app_dir().join("octet-desktop")
        }
    }

    /// Address of the engine's local socket.
    ///
    /// Unix: a socket file inside the (0700) home directory.
    /// Windows: a named pipe whose name is derived from the home directory, so
    /// separate homes (tests, other users) never collide.
    pub fn socket(&self) -> String {
        #[cfg(windows)]
        {
            format!(r"\\.\pipe\octet-{:016x}", fnv1a(self.root.to_string_lossy().to_lowercase().as_bytes()))
        }
        #[cfg(not(windows))]
        {
            self.root.join("engine.sock").to_string_lossy().into_owned()
        }
    }

    /// Address of the line on which Connect's hub takes commands given on
    /// this computer. Like [`Paths::socket`] it is never a network port:
    /// a named pipe of its own on Windows, a socket file under
    /// [`Paths::connect_dir`] elsewhere.
    pub fn hub_socket(&self) -> String {
        #[cfg(windows)]
        {
            format!(
                r"\\.\pipe\octet-hub-{:016x}",
                fnv1a(self.root.to_string_lossy().to_lowercase().as_bytes())
            )
        }
        #[cfg(not(windows))]
        {
            self.connect_dir().join("hub.sock").to_string_lossy().into_owned()
        }
    }
}

/// Write a file only its owner can read, where the system has such a
/// thing. (On Windows a file under the user's own folder is theirs alone
/// already.)
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        // A file from before this is narrowed first.
        if path.is_file() {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    options.open(path)?.write_all(bytes)
}

/// The user's home folder, for the few things Octet reads from other tools'
/// folders there (`~/.codex/prompts`). `OCTET_USER_HOME` replaces it; tests
/// set that so they never look into the real one.
pub fn user_home() -> Option<PathBuf> {
    match std::env::var_os("OCTET_USER_HOME") {
        Some(home) if !home.is_empty() => Some(PathBuf::from(home)),
        _ => dirs::home_dir(),
    }
}

/// A name a file can have on any system, made from `name` (a title, or a
/// name with an ending such as `Notes.md`): characters a file name cannot
/// hold become blanks, it is cut to a sensible length, and a short ending
/// is kept. Never empty, and never a folder: no `/`, `\` or `..` survives.
pub fn safe_file_name(name: &str) -> String {
    const LONGEST: usize = 100;
    let plain = |text: &str| -> String {
        let mut out = String::new();
        for c in text.chars() {
            let c = if c.is_control() || r#"<>:"/\|?*"#.contains(c) { ' ' } else { c };
            if c.is_whitespace() {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            } else {
                out.push(c);
            }
        }
        let cut: String = out.trim_matches([' ', '.']).chars().take(LONGEST).collect();
        cut.trim_matches([' ', '.']).to_string()
    };
    let (stem, ending) = match name.trim().rsplit_once('.') {
        Some((stem, ending))
            if !ending.is_empty()
                && ending.len() <= 10
                && ending.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            (stem, Some(ending))
        }
        _ => (name, None),
    };
    let mut out = plain(stem);
    if out.is_empty() {
        out.push_str("untitled");
    }
    // Names Windows keeps for devices, whatever their ending.
    let device = out.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let numbered = |prefix: &str| {
        device
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.len() == 1 && rest != "0" && rest.as_bytes()[0].is_ascii_digit())
    };
    if ["CON", "PRN", "AUX", "NUL"].contains(&device.as_str()) || numbered("COM") || numbered("LPT") {
        out.insert(0, '_');
    }
    if let Some(ending) = ending {
        out.push('.');
        out.push_str(ending);
    }
    out
}

#[cfg_attr(not(windows), allow(dead_code))]
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_differs_per_home() {
        let a = Paths::at("/tmp/a").socket();
        let b = Paths::at("/tmp/b").socket();
        assert_ne!(a, b);
    }

    #[test]
    fn the_hub_has_a_line_of_its_own() {
        let a = Paths::at("/tmp/a");
        assert_ne!(a.hub_socket(), a.socket());
        assert_ne!(a.hub_socket(), Paths::at("/tmp/b").hub_socket());
        assert_eq!(a.connect_dir(), a.root().join("connect"));
    }

    #[test]
    fn computer_paths_live_under_home_and_thread() {
        let paths = Paths::at("/tmp/a");
        assert_eq!(paths.computer_dir(), paths.root().join("computer"));
        assert_eq!(paths.computer_shots_dir("t1"), paths.root().join("computer").join("shots").join("t1"));
        assert_eq!(
            paths.computer_allowed_file("t1"),
            paths.root().join("threads").join("t1").join("computer-allowed.json")
        );
    }

    #[test]
    fn file_names_are_made_safe() {
        assert_eq!(safe_file_name("Fix the login page.md"), "Fix the login page.md");
        assert_eq!(
            safe_file_name("  What is a/b?\n<Really>: \"yes\" | no*  .md"),
            "What is a b Really yes no.md"
        );
        assert_eq!(safe_file_name("..\\..\\Windows\\system.ini"), "Windows system.ini");
        assert_eq!(safe_file_name("../../etc/passwd"), "etc passwd");
        assert_eq!(
            safe_file_name("Version 2.0 is out"),
            "Version 2.0 is out",
            "not every dot starts an ending"
        );
        assert_eq!(safe_file_name(""), "untitled");
        assert_eq!(safe_file_name("???.md"), "untitled.md");
        assert_eq!(safe_file_name(".md"), "untitled.md");
        assert_eq!(safe_file_name("..."), "untitled");
        assert_eq!(safe_file_name("con.md"), "_con.md");
        assert_eq!(safe_file_name("COM1"), "_COM1");
        assert_eq!(safe_file_name("Console.md"), "Console.md");
        let long = safe_file_name(&format!("{}.md", "é".repeat(300)));
        assert_eq!(long.chars().count(), 103);
        assert!(long.ends_with(".md"));
        assert_eq!(safe_file_name("Grüße 你好.md"), "Grüße 你好.md");
    }
}
