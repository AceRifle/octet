//! `octet mcp …`: the user's own tool servers (Model Context Protocol).
//!
//! (`octet __mcp`, in `mcp.rs`, is Octet's own small tool server and has
//! nothing to do with these.)
//!
//! The servers are written down in `mcp.json` under Octet's home. That file
//! may hold secrets (a token in `--env`, a key in `--header`), so this
//! command writes it itself, through the same library function the app
//! uses; the values never go through the engine.

use std::collections::{BTreeMap, HashMap, HashSet};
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

// ───────────────────────── the on-demand MCP gateway ─────────────────────────

const GATEWAY_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const GATEWAY_CALL_TIMEOUT: Duration = Duration::from_secs(120);
const GATEWAY_PROBE_LIST_ID: &str = "__octet_gw_probe_list_1";

struct GatewayServer {
    name: String,
    command: String,
    args: Vec<String>,
    env: BTreeMap<String, String>,
    cache_path: PathBuf,
}

struct ActiveGatewayChild {
    stdin: Box<dyn Write + Send>,
    lines_rx: mpsc::Receiver<String>,
    killer: Box<dyn FnOnce() + Send>,
    waiter: Box<dyn FnOnce() -> i32 + Send>,
}

fn shutdown_gateway_child(child: ActiveGatewayChild, grace: Duration) {
    let ActiveGatewayChild { stdin, lines_rx: _, killer, waiter } = child;
    drop(stdin);
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let join = std::thread::spawn(move || {
        let _ = waiter();
        let _ = done_tx.send(());
    });
    if done_rx.recv_timeout(grace).is_err() {
        killer();
    }
    let _ = join.join();
}

fn gateway_tools_list(servers: &[GatewayServer]) -> Vec<Value> {
    let search_desc = if servers.is_empty() {
        "Search tools across configured MCP servers (none configured).".to_string()
    } else {
        let names = servers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ");
        format!(
            "Search tools across configured MCP servers ({names}) and inspect their input schemas before \
             calling them via mcp_call. Pass query=\"*\" or a server name to browse."
        )
    };
    vec![
        json!({
            "name": "mcp_search",
            "title": "Search MCP tools",
            "description": search_desc,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Keywords to match against server names, tool names, descriptions, and parameters. Pass \"*\" to list tools."
                    },
                    "server": {
                        "type": "string",
                        "description": "Optional. Restrict search to one configured MCP server by name."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 10,
                        "description": "Optional, 5 when left out (1 to 10). Maximum number of matching tools to return."
                    }
                },
                "required": ["query"],
                "additionalProperties": false
            },
            "annotations": {
                "title": "Search MCP tools",
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "mcp_call",
            "title": "Call an MCP tool",
            "description": "Invoke a tool on one of the configured MCP servers discovered via mcp_search.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "server": {
                        "type": "string",
                        "description": "Name of the configured MCP server (from `mcp_search`)."
                    },
                    "tool": {
                        "type": "string",
                        "description": "Exact name of the tool on that server (from `mcp_search`)."
                    },
                    "arguments": {
                        "type": "object",
                        "description": "Optional JSON object of arguments matching the tool's `inputSchema`."
                    }
                },
                "required": ["server", "tool"],
                "additionalProperties": false
            },
            "annotations": {
                "title": "Call an MCP tool",
                "destructiveHint": false,
                "openWorldHint": true
            }
        }),
    ]
}

fn gateway_error_result(text: impl Into<String>) -> Value {
    json!({ "content": [{ "type": "text", "text": text.into() }], "isError": true })
}

fn gateway_ok_result(text: impl Into<String>) -> Value {
    json!({ "content": [{ "type": "text", "text": text.into() }], "isError": false })
}

fn gateway_configured_names(servers: &[GatewayServer]) -> String {
    if servers.is_empty() {
        "none".to_string()
    } else {
        servers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")
    }
}

/// Spawn a server once on cold cache, run `initialize` + `notifications/initialized` + `tools/list`,
/// persist `CachedTools` atomically, and shut the probe child down cleanly.
fn probe_server_tools<F>(
    srv: &GatewayServer,
    init_params: &Value,
    handshake_timeout: Duration,
    eof_kill_grace: Duration,
    spawner: &mut F,
) -> Result<CachedTools, String>
where
    F: FnMut(&GatewayServer) -> std::io::Result<SpawnedChild>,
{
    let child = spawner(srv).map_err(|err| {
        format!("The tool server {} could not be started ({}): {err}", srv.name, srv.command)
    })?;
    let mut active = ActiveGatewayChild {
        stdin: child.stdin,
        lines_rx: spawn_line_reader(child.stdout),
        killer: child.killer,
        waiter: child.waiter,
    };

    let outcome = (|| -> Result<CachedTools, String> {
        let init_req = json!({
            "jsonrpc": "2.0",
            "id": INTERNAL_INIT_ID,
            "method": "initialize",
            "params": init_params,
        });
        write_json_line(&mut active.stdin, &init_req)
            .map_err(|_| format!("The tool server {} stopped before it finished starting.", srv.name))?;

        let deadline = Instant::now() + handshake_timeout;
        let mut server_info = None;
        let mut protocol_version = DEFAULT_PROTOCOL_VERSION.to_string();
        loop {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Err(format!("The tool server {} did not finish starting in time.", srv.name));
            };
            match active.lines_rx.recv_timeout(remaining) {
                Ok(line) => {
                    if let Ok(msg) = serde_json::from_str::<Value>(&line) {
                        if msg.get("method").is_none()
                            && msg.get("id").and_then(Value::as_str) == Some(INTERNAL_INIT_ID)
                        {
                            if let Some(err) = msg.get("error").filter(|e| !e.is_null()) {
                                let detail = err["message"].as_str().unwrap_or("initialization failed");
                                return Err(format!(
                                    "The tool server {} refused to start: {detail}",
                                    srv.name
                                ));
                            }
                            if let Some(res) = msg.get("result") {
                                if let Some(info) = res.get("serverInfo") {
                                    server_info = Some(info.clone());
                                }
                                if let Some(proto) = res.get("protocolVersion").and_then(Value::as_str) {
                                    if !proto.is_empty() {
                                        protocol_version = proto.to_string();
                                    }
                                }
                            }
                            break;
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(format!("The tool server {} did not finish starting in time.", srv.name));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(format!("The tool server {} stopped before it finished starting.", srv.name));
                }
            }
        }

        write_json_line(
            &mut active.stdin,
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} }),
        )
        .map_err(|_| format!("The tool server {} stopped before listing tools.", srv.name))?;

        write_json_line(
            &mut active.stdin,
            &json!({ "jsonrpc": "2.0", "id": GATEWAY_PROBE_LIST_ID, "method": "tools/list", "params": {} }),
        )
        .map_err(|_| format!("The tool server {} stopped before listing tools.", srv.name))?;

        let list_deadline = Instant::now() + handshake_timeout;
        let tools = loop {
            let Some(remaining) = list_deadline.checked_duration_since(Instant::now()) else {
                return Err(format!("The tool server {} did not list its tools in time.", srv.name));
            };
            match active.lines_rx.recv_timeout(remaining) {
                Ok(line) => {
                    if let Ok(msg) = serde_json::from_str::<Value>(&line) {
                        if msg.get("method").is_none()
                            && msg.get("id").and_then(Value::as_str) == Some(GATEWAY_PROBE_LIST_ID)
                        {
                            if let Some(err) = msg.get("error").filter(|e| !e.is_null()) {
                                let detail = err["message"].as_str().unwrap_or("tools/list failed");
                                return Err(format!(
                                    "The tool server {} failed to list tools: {detail}",
                                    srv.name
                                ));
                            }
                            let tools = msg["result"]["tools"].as_array().cloned().unwrap_or_default();
                            break tools;
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(format!("The tool server {} did not list its tools in time.", srv.name));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(format!("The tool server {} stopped before listing tools.", srv.name));
                }
            }
        };

        let cached = CachedTools {
            version: CACHE_VERSION,
            server_info,
            protocol_version,
            tools,
            cached_at_unix: now_unix(),
        };
        let _ = save_cache(&srv.cache_path, &cached);
        Ok(cached)
    })();

    shutdown_gateway_child(active, eof_kill_grace);
    outcome
}

fn search_gateway_tools(candidates: &[(String, Value)], query: &str, limit: usize) -> Vec<Value> {
    let limit = limit.clamp(1, 10);
    let trimmed = query.trim().to_ascii_lowercase();
    let tokens: Vec<String> = trimmed
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    let project = |server: &str, tool: &Value| {
        json!({
            "server": server,
            "tool": tool["name"],
            "description": tool["description"],
            "inputSchema": tool["inputSchema"],
        })
    };

    if trimmed.is_empty() || trimmed == "*" || tokens.is_empty() {
        return candidates.iter().take(limit).map(|(srv, t)| project(srv, t)).collect();
    }

    let mut scored: Vec<(u32, bool, usize, &str, &Value)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(idx, (server, tool))| {
            let srv_lower = server.to_ascii_lowercase();
            let name = tool["name"].as_str().unwrap_or_default().to_ascii_lowercase();
            let desc = tool["description"].as_str().unwrap_or_default().to_ascii_lowercase();
            let segments: Vec<&str> = name.split(['_', '-']).filter(|s| !s.is_empty()).collect();
            let props: Vec<String> = tool["inputSchema"]["properties"]
                .as_object()
                .map(|m| m.keys().map(|k| k.to_ascii_lowercase()).collect())
                .unwrap_or_default();

            let mut score = 0u32;
            let mut matched_name_or_param = false;
            if name == trimmed
                || format!("{srv_lower}:{name}") == trimmed
                || format!("{srv_lower}__{name}") == trimmed
            {
                score += 100;
                matched_name_or_param = true;
            } else if name.contains(&trimmed) {
                score += 40;
                matched_name_or_param = true;
            }
            for token in &tokens {
                if srv_lower == *token {
                    score += 30;
                    matched_name_or_param = true;
                } else if srv_lower.contains(token.as_str()) {
                    score += 12;
                    matched_name_or_param = true;
                }
                if segments.iter().any(|seg| seg == token) {
                    score += 25;
                    matched_name_or_param = true;
                } else if name.contains(token.as_str()) {
                    score += 15;
                    matched_name_or_param = true;
                }
                if props.iter().any(|p| p.contains(token.as_str())) {
                    score += 8;
                    matched_name_or_param = true;
                }
                if desc.contains(token.as_str()) {
                    score += 5;
                }
            }
            (score > 0).then_some((score, matched_name_or_param, idx, server.as_str(), tool))
        })
        .collect();

    if scored.iter().any(|(_, strong, _, _, _)| *strong) {
        scored.retain(|(_, strong, _, _, _)| *strong);
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
    scored.into_iter().take(limit).map(|(_, _, _, srv, tool)| project(srv, tool)).collect()
}

#[allow(clippy::too_many_arguments)]
fn run_gateway<R, W, F>(
    servers: &[GatewayServer],
    handshake_timeout: Duration,
    call_timeout: Duration,
    eof_kill_grace: Duration,
    stdin: R,
    mut stdout: W,
    mut spawner: F,
) -> i32
where
    R: Read,
    W: Write,
    F: FnMut(&GatewayServer) -> std::io::Result<SpawnedChild>,
{
    let mut stdin_reader = BufReader::new(stdin);
    let mut active: HashMap<String, ActiveGatewayChild> = HashMap::new();
    let mut saved_init_params: Option<Value> = None;
    let mut next_req_id: u64 = 1;
    let mut line = String::new();

    loop {
        line.clear();
        match stdin_reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else { continue };
        let Some(method) = msg.get("method").and_then(Value::as_str) else { continue };
        let id = msg.get("id").filter(|id| !id.is_null()).cloned();
        let Some(id) = id else {
            // Notifications (e.g. notifications/initialized) require no reply.
            continue;
        };

        let init_params_for_child = || {
            saved_init_params.clone().unwrap_or_else(|| {
                json!({
                    "protocolVersion": DEFAULT_PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": { "name": "octet", "version": octet_core::VERSION }
                })
            })
        };

        let reply = match method {
            "initialize" => {
                saved_init_params = msg.get("params").cloned();
                let wanted = msg["params"]["protocolVersion"].as_str().unwrap_or_default();
                let version = GATEWAY_VERSIONS.iter().find(|v| **v == wanted).unwrap_or(&GATEWAY_VERSIONS[0]);
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": version,
                        "capabilities": { "tools": {} },
                        "serverInfo": {
                            "name": octet_backend::MCP_GATEWAY_SERVER,
                            "title": "Octet MCP Gateway",
                            "version": octet_core::VERSION,
                        }
                    }
                })
            }
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": gateway_tools_list(servers) }
            }),
            "tools/call" => {
                let params = &msg["params"];
                let tool_name = params["name"].as_str().unwrap_or_default();
                let args = &params["arguments"];
                let result = match tool_name {
                    "mcp_search" => {
                        let query = args["query"].as_str().unwrap_or("");
                        let limit = args["limit"].as_u64().unwrap_or(5).clamp(1, 10) as usize;
                        let filter_server = args["server"].as_str().map(str::trim).filter(|s| !s.is_empty());

                        let targets: Vec<&GatewayServer> = match filter_server {
                            Some(wanted) => {
                                let matched: Vec<&GatewayServer> =
                                    servers.iter().filter(|s| s.name.eq_ignore_ascii_case(wanted)).collect();
                                if matched.is_empty() {
                                    let text = format!(
                                        "Unknown MCP server `{wanted}`. Configured servers: {}.",
                                        gateway_configured_names(servers)
                                    );
                                    if write_json_line(
                                        &mut stdout,
                                        &json!({ "jsonrpc": "2.0", "id": id, "result": gateway_error_result(text) }),
                                    )
                                    .is_err()
                                    {
                                        break;
                                    }
                                    continue;
                                }
                                matched
                            }
                            None => servers.iter().collect(),
                        };

                        let child_init = init_params_for_child();
                        let now = now_unix();
                        let mut candidates: Vec<(String, Value)> = Vec::new();
                        let mut warnings: Vec<String> = Vec::new();
                        for srv in &targets {
                            let cached = match load_cache(&srv.cache_path, now) {
                                Some(cached) => Ok(cached),
                                None => probe_server_tools(
                                    srv,
                                    &child_init,
                                    handshake_timeout,
                                    eof_kill_grace,
                                    &mut spawner,
                                ),
                            };
                            match cached {
                                Ok(cached) => {
                                    for tool in cached.tools {
                                        candidates.push((srv.name.clone(), tool));
                                    }
                                }
                                Err(err) => warnings.push(err),
                            }
                        }

                        if candidates.is_empty() && !warnings.is_empty() {
                            gateway_error_result(warnings.join("\n"))
                        } else {
                            let matches = search_gateway_tools(&candidates, query, limit);
                            if matches.is_empty() {
                                let mut text = format!(
                                    "No MCP tools matched `{}`. Configured servers: {}.",
                                    query.trim(),
                                    gateway_configured_names(servers)
                                );
                                if !warnings.is_empty() {
                                    text.push_str("\nWarnings:\n");
                                    text.push_str(&warnings.join("\n"));
                                }
                                gateway_ok_result(text)
                            } else {
                                let mut payload = json!({
                                    "tools": matches,
                                    "total_available": candidates.len(),
                                });
                                if !warnings.is_empty() {
                                    payload["warnings"] = json!(warnings);
                                }
                                let text =
                                    serde_json::to_string(&payload).unwrap_or_else(|_| payload.to_string());
                                gateway_ok_result(text)
                            }
                        }
                    }
                    "mcp_call" => {
                        let server_arg = args["server"].as_str().map(str::trim).filter(|s| !s.is_empty());
                        let tool_arg = args["tool"].as_str().map(str::trim).filter(|s| !s.is_empty());
                        let call_args = match args.get("arguments") {
                            None | Some(Value::Null) => Ok(json!({})),
                            Some(obj @ Value::Object(_)) => Ok(obj.clone()),
                            Some(_) => Err("`arguments` must be a JSON object.".to_string()),
                        };
                        match (server_arg, tool_arg, call_args) {
                            (None, _, _) => gateway_error_result(format!(
                                "Pass the MCP server name as `server`. Configured servers: {}.",
                                gateway_configured_names(servers)
                            )),
                            (_, None, _) => {
                                gateway_error_result("Pass the tool name on that server as `tool`.")
                            }
                            (_, _, Err(err)) => gateway_error_result(err),
                            (Some(server_name), Some(inner_tool), Ok(inner_args)) => {
                                let Some(srv) =
                                    servers.iter().find(|s| s.name.eq_ignore_ascii_case(server_name))
                                else {
                                    let text = format!(
                                        "Unknown MCP server `{server_name}`. Configured servers: {}.",
                                        gateway_configured_names(servers)
                                    );
                                    if write_json_line(
                                        &mut stdout,
                                        &json!({ "jsonrpc": "2.0", "id": id, "result": gateway_error_result(text) }),
                                    )
                                    .is_err()
                                    {
                                        break;
                                    }
                                    continue;
                                };

                                let key = srv.name.to_ascii_lowercase();
                                if !active.contains_key(&key) {
                                    match spawner(srv) {
                                        Ok(spawned) => {
                                            let mut child = ActiveGatewayChild {
                                                stdin: spawned.stdin,
                                                lines_rx: spawn_line_reader(spawned.stdout),
                                                killer: spawned.killer,
                                                waiter: spawned.waiter,
                                            };
                                            let mut sink = std::io::sink();
                                            match handshake_child(
                                                &srv.name,
                                                &mut child.stdin,
                                                &child.lines_rx,
                                                &mut sink,
                                                init_params_for_child(),
                                                handshake_timeout,
                                            ) {
                                                Ok(()) => {
                                                    active.insert(key.clone(), child);
                                                }
                                                Err(sentence) => {
                                                    shutdown_gateway_child(child, eof_kill_grace);
                                                    if write_json_line(
                                                        &mut stdout,
                                                        &json!({ "jsonrpc": "2.0", "id": id, "result": gateway_error_result(sentence) }),
                                                    )
                                                    .is_err()
                                                    {
                                                        break;
                                                    }
                                                    continue;
                                                }
                                            }
                                        }
                                        Err(err) => {
                                            let text = format!(
                                                "The tool server {} could not be started ({}): {err}",
                                                srv.name, srv.command
                                            );
                                            if write_json_line(
                                                &mut stdout,
                                                &json!({ "jsonrpc": "2.0", "id": id, "result": gateway_error_result(text) }),
                                            )
                                            .is_err()
                                            {
                                                break;
                                            }
                                            continue;
                                        }
                                    }
                                }

                                let req_id = format!("__octet_gw_{next_req_id}");
                                next_req_id += 1;
                                let req = json!({
                                    "jsonrpc": "2.0",
                                    "id": req_id,
                                    "method": "tools/call",
                                    "params": {
                                        "name": inner_tool,
                                        "arguments": inner_args,
                                    }
                                });

                                let call_outcome = {
                                    let child = active.get_mut(&key).expect("inserted above");
                                    if write_json_line(&mut child.stdin, &req).is_err() {
                                        Err(format!(
                                            "The tool server {} stopped before handling `{inner_tool}`.",
                                            srv.name
                                        ))
                                    } else {
                                        let deadline = Instant::now() + call_timeout;
                                        loop {
                                            let Some(remaining) =
                                                deadline.checked_duration_since(Instant::now())
                                            else {
                                                break Err(format!(
                                                    "The tool server {} did not answer `{inner_tool}` in time.",
                                                    srv.name
                                                ));
                                            };
                                            match child.lines_rx.recv_timeout(remaining) {
                                                Ok(child_line) => {
                                                    let Ok(resp) = serde_json::from_str::<Value>(&child_line)
                                                    else {
                                                        continue;
                                                    };
                                                    if resp.get("method").is_none()
                                                        && resp.get("id").and_then(Value::as_str)
                                                            == Some(req_id.as_str())
                                                    {
                                                        if let Some(err) =
                                                            resp.get("error").filter(|e| !e.is_null())
                                                        {
                                                            let detail = err["message"]
                                                                .as_str()
                                                                .unwrap_or("tool call failed");
                                                            break Ok(gateway_error_result(format!(
                                                                "{}: {detail}",
                                                                srv.name
                                                            )));
                                                        }
                                                        if let Some(res) = resp.get("result") {
                                                            break Ok(res.clone());
                                                        }
                                                        break Ok(gateway_error_result(format!(
                                                            "The tool server {} returned an empty response.",
                                                            srv.name
                                                        )));
                                                    }
                                                }
                                                Err(mpsc::RecvTimeoutError::Timeout) => {
                                                    break Err(format!(
                                                        "The tool server {} did not answer `{inner_tool}` in time.",
                                                        srv.name
                                                    ));
                                                }
                                                Err(mpsc::RecvTimeoutError::Disconnected) => {
                                                    break Err(format!(
                                                        "The tool server {} stopped while running `{inner_tool}`.",
                                                        srv.name
                                                    ));
                                                }
                                            }
                                        }
                                    }
                                };

                                match call_outcome {
                                    Ok(res) => res,
                                    Err(err_text) => {
                                        if let Some(dead) = active.remove(&key) {
                                            shutdown_gateway_child(dead, eof_kill_grace);
                                        }
                                        gateway_error_result(err_text)
                                    }
                                }
                            }
                        }
                    }
                    other => gateway_error_result(format!(
                        "Unknown gateway tool `{other}`. Use `mcp_search` or `mcp_call`."
                    )),
                };
                json!({ "jsonrpc": "2.0", "id": id, "result": result })
            }
            other => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Octet's MCP gateway does not know `{other}`.") }
            }),
        };

        if write_json_line(&mut stdout, &reply).is_err() {
            break;
        }
    }

    for (_, child) in active.drain() {
        shutdown_gateway_child(child, eof_kill_grace);
    }
    0
}

/// `octet __mcp-gateway`: single on-demand stdio MCP server (`octet-mcp`)
/// multiplexing non-eager user/project stdio tool servers behind `mcp_search`
/// (cache-first, zero secrets) and `mcp_call` (lazy per-server spawn).
pub fn gateway(paths: &Paths, project: Option<&Path>, specs: &[String]) -> i32 {
    let mut servers = Vec::new();
    let mut seen = HashSet::new();
    for spec in specs {
        let Some((source, name)) =
            spec.split_once(':').filter(|(src, name)| !src.is_empty() && !name.is_empty())
        else {
            eprintln!("Skipping malformed gateway server spec `{spec}`.");
            continue;
        };
        if !seen.insert(name.to_ascii_lowercase()) {
            continue;
        }
        match to_launch(paths, source, project, name, &octet_backend::mcp::from_env) {
            Ok((command, args, env, _eager)) => {
                let key = cache_key(source, name, &command, &args, &env);
                let cache_path = cache_file(paths, &key);
                servers.push(GatewayServer { name: name.to_string(), command, args, env, cache_path });
            }
            Err(sentence) => {
                eprintln!("{sentence}");
            }
        }
    }
    run_gateway(
        &servers,
        HANDSHAKE_TIMEOUT,
        GATEWAY_CALL_TIMEOUT,
        EOF_KILL_GRACE,
        std::io::stdin(),
        std::io::stdout(),
        |srv| spawn_real_child(&srv.command, &srv.args, &srv.env),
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

    #[test]
    fn gateway_lists_only_search_and_call_and_serves_warm_cache_without_spawning() {
        let (paths, _) = scratch("gw-warm");
        let env: BTreeMap<String, String> =
            [("GITHUB_SECRET".to_string(), "ghp_super_s3cret_value".to_string())].into();
        let key_notes = cache_key("user", "notes", "fake-notes", &[], &env);
        let cache_notes = cache_file(&paths, &key_notes);
        save_cache(
            &cache_notes,
            &CachedTools {
                version: CACHE_VERSION,
                server_info: Some(json!({ "name": "notes", "version": "1.0" })),
                protocol_version: DEFAULT_PROTOCOL_VERSION.to_string(),
                tools: vec![
                    json!({
                        "name": "create_note",
                        "description": "Save a markdown note",
                        "inputSchema": {
                            "type": "object",
                            "properties": { "title": { "type": "string" }, "body": { "type": "string" } },
                            "required": ["title"]
                        }
                    }),
                    json!({
                        "name": "list_notes",
                        "description": "List saved notes",
                        "inputSchema": { "type": "object", "properties": {} }
                    }),
                ],
                cached_at_unix: now_unix(),
            },
        )
        .unwrap();

        let servers = vec![GatewayServer {
            name: "notes".into(),
            command: "fake-notes".into(),
            args: vec![],
            env,
            cache_path: cache_notes.clone(),
        }];

        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"mcp_search","arguments":{"query":"markdown"}}}"#,
            "\n",
        );
        let mut out = Vec::new();
        let code = run_gateway(
            &servers,
            Duration::from_secs(5),
            Duration::from_secs(5),
            Duration::from_millis(200),
            std::io::Cursor::new(input.as_bytes().to_vec()),
            &mut out,
            |_srv| panic!("warm-cache mcp_search must never spawn any child process"),
        );
        assert_eq!(code, 0);

        let msgs = parse_lines(&out);
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0]["result"]["serverInfo"]["name"], "octet-mcp");

        let tools = msgs[1]["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        assert_eq!(names, vec!["mcp_search", "mcp_call"]);
        assert!(tools[0]["description"].as_str().unwrap().contains("notes"));

        assert_eq!(msgs[2]["result"]["isError"], false);
        let text = msgs[2]["result"]["content"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(text).unwrap();
        assert_eq!(parsed["tools"][0]["server"], "notes");
        assert_eq!(parsed["tools"][0]["tool"], "create_note");
        assert!(parsed["tools"][0]["inputSchema"]["properties"].get("body").is_some());
    }

    #[test]
    fn gateway_cold_search_caches_without_secrets_and_mcp_call_reuses_and_shuts_down_children() {
        let (paths, _) = scratch("gw-cold-call");
        let env: BTreeMap<String, String> =
            [("API_TOKEN".to_string(), "gw-secret-token-xyz".to_string())].into();
        let key = cache_key("user", "notes", "fake-mcp", &[], &env);
        let cache_path = cache_file(&paths, &key);
        let marker = paths.root().join("gw-starts.log");
        let spawns = Arc::new(AtomicU64::new(0));
        let exited = Arc::new(AtomicU64::new(0));

        let servers = vec![GatewayServer {
            name: "notes".into(),
            command: "fake-mcp".into(),
            args: vec![],
            env,
            cache_path: cache_path.clone(),
        }];

        // 1) Cold mcp_search spawns once, writes cache with zero secrets, shuts probe child down.
        // 2) Second mcp_search hits warm cache with ZERO additional spawns.
        // 3) Two mcp_call invocations spawn the server once and reuse it for the second call.
        // 4) Unknown server in mcp_call returns isError: true.
        // 5) On stdin EOF, the live child exits cleanly (exited == spawns).
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"mcp_search","arguments":{"query":"greet"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"mcp_search","arguments":{"query":"*"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"mcp_call","arguments":{"server":"notes","tool":"greet","arguments":{"who":"Alice"}}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"mcp_call","arguments":{"server":"notes","tool":"greet","arguments":{"who":"Bob"}}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"mcp_call","arguments":{"server":"unknown","tool":"greet"}}}"#,
            "\n",
        );

        let received = Arc::new(Mutex::new(Vec::new()));
        let mut out = Vec::new();
        let code = run_gateway(
            &servers,
            Duration::from_secs(5),
            Duration::from_secs(5),
            Duration::from_millis(200),
            std::io::Cursor::new(input.as_bytes().to_vec()),
            &mut out,
            |_srv| {
                spawns.fetch_add(1, Ordering::SeqCst);
                let spawned = spawn_fake_mcp_server(marker.clone(), Arc::clone(&received), 0)?;
                let orig_waiter = spawned.waiter;
                let exited_ref = Arc::clone(&exited);
                Ok(SpawnedChild {
                    stdin: spawned.stdin,
                    stdout: spawned.stdout,
                    killer: spawned.killer,
                    waiter: Box::new(move || {
                        let c = orig_waiter();
                        exited_ref.fetch_add(1, Ordering::SeqCst);
                        c
                    }),
                })
            },
        );
        assert_eq!(code, 0);
        // Exactly 2 spawns total: 1 cold probe for mcp_search (then closed), 1 lazy spawn for mcp_call (reused for 2nd call).
        assert_eq!(spawns.load(Ordering::SeqCst), 2, "expected 1 cold probe + 1 lazy mcp_call spawn");
        assert_eq!(exited.load(Ordering::SeqCst), 2, "all spawned children must terminate on EOF");

        // Cache file exists and contains zero secret values or env keys.
        let raw_cache = std::fs::read_to_string(&cache_path).unwrap();
        assert!(raw_cache.contains("\"greet\""), "{raw_cache}");
        assert!(
            !raw_cache.contains("API_TOKEN") && !raw_cache.contains("gw-secret-token-xyz"),
            "{raw_cache}"
        );

        let msgs = parse_lines(&out);
        assert_eq!(msgs.len(), 6);
        assert_eq!(msgs[1]["result"]["isError"], false);
        assert!(msgs[1]["result"]["content"][0]["text"].as_str().unwrap().contains("greet"));
        assert_eq!(msgs[2]["result"]["isError"], false);
        assert_eq!(msgs[3]["result"]["content"][0]["text"], "hello, Alice!");
        assert_eq!(msgs[4]["result"]["content"][0]["text"], "hello, Bob!");
        assert_eq!(msgs[5]["result"]["isError"], true);
        assert!(msgs[5]["result"]["content"][0]["text"].as_str().unwrap().contains("Unknown MCP server"));
    }
}
