//! Where the user's own tool servers (Model Context Protocol) are written
//! down, and which of them an AI is offered.
//!
//! Two files, both in the shape Claude Code uses for its `.mcp.json`:
//!
//! - the user's: `mcp.json` under Octet's home;
//! - a project's: `.mcp.json` in the project folder.
//!
//! ```json
//! { "mcpServers": {
//!     "github": { "command": "npx", "args": ["-y", "server-github"], "env": { "TOKEN": "…" } },
//!     "docs":   { "type": "http", "url": "https://example.com/mcp", "headers": { "K": "V" } } } }
//! ```
//!
//! A project's entry wins over the user's of the same name. The values of
//! `env` and `headers` are secrets: whoever needs them (the engine, a
//! thread's runner, a window that changes the user's file) reads or writes
//! the files through this module; they never travel through the engine's
//! protocol and are never stored anywhere else.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
pub use octet_backend::mcp::name_problem;
pub use octet_backend::{McpServer, McpSource, McpTransport};
use octet_core::model::McpServerInfo;
use octet_core::paths::Paths;
use serde_json::{json, Map, Value};

/// The file in a project folder that lists the project's tool servers.
pub const PROJECT_FILE: &str = ".mcp.json";
const SERVERS: &str = "mcpServers";

/// Text values of an object; numbers and switches are taken as their text.
fn pairs(value: &Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (key, value) in value.as_object().into_iter().flatten() {
        let value = match value {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            Value::Bool(flag) => flag.to_string(),
            _ => continue,
        };
        out.insert(key.clone(), value);
    }
    out
}

/// One entry of a file, when it is one Octet can pass on: a program
/// (`command`) or a web address (`url`, of type `http`).
fn entry(name: &str, source: McpSource, value: &Value) -> Option<McpServer> {
    if name_problem(name).is_some() {
        return None;
    }
    let kind = value["type"].as_str().unwrap_or_default();
    let (transport, eager) =
        if let Some(command) = value["command"].as_str().filter(|command| !command.trim().is_empty()) {
            if !matches!(kind, "" | "stdio") {
                return None;
            }
            let args = value["args"].as_array().into_iter().flatten();
            let eager = value["eager"].as_bool().unwrap_or(false);
            (
                McpTransport::Stdio {
                    command: command.to_string(),
                    args: args.filter_map(|arg| arg.as_str().map(str::to_string)).collect(),
                    env: pairs(&value["env"]),
                },
                eager,
            )
        } else {
            let url = value["url"].as_str().filter(|url| !url.trim().is_empty())?;
            // (The older `sse` kind is not passed on.)
            if !matches!(kind, "" | "http" | "streamable-http" | "streamable_http") {
                return None;
            }
            (McpTransport::Http { url: url.to_string(), headers: pairs(&value["headers"]) }, false)
        };
    Some(McpServer { name: name.to_string(), source, transport, eager })
}

fn read(file: &Path, source: McpSource) -> Vec<McpServer> {
    let Some(text) = std::fs::read(file).ok() else { return Vec::new() };
    let Ok(value) = serde_json::from_slice::<Value>(&text) else { return Vec::new() };
    value[SERVERS]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, value)| entry(name, source, value))
        .collect()
}

/// Every tool server written down: the user's and, with a project folder,
/// that project's, by name. A project's entry wins over the user's of the
/// same name. A file that is missing or unreadable simply lists nothing.
pub fn load(paths: &Paths, project_dir: Option<&Path>) -> Vec<McpServer> {
    let mut found: BTreeMap<String, McpServer> = BTreeMap::new();
    for server in read(&paths.mcp_file(), McpSource::User) {
        found.insert(server.name.to_lowercase(), server);
    }
    if let Some(project) = project_dir {
        for server in read(&project.join(PROJECT_FILE), McpSource::Project) {
            found.insert(server.name.to_lowercase(), server);
        }
    }
    found.into_values().collect()
}

/// The one entry called `name` in the one file `source` names: the user's
/// list, or the `.mcp.json` of `project_dir`. (For Octet's launcher, which
/// is told exactly which entry to start.)
pub fn find(paths: &Paths, source: McpSource, project_dir: Option<&Path>, name: &str) -> Option<McpServer> {
    let file = match source {
        McpSource::User => paths.mcp_file(),
        McpSource::Project => project_dir?.join(PROJECT_FILE),
    };
    read(&file, source).into_iter().find(|server| server.name.eq_ignore_ascii_case(name))
}

/// Whether `name` is among the switched-off names, whatever its letters'
/// case (names are told apart without regard to case everywhere).
fn switched_off(disabled: &BTreeSet<String>, name: &str) -> bool {
    disabled.iter().any(|off| off.eq_ignore_ascii_case(name))
}

/// Whether the user has allowed this project's tool servers. Both sides
/// are compared as the system names the folders.
pub fn is_trusted(trusted: &BTreeSet<PathBuf>, project_dir: &Path) -> bool {
    if trusted.is_empty() {
        return false;
    }
    let real = |dir: &Path| dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let wanted = real(project_dir);
    trusted.iter().any(|dir| dir == project_dir || real(dir) == wanted)
}

/// A project's server waits for the user's yes; the user's own never does.
fn needs_trust(server: &McpServer, trusted: bool) -> bool {
    server.source == McpSource::Project && !trusted
}

/// The tool servers as a window lists them. Nothing secret is in it.
pub fn list(
    paths: &Paths,
    project_dir: Option<&Path>,
    disabled: &BTreeSet<String>,
    trusted: bool,
) -> Vec<McpServerInfo> {
    load(paths, project_dir)
        .into_iter()
        .map(|server| McpServerInfo {
            source: server.source.as_str().to_string(),
            kind: server.kind().to_string(),
            summary: server.summary(),
            env_keys: server.keys(),
            enabled: !switched_off(disabled, &server.name),
            needs_trust: needs_trust(&server, trusted),
            eager: server.eager,
            name: server.name,
        })
        .collect()
}

/// The tool servers an AI working in `project_dir` is offered: those that
/// are switched on and, for the project's own, allowed.
pub fn offered(
    paths: &Paths,
    project_dir: Option<&Path>,
    disabled: &BTreeSet<String>,
    trusted: bool,
) -> Vec<McpServer> {
    load(paths, project_dir)
        .into_iter()
        .filter(|server| !switched_off(disabled, &server.name) && !needs_trust(server, trusted))
        .collect()
}

// ───────────────────────── the user's file ─────────────────────────

/// The user's file as it is, so that whatever Octet does not know in it is
/// kept. A file that cannot be understood is not written over.
fn user_file(paths: &Paths) -> Result<Map<String, Value>> {
    let file = paths.mcp_file();
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(err) => bail!("Octet cannot read {}: {err}", file.display()),
    };
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Map::new());
    }
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(whole)) => Ok(whole),
        _ => bail!(
            "{} is not written the way Octet expects, so it was left alone. Correct it, or remove it and \
             add your tool servers again.",
            file.display()
        ),
    }
}

/// Whole or not at all: written beside the file (for its owner's eyes
/// only, since it may hold secrets), then moved over it.
fn write_user_file(paths: &Paths, whole: &Map<String, Value>) -> Result<()> {
    let file = paths.mcp_file();
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let temp = file.with_extension("json.tmp");
    let mut text = serde_json::to_vec_pretty(whole)?;
    text.push(b'\n');
    octet_core::paths::write_private(&temp, &text)
        .and_then(|()| std::fs::rename(&temp, &file))
        .with_context(|| format!("cannot write {}", file.display()))
}

fn servers_of(whole: &mut Map<String, Value>) -> Result<&mut Map<String, Value>> {
    let servers = whole.entry(SERVERS).or_insert_with(|| json!({}));
    servers
        .as_object_mut()
        .ok_or_else(|| anyhow!("The list of tool servers in mcp.json is not a list of names."))
}

/// What is wrong with a server about to be written down; `None` when it is
/// fine. No value of `env` or `headers` is ever part of the sentence.
fn problem(server: &McpServer) -> Option<String> {
    if let Some(problem) = name_problem(&server.name) {
        return Some(problem);
    }
    match &server.transport {
        McpTransport::Stdio { command, env, .. } => {
            if command.trim().is_empty() {
                return Some("Say which program starts the tool server.".into());
            }
            let bad = env.keys().find(|key| key.is_empty() || key.contains(['=', ' ', '\t', '\n']));
            bad.map(|key| format!("`{key}` cannot be the name of an environment value."))
        }
        McpTransport::Http { url, headers } => {
            let address = url.trim();
            let rest = address.strip_prefix("https://").or_else(|| address.strip_prefix("http://"));
            if rest.is_none_or(|rest| rest.is_empty()) || address.contains(char::is_whitespace) {
                return Some("The address has to start with https:// (or http://).".into());
            }
            let bad = headers.keys().find(|key| key.is_empty() || key.contains([':', ' ', '\t', '\n']));
            bad.map(|key| format!("`{key}` cannot be the name of a header."))
        }
    }
}

/// Add a tool server to the user's list, or replace the whole entry of the
/// same name. Everything else in the file stays as it is.
pub fn save_user_server(paths: &Paths, server: &McpServer) -> Result<()> {
    if let Some(problem) = problem(server) {
        bail!(problem);
    }
    let mut whole = user_file(paths)?;
    let servers = servers_of(&mut whole)?;
    // One entry per name, however its letters were written before.
    servers.retain(|name, _| !name.eq_ignore_ascii_case(&server.name));
    let entry = match &server.transport {
        McpTransport::Stdio { command, args, env } => {
            let mut entry = json!({ "command": command, "args": args });
            if !env.is_empty() {
                entry["env"] = json!(env);
            }
            if server.eager {
                entry["eager"] = json!(true);
            }
            entry
        }
        McpTransport::Http { url, headers } => {
            let mut entry = json!({ "type": "http", "url": url.trim() });
            if !headers.is_empty() {
                entry["headers"] = json!(headers);
            }
            entry
        }
    };
    servers.insert(server.name.clone(), entry);
    write_user_file(paths, &whole)
}

/// Take a tool server off the user's list. `false` when there was none of
/// that name.
pub fn remove_user_server(paths: &Paths, name: &str) -> Result<bool> {
    let mut whole = user_file(paths)?;
    let servers = servers_of(&mut whole)?;
    let before = servers.len();
    servers.retain(|known, _| !known.eq_ignore_ascii_case(name));
    if servers.len() == before {
        return Ok(false);
    }
    write_user_file(paths, &whole)?;
    Ok(true)
}

// ───────────────────────── whole entries, for sharing between machines ─────────────────────────

/// Every tool server on the user's list by its name as it is written,
/// with its **whole entry** as the file has it (command, arguments,
/// environment, address, headers, and whatever else is written there).
/// Only entries Octet can pass on are listed. The values are secrets: the
/// engine reads them here to seal them for the person's other machines,
/// and for nothing else.
///
/// An error (a sentence) when the file is there but cannot be understood:
/// that is not the same as "there are none".
pub fn user_entries(paths: &Paths) -> Result<BTreeMap<String, Value>> {
    let whole = user_file(paths)?;
    let Some(servers) = whole.get(SERVERS) else { return Ok(BTreeMap::new()) };
    let servers = servers
        .as_object()
        .ok_or_else(|| anyhow!("The list of tool servers in mcp.json is not a list of names."))?;
    Ok(servers
        .iter()
        .filter(|(name, value)| entry(name, McpSource::User, value).is_some())
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect())
}

/// What is wrong with a whole entry that arrived for the user's list;
/// `None` when it is one Octet can pass on. Never holds a value of it.
pub fn entry_problem(name: &str, value: &Value) -> Option<String> {
    match entry(name, McpSource::User, value) {
        Some(server) => problem(&server),
        None => name_problem(name)
            .or_else(|| Some("It is neither a program to start nor a web address Octet can use.".into())),
    }
}

/// Put a whole entry on the user's list under exactly this name, in place
/// of the one that is there. Everything else in the file stays as it is.
/// Refused when a server is there whose name differs only in capitals:
/// the two would be one server to every AI.
pub fn put_user_entry(paths: &Paths, name: &str, value: &Value) -> Result<()> {
    if let Some(problem) = entry_problem(name, value) {
        bail!(problem);
    }
    let mut whole = user_file(paths)?;
    let servers = servers_of(&mut whole)?;
    if let Some(other) = servers.keys().find(|known| *known != name && known.eq_ignore_ascii_case(name)) {
        bail!("A tool server called `{other}` is on this computer's list already.");
    }
    servers.insert(name.to_string(), value.clone());
    write_user_file(paths, &whole)
}

/// Take the entry of exactly this name off the user's list. `false` when
/// there was none.
pub fn remove_user_entry(paths: &Paths, name: &str) -> Result<bool> {
    let mut whole = user_file(paths)?;
    let servers = servers_of(&mut whole)?;
    if servers.remove(name).is_none() {
        return Ok(false);
    }
    write_user_file(paths, &whole)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_entries_are_read_put_and_removed_as_they_are() {
        let (paths, _) = scratch("entries");
        assert!(user_entries(&paths).unwrap().is_empty());
        let whole = json!({
            "theme": "kept",
            "mcpServers": {
                "github": { "command": "npx", "args": ["-y", "gh"], "env": { "TOKEN": "t-1" }, "note": "mine" },
                "docs": { "type": "http", "url": "https://example.com/mcp", "headers": { "K": "V" } },
                "old": { "type": "sse", "url": "https://example.com/sse" },
                "bad name!": { "command": "x" }
            }
        });
        std::fs::write(paths.mcp_file(), serde_json::to_vec(&whole).unwrap()).unwrap();
        let entries = user_entries(&paths).unwrap();
        assert_eq!(entries.keys().collect::<Vec<_>>(), ["docs", "github"], "only what Octet can pass on");
        assert_eq!(entries["github"], whole["mcpServers"]["github"], "whole, with what Octet does not know");

        let arrived = json!({ "command": "node", "args": ["s.js"], "env": { "TOKEN": "t-2" }, "extra": 1 });
        put_user_entry(&paths, "notes", &arrived).unwrap();
        put_user_entry(&paths, "github", &arrived).unwrap();
        let entries = user_entries(&paths).unwrap();
        assert_eq!(entries["notes"], arrived);
        assert_eq!(entries["github"], arrived);
        // Another spelling of a name that is there is refused, and what
        // cannot be passed on is not written.
        let refused = put_user_entry(&paths, "GitHub", &arrived).unwrap_err().to_string();
        assert!(refused.contains("`github` is on this computer's list already"), "{refused}");
        assert!(put_user_entry(&paths, "x", &json!({ "type": "sse", "url": "https://e.com" })).is_err());
        assert!(put_user_entry(&paths, "x", &json!("text")).is_err());
        assert!(put_user_entry(&paths, "bad name!", &arrived).is_err());
        let refused =
            put_user_entry(&paths, "x", &json!({ "command": "p", "env": { "A B": "secret-value" } }))
                .unwrap_err()
                .to_string();
        assert!(!refused.contains("secret-value"), "{refused}");

        assert!(!remove_user_entry(&paths, "GITHUB").unwrap(), "exactly this name");
        assert!(remove_user_entry(&paths, "github").unwrap());
        assert!(!remove_user_entry(&paths, "github").unwrap());
        let left: Value = serde_json::from_slice(&std::fs::read(paths.mcp_file()).unwrap()).unwrap();
        assert_eq!(left["theme"], "kept");
        assert_eq!(left["mcpServers"]["old"], whole["mcpServers"]["old"], "what Octet does not use stays");
        assert!(left["mcpServers"].get("github").is_none());

        // A file that cannot be understood is not "no servers".
        std::fs::write(paths.mcp_file(), "{ not json").unwrap();
        assert!(user_entries(&paths).is_err());
        assert!(put_user_entry(&paths, "notes", &arrived).is_err());
    }

    fn scratch(name: &str) -> (Paths, PathBuf) {
        let root = std::env::temp_dir().join(format!("octet-mcp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(root.join("home")).unwrap();
        (Paths::at(root.join("home")), project)
    }

    fn stdio(name: &str, command: &str, env: &[(&str, &str)]) -> McpServer {
        McpServer {
            name: name.into(),
            source: McpSource::User,
            transport: McpTransport::Stdio {
                command: command.into(),
                args: vec!["--stdio".into()],
                env: env.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect(),
            },
            eager: false,
        }
    }

    fn names(servers: &[McpServer]) -> Vec<(&str, McpSource)> {
        servers.iter().map(|server| (server.name.as_str(), server.source)).collect()
    }

    #[test]
    fn reads_both_files_and_the_projects_entry_wins() {
        let (paths, project) = scratch("merge");
        std::fs::write(
            paths.mcp_file(),
            r#"{ "mcpServers": {
                "github": { "command": "npx", "args": ["-y", "server-github", 7], "env": { "TOKEN": "user-secret", "PORT": 8080 } },
                "docs": { "type": "http", "url": "https://example.com/mcp", "headers": { "Authorization": "Bearer x" } },
                "octet": { "command": "pretender" },
                "bad name": { "command": "x" },
                "old": { "type": "sse", "url": "https://example.com/sse" },
                "empty": {}
            } }"#,
        )
        .unwrap();
        std::fs::write(
            project.join(PROJECT_FILE),
            r#"{ "mcpServers": { "GitHub": { "command": "project-github" }, "db": { "command": "db-server" } } }"#,
        )
        .unwrap();

        // Without a project: the user's own, and only what can be passed on.
        let own = load(&paths, None);
        assert_eq!(names(&own), [("docs", McpSource::User), ("github", McpSource::User)]);
        let McpTransport::Stdio { command, args, env } = &own[1].transport else { panic!("a program") };
        assert_eq!(
            (command.as_str(), args.as_slice()),
            ("npx", ["-y".to_string(), "server-github".into()].as_slice())
        );
        assert_eq!(env.get("TOKEN").map(String::as_str), Some("user-secret"));
        assert_eq!(env.get("PORT").map(String::as_str), Some("8080"));

        // With it: the project's entry takes the place of the user's.
        let all = load(&paths, Some(&project));
        assert_eq!(
            names(&all),
            [("db", McpSource::Project), ("docs", McpSource::User), ("GitHub", McpSource::Project)]
        );
        assert_eq!(all[2].summary(), "project-github");

        // A file that is missing or broken lists nothing.
        std::fs::write(paths.mcp_file(), "{ not json").unwrap();
        assert_eq!(
            names(&load(&paths, Some(&project))),
            [("db", McpSource::Project), ("GitHub", McpSource::Project)]
        );
        assert!(load(&Paths::at(project.join("nowhere")), None).is_empty());
    }

    #[test]
    fn the_list_says_what_is_on_and_allowed_and_no_secret() {
        let (paths, project) = scratch("list");
        save_user_server(&paths, &stdio("github", "npx", &[("TOKEN", "s3cret-value")])).unwrap();
        std::fs::write(
            project.join(PROJECT_FILE),
            r#"{ "mcpServers": { "db": { "command": "db-server" } } }"#,
        )
        .unwrap();
        let disabled: BTreeSet<String> = ["github".to_string()].into();

        let listed = list(&paths, Some(&project), &disabled, false);
        assert_eq!(
            serde_json::to_value(&listed).unwrap(),
            json!([
                { "name": "db", "source": "project", "kind": "stdio", "summary": "db-server", "env_keys": [],
                  "enabled": true, "needs_trust": true },
                { "name": "github", "source": "user", "kind": "stdio", "summary": "npx --stdio",
                  "env_keys": ["TOKEN"], "enabled": false, "needs_trust": false },
            ])
        );
        assert!(!format!("{listed:?}").contains("s3cret-value"));

        // What an AI is offered: switched on, and allowed.
        assert!(offered(&paths, Some(&project), &disabled, false).is_empty());
        assert_eq!(names(&offered(&paths, Some(&project), &disabled, true)), [("db", McpSource::Project)]);
        assert_eq!(
            names(&offered(&paths, Some(&project), &BTreeSet::new(), false)),
            [("github", McpSource::User)]
        );

        // A name is switched off whatever the case of its letters, as
        // names are told apart everywhere else.
        let shouted: BTreeSet<String> = ["GitHub".to_string(), "DB".to_string()].into();
        let listed = list(&paths, Some(&project), &shouted, true);
        assert!(listed.iter().all(|server| !server.enabled), "{listed:?}");
        assert!(offered(&paths, Some(&project), &shouted, true).is_empty());
    }

    #[test]
    fn one_entry_is_found_in_the_one_file_asked() {
        let (paths, project) = scratch("find");
        save_user_server(&paths, &stdio("github", "the-users", &[("TOKEN", "s3cret-value")])).unwrap();
        std::fs::write(
            project.join(PROJECT_FILE),
            r#"{ "mcpServers": { "GitHub": { "command": "the-projects" }, "db": { "command": "db-server" } } }"#,
        )
        .unwrap();
        let summary = |source, project_dir: Option<&Path>, name: &str| {
            find(&paths, source, project_dir, name).map(|server| (server.summary(), server.source))
        };
        assert_eq!(
            summary(McpSource::User, None, "github"),
            Some(("the-users --stdio".into(), McpSource::User))
        );
        // (The project's entry of that name does not stand in for the user's here.)
        assert_eq!(
            summary(McpSource::User, Some(&project), "GITHUB"),
            Some(("the-users --stdio".into(), McpSource::User))
        );
        assert_eq!(
            summary(McpSource::Project, Some(&project), "github"),
            Some(("the-projects".into(), McpSource::Project))
        );
        assert_eq!(summary(McpSource::User, Some(&project), "db"), None);
        assert_eq!(summary(McpSource::Project, None, "db"), None);
        assert_eq!(summary(McpSource::Project, Some(&project), "nobody"), None);
    }

    #[test]
    fn a_project_is_trusted_however_its_folder_is_written() {
        let (_, project) = scratch("trust");
        let mut trusted = BTreeSet::new();
        assert!(!is_trusted(&trusted, &project));
        trusted.insert(project.canonicalize().unwrap());
        assert!(is_trusted(&trusted, &project));
        assert!(is_trusted(&trusted, &project.join("..").join("project")));
        assert!(!is_trusted(&trusted, project.parent().unwrap()));
    }

    #[test]
    fn writing_keeps_what_octet_does_not_know() {
        let (paths, _) = scratch("write");
        std::fs::write(
            paths.mcp_file(),
            r#"{ "note": "mine", "mcpServers": {
                "keep": { "command": "kept", "cwd": "/somewhere", "futureField": { "a": 1 } },
                "odd": { "type": "sse", "url": "https://example.com/sse" } } }"#,
        )
        .unwrap();
        save_user_server(&paths, &stdio("github", "npx", &[("TOKEN", "s3cret")])).unwrap();
        let web = McpServer {
            name: "docs".into(),
            source: McpSource::User,
            transport: McpTransport::Http {
                url: " https://example.com/mcp ".into(),
                headers: [("Authorization".to_string(), "Bearer x".to_string())].into(),
            },
            eager: false,
        };
        save_user_server(&paths, &web).unwrap();
        let read = || serde_json::from_slice::<Value>(&std::fs::read(paths.mcp_file()).unwrap()).unwrap();
        assert_eq!(
            read(),
            json!({ "note": "mine", "mcpServers": {
                "keep": { "command": "kept", "cwd": "/somewhere", "futureField": { "a": 1 } },
                "odd": { "type": "sse", "url": "https://example.com/sse" },
                "github": { "command": "npx", "args": ["--stdio"], "env": { "TOKEN": "s3cret" } },
                "docs": { "type": "http", "url": "https://example.com/mcp", "headers": { "Authorization": "Bearer x" } },
            } })
        );
        assert!(!paths.mcp_file().with_extension("json.tmp").exists());

        // Saving again replaces the whole entry, whatever case the name had.
        save_user_server(&paths, &stdio("GitHub", "other", &[])).unwrap();
        let now = read();
        assert_eq!(now["mcpServers"]["GitHub"], json!({ "command": "other", "args": ["--stdio"] }));
        assert!(now["mcpServers"].get("github").is_none());

        assert!(remove_user_server(&paths, "github").unwrap());
        assert!(!remove_user_server(&paths, "github").unwrap());
        assert_eq!(read()["mcpServers"]["keep"]["cwd"], "/somewhere");
        assert_eq!(read()["note"], "mine");
    }

    #[test]
    fn what_cannot_be_used_is_refused_and_a_broken_file_is_left_alone() {
        let (paths, _) = scratch("refuse");
        let refused = |server: McpServer| save_user_server(&paths, &server).unwrap_err().to_string();
        assert!(refused(stdio("octet", "x", &[])).contains("taken by Octet"));
        assert!(refused(stdio("two words", "x", &[])).contains("letters, digits"));
        assert!(refused(stdio("fine", "  ", &[])).contains("which program"));
        let told = refused(stdio("fine", "x", &[("A=B", "s3cret-value")]));
        assert!(told.contains("A=B") && !told.contains("s3cret-value"), "{told}");
        let web = |url: &str| McpServer {
            name: "web".into(),
            source: McpSource::User,
            transport: McpTransport::Http { url: url.into(), headers: BTreeMap::new() },
            eager: false,
        };
        assert!(refused(web("ftp://example.com")).contains("https://"));
        assert!(refused(web("https://")).contains("https://"));
        assert!(!paths.mcp_file().exists(), "nothing was written");

        std::fs::write(paths.mcp_file(), "{ not json").unwrap();
        let told = refused(stdio("fine", "x", &[]));
        assert!(told.contains("left alone"), "{told}");
        assert_eq!(std::fs::read_to_string(paths.mcp_file()).unwrap(), "{ not json");
        assert!(remove_user_server(&paths, "fine").is_err());
    }

    #[test]
    fn eager_round_trips_and_omits_when_false() {
        let (paths, _) = scratch("eager");
        let mut eager_server = stdio("fast", "npx", &[]);
        eager_server.eager = true;
        save_user_server(&paths, &eager_server).unwrap();
        save_user_server(&paths, &stdio("lazy", "npx", &[])).unwrap();

        let raw: Value = serde_json::from_slice(&std::fs::read(paths.mcp_file()).unwrap()).unwrap();
        assert_eq!(raw["mcpServers"]["fast"]["eager"], json!(true));
        assert!(raw["mcpServers"]["lazy"].get("eager").is_none(), "false is omitted: {raw}");

        let loaded = load(&paths, None);
        let fast = loaded.iter().find(|s| s.name == "fast").unwrap();
        let lazy = loaded.iter().find(|s| s.name == "lazy").unwrap();
        assert!(fast.eager);
        assert!(!lazy.eager);

        let listed = list(&paths, None, &BTreeSet::new(), false);
        let listed_json = serde_json::to_value(&listed).unwrap();
        let fast_info = listed_json.as_array().unwrap().iter().find(|v| v["name"] == "fast").unwrap();
        let lazy_info = listed_json.as_array().unwrap().iter().find(|v| v["name"] == "lazy").unwrap();
        assert_eq!(fast_info["eager"], json!(true));
        assert!(lazy_info.get("eager").is_none());
    }
}
