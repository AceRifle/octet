//! `octet mcp …`: the user's own tool servers (Model Context Protocol).
//!
//! (`octet __mcp`, in `mcp.rs`, is Octet's own small tool server and has
//! nothing to do with these.)
//!
//! The servers are written down in `mcp.json` under Octet's home. That file
//! may hold secrets (a token in `--env`, a key in `--header`), so this
//! command writes it itself, through the same library function the app
//! uses; the values never go through the engine.

use std::collections::{BTreeMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Result};
use clap::Subcommand;
use octet_core::model::McpServerInfo;
use octet_core::paths::Paths;
use octet_routing::mcp::{self, McpServer, McpSource, McpTransport};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

#[derive(Subcommand)]
pub enum McpAction {
    /// Show your tool servers and, in a project folder, that project's.
    List {
        /// The project folder (default: the current folder).
        #[arg(long)]
        project: Option<PathBuf>,
    },
    /// Add a tool server, or replace the one with the same name:
    /// `octet mcp add github --env TOKEN=… -- npx -y server-github`, or
    /// `octet mcp add docs --url https://example.com/mcp`.
    Add {
        /// A short name: letters, digits, - and _.
        name: String,
        /// A value the program is started with, as NAME=value (repeatable).
        #[arg(long = "env", value_name = "NAME=VALUE")]
        env: Vec<String>,
        /// The address of a tool server on the web (instead of a program).
        #[arg(long, conflicts_with_all = ["env", "command"])]
        url: Option<String>,
        /// A header sent to a tool server on the web, as Name=value (repeatable).
        #[arg(long = "header", value_name = "NAME=VALUE", requires = "url")]
        header: Vec<String>,
        /// The program that is the tool server, and its arguments, after `--`.
        #[arg(last = true)]
        command: Vec<String>,
    },
    /// Take a tool server off your list.
    Remove { name: String },
    /// Offer a tool server to the AI again.
    Enable { name: String },
    /// Stop offering a tool server to the AI, without removing it.
    Disable { name: String },
    /// Keep one of your tool servers on this computer only: it is not
    /// shared with your other computers through Octet Connect, and one of
    /// that name from them is not taken here.
    KeepHere { name: String },
    /// Share a tool server you kept on this computer only with your other
    /// computers again (the way every tool server is shared).
    Share { name: String },
    /// Allow the tool servers a project lists in its `.mcp.json`. They are
    /// programs the project chose, so Octet starts them only after this.
    Trust {
        /// The project folder (default: the current folder).
        dir: Option<PathBuf>,
    },
    /// Start a tool server, ask which tools it has, and stop it again.
    Test {
        name: String,
        /// The project folder (default: the current folder).
        #[arg(long)]
        project: Option<PathBuf>,
    },
}

/// `NAME=value` pairs as a table. `what` names one in a sentence.
fn pairs(given: &[String], what: &str) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for pair in given {
        // (The value is not repeated in the message: it is usually a secret.)
        let Some((name, value)) = pair.split_once('=').filter(|(name, _)| !name.trim().is_empty()) else {
            bail!("Write each {what} as NAME=value.");
        };
        out.insert(name.trim().to_string(), value.to_string());
    }
    Ok(out)
}

/// One line per tool server, for a list in the terminal or on the screen:
/// (name, state, the rest).
pub fn lines(servers: &[McpServerInfo]) -> Vec<(String, &'static str, String)> {
    servers
        .iter()
        .map(|server| {
            let state = match (server.needs_trust, server.enabled) {
                (true, _) => "waits for your OK",
                (false, true) => "on",
                (false, false) => "off",
            };
            let mut rest = server.summary.clone();
            if !server.env_keys.is_empty() {
                let what = if server.kind == "http" { "headers" } else { "values" };
                rest.push_str(&format!("   ({what}: {})", server.env_keys.join(", ")));
            }
            if server.source == "project" {
                rest.push_str("   · from this project");
            }
            (server.name.clone(), state, rest)
        })
        .collect()
}

fn find<'a>(servers: &'a [McpServerInfo], name: &str) -> Result<&'a McpServerInfo> {
    servers
        .iter()
        .find(|server| server.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| anyhow!("There is no tool server called `{name}`. See them with: octet mcp list"))
}

/// `cwd`: the folder given with `--cwd`, when one was. It is only asked
/// for (`reach::folder`) where a project folder is needed and none was
/// named.
pub async fn run(paths: &Paths, cwd: Option<PathBuf>, action: McpAction) -> Result<()> {
    let folder = |named: Option<PathBuf>| match named {
        Some(dir) => Ok(dir),
        None => crate::reach::folder(cwd.clone()),
    };
    match action {
        McpAction::List { project } => {
            let project = folder(project)?;
            let (client, _) = crate::reach::connect(paths).await?;
            let servers = client.mcp_servers(Some(&project)).await?;
            if servers.is_empty() {
                println!("No tool servers yet. Add one{} with:", crate::reach::there());
                println!("  octet mcp add <name> -- <program> [arguments]");
                println!("  octet mcp add <name> --url https://…");
                return Ok(());
            }
            let wide = servers.iter().map(|server| server.name.chars().count()).max().unwrap_or(0);
            // (Which of the person's own stay on this computer: an older
            // engine says nothing of it.)
            let local =
                client.settings().await.map(|settings| settings.local_mcp_servers).unwrap_or_default();
            for ((name, state, rest), server) in lines(&servers).into_iter().zip(&servers) {
                let here =
                    server.source == "user" && local.iter().any(|kept| kept.eq_ignore_ascii_case(&name));
                let rest = if here { format!("{rest}   · only on this computer") } else { rest };
                println!("{name:<wide$}  {state:<17}  {rest}");
            }
            if servers.iter().any(|server| server.needs_trust) {
                println!();
                println!(
                    "This project lists tool servers of its own. Allow them{} with: octet mcp trust",
                    crate::reach::there()
                );
            }
        }
        McpAction::Add { name, env, url, header, command } => {
            let transport = match (url, command.split_first()) {
                (Some(url), _) => McpTransport::Http { url, headers: pairs(&header, "header")? },
                (None, Some((program, args))) => McpTransport::Stdio {
                    command: program.clone(),
                    args: args.to_vec(),
                    env: pairs(&env, "value")?,
                },
                (None, None) => bail!(
                    "Say what the tool server is: a program after `--`, or an address with --url.\n  \
                     octet mcp add {name} -- <program> [arguments]\n  octet mcp add {name} --url https://…"
                ),
            };
            let server = McpServer { name: name.clone(), source: McpSource::User, transport, eager: false };
            mcp::save_user_server(paths, &server)?;
            println!("Added the tool server {name}. Threads are offered it from their next start.");
            println!("Check that it works with: octet mcp test {name}");
        }
        McpAction::Remove { name } => {
            if !mcp::remove_user_server(paths, &name)? {
                bail!("You have no tool server called `{name}`. See them with: octet mcp list");
            }
            println!("Removed the tool server {name}.");
        }
        McpAction::Enable { name } => switch(paths, &folder(None)?, &name, true).await?,
        McpAction::Disable { name } => switch(paths, &folder(None)?, &name, false).await?,
        McpAction::KeepHere { name } => keep_here(paths, &name, true).await?,
        McpAction::Share { name } => keep_here(paths, &name, false).await?,
        McpAction::Trust { dir } => {
            let dir = folder(dir)?;
            let real = dir
                .canonicalize()
                .ok()
                .filter(|dir| dir.is_dir())
                .ok_or_else(|| anyhow!("{} is not a folder on this computer.", dir.display()))?;
            let (client, _) = octet_engine::connect(paths).await?;
            let mut settings = client.settings().await?;
            settings.trusted_mcp_projects.insert(real.clone());
            client.set_settings(settings).await?;
            let listed = client.mcp_servers(Some(&real)).await?;
            let own: Vec<&str> = listed
                .iter()
                .filter(|server| server.source == "project")
                .map(|server| server.name.as_str())
                .collect();
            if own.is_empty() {
                println!("Allowed. {} lists no tool servers of its own right now.", real.display());
            } else {
                println!("Allowed the tool servers of {}: {}.", real.display(), own.join(", "));
            }
        }
        McpAction::Test { name, project } => {
            let project = folder(project)?;
            let (client, _) = crate::reach::connect(paths).await?;
            println!("{}", client.mcp_test(&name, Some(&project)).await?);
        }
    }
    Ok(())
}

async fn switch(paths: &Paths, cwd: &Path, name: &str, on: bool) -> Result<()> {
    let (client, _) = crate::reach::connect(paths).await?;
    let servers = client.mcp_servers(Some(cwd)).await?;
    let name = find(&servers, name)?.name.clone();
    let mut settings = client.settings().await?;
    if on {
        settings.disabled_mcp_servers.remove(&name);
    } else {
        settings.disabled_mcp_servers.insert(name.clone());
    }
    client.set_settings(settings).await?;
    if on {
        println!("{name} is on: the AI is offered it from a thread's next message.");
    } else {
        println!("{name} is off: no AI is offered it. Turn it back on with: octet mcp enable {name}");
    }
    Ok(())
}

/// Mark one of the person's own tool servers as kept on this computer only
/// (`Settings::local_mcp_servers`, which is never shared), or take the mark
/// away. A name that is not on the list yet can be marked too: a server
/// added later under it is then never shared.
async fn keep_here(paths: &Paths, name: &str, keep: bool) -> Result<()> {
    if name.trim().is_empty() || name.contains(['/', '\\']) {
        bail!("`{name}` is not the name of a tool server.");
    }
    let (client, _) = crate::reach::connect(paths).await?;
    let servers = client.mcp_servers(None).await?;
    // The spelling it has on the list, when it is there.
    let name = servers
        .iter()
        .find(|server| server.source == "user" && server.name.eq_ignore_ascii_case(name))
        .map_or_else(|| name.trim().to_string(), |server| server.name.clone());
    let mut settings = client.settings().await?;
    let marked = settings.local_mcp_servers.iter().find(|kept| kept.eq_ignore_ascii_case(&name)).cloned();
    match (keep, marked) {
        (true, Some(_)) => {
            println!("{name} is kept on this computer only already.");
            return Ok(());
        }
        (false, None) => {
            println!("{name} is not kept on this computer only: it is shared with your other computers.");
            return Ok(());
        }
        (true, None) => {
            settings.local_mcp_servers.insert(name.clone());
        }
        (false, Some(marked)) => {
            settings.local_mcp_servers.remove(&marked);
        }
    }
    client.set_settings(settings).await?;
    if keep {
        println!(
            "{name} stays on this computer only: it is not shared with your other computers, and one of that \
             name from them is not taken here. (Where it was shared already, it stays until it is removed there.)"
        );
        println!("Share it again with: octet mcp share {name}");
    } else {
        println!("{name} is shared with your other computers again (through Octet Connect, sealed).");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_read_as_name_and_value() {
        let read = pairs(&["TOKEN=abc=def".into(), " PORT =8080".into(), "EMPTY=".into()], "value").unwrap();
        assert_eq!(read.get("TOKEN").map(String::as_str), Some("abc=def"));
        assert_eq!(read.get("PORT").map(String::as_str), Some("8080"));
        assert_eq!(read.get("EMPTY").map(String::as_str), Some(""));
        // What is wrong is said without repeating what was typed.
        let told = pairs(&["s3cret-without-a-name".into()], "value").unwrap_err().to_string();
        assert_eq!(told, "Write each value as NAME=value.");
        assert!(pairs(&["=x".into()], "header").is_err());
    }

    #[test]
    fn a_list_says_the_state_and_only_the_names_of_values() {
        let server = |name: &str, source: &str, kind: &str, enabled: bool, needs_trust: bool| McpServerInfo {
            name: name.into(),
            source: source.into(),
            kind: kind.into(),
            summary: "npx -y server".into(),
            env_keys: vec!["TOKEN".into()],
            enabled,
            needs_trust,
            eager: false,
        };
        let listed = lines(&[
            server("github", "user", "stdio", true, false),
            server("docs", "user", "http", false, false),
            server("db", "project", "stdio", true, true),
        ]);
        assert_eq!(listed[0], ("github".into(), "on", "npx -y server   (values: TOKEN)".into()));
        assert_eq!(listed[1], ("docs".into(), "off", "npx -y server   (headers: TOKEN)".into()));
        assert_eq!(
            listed[2],
            (
                "db".into(),
                "waits for your OK",
                "npx -y server   (values: TOKEN)   · from this project".into()
            )
        );
    }
}

// ───────────────────────── the launcher ─────────────────────────

/// A program to start: (the program, its arguments, what its entry adds to
/// the environment, whether to start eagerly without the lazy proxy).
type Launch = (String, Vec<String>, BTreeMap<String, String>, bool);

const CACHE_VERSION: u32 = 1;
const CACHE_TTL_SECS: u64 = 7 * 24 * 3600;
const DEFAULT_PROTOCOL_VERSION: &str = "2025-06-18";
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
const EOF_KILL_GRACE: Duration = Duration::from_secs(2);
const INTERNAL_INIT_ID: &str = "__octet_lazy_init_1";

/// Public tool schema metadata cached on disk for a stdio tool server.
/// Never contains any environment variable names, values, or secrets.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct CachedTools {
    version: u32,
    #[serde(default)]
    server_info: Option<Value>,
    protocol_version: String,
    tools: Vec<Value>,
    cached_at_unix: u64,
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// SHA-256 cache key over `"v1\0" + source + "\0" + name + "\0" + command +
/// "\0" + args + "\0" + sorted env KEY names + SHA-256(env values)`.
/// Changing any argument, env key, or secret value invalidates the cache key
/// without ever writing any env key or secret value to disk.
fn cache_key(
    source: &str,
    name: &str,
    command: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
) -> String {
    let mut val_hasher = Sha256::new();
    for value in env.values() {
        val_hasher.update(value.as_bytes());
        val_hasher.update([0u8]);
    }
    let val_digest = val_hasher.finalize();

    let mut hasher = Sha256::new();
    hasher.update(b"v1\0");
    hasher.update(source.as_bytes());
    hasher.update([0u8]);
    hasher.update(name.as_bytes());
    hasher.update([0u8]);
    hasher.update(command.as_bytes());
    hasher.update([0u8]);
    for arg in args {
        hasher.update(arg.as_bytes());
        hasher.update([0u8]);
    }
    hasher.update([0u8]);
    for key in env.keys() {
        hasher.update(key.as_bytes());
        hasher.update([0u8]);
    }
    hasher.update(val_digest);
    let digest = hasher.finalize();

    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn cache_file(paths: &Paths, key: &str) -> PathBuf {
    paths.mcp_cache_dir().join(format!("{key}.json"))
}

fn load_cache(path: &Path, now: u64) -> Option<CachedTools> {
    let bytes = std::fs::read(path).ok()?;
    let cached: CachedTools = serde_json::from_slice(&bytes).ok()?;
    if cached.version != CACHE_VERSION {
        return None;
    }
    if now.saturating_sub(cached.cached_at_unix) >= CACHE_TTL_SECS {
        return None;
    }
    Some(cached)
}

fn save_cache(path: &Path, cached: &CachedTools) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let bytes = serde_json::to_vec(cached)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("{}.{seq}.tmp", std::process::id()));
    octet_core::paths::write_private(&tmp, &bytes)?;
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn use_lazy_proxy(eager: bool, env_override: Option<&str>) -> bool {
    !eager && env_override != Some("0")
}

/// What `octet __mcp-run` is to start: the entry called `name` on the list
/// `source` names, with `${VAR}` filled in from `lookup`. `Err` is one
/// sentence; it never holds a value of the entry's `env`.
fn to_launch(
    paths: &Paths,
    source: &str,
    project: Option<&Path>,
    name: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<Launch, String> {
    let source = match source {
        "user" => McpSource::User,
        "project" => McpSource::Project,
        other => return Err(format!("Octet does not know a list of tool servers called `{other}`.")),
    };
    if source == McpSource::Project && project.is_none() {
        return Err(format!("Octet was not told which project the tool server {name} belongs to."));
    }
    let Some(server) = mcp::find(paths, source, project, name) else {
        return Err(match source {
            McpSource::User => format!("You have no tool server called {name} any more."),
            McpSource::Project => format!("This project has no tool server called {name} any more."),
        });
    };
    let filled = server.expanded(lookup).map_err(|variable| {
        format!(
            "The tool server {name} was not started: its entry uses ${{{variable}}}, and {variable} is not \
             set on this computer."
        )
    })?;
    match filled.transport {
        McpTransport::Stdio { command, args, env } => Ok((command, args, env, filled.eager)),
        McpTransport::Http { .. } => Err(format!("The tool server {name} is a web address, not a program.")),
    }
}

struct SpawnedChild {
    stdin: Box<dyn Write + Send>,
    stdout: Box<dyn Read + Send>,
    killer: Box<dyn FnOnce() + Send>,
    waiter: Box<dyn FnOnce() -> i32 + Send>,
}

fn spawn_real_child(
    command: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
) -> std::io::Result<SpawnedChild> {
    let mut cmd = std::process::Command::new(octet_backend::mcp::program(command));
    cmd.args(args);
    for secret in octet_backend::mcp::octets_secrets() {
        cmd.env_remove(secret);
    }
    cmd.envs(env);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn()?;
    #[cfg(windows)]
    octet_core::proc::end_with_this_process(&child);
    let stdin = child.stdin.take().ok_or_else(|| std::io::Error::other("child stdin was not piped"))?;
    let stdout = child.stdout.take().ok_or_else(|| std::io::Error::other("child stdout was not piped"))?;
    let shared = Arc::new(Mutex::new(Some(child)));
    let for_kill = Arc::clone(&shared);
    let for_wait = shared;
    Ok(SpawnedChild {
        stdin: Box::new(stdin),
        stdout: Box::new(stdout),
        killer: Box::new(move || {
            if let Ok(mut guard) = for_kill.lock() {
                if let Some(child) = guard.as_mut() {
                    let _ = child.kill();
                }
            }
        }),
        waiter: Box::new(move || {
            let child = for_wait.lock().ok().and_then(|mut guard| guard.take());
            match child {
                Some(mut child) => child.wait().ok().and_then(|status| status.code()).unwrap_or(1),
                None => 1,
            }
        }),
    })
}

fn id_key(id: &Value) -> String {
    id.to_string()
}

fn write_json_line(out: &mut impl Write, value: &Value) -> std::io::Result<()> {
    serde_json::to_writer(&mut *out, value)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    out.write_all(b"\n")?;
    out.flush()
}

fn write_raw_line(out: &mut impl Write, line: &str) -> std::io::Result<()> {
    out.write_all(line.as_bytes())?;
    out.write_all(b"\n")?;
    out.flush()
}

fn spawn_line_reader(reader: Box<dyn Read + Send>) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = BufReader::new(reader);
        let mut line = String::new();
        loop {
            line.clear();
            match buf.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
                    if tx.send(trimmed).is_err() {
                        break;
                    }
                }
            }
        }
    });
    rx
}

#[derive(Default)]
struct ColdIntercept {
    init_ids: HashSet<String>,
    tools_list_ids: HashSet<String>,
    server_info: Option<Value>,
    protocol_version: Option<String>,
}

struct RunningChild {
    stdin: Box<dyn Write + Send>,
    lines_rx: mpsc::Receiver<String>,
    killer: Box<dyn FnOnce() + Send>,
    waiter: Box<dyn FnOnce() -> i32 + Send>,
}

/// Transparent bidirectional passthrough once a child is running.
/// If `cache_path` is `Some`, also records `initialize` and unpaginated
/// `tools/list` responses and writes the cache file atomically.
fn run_passthrough<R, W>(
    mut stdin_reader: BufReader<R>,
    stdout: &mut W,
    mut child: RunningChild,
    eof_kill_grace: Duration,
    cache_path: Option<PathBuf>,
) -> i32
where
    R: Read + Send + 'static,
    W: Write,
{
    let (child_done_tx, child_done_rx) = mpsc::channel::<()>();
    let intercept = cache_path.is_some().then(|| Arc::new(Mutex::new(ColdIntercept::default())));
    let intercept_in = intercept.clone();
    let killer = child.killer;

    std::thread::spawn(move || {
        let mut line = String::new();
        loop {
            line.clear();
            match stdin_reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let trimmed = line.trim_end_matches(['\r', '\n']);
                    if let Some(state) = &intercept_in {
                        if let Ok(msg) = serde_json::from_str::<Value>(trimmed) {
                            if let (Some(method), Some(id)) =
                                (msg.get("method").and_then(Value::as_str), msg.get("id"))
                            {
                                if !id.is_null() {
                                    if let Ok(mut guard) = state.lock() {
                                        if method == "initialize" {
                                            guard.init_ids.insert(id_key(id));
                                        } else if method == "tools/list"
                                            && msg
                                                .get("params")
                                                .and_then(|p| p.get("cursor"))
                                                .is_none_or(Value::is_null)
                                        {
                                            guard.tools_list_ids.insert(id_key(id));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if write_raw_line(&mut child.stdin, trimmed).is_err() {
                        break;
                    }
                }
            }
        }
        // Closing child stdin signals EOF to the child; if it does not exit
        // within the grace window, kill it so no orphan survives parent EOF.
        drop(child.stdin);
        if child_done_rx.recv_timeout(eof_kill_grace).is_err() {
            killer();
        }
    });

    while let Ok(line) = child.lines_rx.recv() {
        if let (Some(state), Some(path)) = (&intercept, &cache_path) {
            if let Ok(msg) = serde_json::from_str::<Value>(&line) {
                if msg.get("method").is_none()
                    && msg.get("error").is_none_or(Value::is_null)
                    && msg.get("id").is_some_and(|id| !id.is_null())
                {
                    let key = id_key(&msg["id"]);
                    if let Some(result) = msg.get("result").filter(|r| r.is_object()) {
                        let to_save = state.lock().ok().and_then(|mut guard| {
                            if guard.init_ids.remove(&key) {
                                if let Some(info) = result.get("serverInfo") {
                                    guard.server_info = Some(info.clone());
                                }
                                if let Some(proto) = result.get("protocolVersion").and_then(Value::as_str) {
                                    guard.protocol_version = Some(proto.to_string());
                                }
                            }
                            if guard.tools_list_ids.remove(&key) {
                                let has_next =
                                    result.get("nextCursor").is_some_and(|v| !v.is_null() && v != "");
                                if !has_next {
                                    if let Some(tools) = result.get("tools").and_then(Value::as_array) {
                                        return Some(CachedTools {
                                            version: CACHE_VERSION,
                                            server_info: guard.server_info.clone(),
                                            protocol_version: guard
                                                .protocol_version
                                                .clone()
                                                .unwrap_or_else(|| DEFAULT_PROTOCOL_VERSION.to_string()),
                                            tools: tools.clone(),
                                            cached_at_unix: now_unix(),
                                        });
                                    }
                                }
                            }
                            None
                        });
                        if let Some(cached) = to_save {
                            let _ = save_cache(path, &cached);
                        }
                    }
                }
            }
        }
        if write_raw_line(stdout, &line).is_err() {
            break;
        }
    }

    let code = (child.waiter)();
    let _ = child_done_tx.send(());
    code
}

/// Perform the real `initialize` + `notifications/initialized` handshake with a
/// freshly spawned child during a warm-cache lazy transition.
fn handshake_child<W: Write>(
    server_name: &str,
    child_stdin: &mut Box<dyn Write + Send>,
    child_lines_rx: &mpsc::Receiver<String>,
    stdout: &mut W,
    init_params: Value,
    timeout: Duration,
) -> Result<(), String> {
    let init_req = json!({
        "jsonrpc": "2.0",
        "id": INTERNAL_INIT_ID,
        "method": "initialize",
        "params": init_params,
    });
    write_json_line(child_stdin, &init_req)
        .map_err(|_| format!("The tool server {server_name} stopped before it finished starting."))?;

    let deadline = Instant::now() + timeout;
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(format!("The tool server {server_name} did not finish starting in time."));
        };
        match child_lines_rx.recv_timeout(remaining) {
            Ok(line) => {
                if let Ok(msg) = serde_json::from_str::<Value>(&line) {
                    if msg.get("method").is_none()
                        && msg.get("id").and_then(Value::as_str) == Some(INTERNAL_INIT_ID)
                    {
                        if let Some(err) = msg.get("error").filter(|e| !e.is_null()) {
                            let detail = err["message"].as_str().unwrap_or("initialization failed");
                            return Err(format!("The tool server {server_name} refused to start: {detail}"));
                        }
                        break;
                    }
                }
                // Forward any server-initiated notifications emitted during startup.
                let _ = write_raw_line(stdout, &line);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err(format!("The tool server {server_name} did not finish starting in time."));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(format!("The tool server {server_name} stopped before it finished starting."));
            }
        }
    }

    let initialized = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized",
        "params": {},
    });
    write_json_line(child_stdin, &initialized)
        .map_err(|_| format!("The tool server {server_name} stopped before it finished starting."))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_lazy_proxy<R, W, F>(
    server_name: &str,
    command: &str,
    cache_path: &Path,
    handshake_timeout: Duration,
    eof_kill_grace: Duration,
    stdin: R,
    mut stdout: W,
    mut spawner: F,
) -> i32
where
    R: Read + Send + 'static,
    W: Write,
    F: FnMut() -> std::io::Result<SpawnedChild>,
{
    let mut stdin_reader = BufReader::new(stdin);

    // Cold cache: spawn the real server immediately and populate the cache on `tools/list`.
    let Some(cached) = load_cache(cache_path, now_unix()) else {
        let child = match spawner() {
            Ok(child) => child,
            Err(err) => {
                eprintln!("The tool server {server_name} could not be started ({command}): {err}");
                return 1;
            }
        };
        let child_lines_rx = spawn_line_reader(child.stdout);
        return run_passthrough(
            stdin_reader,
            &mut stdout,
            RunningChild {
                stdin: child.stdin,
                lines_rx: child_lines_rx,
                killer: child.killer,
                waiter: child.waiter,
            },
            eof_kill_grace,
            Some(cache_path.to_path_buf()),
        );
    };

    // Warm cache: answer initialize / notifications/initialized / ping / tools/list
    // locally without spawning the child until the first tools/call or non-cached message.
    let mut saved_init_params: Option<Value> = None;
    let mut line = String::new();
    loop {
        line.clear();
        match stdin_reader.read_line(&mut line) {
            Ok(0) | Err(_) => return 0,
            Ok(_) => {}
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.trim().is_empty() {
            continue;
        }
        let parsed = serde_json::from_str::<Value>(trimmed).ok();
        let method = parsed.as_ref().and_then(|v| v.get("method")).and_then(Value::as_str);
        let id = parsed.as_ref().and_then(|v| v.get("id")).filter(|id| !id.is_null());

        match (method, id) {
            (Some("initialize"), Some(id)) => {
                saved_init_params = parsed.as_ref().and_then(|v| v.get("params")).cloned();
                let proto = saved_init_params
                    .as_ref()
                    .and_then(|p| p.get("protocolVersion"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        (!cached.protocol_version.is_empty()).then_some(cached.protocol_version.as_str())
                    })
                    .unwrap_or(DEFAULT_PROTOCOL_VERSION);
                let server_info = cached
                    .server_info
                    .clone()
                    .unwrap_or_else(|| json!({ "name": server_name, "version": "0.0.0" }));
                let resp = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": proto,
                        "capabilities": { "tools": {} },
                        "serverInfo": server_info,
                    }
                });
                if write_json_line(&mut stdout, &resp).is_err() {
                    return 0;
                }
                continue;
            }
            (Some("notifications/initialized"), _) => {
                continue;
            }
            (Some("ping"), Some(id)) => {
                let resp = json!({ "jsonrpc": "2.0", "id": id, "result": {} });
                if write_json_line(&mut stdout, &resp).is_err() {
                    return 0;
                }
                continue;
            }
            (Some("tools/list"), Some(id))
                if parsed
                    .as_ref()
                    .and_then(|v| v.get("params"))
                    .and_then(|p| p.get("cursor"))
                    .is_none_or(Value::is_null) =>
            {
                let resp = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "tools": cached.tools }
                });
                if write_json_line(&mut stdout, &resp).is_err() {
                    return 0;
                }
                continue;
            }
            _ => {}
        }

        // First tools/call or any non-cached request/notification: spawn the real child now.
        let mut child = match spawner() {
            Ok(child) => child,
            Err(err) => {
                if let Some(id) = id {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {
                            "code": -32603,
                            "message": format!("The tool server {server_name} could not be started ({command}): {err}")
                        }
                    });
                    if write_json_line(&mut stdout, &resp).is_err() {
                        return 1;
                    }
                }
                continue;
            }
        };

        let child_lines_rx = spawn_line_reader(child.stdout);
        let init_params = saved_init_params.clone().unwrap_or_else(|| {
            let proto = if cached.protocol_version.is_empty() {
                DEFAULT_PROTOCOL_VERSION
            } else {
                &cached.protocol_version
            };
            json!({
                "protocolVersion": proto,
                "capabilities": {},
                "clientInfo": { "name": "octet", "version": env!("CARGO_PKG_VERSION") }
            })
        });

        if let Err(sentence) = handshake_child(
            server_name,
            &mut child.stdin,
            &child_lines_rx,
            &mut stdout,
            init_params,
            handshake_timeout,
        ) {
            drop(child.stdin);
            (child.killer)();
            let _ = (child.waiter)();
            if let Some(id) = id {
                let resp = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {
                        "code": -32603,
                        "message": sentence
                    }
                });
                if write_json_line(&mut stdout, &resp).is_err() {
                    return 1;
                }
            }
            continue;
        }

        if write_raw_line(&mut child.stdin, trimmed).is_err() {
            drop(child.stdin);
            (child.killer)();
            let code = (child.waiter)();
            if let Some(id) = id {
                let resp = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {
                        "code": -32603,
                        "message": format!("The tool server {server_name} stopped before handling the request.")
                    }
                });
                let _ = write_json_line(&mut stdout, &resp);
            }
            return code;
        }

        return run_passthrough(
            stdin_reader,
            &mut stdout,
            RunningChild {
                stdin: child.stdin,
                lines_rx: child_lines_rx,
                killer: child.killer,
                waiter: child.waiter,
            },
            eof_kill_grace,
            None,
        );
    }
}

fn launch_direct(name: &str, command: &str, args: &[String], env: &BTreeMap<String, String>) -> i32 {
    let mut cmd = std::process::Command::new(octet_backend::mcp::program(command));
    cmd.args(args);
    for secret in octet_backend::mcp::octets_secrets() {
        cmd.env_remove(secret);
    }
    cmd.envs(env);
    // (The reason below is the system's own: it never holds a value.)
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = cmd.exec();
        eprintln!("The tool server {name} could not be started ({command}): {err}");
        1
    }
    #[cfg(not(unix))]
    {
        // No console window of its own: the vendor's program may have
        // started this launcher without one, and a console program started
        // from there would open a window. The server talks through the
        // input and output it is handed (the vendor program's pipes), which
        // need no console, and ends with this process (below).
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(err) => {
                eprintln!("The tool server {name} could not be started ({command}): {err}");
                return 1;
            }
        };
        #[cfg(windows)]
        octet_core::proc::end_with_this_process(&child);
        match child.wait() {
            Ok(status) => status.code().unwrap_or(1),
            Err(_) => 1,
        }
    }
}

/// `octet __mcp-run`: start one of the user's tool servers for a vendor's
/// program, which only ever sees this command. The entry (and with it any
/// secret in its `env`) is read from its file here, so that no value of it
/// is on a command line or in a vendor's settings.
///
/// By default (`eager == false` and `OCTET_MCP_LAZY != "0"`), runs a thin
/// JSON-RPC proxy that caches `tools/list` on disk and defers spawning the
/// real child until the first `tools/call` (or other non-cached message).
/// With `eager == true` or `OCTET_MCP_LAZY=0`, launches the server directly.
pub fn launch(paths: &Paths, source: &str, project: Option<&Path>, name: &str) -> i32 {
    let (command, args, env, eager) =
        match to_launch(paths, source, project, name, &octet_backend::mcp::from_env) {
            Ok(found) => found,
            Err(sentence) => {
                eprintln!("{sentence}");
                return 1;
            }
        };
    let env_override = std::env::var("OCTET_MCP_LAZY").ok();
    if !use_lazy_proxy(eager, env_override.as_deref()) {
        return launch_direct(name, &command, &args, &env);
    }
    let key = cache_key(source, name, &command, &args, &env);
    let path = cache_file(paths, &key);
    run_lazy_proxy(
        name,
        &command,
        &path,
        HANDSHAKE_TIMEOUT,
        EOF_KILL_GRACE,
        std::io::stdin(),
        std::io::stdout(),
        || spawn_real_child(&command, &args, &env),
    )
}

#[cfg(test)]
mod launcher_tests {
    use super::*;

    fn scratch(name: &str) -> (Paths, PathBuf) {
        let root = std::env::temp_dir().join(format!("octet-launch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(root.join("home")).unwrap();
        (Paths::at(root.join("home")), project)
    }

    #[test]
    fn the_launcher_reads_the_one_entry_it_is_told_to_start() {
        let (paths, project) = scratch("find");
        let lookup = |name: &str| (name == "TOKEN").then(|| "s3cret".to_string());
        std::fs::write(
            paths.mcp_file(),
            r#"{ "mcpServers": {
                "notes": { "command": "run-${TOKEN:-x}", "args": ["--key", "${TOKEN}"], "env": { "K": "v-${TOKEN}" } },
                "needy": { "command": "run", "env": { "K": "${NOT_SET_ANYWHERE}" } },
                "docs": { "type": "http", "url": "https://example.com/mcp" } } }"#,
        )
        .unwrap();
        std::fs::write(
            project.join(".mcp.json"),
            r#"{ "mcpServers": { "notes": { "command": "the-projects", "env": { "K": "hidden-value" } } } }"#,
        )
        .unwrap();

        let mine = to_launch(&paths, "user", None, "notes", &lookup).unwrap();
        assert_eq!(mine.0, "run-s3cret");
        assert_eq!(mine.1, ["--key", "s3cret"]);
        assert_eq!(mine.2, [("K".to_string(), "v-s3cret".to_string())].into());
        // The project's entry of the same name is another one: each list is asked by name.
        let theirs = to_launch(&paths, "project", Some(&project), "notes", &lookup).unwrap();
        assert_eq!(theirs.0, "the-projects");

        let said = |source: &str, project: Option<&Path>, name: &str| {
            to_launch(&paths, source, project, name, &lookup).unwrap_err()
        };
        assert_eq!(said("user", None, "gone"), "You have no tool server called gone any more.");
        assert_eq!(
            said("project", Some(&project), "gone"),
            "This project has no tool server called gone any more."
        );
        assert_eq!(said("user", None, "docs"), "The tool server docs is a web address, not a program.");
        assert_eq!(
            said("user", None, "needy"),
            "The tool server needy was not started: its entry uses ${NOT_SET_ANYWHERE}, and \
             NOT_SET_ANYWHERE is not set on this computer."
        );
        assert!(said("project", None, "notes").contains("which project"));
        assert!(said("elsewhere", None, "notes").contains("does not know a list"));
        for sentence in [said("project", None, "notes"), said("user", None, "needy")] {
            assert!(!sentence.contains("hidden-value") && !sentence.contains("s3cret"), "{sentence}");
        }
    }

    // ─── In-process pipe harness for testing the lazy JSON-RPC proxy ───

    struct PipeWriter(mpsc::Sender<Vec<u8>>);

    impl Write for PipeWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0
                .send(buf.to_vec())
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "pipe closed"))?;
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct PipeReader {
        rx: mpsc::Receiver<Vec<u8>>,
        buf: Vec<u8>,
        pos: usize,
    }

    impl Read for PipeReader {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            while self.pos >= self.buf.len() {
                match self.rx.recv() {
                    Ok(chunk) => {
                        self.buf = chunk;
                        self.pos = 0;
                    }
                    Err(_) => return Ok(0),
                }
            }
            let n = (self.buf.len() - self.pos).min(out.len());
            out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    fn pipe() -> (PipeWriter, PipeReader) {
        let (tx, rx) = mpsc::channel();
        (PipeWriter(tx), PipeReader { rx, buf: Vec::new(), pos: 0 })
    }

    /// Spawn a fake in-process MCP server that logs a line to `marker_file` on
    /// startup, records received JSON-RPC messages, and answers `initialize`,
    /// `tools/list`, and `tools/call`.
    fn spawn_fake_mcp_server(
        marker_file: PathBuf,
        received: Arc<Mutex<Vec<Value>>>,
        exit_code: i32,
    ) -> std::io::Result<SpawnedChild> {
        use std::fs::OpenOptions;
        let mut f = OpenOptions::new().create(true).append(true).open(&marker_file)?;
        writeln!(f, "started")?;

        let (to_child_tx, to_child_rx) = pipe();
        let (mut from_child_tx, from_child_rx) = pipe();

        let handle = std::thread::spawn(move || {
            let mut reader = BufReader::new(to_child_rx);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else { continue };
                        received.lock().unwrap().push(msg.clone());
                        let method = msg.get("method").and_then(Value::as_str);
                        let id = msg.get("id");
                        let reply = match (method, id) {
                            (Some("initialize"), Some(id)) => Some(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "protocolVersion": "2025-06-18",
                                    "capabilities": { "tools": {} },
                                    "serverInfo": { "name": "fake-mcp", "version": "1.2.3" }
                                }
                            })),
                            (Some("tools/list"), Some(id)) => Some(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "tools": [{
                                        "name": "greet",
                                        "description": "Say hello",
                                        "inputSchema": {
                                            "type": "object",
                                            "properties": { "who": { "type": "string" } }
                                        }
                                    }]
                                }
                            })),
                            (Some("tools/call"), Some(id)) => {
                                let who = msg["params"]["arguments"]["who"].as_str().unwrap_or("world");
                                Some(json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": {
                                        "content": [{ "type": "text", "text": format!("hello, {who}!") }],
                                        "isError": false
                                    }
                                }))
                            }
                            _ => None,
                        };
                        if let Some(reply) = reply {
                            if write_json_line(&mut from_child_tx, &reply).is_err() {
                                break;
                            }
                        }
                    }
                }
            }
            drop(from_child_tx);
            exit_code
        });

        Ok(SpawnedChild {
            stdin: Box::new(to_child_tx),
            stdout: Box::new(from_child_rx),
            killer: Box::new(|| {}),
            waiter: Box::new(move || handle.join().unwrap_or(1)),
        })
    }

    fn parse_lines(bytes: &[u8]) -> Vec<Value> {
        String::from_utf8_lossy(bytes)
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect()
    }

    #[test]
    fn cache_key_secrecy_and_invalidation() {
        let (paths, _) = scratch("secrecy");
        let env: BTreeMap<String, String> = [
            ("SECRET_API_KEY".to_string(), "super-s3cret-token-999".to_string()),
            ("OTHER_SECRET".to_string(), "hidden-password-xyz".to_string()),
        ]
        .into();
        let args = vec!["--stdio".to_string()];
        let key1 = cache_key("user", "notes", "npx", &args, &env);

        // Changing a secret value or env key invalidates the cache key.
        let mut env_changed_val = env.clone();
        env_changed_val.insert("SECRET_API_KEY".to_string(), "rotated-token-000".to_string());
        assert_ne!(key1, cache_key("user", "notes", "npx", &args, &env_changed_val));

        let mut env_changed_key = env.clone();
        env_changed_key.insert("EXTRA_KEY".to_string(), "".to_string());
        assert_ne!(key1, cache_key("user", "notes", "npx", &args, &env_changed_key));

        // Run a cold pass so the cache file is written to <home>/mcp-cache/<hash>.json.
        let cache_path = cache_file(&paths, &key1);
        let marker = paths.root().join("marker.txt");
        let received = Arc::new(Mutex::new(Vec::new()));
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1.0"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
            "\n",
        );
        let mut output = Vec::new();
        let code = run_lazy_proxy(
            "notes",
            "npx",
            &cache_path,
            Duration::from_secs(5),
            Duration::from_millis(200),
            std::io::Cursor::new(input.as_bytes().to_vec()),
            &mut output,
            || spawn_fake_mcp_server(marker.clone(), Arc::clone(&received), 0),
        );
        assert_eq!(code, 0);
        assert!(cache_path.is_file(), "cache file should be created under mcp-cache/");

        let raw = std::fs::read_to_string(&cache_path).unwrap();
        assert!(raw.contains("\"greet\""), "cache file should contain tool definitions: {raw}");
        for forbidden in ["SECRET_API_KEY", "super-s3cret-token-999", "OTHER_SECRET", "hidden-password-xyz"] {
            assert!(!raw.contains(forbidden), "cache file must never contain {forbidden}: {raw}");
        }
    }

    #[test]
    fn cold_then_warm_lazy_startup_and_transparent_tool_call() {
        let (paths, _) = scratch("cold-warm");
        let key = cache_key("user", "notes", "fake-mcp", &[], &BTreeMap::new());
        let cache_path = cache_file(&paths, &key);
        let marker = paths.root().join("starts.log");
        let starts = Arc::new(AtomicU64::new(0));

        // 1) Cold cache: spawns child once, populates cache on tools/list, exits 0.
        let received1 = Arc::new(Mutex::new(Vec::new()));
        let cold_input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"client","version":"1.0"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
            "\n",
        );
        let mut cold_out = Vec::new();
        let code = run_lazy_proxy(
            "notes",
            "fake-mcp",
            &cache_path,
            Duration::from_secs(5),
            Duration::from_millis(200),
            std::io::Cursor::new(cold_input.as_bytes().to_vec()),
            &mut cold_out,
            || {
                starts.fetch_add(1, Ordering::SeqCst);
                spawn_fake_mcp_server(marker.clone(), Arc::clone(&received1), 0)
            },
        );
        assert_eq!(code, 0);
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        assert_eq!(std::fs::read_to_string(&marker).unwrap().lines().count(), 1);
        let cold_msgs = parse_lines(&cold_out);
        assert_eq!(cold_msgs.len(), 2);
        assert_eq!(cold_msgs[1]["result"]["tools"][0]["name"], "greet");

        // 2) Warm cache (no tools/call): serves initialize, ping, tools/list, exits 0 with ZERO child spawns.
        let warm_no_call_input = concat!(
            r#"{"jsonrpc":"2.0","id":10,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"client","version":"2.0"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":11,"method":"ping"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":12,"method":"tools/list","params":{}}"#,
            "\n",
        );
        let mut warm_no_call_out = Vec::new();
        let code = run_lazy_proxy(
            "notes",
            "fake-mcp",
            &cache_path,
            Duration::from_secs(5),
            Duration::from_millis(200),
            std::io::Cursor::new(warm_no_call_input.as_bytes().to_vec()),
            &mut warm_no_call_out,
            || {
                starts.fetch_add(1, Ordering::SeqCst);
                panic!("spawner must not be invoked on warm cache without tools/call");
            },
        );
        assert_eq!(code, 0);
        assert_eq!(starts.load(Ordering::SeqCst), 1, "still only 1 spawn total");
        assert_eq!(std::fs::read_to_string(&marker).unwrap().lines().count(), 1);
        let msgs = parse_lines(&warm_no_call_out);
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0]["id"], 10);
        assert_eq!(msgs[0]["result"]["protocolVersion"], "2025-11-25");
        assert_eq!(msgs[0]["result"]["serverInfo"]["name"], "fake-mcp");
        assert_eq!(msgs[1]["id"], 11);
        assert_eq!(msgs[1]["result"], json!({}));
        assert_eq!(msgs[2]["id"], 12);
        assert_eq!(msgs[2]["result"]["tools"][0]["name"], "greet");

        // 3) Warm cache WITH tools/call: serves tools/list from cache, then spawns child on
        //    tools/call, performs real handshake with original client params, forwards tools/call.
        let received3 = Arc::new(Mutex::new(Vec::new()));
        let warm_call_input = concat!(
            r#"{"jsonrpc":"2.0","id":20,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{"roots":{}},"clientInfo":{"name":"client","version":"3.0"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":21,"method":"tools/list","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"greet","arguments":{"who":"Octet"}}}"#,
            "\n",
        );
        let mut warm_call_out = Vec::new();
        let code = run_lazy_proxy(
            "notes",
            "fake-mcp",
            &cache_path,
            Duration::from_secs(5),
            Duration::from_millis(200),
            std::io::Cursor::new(warm_call_input.as_bytes().to_vec()),
            &mut warm_call_out,
            || {
                starts.fetch_add(1, Ordering::SeqCst);
                spawn_fake_mcp_server(marker.clone(), Arc::clone(&received3), 0)
            },
        );
        assert_eq!(code, 0);
        assert_eq!(starts.load(Ordering::SeqCst), 2, "child spawned once on tools/call");
        assert_eq!(std::fs::read_to_string(&marker).unwrap().lines().count(), 2);

        let msgs = parse_lines(&warm_call_out);
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0]["id"], 20);
        assert_eq!(msgs[1]["id"], 21);
        assert_eq!(msgs[1]["result"]["tools"][0]["name"], "greet");
        assert_eq!(msgs[2]["id"], 22);
        assert_eq!(msgs[2]["result"]["content"][0]["text"], "hello, Octet!");

        // Verify the real child received initialize (with client's original params),
        // notifications/initialized, and tools/call — and did NOT receive tools/list!
        let seen = received3.lock().unwrap();
        let methods: Vec<&str> = seen.iter().filter_map(|v| v["method"].as_str()).collect();
        assert_eq!(methods, vec!["initialize", "notifications/initialized", "tools/call"]);
        assert_eq!(seen[0]["params"]["clientInfo"]["version"], "3.0");
        assert_eq!(seen[0]["params"]["capabilities"], json!({"roots": {}}));
    }

    #[test]
    fn warm_cache_spawn_failure_returns_jsonrpc_error() {
        let (paths, _) = scratch("spawn-fail");
        let cache_path = cache_file(&paths, "failkey");
        save_cache(
            &cache_path,
            &CachedTools {
                version: CACHE_VERSION,
                server_info: Some(json!({ "name": "broken", "version": "1.0" })),
                protocol_version: DEFAULT_PROTOCOL_VERSION.to_string(),
                tools: vec![json!({ "name": "ping_tool", "inputSchema": { "type": "object" } })],
                cached_at_unix: now_unix(),
            },
        )
        .unwrap();

        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"ping_tool","arguments":{}}}"#,
            "\n",
        );
        let mut out = Vec::new();
        let code = run_lazy_proxy(
            "broken",
            "missing-binary",
            &cache_path,
            Duration::from_secs(5),
            Duration::from_millis(200),
            std::io::Cursor::new(input.as_bytes().to_vec()),
            &mut out,
            || Err(std::io::Error::new(std::io::ErrorKind::NotFound, "program not found")),
        );
        assert_eq!(code, 0);
        let msgs = parse_lines(&out);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[1]["id"], 2);
        assert_eq!(msgs[1]["error"]["code"], -32603);
        let msg = msgs[1]["error"]["message"].as_str().unwrap();
        assert!(msg.contains("broken") && msg.contains("could not be started"), "{msg}");
    }

    #[test]
    fn expired_cache_is_treated_as_cold() {
        let (paths, _) = scratch("expired");
        let cache_path = cache_file(&paths, "stalekey");
        let stale_ts = now_unix().saturating_sub(CACHE_TTL_SECS + 10);
        save_cache(
            &cache_path,
            &CachedTools {
                version: CACHE_VERSION,
                server_info: None,
                protocol_version: DEFAULT_PROTOCOL_VERSION.to_string(),
                tools: vec![],
                cached_at_unix: stale_ts,
            },
        )
        .unwrap();
        assert!(load_cache(&cache_path, now_unix()).is_none());
    }

    #[test]
    fn eager_opt_out_and_env_override_skip_lazy_proxy() {
        let (paths, _) = scratch("eager-launch");
        std::fs::write(
            paths.mcp_file(),
            r#"{ "mcpServers": {
                "fast": { "command": "run-fast", "eager": true },
                "lazy": { "command": "run-lazy" }
            } }"#,
        )
        .unwrap();
        let none = |_: &str| None;
        let fast = to_launch(&paths, "user", None, "fast", &none).unwrap();
        let lazy = to_launch(&paths, "user", None, "lazy", &none).unwrap();
        assert!(fast.3, "fast should be eager");
        assert!(!lazy.3, "lazy should default to false");

        assert!(!use_lazy_proxy(fast.3, None));
        assert!(!use_lazy_proxy(lazy.3, Some("0")));
        assert!(use_lazy_proxy(lazy.3, None));
        assert!(use_lazy_proxy(lazy.3, Some("1")));
    }
}
