//! A project's servers, and the AI's tools for them (capability
//! `project_servers`; `Request::Servers`, `ServerAdd`, `ServerSet`,
//! `ServerRemove`, `ServerLock`, `ServerUnlock`, `ServerForgetHost`,
//! `ServerTool`, `Notification::Servers`).
//!
//! A server belongs to a project on this computer; the list is the setting
//! `project_servers`, with the public half of each key and never a private
//! key. The private key is in the key store by the server's id
//! (`secrets::server_key`), locked with a passphrase wherever the store is
//! plain files. **The key is used only here, inside the engine**, by its
//! own SSH client (`crate::ssh`): it is never a file in the clear, an
//! environment value, an argument or an agent, and it never goes through
//! the protocol. A locked key is opened with the passphrase the person
//! types at this computer (`ServerUnlock`, never written down) and held in
//! memory until the engine stops, `ServerLock`, or 12 hours without a use.
//!
//! One use of a tool goes in steps on the loop, without waiting there:
//! what the AI asked is checked; a first connection reads the server's
//! identity; the person is asked as the server's rule says (always, the
//! first time); then the key signs in and the command runs (or the file
//! goes), and what came back is the tool's answer.

use std::future::Future;

use octet_accounts::{secrets, server_key};
use octet_core::event::ApprovalDecision;
use octet_core::proto::{
    ServerHostKey, ServerInfo, ServerKeyInfo, ServerRule, SERVER_NAME_MAX, SERVER_NOTE_MAX,
};
use russh::keys::PrivateKey;
use serde_json::{json, Value};

use super::browser_tools::SAID_NO;
use super::project_pages::key;
use super::*;
use crate::ssh::{self, Failure, Place};

/// Where the servers are kept (never a private key).
const SETTING: &str = "project_servers";
/// How long an opened key is held without a use.
const OPEN_FOR: Duration = Duration::from_secs(12 * 60 * 60);
/// Wrong passphrases in a row before asking stops for a while, and how long.
const TRIES: u32 = 5;
const TRIES_WAIT: Duration = Duration::from_secs(60);
/// A command's time when none is said, and at most (seconds).
const RUN_DEFAULT: u64 = 120;
const SYNC_DEFAULT: u64 = 300;
const RUN_MOST: u64 = 600;
/// Maximum number of custom exclude patterns in `server_sync`.
const SYNC_EXCLUDE_MAX: usize = 200;
/// How long sending or fetching one file may take.
const FILE_TIME: Duration = Duration::from_secs(600);
/// The ids of Octet's own questions about a server.
const ASK_PREFIX: &str = "octet-server-";

pub(super) const NOT_WORKING: &str = "The server tools work only while this thread's AI is working.";
const READ_ONLY: &str = "This thread may only look, so it cannot use a server.";
const NO_SERVERS: &str = "This thread's project has no servers.";
const NO_SUCH: &str = "There is no such server.";
const WAIT_A_MINUTE: &str = "Five wrong passphrases in a row: try again in a minute.";
const MADE_LOCKED: &str = "A locked key is made where its passphrase is typed: with `octet server add` in a terminal, or in the window.";
const NOT_IN_STORE: &str =
    "The key of this server is not in this computer's key store. Remove the server and add it again.";
const CHANGED_MEANWHILE: &str = "The server was changed or removed meanwhile. Try again.";
/// A named secret is used only in a command on this computer (`secret_run`).
const NO_SECRETS_HERE: &str = "Secrets cannot be used in a command on a server.";

fn locked_sentence(name: &str, computer: &str) -> String {
    format!("The key for {name} is locked. Ask the person to unlock it on {computer}.")
}

fn changed_sentence(name: &str) -> String {
    format!(
        "{name} answered with a different identity than before. Nothing was sent. If the server was \
         reinstalled, forget its identity on the project's page."
    )
}

fn refused_sentence(name: &str, user: &str) -> String {
    format!(
        "{name} did not accept Octet's key for {user}. Its public line must be in ~/.ssh/authorized_keys of \
         {user} on the server (the project's page shows it)."
    )
}

fn rsa_only_sentence(name: &str) -> String {
    format!("{name} identifies itself with RSA only, which Octet does not accept.")
}

fn first_time(fingerprint: &str) -> String {
    format!("First time: its fingerprint is {fingerprint}")
}

/// A server as it is kept: never a private key.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct Kept {
    id: String,
    project: PathBuf,
    name: String,
    host: String,
    port: u16,
    user: String,
    #[serde(default)]
    note: String,
    key: ServerKeyInfo,
    #[serde(default)]
    locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host_key: Option<ServerHostKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host_key_changed: Option<ServerHostKey>,
    #[serde(default)]
    rule: ServerRule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_used: Option<DateTime<Utc>>,
}

impl Kept {
    fn place(&self) -> Place {
        Place { host: self.host.clone(), port: self.port, user: self.user.clone() }
    }

    fn who(&self) -> String {
        format!("{}@{}", self.user, self.host)
    }
}

/// A key held open, and when it was last used.
struct Opened {
    key: Arc<PrivateKey>,
    used: Instant,
}

type Then = Box<dyn FnOnce(&mut Engine, bool) + Send>;
type Done = Box<dyn FnOnce(&mut Engine, Said) + Send>;

/// One of Octet's questions about a server, not answered yet.
struct Question {
    thread: String,
    then: Then,
}

/// What a tool says to the AI.
struct Said {
    text: String,
    error: bool,
}

impl Said {
    fn ok(text: impl Into<String>) -> Said {
        Said { text: text.into(), error: false }
    }

    fn failed(text: impl Into<String>) -> Said {
        Said { text: text.into(), error: true }
    }
}

/// What the engine keeps for the servers.
#[derive(Default)]
pub(super) struct Servers {
    kept: Vec<Kept>,
    /// The connections that asked for servers: only they are told.
    asked: HashSet<u64>,
    /// The locked keys the person opened, by server id. In memory only.
    opened: HashMap<String, Opened>,
    /// Wrong passphrases in a row, and until when asking waits.
    wrong: u32,
    wait_until: Option<Instant>,
    /// (thread, server id): uses a server of rule `thread` allows there.
    allowed: HashSet<(String, String)>,
    /// (thread, server id): the person was told where to unlock its key.
    told: HashSet<(String, String)>,
    questions: HashMap<String, Question>,
    /// This computer's name, as the AI is told it.
    computer: String,
}

impl Servers {
    pub(super) fn load(store: &Store) -> Servers {
        Servers {
            kept: store.setting(SETTING).unwrap_or_default(),
            computer: computer(),
            ..Default::default()
        }
    }
}

/// This computer's name as the system has it (no program is started).
pub(super) fn computer() -> String {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .chain(std::fs::read_to_string("/etc/hostname").ok())
        .map(|name| name.trim().to_string())
        .find(|name| !name.is_empty())
        .unwrap_or_else(|| "this computer".to_string())
}

// ───────────────────────── checking what is given ─────────────────────────

fn tidy_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > SERVER_NAME_MAX
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("A server's name is 1 to {SERVER_NAME_MAX} letters, digits, - and _.");
    }
    Ok(name.to_string())
}

fn tidy_host(host: &str) -> Result<String> {
    let host = host.trim();
    if host.is_empty()
        || host.len() > 253
        || host.starts_with('-')
        || host.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '@' | '\\'))
    {
        bail!("A server's host is its name or address, such as example.com or 203.0.113.5.");
    }
    Ok(host.to_string())
}

fn tidy_user(user: &str) -> Result<String> {
    let user = user.trim();
    if user.is_empty()
        || user.chars().count() > 64
        || user.starts_with('-')
        || user.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '@' | ':' | '/'))
    {
        bail!("A server's user is the name Octet signs in as, such as deploy.");
    }
    Ok(user.to_string())
}

fn tidy_note(note: &str) -> Result<String> {
    let note = note.trim();
    if note.contains(['\n', '\r']) {
        bail!("A server's note is one line.");
    }
    if note.chars().count() > SERVER_NOTE_MAX {
        bail!("A server's note can be at most {SERVER_NOTE_MAX} characters.");
    }
    Ok(note.to_string())
}

fn check_port(port: u16) -> Result<u16> {
    if port == 0 {
        bail!("A server's port is a number from 1 to 65535.");
    }
    Ok(port)
}

fn check_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 100
        || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("A server's id is letters, digits, - and _.");
    }
    Ok(())
}

// ───────────────────────── the AI's tools ─────────────────────────

/// What a tool asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Work {
    Run { command: String, seconds: u64 },
    Upload { from: String, to: String },
    Download { from: String, to: String },
    Sync { remote_dir: String, exclude: Vec<String>, command: Option<String>, clean: bool, timeout_secs: u64 },
}

fn text(input: &Value, name: &str) -> Option<String> {
    input[name].as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string)
}

fn project_slug(project_dir: &Path) -> String {
    let raw = project_dir.file_name().and_then(|name| name.to_str()).unwrap_or("workspace");
    let mut slug = String::new();
    let mut last_dash = false;
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
            slug.push(c.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches(['-', '.']);
    if slug.is_empty() || slug == "." || slug == ".." {
        "workspace".to_string()
    } else {
        slug.chars().take(64).collect()
    }
}

fn validate_remote_dir(raw: &str, clean: bool) -> std::result::Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Say a valid folder path for `remote_dir`, or leave it out for the default.".into());
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || matches!(c, '\0' | '\\' | ';' | '|' | '&' | '$' | '`' | '<' | '>'))
    {
        return Err("That `remote_dir` contains a character Octet does not allow in a folder path.".into());
    }
    if trimmed.starts_with('~') {
        return Err(
            "Do not start `remote_dir` with `~`; relative paths already start in the server user's home folder."
                .into(),
        );
    }
    if trimmed.starts_with('-') {
        return Err("`remote_dir` cannot start with `-`.".into());
    }
    let absolute = trimmed.starts_with('/');
    let stripped = trimmed.trim_end_matches('/');
    if stripped.is_empty() {
        return Err("Refusing to sync into `/`.".into());
    }
    let segments: Vec<&str> = stripped.split('/').filter(|seg| !seg.is_empty()).collect();
    if segments.is_empty() {
        return Err("Refusing to sync into `/`.".into());
    }
    if segments.iter().any(|seg| *seg == "." || *seg == "..") {
        return Err("`remote_dir` cannot contain `.` or `..` segments.".into());
    }
    if segments.contains(&".ssh") {
        return Err("Refusing to sync into an `.ssh` folder.".into());
    }
    if clean && absolute {
        if segments.len() < 2 {
            return Err(format!(
                "Refusing `clean: true` on shallow root `{stripped}`. Pick a deeper folder such as `/tmp/my-build` or `.octet-offload/my-app`."
            ));
        }
        if segments.len() == 2 && matches!(segments[0], "home" | "Users") {
            return Err(format!(
                "Refusing `clean: true` on home directory `{stripped}`. Pick a subfolder inside it."
            ));
        }
    }
    Ok(if absolute { format!("/{}", segments.join("/")) } else { segments.join("/") })
}

/// Strictly single-quote a string for POSIX `sh`.
fn shell_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

fn build_sync_script(remote_dir: &str, remote_tmp: &str, clean: bool, command: Option<&str>) -> String {
    let q_dir = shell_quote(remote_dir);
    let q_tmp = shell_quote(remote_tmp);
    let mut script = String::new();
    script.push_str("set -e\n");
    script.push_str(&format!("OCTET_SYNC_TMP=\"$PWD/\"{q_tmp}\n"));
    script.push_str("trap 'rm -f -- \"$OCTET_SYNC_TMP\"' EXIT\n");
    script.push_str(&format!("mkdir -p -- {q_dir}\n"));
    if clean {
        script.push_str(&format!("find {q_dir} -mindepth 1 -maxdepth 1 -exec rm -rf -- {{}} +\n"));
    }
    script.push_str(&format!("tar -xzf \"$OCTET_SYNC_TMP\" -C {q_dir}\n"));
    script.push_str("rm -f -- \"$OCTET_SYNC_TMP\"\n");
    if let Some(cmd) = command {
        script.push_str(&format!("cd -- {q_dir}\n"));
        script.push_str("set +e\n");
        script.push_str(cmd);
    }
    script
}

/// The server a tool names, and what it is to do.
fn parse(tool: &str, input: &Value, project_dir: &Path) -> Result<(String, Work), String> {
    let server = text(input, "server").ok_or("Say which server: `server`, its name from `server_list`.")?;
    let work = match tool {
        "server_run" => {
            let command = input["command"].as_str().filter(|command| !command.trim().is_empty());
            let command = command.ok_or("Say the command to run: `command`.")?.to_string();
            if command.contains(super::secret_use::OPENS) {
                return Err(NO_SECRETS_HERE.into());
            }
            let seconds = match &input["timeout_secs"] {
                Value::Null => RUN_DEFAULT,
                value => match value.as_u64() {
                    Some(seconds) if (1..=RUN_MOST).contains(&seconds) => seconds,
                    _ => return Err(format!("`timeout_secs` is a number of seconds from 1 to {RUN_MOST}.")),
                },
            };
            Work::Run { command, seconds }
        }
        "server_upload" | "server_download" => {
            let from = text(input, "from").ok_or("Say which file: `from`.")?;
            let to = text(input, "to").ok_or("Say where it goes: `to`.")?;
            if from.contains('\0') || to.contains('\0') {
                return Err("A path cannot hold that character.".into());
            }
            match tool {
                "server_upload" => Work::Upload { from, to },
                _ => Work::Download { from, to },
            }
        }
        "server_sync" => {
            let clean = match &input["clean"] {
                Value::Null => false,
                Value::Bool(b) => *b,
                _ => return Err("`clean` must be true or false.".into()),
            };
            let raw_dir = match &input["remote_dir"] {
                Value::Null => format!(".octet-offload/{}", project_slug(project_dir)),
                Value::String(s) => s.clone(),
                _ => return Err("`remote_dir` must be a folder path string.".into()),
            };
            let remote_dir = validate_remote_dir(&raw_dir, clean)?;
            let exclude = match &input["exclude"] {
                Value::Null => Vec::new(),
                Value::Array(items) => {
                    if items.len() > SYNC_EXCLUDE_MAX {
                        return Err(format!("`exclude` can have at most {SYNC_EXCLUDE_MAX} entries."));
                    }
                    let mut parsed = Vec::with_capacity(items.len());
                    for item in items {
                        let Some(s) = item.as_str() else {
                            return Err("`exclude` must be a list of file or folder patterns.".into());
                        };
                        if s.contains('\0') || s.len() > 256 {
                            return Err("An `exclude` pattern is invalid or too long.".into());
                        }
                        let trimmed = s.trim();
                        if !trimmed.is_empty() {
                            parsed.push(trimmed.to_string());
                        }
                    }
                    parsed
                }
                _ => return Err("`exclude` must be a list of strings.".into()),
            };
            let command = match &input["command"] {
                Value::Null => None,
                Value::String(s) => {
                    if s.trim().is_empty() {
                        None
                    } else {
                        if s.contains(super::secret_use::OPENS) {
                            return Err(NO_SECRETS_HERE.into());
                        }
                        Some(s.clone())
                    }
                }
                _ => return Err("`command` must be a string.".into()),
            };
            let timeout_secs = match &input["timeout_secs"] {
                Value::Null => SYNC_DEFAULT,
                value => match value.as_u64() {
                    Some(seconds) if (1..=RUN_MOST).contains(&seconds) => seconds,
                    _ => return Err(format!("`timeout_secs` is a number of seconds from 1 to {RUN_MOST}.")),
                },
            };
            Work::Sync { remote_dir, exclude, command, clean, timeout_secs }
        }
        other => return Err(format!("Octet has no server tool called {other}.")),
    };
    Ok((server, work))
}

impl Work {
    fn tool(&self) -> &'static str {
        match self {
            Work::Run { .. } => "server_run",
            Work::Upload { .. } => "server_upload",
            Work::Download { .. } => "server_download",
            Work::Sync { .. } => "server_sync",
        }
    }

    /// The question's card: one line, and the exact command (or file).
    fn card(&self, server: &Kept) -> (String, String) {
        let (name, who) = (&server.name, server.who());
        match self {
            Work::Run { command, .. } => (format!("Run a command on {name} ({who})"), command.clone()),
            Work::Upload { from, to } => {
                (format!("Send a file to {name} ({who})"), format!("Send {from} to {to}"))
            }
            Work::Download { from, to } => {
                (format!("Fetch a file from {name} ({who})"), format!("Fetch {from} into {to}"))
            }
            Work::Sync { remote_dir, exclude, command, clean, .. } => {
                let summary = if command.is_some() {
                    format!("Sync workspace & run on {name} ({who})")
                } else {
                    format!("Sync workspace to {name} ({who})")
                };
                let mut lines = vec![
                    format!("Server: {}@{}:{}", server.user, server.host, server.port),
                    if *clean {
                        format!("Destination: {remote_dir} (clean before extract)")
                    } else {
                        format!("Destination: {remote_dir}")
                    },
                ];
                if !exclude.is_empty() {
                    lines.push(format!("Extra excludes: {}", exclude.join(", ")));
                }
                if let Some(cmd) = command {
                    lines.push(format!("Command: {cmd}"));
                }
                lines.push("Skipped automatically: .git, build folders, symlinks, and .env* files.".into());
                (summary, lines.join("\n"))
            }
        }
    }
}

/// Why a local path is refused, said to the AI.
const OUTSIDE: &str = "That path is outside this thread's folder; Octet sends and fetches files only there.";
const OCTETS_HOME: &str = "That path is in Octet's own folder, which the server tools never touch.";

/// A local path the AI named, resolved inside the thread's folder `folder`
/// without following a link out of it, and never in Octet's own folder
/// `home` (unless the thread's folder is itself inside it, as a thread's
/// copy is; Octet's keys folder never). `write`: a file to be written (a new
/// one, or a plain file that is there), else a file to be read.
fn local_path(folder: &Path, home: &Path, given: &str, write: bool) -> std::result::Result<PathBuf, String> {
    let folder =
        std::fs::canonicalize(folder).map_err(|_| "This thread's folder is not there.".to_string())?;
    let home = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let named = Path::new(given);
    let path = if named.is_absolute() { named.to_path_buf() } else { folder.join(named) };
    let real = if write {
        let name = match path.components().next_back() {
            Some(std::path::Component::Normal(name)) => name.to_os_string(),
            _ => return Err("Name the file to write, not a folder.".into()),
        };
        let parent = path.parent().ok_or_else(|| OUTSIDE.to_string())?;
        let parent = std::fs::canonicalize(parent).map_err(|_| format!("There is no folder for {given}."))?;
        let target = parent.join(name);
        if let Ok(meta) = std::fs::symlink_metadata(&target) {
            if !meta.is_file() {
                return Err(format!("{given} is a link or a folder; Octet writes only a plain file."));
            }
        }
        target
    } else {
        let real = std::fs::canonicalize(&path).map_err(|_| format!("There is no file {given}."))?;
        if !real.is_file() {
            return Err(format!("{given} is not a file."));
        }
        real
    };
    if !real.starts_with(&folder) {
        return Err(OUTSIDE.into());
    }
    if real.starts_with(home.join("keys")) || (real.starts_with(&home) && !folder.starts_with(&home)) {
        return Err(OCTETS_HOME.into());
    }
    if !write && std::fs::metadata(&real).map(|meta| meta.len()).unwrap_or(0) > ssh::FILE_MOST {
        return Err(format!("{given} is larger than {} MB.", ssh::FILE_MOST / 1024 / 1024));
    }
    Ok(real)
}

/// What a command came to, as the AI is told it.
fn ran_text(ran: &ssh::Ran, seconds: u64) -> String {
    let mut said = json!({
        "exit_code": ran.exit_code,
        "stdout": ran.stdout,
        "stderr": ran.stderr,
        "cut": ran.cut,
        "timed_out": ran.timed_out,
    });
    let mut notes = Vec::new();
    if ran.timed_out {
        notes.push(format!("The command was still running after {seconds} seconds; Octet ended it."));
    }
    if ran.cut {
        notes.push(format!("Only the last {} KiB of each output is shown.", ssh::OUTPUT_KEPT / 1024));
    }
    if !notes.is_empty() {
        said["note"] = json!(notes.join(" "));
    }
    said.to_string()
}

#[allow(clippy::too_many_arguments)]
fn sync_said(
    remote_dir: &str,
    file_count: usize,
    skipped_count: usize,
    archive_bytes: u64,
    uncompressed_bytes: u64,
    ran: &ssh::Ran,
    seconds: u64,
    has_command: bool,
) -> Said {
    if !has_command {
        if ran.timed_out {
            return Said::failed(format!(
                "Extracting the workspace into {remote_dir} was still running after {seconds} seconds; Octet ended it."
            ));
        }
        if ran.exit_code != Some(0) {
            let mut msg = format!(
                "Octet uploaded the archive ({archive_bytes} bytes), but extracting it into {remote_dir} failed"
            );
            if let Some(code) = ran.exit_code {
                msg.push_str(&format!(" (exit code {code})"));
            }
            let err_detail = ran.stderr.trim();
            if !err_detail.is_empty() {
                msg.push_str(": ");
                msg.push_str(err_detail);
            } else {
                msg.push('.');
            }
            return Said::failed(msg);
        }
        return Said::ok(
            json!({
                "remote_dir": remote_dir,
                "files_synced": file_count,
                "skipped": skipped_count,
                "archive_bytes": archive_bytes,
                "uncompressed_bytes": uncompressed_bytes,
            })
            .to_string(),
        );
    }

    let mut said = json!({
        "remote_dir": remote_dir,
        "files_synced": file_count,
        "skipped": skipped_count,
        "archive_bytes": archive_bytes,
        "uncompressed_bytes": uncompressed_bytes,
        "exit_code": ran.exit_code,
        "stdout": ran.stdout,
        "stderr": ran.stderr,
        "cut": ran.cut,
        "timed_out": ran.timed_out,
    });
    let mut notes = Vec::new();
    if ran.timed_out {
        notes.push(format!("The command was still running after {seconds} seconds; Octet ended it."));
    }
    if ran.cut {
        notes.push(format!("Only the last {} KiB of each output is shown.", ssh::OUTPUT_KEPT / 1024));
    }
    if !notes.is_empty() {
        said["note"] = json!(notes.join(" "));
    }
    Said { error: ran.timed_out, text: said.to_string() }
}

impl Engine {
    // ───────────────────────── the list ─────────────────────────

    fn servers_of(&self, project: &str) -> Vec<ServerInfo> {
        self.servers
            .kept
            .iter()
            .filter(|kept| key(&kept.project) == project)
            .map(|kept| self.server_shown(kept))
            .collect()
    }

    fn server_shown(&self, kept: &Kept) -> ServerInfo {
        ServerInfo {
            id: kept.id.clone(),
            project: kept.project.clone(),
            name: kept.name.clone(),
            host: kept.host.clone(),
            port: kept.port,
            user: kept.user.clone(),
            note: kept.note.clone(),
            key: kept.key.clone(),
            locked: kept.locked,
            host_key: kept.host_key.clone(),
            host_key_changed: kept.host_key_changed.clone(),
            rule: kept.rule,
            last_used: kept.last_used,
            unlocked: !kept.locked || self.servers.opened.contains_key(&kept.id),
        }
    }

    fn server_kept(&self, id: &str) -> Result<&Kept> {
        self.servers.kept.iter().find(|kept| kept.id == id).ok_or_else(|| anyhow!(NO_SUCH))
    }

    fn keep_servers(&mut self, before: Vec<Kept>) -> Result<()> {
        if let Err(err) = self.store.set_setting(SETTING, &self.servers.kept) {
            self.servers.kept = before;
            bail!("Octet could not keep that: {err:#}");
        }
        Ok(())
    }

    /// A project's servers changed: the connections that asked are told.
    fn servers_changed(&mut self, project: &Path) {
        let listed = self.servers_of(&key(project));
        let frame =
            EngineFrame::Notify(Notification::Servers { project: project.to_path_buf(), servers: listed });
        let uis = &self.uis;
        self.servers.asked.retain(|conn| uis.contains_key(conn));
        for conn in &self.servers.asked {
            if let Some(ui) = self.uis.get(conn) {
                push(&ui.tx, &frame);
            }
        }
    }

    /// Whether the thread's project has a server (the tool server hands the
    /// tools only then).
    fn thread_project_key(&self, meta: &ThreadMeta) -> Option<String> {
        (!meta.no_project).then(|| key(&meta.project_dir))
    }

    /// `Request::Servers`.
    pub(super) fn servers_list(&mut self, reply: Reply, project: PathBuf) -> Result<Option<Response>> {
        let (_, project) = self.project_dir_asked(&project)?;
        self.servers.asked.insert(reply.conn);
        Ok(Some(Response::Servers(self.servers_of(&project))))
    }

    // ───────────────────────── adding and changing ─────────────────────────

    /// `Request::ServerAdd`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn server_add(
        &mut self,
        reply: Reply,
        project: PathBuf,
        name: String,
        host: String,
        port: u16,
        user: String,
        note: String,
        rule: ServerRule,
        make: bool,
        locked: bool,
        id: Option<String>,
        said: Option<ServerKeyInfo>,
    ) -> Result<Option<Response>> {
        let (dir, project_key) = self.project_dir_asked(&project)?;
        self.refuse_while_removing(&dir)?;
        let name = tidy_name(&name)?;
        let host = tidy_host(&host)?;
        let port = check_port(port)?;
        let user = tidy_user(&user)?;
        let note = tidy_note(&note)?;
        if self
            .servers
            .kept
            .iter()
            .any(|kept| key(&kept.project) == project_key && kept.name.eq_ignore_ascii_case(&name))
        {
            bail!("This project already has a server called {name}.");
        }
        let files = secrets::store_is_files();
        let paths = self.paths.clone();
        let made_for = name.clone();
        let record = move |id: String, key: ServerKeyInfo, locked: bool| Kept {
            id,
            project: dir,
            name,
            host,
            port,
            user,
            note,
            key,
            locked,
            host_key: None,
            host_key_changed: None,
            rule,
            last_used: None,
        };
        if make {
            if locked {
                bail!(MADE_LOCKED);
            }
            if files {
                bail!(server_key::NEEDS_PASSPHRASE);
            }
            let id = octet_core::new_id();
            let stored_as = id.clone();
            self.key_work(
                move || -> Result<ServerKeyInfo> {
                    let made = server_key::make(&made_for, None)?;
                    secrets::set_server_key(&paths, &stored_as, &made.text)?;
                    Ok(made.info)
                },
                move |engine, made| {
                    let answer = made.and_then(|info| engine.server_keep(record(id, info, false)));
                    engine.answer(reply, answer);
                },
            );
            return Ok(None);
        }
        let id = id.ok_or_else(|| anyhow!("Say where the key is kept: `id`."))?;
        check_id(&id)?;
        if self.servers.kept.iter().any(|kept| kept.id == id) {
            bail!("There is already a server with that id.");
        }
        let said = said.ok_or_else(|| anyhow!("Say the key's public half: `key`."))?;
        let stored_as = id.clone();
        self.key_work(
            move || -> Result<ServerKeyInfo> {
                let checked = (|| {
                    if files && !locked {
                        bail!(server_key::NEEDS_PASSPHRASE);
                    }
                    let kept =
                        secrets::server_key(&paths, &stored_as)?.ok_or_else(|| anyhow!(NOT_IN_STORE))?;
                    server_key::check_kept(&kept, &said, locked)
                })();
                if checked.is_err() {
                    // Refused: what was written for it goes.
                    if let Err(err) = secrets::clear_server_key(&paths, &stored_as) {
                        eprintln!("[{}] could not remove a refused server key: {err:#}", Utc::now());
                    }
                }
                checked
            },
            move |engine, checked| {
                let answer = checked.and_then(|info| engine.server_keep(record(id, info, locked)));
                engine.answer(reply, answer);
            },
        );
        Ok(None)
    }

    /// Keep a new server (its key is in the key store already).
    fn server_keep(&mut self, kept: Kept) -> Result<Response> {
        // Checked again: another may have been added meanwhile.
        let project = key(&kept.project);
        let taken = self.servers.kept.iter().any(|other| {
            other.id == kept.id
                || (key(&other.project) == project && other.name.eq_ignore_ascii_case(&kept.name))
        });
        if taken {
            let (paths, id) = (self.paths.clone(), kept.id.clone());
            self.key_work(move || secrets::clear_server_key(&paths, &id), |_, _| {});
            bail!("This project already has a server called {}.", kept.name);
        }
        let before = self.servers.kept.clone();
        self.servers.kept.push(kept.clone());
        if let Err(err) = self.keep_servers(before) {
            let (paths, id) = (self.paths.clone(), kept.id.clone());
            self.key_work(move || secrets::clear_server_key(&paths, &id), |_, _| {});
            return Err(err);
        }
        eprintln!(
            "[{}] a server was added to a project ({}, locked: {})",
            Utc::now(),
            kept.key.algorithm,
            kept.locked
        );
        self.servers_changed(&kept.project);
        Ok(Response::Server(self.server_shown(&kept)))
    }

    /// `Request::ServerSet`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn server_set(
        &mut self,
        id: &str,
        name: Option<String>,
        host: Option<String>,
        port: Option<u16>,
        user: Option<String>,
        note: Option<String>,
        rule: Option<ServerRule>,
    ) -> Result<Response> {
        let mut changed = self.server_kept(id)?.clone();
        if let Some(name) = name {
            let name = tidy_name(&name)?;
            let project = key(&changed.project);
            if self.servers.kept.iter().any(|other| {
                other.id != changed.id
                    && key(&other.project) == project
                    && other.name.eq_ignore_ascii_case(&name)
            }) {
                bail!("This project already has a server called {name}.");
            }
            changed.name = name;
        }
        let mut moved = false;
        if let Some(host) = host {
            let host = tidy_host(&host)?;
            moved |= host != changed.host;
            changed.host = host;
        }
        if let Some(port) = port {
            let port = check_port(port)?;
            moved |= port != changed.port;
            changed.port = port;
        }
        if let Some(user) = user {
            let user = tidy_user(&user)?;
            moved |= user != changed.user;
            changed.user = user;
        }
        if let Some(note) = note {
            changed.note = tidy_note(&note)?;
        }
        let ruled = rule.is_some_and(|rule| rule != changed.rule);
        if let Some(rule) = rule {
            changed.rule = rule;
        }
        if moved {
            // Another place: the identity pinned for the old one means nothing.
            changed.host_key = None;
            changed.host_key_changed = None;
        }
        let before = self.servers.kept.clone();
        if let Some(slot) = self.servers.kept.iter_mut().find(|kept| kept.id == id) {
            *slot = changed.clone();
        }
        self.keep_servers(before)?;
        if moved || ruled {
            self.servers.allowed.retain(|(_, server)| server != id);
        }
        self.servers_changed(&changed.project);
        Ok(Response::Server(self.server_shown(&changed)))
    }

    /// Forget servers (and what is held for them); their keys are cleared
    /// from the key store off the loop, then `then`.
    fn servers_forget(
        &mut self,
        ids: &[String],
        then: impl FnOnce(&mut Engine) + Send + 'static,
    ) -> Result<()> {
        let before = self.servers.kept.clone();
        let projects: Vec<PathBuf> =
            before.iter().filter(|kept| ids.contains(&kept.id)).map(|kept| kept.project.clone()).collect();
        self.servers.kept.retain(|kept| !ids.contains(&kept.id));
        self.keep_servers(before)?;
        for id in ids {
            self.servers.opened.remove(id);
        }
        self.servers.allowed.retain(|(_, server)| !ids.contains(server));
        self.servers.told.retain(|(_, server)| !ids.contains(server));
        for project in projects {
            self.servers_changed(&project);
        }
        let (paths, ids) = (self.paths.clone(), ids.to_vec());
        self.key_work(
            move || {
                for id in &ids {
                    if let Err(err) = secrets::clear_server_key(&paths, id) {
                        eprintln!("[{}] could not remove the stored key of a server: {err:#}", Utc::now());
                    }
                }
            },
            move |engine, ()| then(engine),
        );
        Ok(())
    }

    /// `Request::ServerRemove`: the server goes at once; the answer comes
    /// once its key is gone from the key store too.
    pub(super) fn server_remove(&mut self, reply: Reply, id: &str) -> Result<Option<Response>> {
        self.server_kept(id)?;
        self.servers_forget(&[id.to_string()], move |engine| engine.answer(reply, Ok(Response::Ok)))?;
        Ok(None)
    }

    /// A project was removed: its servers go, and their keys.
    pub(super) fn servers_project_removed(&mut self, project: &str) {
        let ids: Vec<String> = self
            .servers
            .kept
            .iter()
            .filter(|kept| key(&kept.project) == project)
            .map(|kept| kept.id.clone())
            .collect();
        if ids.is_empty() {
            return;
        }
        if let Err(err) = self.servers_forget(&ids, |_| {}) {
            eprintln!("[{}] could not forget the servers of a removed project: {err:#}", Utc::now());
        } else {
            eprintln!("[{}] {} servers went with their project", Utc::now(), ids.len());
        }
    }

    pub(super) fn has_servers_for_project(&self, project_key: &str) -> bool {
        self.servers.kept.iter().any(|kept| key(&kept.project) == project_key)
    }

    /// A project's folder moved on disk: re-point its servers to the new folder.
    pub(super) fn servers_project_relocated(&mut self, from: &Path, from_key: &str, to: &Path) {
        let mut changed = false;
        for kept in &mut self.servers.kept {
            if key(&kept.project) == from_key {
                kept.project = to.to_path_buf();
                changed = true;
            }
        }
        if changed {
            if let Err(err) = self.store.set_setting(SETTING, &self.servers.kept) {
                eprintln!("[{}] could not save relocated project servers: {err:#}", Utc::now());
            }
            self.servers_changed(from);
            self.servers_changed(to);
        }
    }

    /// `Request::ServerLock`.
    pub(super) fn server_lock(&mut self, id: &str) -> Result<Response> {
        let kept = self.server_kept(id)?.clone();
        if self.servers.opened.remove(id).is_some() {
            self.servers_changed(&kept.project);
        }
        Ok(Response::Server(self.server_shown(&kept)))
    }

    /// `Request::ServerForgetHost`.
    pub(super) fn server_forget_host(&mut self, id: &str) -> Result<Response> {
        let mut kept = self.server_kept(id)?.clone();
        kept.host_key = None;
        kept.host_key_changed = None;
        self.server_replace(kept.clone())?;
        self.servers.allowed.retain(|(_, server)| server != id);
        self.servers_changed(&kept.project);
        Ok(Response::Server(self.server_shown(&kept)))
    }

    fn server_replace(&mut self, kept: Kept) -> Result<()> {
        let before = self.servers.kept.clone();
        match self.servers.kept.iter_mut().find(|other| other.id == kept.id) {
            Some(slot) => *slot = kept,
            None => bail!(NO_SUCH),
        }
        self.keep_servers(before)
    }

    /// `Request::ServerUnlock`: the key is read from the store, opened off
    /// the loop with the passphrase, and held. The passphrase is dropped
    /// (and wiped) once tried; it is never written down nor logged.
    pub(super) fn server_unlock(
        &mut self,
        reply: Reply,
        id: &str,
        passphrase: String,
    ) -> Result<Option<Response>> {
        let passphrase = zeroize::Zeroizing::new(passphrase);
        let kept = self.server_kept(id)?.clone();
        if !kept.locked || self.servers.opened.contains_key(id) {
            return Ok(Some(Response::Server(self.server_shown(&kept))));
        }
        if self.servers.wait_until.is_some_and(|until| Instant::now() < until) {
            bail!(WAIT_A_MINUTE);
        }
        let (paths, stored_as) = (self.paths.clone(), id.to_string());
        let id = id.to_string();
        self.key_work(
            move || secrets::server_key(&paths, &stored_as),
            move |engine, text| {
                let text = match text {
                    Ok(Some(text)) => zeroize::Zeroizing::new(text),
                    Ok(None) => return engine.answer(reply, Err(anyhow!(NOT_IN_STORE))),
                    Err(err) => {
                        return engine.answer(reply, Err(anyhow!("The key store could not be read: {err:#}")))
                    }
                };
                engine.off_loop(
                    move || server_key::open(&text, Some(&passphrase)),
                    move |engine, opened| {
                        let answer = engine.server_opened(&id, opened);
                        engine.answer(reply, answer);
                    },
                );
            },
        );
        Ok(None)
    }

    fn server_opened(&mut self, id: &str, opened: Result<PrivateKey>) -> Result<Response> {
        let key = match opened {
            Ok(key) => key,
            Err(err) => {
                if err.to_string() == server_key::WRONG_PASSPHRASE {
                    self.servers.wrong += 1;
                    if self.servers.wrong >= TRIES {
                        self.servers.wrong = 0;
                        self.servers.wait_until = Some(Instant::now() + TRIES_WAIT);
                    }
                }
                return Err(err);
            }
        };
        self.servers.wrong = 0;
        self.servers.wait_until = None;
        let kept = self.server_kept(id)?.clone();
        self.servers.opened.insert(id.to_string(), Opened { key: Arc::new(key), used: Instant::now() });
        eprintln!("[{}] a server's key was unlocked", Utc::now());
        self.servers_changed(&kept.project);
        Ok(Response::Server(self.server_shown(&kept)))
    }

    /// Each second: keys held 12 hours without a use are closed; what was
    /// allowed in a thread that is archived or gone is forgotten.
    pub(super) fn check_servers(&mut self, now: Instant) {
        let expired: Vec<String> = self
            .servers
            .opened
            .iter()
            .filter(|(_, opened)| now.duration_since(opened.used) >= OPEN_FOR)
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            self.servers.opened.remove(&id);
            if let Some(project) =
                self.servers.kept.iter().find(|kept| kept.id == id).map(|kept| kept.project.clone())
            {
                self.servers_changed(&project);
            }
        }
        let threads = &self.threads;
        let live = |thread: &String| threads.get(thread).is_some_and(|snapshot| !snapshot.meta.archived);
        self.servers.allowed.retain(|(thread, _)| live(thread));
        self.servers.told.retain(|(thread, _)| live(thread));
    }

    // ───────────────────────── the AI's tools ─────────────────────────

    /// `Request::ServerTool`: answered once the tool has been done.
    pub(super) fn server_tool(
        &mut self,
        reply: Reply,
        thread: String,
        tool: String,
        input: Value,
    ) -> Result<Option<Response>> {
        let done: Done = Box::new(move |engine, said| {
            engine.answer(reply, Ok(Response::ServerTool { text: said.text, error: said.error }));
        });
        let snapshot = self.thread(&thread)?;
        let working = snapshot.meta.status.is_busy() || self.turn_started.contains_key(&thread);
        if !working
            || !matches!(self.runners.get(&thread).map(|slot| &slot.phase), Some(Phase::Connected { .. }))
        {
            bail!(NOT_WORKING);
        }
        let meta = snapshot.meta.clone();
        if meta.read_only {
            done(self, Said::failed(READ_ONLY));
            return Ok(None);
        }
        let project = self.thread_project_key(&meta);
        let servers: Vec<Kept> = self
            .servers
            .kept
            .iter()
            .filter(|kept| project.as_deref() == Some(key(&kept.project).as_str()))
            .cloned()
            .collect();
        if tool == "server_list" {
            let listed: Vec<Value> = servers
                .iter()
                .map(|kept| {
                    json!({
                        "name": kept.name,
                        "address": format!("{}@{}:{}", kept.user, kept.host, kept.port),
                        "note": kept.note,
                        "unlocked": !kept.locked || self.servers.opened.contains_key(&kept.id),
                    })
                })
                .collect();
            let said = if listed.is_empty() {
                Said::failed(NO_SERVERS)
            } else {
                Said::ok(Value::Array(listed).to_string())
            };
            done(self, said);
            return Ok(None);
        }
        let (name, work) = match parse(&tool, &input, &meta.project_dir) {
            Ok(parsed) => parsed,
            Err(sentence) => {
                done(self, Said::failed(sentence));
                return Ok(None);
            }
        };
        let Some(server) = servers.iter().find(|kept| kept.name.eq_ignore_ascii_case(&name)).cloned() else {
            let names: Vec<&str> = servers.iter().map(|kept| kept.name.as_str()).collect();
            let sentence = match names.is_empty() {
                true => NO_SERVERS.to_string(),
                false => {
                    format!("This project has no server called {name}. Its servers: {}.", names.join(", "))
                }
            };
            done(self, Said::failed(sentence));
            return Ok(None);
        };
        if server.host_key_changed.is_some() {
            done(self, Said::failed(changed_sentence(&server.name)));
            return Ok(None);
        }
        if server.locked && !self.servers.opened.contains_key(&server.id) {
            self.server_locked_told(&thread, &server);
            done(self, Said::failed(locked_sentence(&server.name, &self.servers.computer)));
            return Ok(None);
        }
        // Off the loop: the local file's place, and a first look at the
        // server's identity when none is pinned yet.
        let (folder, home) = (meta.work_dir().to_path_buf(), self.paths.root().to_path_buf());
        let (place, pinned) = (server.place(), server.host_key.clone());
        let looked_at = server.name.clone();
        let work_checked = work.clone();
        self.server_async(
            async move {
                let local = match &work_checked {
                    Work::Run { .. } => None,
                    Work::Upload { from, .. } => Some(local_path(&folder, &home, from, false)),
                    Work::Download { to, .. } => Some(local_path(&folder, &home, to, true)),
                    Work::Sync { .. } => Some(
                        std::fs::canonicalize(&folder)
                            .ok()
                            .filter(|dir| dir.is_dir())
                            .map(|_| folder.clone())
                            .ok_or_else(|| "This thread's folder is not there.".to_string()),
                    ),
                };
                let local = match local.transpose() {
                    Ok(local) => local,
                    Err(sentence) => return Err(Said::failed(sentence)),
                };
                let first = match pinned {
                    Some(_) => None,
                    None => match ssh::look(&place).await {
                        Ok(shown) => Some(shown),
                        Err(failure) => {
                            return Err(Said::failed(match failure {
                                Failure::RsaOnly => rsa_only_sentence(&looked_at),
                                Failure::Other(why) => format!("Octet could not reach the server: {why}."),
                                _ => "Octet could not reach the server.".to_string(),
                            }))
                        }
                    },
                };
                Ok((local, first))
            },
            move |engine, looked| match looked {
                Err(said) => done(engine, said),
                Ok((local, first)) => engine.server_decide(thread, server, work, local, first, done),
            },
        );
        Ok(None)
    }

    /// Async work away from the loop, then carry on here.
    fn server_async<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(&mut Engine, T) + Send + 'static,
    ) {
        let inbox = self.inbox.clone();
        tokio::spawn(async move {
            let produced = work.await;
            let _ = inbox.send(Msg::Then(Box::new(move |engine| then(engine, produced))));
        });
    }

    /// Tell the person once in the thread where the locked key is unlocked.
    fn server_locked_told(&mut self, thread: &str, server: &Kept) {
        if !self.servers.told.insert((thread.to_string(), server.id.clone())) {
            return;
        }
        let text = format!(
            "The AI asked to use the server {name}, whose key is locked. Unlock it on {computer}: on the \
             project's page, or with `octet server unlock \"{project}\" {name}` in a terminal.",
            name = server.name,
            computer = self.servers.computer,
            project = server.project.display(),
        );
        let _ = self.command_runner(thread, RunnerCommand::Say { text }, false);
    }

    /// The server as it is now, if it is still the one the AI asked about
    /// (not removed, not moved meanwhile).
    fn server_still(&self, asked: &Kept) -> Option<Kept> {
        self.servers
            .kept
            .iter()
            .find(|kept| {
                kept.id == asked.id
                    && kept.host == asked.host
                    && kept.port == asked.port
                    && kept.user == asked.user
            })
            .cloned()
    }

    /// Ask the person as the server's rule says, then go on.
    fn server_decide(
        &mut self,
        thread: String,
        asked: Kept,
        work: Work,
        local: Option<PathBuf>,
        first: Option<ServerHostKey>,
        done: Done,
    ) {
        let Some(server) = self.server_still(&asked) else {
            return done(self, Said::failed(CHANGED_MEANWHILE));
        };
        if server.host_key_changed.is_some() {
            return done(self, Said::failed(changed_sentence(&server.name)));
        }
        // Another use pinned it meanwhile: this first look must agree.
        if let (Some(shown), Some(pinned)) = (&first, &server.host_key) {
            if shown.key != pinned.key {
                return done(self, Said::failed(changed_sentence(&server.name)));
            }
        }
        let first = first.filter(|_| server.host_key.is_none());
        let allowed = server.rule == ServerRule::Thread
            && first.is_none()
            && self.servers.allowed.contains(&(thread.clone(), server.id.clone()));
        if allowed {
            return self.server_go(thread, server.id, work, local, done);
        }
        let (summary, mut detail) = work.card(&server);
        if let Some(shown) = &first {
            detail = format!("{detail}\n\n{}", first_time(&shown.fingerprint));
        }
        let id = server.id.clone();
        let of = thread.clone();
        let then: Then = Box::new(move |engine, yes| {
            if !yes {
                return done(engine, Said::failed(SAID_NO));
            }
            let Some(mut server) = engine.server_still(&server) else {
                return done(engine, Said::failed(CHANGED_MEANWHILE));
            };
            if let Some(shown) = first {
                match &server.host_key {
                    None => {
                        server.host_key = Some(shown);
                        if let Err(err) = engine.server_replace(server.clone()) {
                            return done(engine, Said::failed(format!("{err:#}")));
                        }
                        engine.servers_changed(&server.project);
                    }
                    Some(pinned) if pinned.key != shown.key => {
                        return done(engine, Said::failed(changed_sentence(&server.name)));
                    }
                    Some(_) => {}
                }
            }
            if server.rule == ServerRule::Thread {
                engine.servers.allowed.insert((thread.clone(), id.clone()));
            }
            engine.server_go(thread, id, work, local, done);
        });
        self.server_ask(&of, work_tool_name(&summary), summary, detail, then);
    }

    fn server_ask(&mut self, thread: &str, tool: &str, summary: String, detail: String, then: Then) {
        let id = format!("{ASK_PREFIX}{}", octet_core::new_id());
        self.servers.questions.insert(id.clone(), Question { thread: thread.to_string(), then });
        let ask = RunnerCommand::Ask {
            id: id.clone(),
            tool: tool.to_string(),
            summary,
            detail: Value::String(detail),
        };
        if self.command_runner(thread, ask, false).is_err() {
            self.server_answered(thread, &id, ApprovalDecision::Deny);
        }
    }

    /// Whether an answer is to one of Octet's questions about a server.
    pub(super) fn is_server_question(id: &str) -> bool {
        id.starts_with(ASK_PREFIX)
    }

    /// The person answered a question about a server (`RunnerMessage::Answered`),
    /// or it was answered no because its turn ended. Any yes is one yes:
    /// a server's rule says how long it holds, not the card.
    pub(super) fn server_answered(&mut self, thread: &str, id: &str, decision: ApprovalDecision) {
        let Some(question) = self.servers.questions.remove(id) else { return };
        if question.thread != thread {
            self.servers.questions.insert(id.to_string(), question);
            return;
        }
        (question.then)(self, decision != ApprovalDecision::Deny);
    }

    /// The thread's runner went: nobody can answer its questions any more.
    pub(super) fn servers_runner_gone(&mut self, thread: &str) {
        let mut open: Vec<String> = self
            .servers
            .questions
            .iter()
            .filter(|(_, question)| question.thread == thread)
            .map(|(id, _)| id.clone())
            .collect();
        open.sort();
        for id in open {
            self.server_answered(thread, &id, ApprovalDecision::Deny);
        }
    }

    /// The person said yes: the key signs in and the work is done.
    fn server_go(&mut self, thread: String, id: String, work: Work, local: Option<PathBuf>, done: Done) {
        let Some(server) = self.servers.kept.iter().find(|kept| kept.id == id).cloned() else {
            return done(self, Said::failed(CHANGED_MEANWHILE));
        };
        let Some(pinned) = server.host_key.clone() else {
            return done(self, Said::failed(CHANGED_MEANWHILE));
        };
        if server.locked {
            let Some(opened) = self.servers.opened.get_mut(&id) else {
                self.server_locked_told(&thread, &server);
                return done(self, Said::failed(locked_sentence(&server.name, &self.servers.computer)));
            };
            opened.used = Instant::now();
            let key = opened.key.clone();
            return self.server_use(server, pinned, key, work, local, done);
        }
        let paths = self.paths.clone();
        self.key_work(
            move || -> Result<Option<PrivateKey>> {
                let Some(text) = secrets::server_key(&paths, &id)? else { return Ok(None) };
                let text = zeroize::Zeroizing::new(text);
                server_key::open(&text, None).map(Some)
            },
            move |engine, key| match key {
                Ok(Some(key)) => engine.server_use(server, pinned, Arc::new(key), work, local, done),
                Ok(None) => done(engine, Said::failed(NOT_IN_STORE)),
                Err(err) => done(engine, Said::failed(format!("The key store could not be read: {err:#}"))),
            },
        );
    }

    fn server_use(
        &mut self,
        server: Kept,
        pinned: ServerHostKey,
        key: Arc<PrivateKey>,
        work: Work,
        local: Option<PathBuf>,
        done: Done,
    ) {
        eprintln!("[{}] the AI used a server of a project ({})", Utc::now(), work.tool());
        let place = server.place();
        let id = server.id.clone();
        let octet_home = self.paths.root().to_path_buf();
        self.server_async(
            async move {
                match (&work, local) {
                    (Work::Run { command, seconds }, _) => {
                        ssh::run(&place, &pinned, key, command, Duration::from_secs(*seconds))
                            .await
                            .map(|ran| Said { error: ran.timed_out, text: ran_text(&ran, *seconds) })
                    }
                    (Work::Upload { from, to }, Some(local)) => {
                        ssh::upload(&place, &pinned, key, &local, to, FILE_TIME)
                            .await
                            .map(|sent| Said::ok(format!("Sent {from} to {to} ({sent} bytes).")))
                    }
                    (Work::Download { from, to }, Some(local)) => {
                        ssh::download(&place, &pinned, key, from, &local, FILE_TIME)
                            .await
                            .map(|got| Said::ok(format!("Fetched {from} into {to} ({got} bytes).")))
                    }
                    (Work::Sync { remote_dir, exclude, command, clean, timeout_secs }, Some(work_dir)) => {
                        let pack_exclude = exclude.clone();
                        let packed = tokio::task::spawn_blocking(move || {
                            crate::workspace_pack::pack_workspace(&work_dir, &octet_home, &pack_exclude)
                        })
                        .await
                        .map_err(|err| {
                            Failure::Other(format!("packing the workspace stopped unexpectedly: {err}"))
                        })?
                        .map_err(Failure::Other)?;

                        let file_count = packed.file_count;
                        let skipped_count = packed.skipped_count;
                        let archive_bytes = packed.archive_bytes;
                        let uncompressed_bytes = packed.uncompressed_bytes;
                        let remote_tmp = format!(".octet-sync-{}.tar.gz", uuid::Uuid::new_v4());

                        let uploaded =
                            ssh::upload(&place, &pinned, key.clone(), &packed.path, &remote_tmp, FILE_TIME)
                                .await;
                        // Remove the local temporary archive right after uploading.
                        drop(packed);
                        uploaded?;

                        let script = build_sync_script(remote_dir, &remote_tmp, *clean, command.as_deref());
                        let ran = ssh::run(&place, &pinned, key, &script, Duration::from_secs(*timeout_secs))
                            .await?;
                        Ok(sync_said(
                            remote_dir,
                            file_count,
                            skipped_count,
                            archive_bytes,
                            uncompressed_bytes,
                            &ran,
                            *timeout_secs,
                            command.is_some(),
                        ))
                    }
                    _ => Err(Failure::Other("no local file was named".into())),
                }
            },
            move |engine, outcome| {
                let said = engine.server_used(&id, outcome);
                done(engine, said);
            },
        );
    }

    /// What one use came to: `last_used` moves; a different identity is
    /// written down (and every use refused until it is forgotten).
    fn server_used(&mut self, id: &str, outcome: std::result::Result<Said, Failure>) -> Said {
        let Some(mut server) = self.servers.kept.iter().find(|kept| kept.id == id).cloned() else {
            return outcome.unwrap_or_else(|_| Said::failed(CHANGED_MEANWHILE));
        };
        let name = server.name.clone();
        let said = match outcome {
            Ok(said) => {
                server.last_used = Some(Utc::now());
                said
            }
            Err(Failure::Changed(shown)) => {
                server.host_key_changed = Some(shown);
                Said::failed(changed_sentence(&name))
            }
            Err(Failure::Refused) => {
                server.last_used = Some(Utc::now());
                Said::failed(refused_sentence(&name, &server.user))
            }
            Err(Failure::RsaOnly) => Said::failed(rsa_only_sentence(&name)),
            Err(Failure::Other(why)) => Said::failed(format!("Octet could not use {name}: {why}.")),
        };
        if let Err(err) = self.server_replace(server.clone()) {
            eprintln!("[{}] could not keep a server's last use: {err:#}", Utc::now());
        }
        self.servers_changed(&server.project);
        said
    }
}

/// The tool a question is about, from its card's first word.
fn work_tool_name(summary: &str) -> &'static str {
    if summary.starts_with("Send") {
        "server_upload"
    } else if summary.starts_with("Fetch") {
        "server_download"
    } else if summary.starts_with("Sync") {
        "server_sync"
    } else {
        "server_run"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("octet-servers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn what_a_server_is_called_and_where_it_is_are_checked() {
        assert_eq!(tidy_name(" staging_2 ").unwrap(), "staging_2");
        for bad in ["", "my server", "a/b", &"x".repeat(41), "naïve"] {
            assert!(tidy_name(bad).is_err(), "{bad}");
        }
        assert!(tidy_host("example.com").is_ok() && tidy_host("203.0.113.5").is_ok());
        for bad in ["", "-oProxyCommand=x", "a b", "user@host", "a/b"] {
            assert!(tidy_host(bad).is_err(), "{bad}");
        }
        assert!(tidy_user("deploy").is_ok());
        for bad in ["", "-l", "a b", "a@b"] {
            assert!(tidy_user(bad).is_err(), "{bad}");
        }
        assert!(tidy_note("one line").is_ok() && tidy_note("two\nlines").is_err());
        assert!(check_port(0).is_err() && check_port(22).is_ok());
        assert!(check_id("0198-ab_c").is_ok() && check_id("../x").is_err());
    }

    #[test]
    fn a_tool_says_what_it_lacks() {
        let project = Path::new("/work/My App!");
        let run = parse("server_run", &json!({ "server": "staging", "command": "uptime" }), project).unwrap();
        assert_eq!(run, ("staging".into(), Work::Run { command: "uptime".into(), seconds: RUN_DEFAULT }));
        let timed =
            parse("server_run", &json!({ "server": "s", "command": "x", "timeout_secs": 600 }), project)
                .unwrap();
        assert_eq!(timed.1, Work::Run { command: "x".into(), seconds: 600 });
        assert!(
            parse("server_run", &json!({ "server": "s", "command": "x", "timeout_secs": 601 }), project,)
                .is_err()
        );
        assert!(parse("server_run", &json!({ "server": "s", "command": "x", "timeout_secs": 0 }), project,)
            .is_err());
        assert!(parse("server_run", &json!({ "server": "s" }), project).is_err());
        assert!(parse("server_run", &json!({ "command": "x" }), project).is_err());
        assert!(parse("server_upload", &json!({ "server": "s", "from": "a" }), project).is_err());
        assert!(parse("server_other", &json!({ "server": "s" }), project).is_err());
        let kept = Kept {
            id: "x".into(),
            project: PathBuf::from("/p"),
            name: "staging".into(),
            host: "203.0.113.5".into(),
            port: 22,
            user: "deploy".into(),
            note: String::new(),
            key: ServerKeyInfo::default(),
            locked: false,
            host_key: None,
            host_key_changed: None,
            rule: ServerRule::Ask,
            last_used: None,
        };
        let (summary, detail) =
            Work::Upload { from: "dist/app.tar".into(), to: "/srv/app.tar".into() }.card(&kept);
        assert_eq!(summary, "Send a file to staging (deploy@203.0.113.5)");
        assert_eq!(detail, "Send dist/app.tar to /srv/app.tar");
        assert_eq!(work_tool_name(&summary), "server_upload");
    }

    #[test]
    fn server_sync_parses_validates_and_builds_cards_and_shell_scripts() {
        let project = Path::new("/work/AI-Harness-App");
        let (server, work) = parse("server_sync", &json!({ "server": "buildbox" }), project).unwrap();
        assert_eq!(server, "buildbox");
        assert_eq!(
            work,
            Work::Sync {
                remote_dir: ".octet-offload/ai-harness-app".into(),
                exclude: Vec::new(),
                command: None,
                clean: false,
                timeout_secs: SYNC_DEFAULT,
            }
        );

        let (_, full) = parse(
            "server_sync",
            &json!({
                "server": "buildbox",
                "remote_dir": "/tmp/my-build/",
                "exclude": ["*.bin", "fixtures/big"],
                "command": "cargo test --workspace",
                "clean": true,
                "timeout_secs": 420
            }),
            project,
        )
        .unwrap();
        assert_eq!(
            full,
            Work::Sync {
                remote_dir: "/tmp/my-build".into(),
                exclude: vec!["*.bin".into(), "fixtures/big".into()],
                command: Some("cargo test --workspace".into()),
                clean: true,
                timeout_secs: 420,
            }
        );

        // Secrets in `server_sync` command are rejected with `NO_SECRETS_HERE`.
        let secret_err = parse(
            "server_sync",
            &json!({ "server": "buildbox", "command": "TOKEN=$secret(api_token) cargo test" }),
            project,
        )
        .unwrap_err();
        assert_eq!(secret_err, NO_SECRETS_HERE);

        // Invalid `timeout_secs` and types.
        assert!(parse("server_sync", &json!({ "server": "s", "timeout_secs": 0 }), project).is_err());
        assert!(parse("server_sync", &json!({ "server": "s", "timeout_secs": 601 }), project).is_err());
        assert!(parse("server_sync", &json!({ "server": "s", "clean": "yes" }), project).is_err());
        assert!(parse("server_sync", &json!({ "server": "s", "exclude": "foo" }), project).is_err());

        // Unsafe `remote_dir` values are rejected.
        for bad in [
            "",
            "   ",
            "/",
            "///",
            "~",
            "~/work",
            ".",
            "..",
            "../escape",
            "a/../b",
            "-rf",
            ".ssh",
            "a;rm -rf /",
            "a\nb",
        ] {
            assert!(
                parse("server_sync", &json!({ "server": "s", "remote_dir": bad }), project).is_err(),
                "expected refusal for remote_dir={bad:?}"
            );
        }
        // Shallow roots and user home roots are rejected when `clean: true`.
        for shallow in ["/tmp", "/var", "/home", "/home/deploy", "/Users/sam", "/etc"] {
            assert!(
                parse(
                    "server_sync",
                    &json!({ "server": "s", "remote_dir": shallow, "clean": true }),
                    project
                )
                .is_err(),
                "expected clean refusal for {shallow}"
            );
        }
        assert!(parse(
            "server_sync",
            &json!({ "server": "s", "remote_dir": "/home/deploy/builds/app", "clean": true }),
            project
        )
        .is_ok());

        // Card formatting for sync-only and sync+command.
        let kept = Kept {
            id: "x".into(),
            project: PathBuf::from("/p"),
            name: "buildbox".into(),
            host: "203.0.113.5".into(),
            port: 2222,
            user: "deploy".into(),
            note: String::new(),
            key: ServerKeyInfo::default(),
            locked: false,
            host_key: None,
            host_key_changed: None,
            rule: ServerRule::Ask,
            last_used: None,
        };
        let (summary_only, detail_only) = work.card(&kept);
        assert_eq!(summary_only, "Sync workspace to buildbox (deploy@203.0.113.5)");
        assert_eq!(work_tool_name(&summary_only), "server_sync");
        assert!(detail_only.contains("Server: deploy@203.0.113.5:2222"));
        assert!(detail_only.contains("Destination: .octet-offload/ai-harness-app"));
        assert!(detail_only.contains(".env*"));
        assert!(!detail_only.contains("Command:"));

        let (summary_cmd, detail_cmd) = full.card(&kept);
        assert_eq!(summary_cmd, "Sync workspace & run on buildbox (deploy@203.0.113.5)");
        assert_eq!(work_tool_name(&summary_cmd), "server_sync");
        assert!(detail_cmd.contains("Destination: /tmp/my-build (clean before extract)"));
        assert!(detail_cmd.contains("Command: cargo test --workspace"));

        // Shell quoting and remote sync script construction.
        assert_eq!(shell_quote("simple/path"), "'simple/path'");
        assert_eq!(shell_quote("o'malley/my app"), "'o'\\''malley/my app'");
        let script = build_sync_script(
            "o'malley/my app",
            ".octet-sync-123.tar.gz",
            true,
            Some("cargo test --workspace"),
        );
        assert!(script.contains("trap 'rm -f -- \"$OCTET_SYNC_TMP\"' EXIT"));
        assert!(script.contains("mkdir -p -- 'o'\\''malley/my app'"));
        assert!(script.contains("find 'o'\\''malley/my app' -mindepth 1 -maxdepth 1 -exec rm -rf -- {} +"));
        assert!(script.contains("tar -xzf \"$OCTET_SYNC_TMP\" -C 'o'\\''malley/my app'"));
        assert!(script.contains("cd -- 'o'\\''malley/my app'\nset +e\ncargo test --workspace"));
    }

    #[test]
    fn a_local_path_stays_in_the_threads_folder_and_out_of_octets_own() {
        let root = scratch("paths");
        let (folder, home) = (root.join("project"), root.join("home"));
        std::fs::create_dir_all(folder.join("dist")).unwrap();
        std::fs::create_dir_all(home.join("keys")).unwrap();
        std::fs::write(folder.join("dist").join("app.tar"), "app").unwrap();
        std::fs::write(root.join("outside.txt"), "no").unwrap();
        std::fs::write(home.join("keys").join(".server-x"), "secret").unwrap();
        let canon = |path: PathBuf| std::fs::canonicalize(path).unwrap();
        assert_eq!(
            local_path(&folder, &home, "dist/app.tar", false).unwrap(),
            canon(folder.join("dist/app.tar"))
        );
        assert_eq!(local_path(&folder, &home, "../outside.txt", false).unwrap_err(), OUTSIDE);
        let absolute = root.join("outside.txt").display().to_string();
        assert_eq!(local_path(&folder, &home, &absolute, false).unwrap_err(), OUTSIDE);
        assert!(local_path(&folder, &home, "missing.txt", false).is_err());
        assert!(local_path(&folder, &home, "dist", false).is_err());
        // Writing: a new file in a folder that is there; never a folder.
        assert_eq!(
            local_path(&folder, &home, "dist/new.txt", true).unwrap(),
            canon(folder.join("dist")).join("new.txt")
        );
        assert!(local_path(&folder, &home, "nowhere/new.txt", true).is_err());
        assert!(local_path(&folder, &home, "dist", true).is_err());
        assert_eq!(local_path(&folder, &home, "../new.txt", true).unwrap_err(), OUTSIDE);
        // A project folder that holds Octet's home: its folder is refused.
        let wide = root.clone();
        let key_file = home.join("keys").join(".server-x").display().to_string();
        assert_eq!(local_path(&wide, &home, &key_file, false).unwrap_err(), OCTETS_HOME);
        assert_eq!(local_path(&wide, &home, "home/new.txt", true).unwrap_err(), OCTETS_HOME);
        // A thread's copy inside Octet's home works in its own folder only.
        let copy = home.join("worktrees").join("t1");
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::write(copy.join("a.txt"), "a").unwrap();
        assert!(local_path(&copy, &home, "a.txt", false).is_ok());
        assert_eq!(local_path(&copy, &home, &key_file, false).unwrap_err(), OUTSIDE);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_a_command_came_to_is_told_with_its_notes() {
        let ran = ssh::Ran {
            exit_code: Some(3),
            stdout: "out\n".into(),
            stderr: "err\n".into(),
            cut: false,
            timed_out: false,
        };
        assert_eq!(
            serde_json::from_str::<Value>(&ran_text(&ran, 120)).unwrap(),
            json!({ "exit_code": 3, "stdout": "out\n", "stderr": "err\n", "cut": false, "timed_out": false })
        );
        let ended = ssh::Ran { exit_code: None, cut: true, timed_out: true, ..Default::default() };
        let said: Value = serde_json::from_str(&ran_text(&ended, 5)).unwrap();
        assert_eq!(said["exit_code"], Value::Null);
        assert_eq!(
            said["note"],
            "The command was still running after 5 seconds; Octet ended it. Only the last 64 KiB of each output is shown."
        );
    }

    #[test]
    fn server_sync_result_reports_extract_status_and_command_output() {
        let ok_extract = ssh::Ran { exit_code: Some(0), ..Default::default() };
        let said = sync_said(".octet-offload/app", 12, 4, 2048, 8192, &ok_extract, 300, false);
        assert!(!said.error);
        let parsed: Value = serde_json::from_str(&said.text).unwrap();
        assert_eq!(parsed["remote_dir"], ".octet-offload/app");
        assert_eq!(parsed["files_synced"], 12);
        assert_eq!(parsed["skipped"], 4);
        assert_eq!(parsed["archive_bytes"], 2048);
        assert_eq!(parsed["uncompressed_bytes"], 8192);

        let bad_extract =
            ssh::Ran { exit_code: Some(2), stderr: "tar: disk full\n".into(), ..Default::default() };
        let failed = sync_said(".octet-offload/app", 12, 4, 2048, 8192, &bad_extract, 300, false);
        assert!(failed.error);
        assert!(
            failed.text.contains("exit code 2") && failed.text.contains("tar: disk full"),
            "{}",
            failed.text
        );

        let cmd_ran = ssh::Ran {
            exit_code: Some(101),
            stdout: "test result: FAILED\n".into(),
            stderr: "assertion failed\n".into(),
            cut: false,
            timed_out: false,
        };
        let cmd_said = sync_said("/tmp/build", 5, 1, 512, 1024, &cmd_ran, 300, true);
        assert!(!cmd_said.error);
        let parsed: Value = serde_json::from_str(&cmd_said.text).unwrap();
        assert_eq!(parsed["exit_code"], 101);
        assert_eq!(parsed["stdout"], "test result: FAILED\n");
        assert_eq!(parsed["stderr"], "assertion failed\n");
        assert_eq!(parsed["files_synced"], 5);

        let cmd_timeout = ssh::Ran { exit_code: None, cut: true, timed_out: true, ..Default::default() };
        let timeout_said = sync_said("/tmp/build", 5, 1, 512, 1024, &cmd_timeout, 10, true);
        assert!(timeout_said.error);
        let parsed: Value = serde_json::from_str(&timeout_said.text).unwrap();
        assert_eq!(parsed["timed_out"], true);
        assert!(parsed["note"].as_str().unwrap().contains("10 seconds"));
    }
}
