//! `octet mcp …`: the user's own tool servers (Model Context Protocol).
//!
//! (`octet __mcp`, in `mcp.rs`, is Octet's own small tool server and has
//! nothing to do with these.)
//!
//! The servers are written down in `mcp.json` under Octet's home. That file
//! may hold secrets (a token in `--env`, a key in `--header`), so this
//! command writes it itself, through the same library function the app
//! uses; the values never go through the engine.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use clap::Subcommand;
use octet_core::model::McpServerInfo;
use octet_core::paths::Paths;
use octet_routing::mcp::{self, McpServer, McpSource, McpTransport};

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
            let server = McpServer { name: name.clone(), source: McpSource::User, transport };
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
/// the environment).
type Launch = (String, Vec<String>, BTreeMap<String, String>);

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
        McpTransport::Stdio { command, args, env } => Ok((command, args, env)),
        McpTransport::Http { .. } => Err(format!("The tool server {name} is a web address, not a program.")),
    }
}

/// `octet __mcp-run`: start one of the user's tool servers for a vendor's
/// program, which only ever sees this command. The entry (and with it any
/// secret in its `env`) is read from its file here, so that no value of it
/// is on a command line or in a vendor's settings. The server talks to the
/// vendor's program directly, through this process's own input and output.
///
/// Its environment: this process's own (which is the vendor program's)
/// without Octet's secrets, plus the entry's `env`. On unix the server
/// takes this process's place; on Windows this process waits for it, hands
/// on how it ended, and the system stops the server should this process be
/// stopped first. Returns the exit code when it comes back at all.
pub fn launch(paths: &Paths, source: &str, project: Option<&Path>, name: &str) -> i32 {
    let (command, args, env) = match to_launch(paths, source, project, name, &octet_backend::mcp::from_env) {
        Ok(found) => found,
        Err(sentence) => {
            eprintln!("{sentence}");
            return 1;
        }
    };
    let mut cmd = std::process::Command::new(octet_backend::mcp::program(&command));
    cmd.args(&args);
    for secret in octet_backend::mcp::octets_secrets() {
        cmd.env_remove(secret);
    }
    cmd.envs(&env);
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
}
