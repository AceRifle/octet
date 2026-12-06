//! `octet server …`: a project's servers and their SSH keys.
//!
//! A key is made or read here, locked here with the passphrase typed here
//! (asked twice, never shown, or read as lines from the input when it is
//! not a terminal), and written straight into this computer's key store;
//! the engine is told only the server and the key's public half. Unlocking
//! hands the passphrase to this computer's engine over its local
//! connection, as a sign-in's code is: never kept, never logged. A key
//! never travels in an argument, a variable or a log.

use std::io::{BufRead, IsTerminal};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::{Subcommand, ValueEnum};
use octet_accounts::server_key::{self, Kept};
use octet_core::paths::Paths;
use octet_core::proto::{ServerInfo, ServerRule};
use octet_engine::client::NewServer;
use octet_engine::Client;
use zeroize::Zeroizing;

use crate::reach;

#[derive(Subcommand)]
pub enum ServerAction {
    /// A project's servers, with whether each key is unlocked.
    List {
        /// The project's folder.
        folder: PathBuf,
    },
    /// Add a server to a project. A new key is made unless --key-file names
    /// yours; it is locked with a passphrase you type (twice, not shown).
    /// The line to put into ~/.ssh/authorized_keys on the server is printed.
    Add {
        /// The project's folder.
        folder: PathBuf,
        /// What you and the AI call it: letters, digits, - and _.
        name: String,
        /// Its name or address.
        #[arg(long)]
        host: String,
        /// The user Octet signs in as.
        #[arg(long)]
        user: String,
        #[arg(long, default_value_t = 22)]
        port: u16,
        /// One line for the AI, e.g. "the staging box; deploys live in /srv/app".
        #[arg(long, default_value = "")]
        note: String,
        /// ask: every use is asked; thread: the first use in each thread.
        #[arg(long, value_enum, default_value = "ask")]
        rule: Rule,
        /// Use this private key (OpenSSH's format: Ed25519 or ECDSA; not
        /// RSA) instead of making one. If it has a passphrase it is asked for.
        #[arg(long, value_name = "PATH")]
        key_file: Option<PathBuf>,
        /// Keep the key without a passphrase (only where Octet's key store
        /// is the system's own, as on Windows).
        #[arg(long)]
        no_passphrase: bool,
    },
    /// Open a server's locked key with its passphrase, so that the AI can
    /// use the server (until Octet stops, `lock`, or 12 hours without a use).
    Unlock { folder: PathBuf, name: String },
    /// Close a server's key again.
    Lock { folder: PathBuf, name: String },
    /// Remove a server, and its key.
    Remove { folder: PathBuf, name: String },
    /// Forget the identity a server showed (after it was reinstalled): its
    /// next use shows its fingerprint and asks again.
    ForgetHost { folder: PathBuf, name: String },
    /// The line to put into ~/.ssh/authorized_keys on the server.
    Public { folder: PathBuf, name: String },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Rule {
    Ask,
    Thread,
}

impl From<Rule> for ServerRule {
    fn from(rule: Rule) -> ServerRule {
        match rule {
            Rule::Ask => ServerRule::Ask,
            Rule::Thread => ServerRule::Thread,
        }
    }
}

/// Whether `octet server …` must be typed at the computer whose engine it
/// talks to: a key is written into this computer's key store, and a
/// passphrase is handed only to this computer's own engine.
pub fn here_only(action: &ServerAction) -> Option<&'static str> {
    match action {
        ServerAction::Add { .. } => Some("server add"),
        ServerAction::Unlock { .. } => Some("server unlock"),
        ServerAction::List { .. }
        | ServerAction::Lock { .. }
        | ServerAction::Remove { .. }
        | ServerAction::ForgetHost { .. }
        | ServerAction::Public { .. } => None,
    }
}

pub async fn run(paths: &Paths, action: ServerAction) -> Result<()> {
    match action {
        ServerAction::List { folder } => {
            let folder = whole(&folder)?;
            let (client, _) = reach::connect(paths).await?;
            print!("{}", listed(&client.servers(&folder).await?, &folder));
            Ok(())
        }
        ServerAction::Add { folder, name, host, user, port, note, rule, key_file, no_passphrase } => {
            let server =
                NewServer { project: whole(&folder)?, name, host, port, user, note, rule: rule.into() };
            add(paths, server, key_file, no_passphrase).await
        }
        ServerAction::Unlock { folder, name } => {
            let (client, _) = octet_engine::connect(paths).await?;
            let found = find(&client, &whole(&folder)?, &name).await?;
            if !found.locked {
                println!("The key of {} has no passphrase: it is always ready.", found.name);
                return Ok(());
            }
            let passphrase =
                ask(vec![format!("The passphrase of {}'s key (not shown): ", found.name)]).await?;
            client.server_unlock(&found.id, &passphrase[0]).await?;
            println!(
                "Unlocked the key of {}. It stays open until Octet stops, octet server lock, or 12 hours without a use.",
                found.name
            );
            Ok(())
        }
        ServerAction::Lock { folder, name } => {
            let (client, _) = reach::connect(paths).await?;
            let found = find(&client, &whole(&folder)?, &name).await?;
            if !found.locked {
                println!("The key of {} has no passphrase, so it cannot be locked.", found.name);
                return Ok(());
            }
            client.server_lock(&found.id).await?;
            println!("Locked the key of {}.", found.name);
            Ok(())
        }
        ServerAction::Remove { folder, name } => {
            let (client, _) = reach::connect(paths).await?;
            let found = find(&client, &whole(&folder)?, &name).await?;
            client.server_remove(&found.id).await?;
            println!("Removed the server {} and its key.", found.name);
            Ok(())
        }
        ServerAction::ForgetHost { folder, name } => {
            let (client, _) = reach::connect(paths).await?;
            let found = find(&client, &whole(&folder)?, &name).await?;
            client.server_forget_host(&found.id).await?;
            println!(
                "Octet forgot the identity of {}. Its next use shows its fingerprint and asks again.",
                found.name
            );
            Ok(())
        }
        ServerAction::Public { folder, name } => {
            let (client, _) = reach::connect(paths).await?;
            let found = find(&client, &whole(&folder)?, &name).await?;
            println!("{}", found.key.public);
            Ok(())
        }
    }
}

/// Make or read the key, lock it with the passphrase typed here, keep it in
/// this computer's key store, and tell the engine.
async fn add(paths: &Paths, server: NewServer, key_file: Option<PathBuf>, no_passphrase: bool) -> Result<()> {
    let (client, _) = octet_engine::connect(paths).await?;
    let name = server.name.clone();
    let added = match (key_file, no_passphrase) {
        // The engine makes it: only allowed unlocked, where the store is the
        // system's own.
        (None, true) => client.server_add_made(&server).await?,
        (file, _) => {
            let text = match &file {
                Some(file) => Some(read_key_file(file)?),
                None => None,
            };
            let mut questions = Vec::new();
            let file_locked = match &text {
                Some(text) => server_key::is_locked(text)?,
                None => false,
            };
            if file_locked {
                questions.push("The passphrase of that key file (not shown): ".to_string());
            }
            if !no_passphrase {
                questions.push(format!(
                    "A passphrase for this key, at least {} characters (not shown): ",
                    server_key::PASSPHRASE_MIN
                ));
                questions.push("The same passphrase again: ".to_string());
            }
            let answers = ask(questions).await?;
            let opened_with = file_locked.then(|| answers[0].as_str());
            let lock_with = if no_passphrase {
                None
            } else {
                let (first, again) = (&answers[answers.len() - 2], &answers[answers.len() - 1]);
                if first != again {
                    bail!("The two passphrases differ, so no server was added.");
                }
                server_key::check_passphrase(first)?;
                Some(first.as_str())
            };
            let (text, lock_with) =
                (text.map(Zeroizing::new), lock_with.map(str::to_string).map(Zeroizing::new));
            let opened_with = opened_with.map(str::to_string).map(Zeroizing::new);
            let kept: Kept = tokio::task::spawn_blocking({
                let name = name.clone();
                let lock_with = lock_with.clone();
                move || match &text {
                    Some(text) => server_key::import(
                        &name,
                        text,
                        opened_with.as_deref().map(String::as_str),
                        lock_with.as_deref().map(String::as_str),
                    ),
                    None => server_key::make(&name, lock_with.as_deref().map(String::as_str)),
                }
            })
            .await??;
            let added = client.server_add_kept(paths, &server, kept).await?;
            // Typed here already: the key is opened now, for this engine's life.
            if let Some(passphrase) = lock_with {
                client.server_unlock(&added.id, &passphrase).await?
            } else {
                added
            }
        }
    };
    println!("Added the server {} ({}@{}:{}).", added.name, added.user, added.host, added.port);
    println!("Put this line into ~/.ssh/authorized_keys of {} on the server:", added.user);
    println!("{}", added.key.public);
    if added.locked {
        println!(
            "Its key is locked with your passphrase and open now; after Octet restarts, unlock it with: octet server unlock {} {}",
            quoted(&added.project),
            added.name
        );
    }
    Ok(())
}

/// A key file's text (a private key is small).
fn read_key_file(file: &Path) -> Result<String> {
    let size = std::fs::metadata(file).with_context(|| format!("There is no file {}", file.display()))?.len();
    if size > 64 * 1024 {
        bail!("{} is too large to be a private key.", file.display());
    }
    std::fs::read_to_string(file).with_context(|| format!("{} could not be read", file.display()))
}

/// Ask each question in turn: hidden at a terminal, else one line each from
/// the input.
async fn ask(questions: Vec<String>) -> Result<Vec<String>> {
    tokio::task::spawn_blocking(move || -> Result<Vec<String>> {
        let terminal = std::io::stdin().is_terminal();
        let mut answers = Vec::new();
        let mut input = std::io::stdin().lock();
        for question in questions {
            let answer = if terminal {
                rpassword::prompt_password(question)?
            } else {
                let mut line = String::new();
                input.read_line(&mut line)?;
                line
            };
            let answer = answer.trim_end_matches(['\r', '\n']).to_string();
            if answer.is_empty() {
                bail!("No passphrase was given.");
            }
            answers.push(answer);
        }
        Ok(answers)
    })
    .await?
}

async fn find(client: &Client, folder: &Path, name: &str) -> Result<ServerInfo> {
    let servers = client.servers(folder).await?;
    match servers.into_iter().find(|server| server.name.eq_ignore_ascii_case(name.trim())) {
        Some(found) => Ok(found),
        None => bail!(
            "{} has no server called {name}. See them with: octet server list {}",
            folder.display(),
            quoted(folder)
        ),
    }
}

/// A folder as the engine is to be told it: whole. With `--on` it is a
/// folder of that computer, passed on as it was typed.
fn whole(folder: &Path) -> Result<PathBuf> {
    if reach::machine().is_some() || folder.is_absolute() {
        return Ok(folder.to_path_buf());
    }
    Ok(std::path::absolute(folder)?)
}

fn quoted(folder: &Path) -> String {
    let text = folder.display().to_string();
    if text.contains(' ') {
        format!("\"{text}\"")
    } else {
        text
    }
}

fn listed(servers: &[ServerInfo], folder: &Path) -> String {
    if servers.is_empty() {
        return format!(
            "{} has no servers yet. Add one with: octet server add {} <name> --host <host> --user <user>\n",
            folder.display(),
            quoted(folder)
        );
    }
    let mut text = String::new();
    for server in servers {
        let key = match (server.locked, server.unlocked) {
            (false, _) => "key without a passphrase",
            (true, true) => "key unlocked",
            (true, false) => "key locked",
        };
        let rule = match server.rule {
            ServerRule::Ask => "asks every use",
            ServerRule::Thread => "asks once per thread",
        };
        let changed =
            if server.host_key_changed.is_some() { "  (answered with a different identity!)" } else { "" };
        let note = if server.note.is_empty() { String::new() } else { format!("  — {}", server.note) };
        text.push_str(&format!(
            "{}  {}@{}:{}  {key}  {rule}{changed}{note}\n",
            server.name, server.user, server.host, server.port
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_adding_and_unlocking_are_tied_to_this_computer() {
        let folder = PathBuf::from("/p");
        let add = ServerAction::Add {
            folder: folder.clone(),
            name: "s".into(),
            host: "h".into(),
            user: "u".into(),
            port: 22,
            note: String::new(),
            rule: Rule::Ask,
            key_file: None,
            no_passphrase: false,
        };
        assert_eq!(here_only(&add), Some("server add"));
        assert_eq!(
            here_only(&ServerAction::Unlock { folder: folder.clone(), name: "s".into() }),
            Some("server unlock")
        );
        assert_eq!(here_only(&ServerAction::Lock { folder: folder.clone(), name: "s".into() }), None);
        assert_eq!(here_only(&ServerAction::List { folder }), None);
    }

    #[test]
    fn servers_are_listed_one_to_a_line() {
        let server = ServerInfo {
            name: "staging".into(),
            host: "203.0.113.5".into(),
            port: 22,
            user: "deploy".into(),
            note: "the staging box".into(),
            locked: true,
            ..ServerInfo::default()
        };
        assert_eq!(
            listed(&[server], Path::new("/p")),
            "staging  deploy@203.0.113.5:22  key locked  asks every use  — the staging box\n"
        );
        assert!(listed(&[], Path::new("/p")).starts_with("/p has no servers yet."));
    }
}
