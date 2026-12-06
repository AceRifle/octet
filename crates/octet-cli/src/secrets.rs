//! `octet secret …`: this computer's named secrets.
//!
//! A value is asked for hidden at a terminal (else read whole from the
//! input), a passphrase likewise (else one line each), and both are handed
//! to this computer's engine over its local connection only, as a server's
//! passphrase is: never kept, never logged, never an argument. No command
//! here prints a value.

use std::io::{BufRead, IsTerminal, Read};

use anyhow::{bail, Result};
use clap::{Subcommand, ValueEnum};
use octet_accounts::{secrets, server_key};
use octet_core::paths::Paths;
use octet_core::proto::{SecretList, SecretLockState, ServerRule};
use octet_engine::Client;
use zeroize::Zeroizing;

use crate::reach;

#[derive(Subcommand)]
pub enum SecretAction {
    /// This computer's secrets, with their notes and when each changed, and
    /// whether they are locked. Never a value.
    List,
    /// Keep a new secret. Its value is asked for (not shown), or read whole
    /// from the input when that is not a terminal. Where secrets need a
    /// passphrase and there is none yet, a new one is asked for first.
    Add {
        /// What you and the AI call it: lower-case letters, digits and -.
        name: String,
        /// One line for the AI: what it is for (it never sees the value).
        #[arg(long, default_value = "")]
        note: String,
        /// every: every use is asked; thread: the first use in each thread.
        #[arg(long, value_enum, default_value = "every")]
        ask: Ask,
    },
    /// Replace a secret's value (asked for the same way).
    Set { name: String },
    /// Change a secret's note or when it is asked. Asking only once per
    /// thread needs the secrets' passphrase where they have one (asked
    /// for, not shown), so only at the computer itself.
    Change {
        name: String,
        #[arg(long)]
        note: Option<String>,
        #[arg(long, value_enum)]
        ask: Option<Ask>,
    },
    /// Remove a secret, and its value.
    Remove { name: String },
    /// Open the secrets with their passphrase, so that they can be used
    /// (until Octet stops, `lock`, or 12 hours without a use).
    Unlock,
    /// Close the secrets again.
    Lock,
    /// Set the secrets' passphrase, or change it (the one in use now is
    /// asked for first). With --remove, take it away (only where Octet's
    /// key store is the system's own, as on Windows).
    Passphrase {
        #[arg(long)]
        remove: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Ask {
    Every,
    Thread,
}

impl From<Ask> for ServerRule {
    fn from(ask: Ask) -> ServerRule {
        match ask {
            Ask::Every => ServerRule::Ask,
            Ask::Thread => ServerRule::Thread,
        }
    }
}

/// Whether `octet secret …` must be typed at the computer whose engine it
/// talks to: a value and a passphrase go only to this computer's engine.
pub fn here_only(action: &SecretAction) -> Option<&'static str> {
    match action {
        SecretAction::Add { .. } => Some("secret add"),
        SecretAction::Set { .. } => Some("secret set"),
        SecretAction::Unlock => Some("secret unlock"),
        // Loosening a rule may need the passphrase.
        SecretAction::Change { ask: Some(Ask::Thread), .. } => Some("secret change --ask thread"),
        SecretAction::Passphrase { .. } => Some("secret passphrase"),
        SecretAction::List
        | SecretAction::Change { .. }
        | SecretAction::Remove { .. }
        | SecretAction::Lock => None,
    }
}

const OPEN_UNTIL: &str = "They stay open until Octet stops, octet secret lock, or 12 hours without a use.";

pub async fn run(paths: &Paths, action: SecretAction) -> Result<()> {
    match action {
        SecretAction::List => {
            let (client, _) = reach::connect(paths).await?;
            print!("{}", listed(&client.secrets().await?));
            Ok(())
        }
        SecretAction::Add { name, note, ask } => {
            secrets::check_secret_name(&name)?;
            let (client, _) = octet_engine::connect(paths).await?;
            let list = client.secrets().await?;
            if list.secrets.iter().any(|secret| secret.name == name) {
                bail!("There is already a secret called {name}.");
            }
            let mut input = Input::new();
            let set = ready_to_write(&client, &list, &mut input).await?;
            let value = input.value(&name)?;
            client.secret_add(&name, &note, ask.into(), &value).await?;
            if set {
                println!("Set the passphrase and added the secret {name}. {OPEN_UNTIL}");
            } else {
                println!("Added the secret {name}.");
            }
            Ok(())
        }
        SecretAction::Set { name } => {
            let (client, _) = octet_engine::connect(paths).await?;
            let list = client.secrets().await?;
            if !list.secrets.iter().any(|secret| secret.name == name) {
                bail!("There is no secret called {name}. See them with: octet secret list");
            }
            let mut input = Input::new();
            ready_to_write(&client, &list, &mut input).await?;
            let value = input.value(&name)?;
            client.secret_set(&name, &value).await?;
            println!("Replaced the value of {name}.");
            Ok(())
        }
        SecretAction::Change { name, note, ask } => {
            if note.is_none() && ask.is_none() {
                bail!("Say what to change: --note or --ask.");
            }
            let (client, _) = reach::connect(paths).await?;
            let rule = ask.map(ServerRule::from);
            let list = client.secrets().await?;
            let asks_every =
                list.secrets.iter().any(|secret| secret.name == name && secret.rule == ServerRule::Ask);
            if rule == Some(ServerRule::Thread) && asks_every && list.lock != SecretLockState::None {
                // Where the secrets have a passphrase, asking only once per
                // thread needs it; the lock stays as it is.
                let passphrase = Input::new().line("The secrets' passphrase (not shown): ")?;
                client.secret_ask_once(&name, &passphrase).await?;
                if note.is_some() {
                    client.secret_change(&name, note, None).await?;
                }
            } else {
                client.secret_change(&name, note, rule).await?;
            }
            println!("Changed the secret {name}.");
            Ok(())
        }
        SecretAction::Remove { name } => {
            let (client, _) = reach::connect(paths).await?;
            client.secret_remove(&name).await?;
            println!("Removed the secret {name} and its value.");
            Ok(())
        }
        SecretAction::Unlock => {
            let (client, _) = octet_engine::connect(paths).await?;
            match client.secrets().await?.lock {
                SecretLockState::None => println!("The secrets have no passphrase: they are always ready."),
                SecretLockState::Open => println!("The secrets are unlocked already."),
                SecretLockState::Locked => {
                    let passphrase = Input::new().line("The secrets' passphrase (not shown): ")?;
                    client.secret_unlock(&passphrase).await?;
                    println!("Unlocked the secrets. {OPEN_UNTIL}");
                }
            }
            Ok(())
        }
        SecretAction::Lock => {
            let (client, _) = reach::connect(paths).await?;
            let list = client.secrets().await?;
            if list.lock == SecretLockState::None {
                println!("The secrets have no passphrase, so they cannot be locked.");
                return Ok(());
            }
            client.secret_lock().await?;
            println!("Locked the secrets.");
            Ok(())
        }
        SecretAction::Passphrase { remove } => {
            let (client, _) = octet_engine::connect(paths).await?;
            let list = client.secrets().await?;
            let mut input = Input::new();
            match (list.lock, remove) {
                (SecretLockState::None, true) => println!("The secrets have no passphrase to remove."),
                (SecretLockState::None, false) => {
                    let new = input.new_passphrase()?;
                    client.secret_passphrase(None, Some(&new)).await?;
                    println!("Set the passphrase; every secret is locked with it. {OPEN_UNTIL}");
                }
                (_, true) => {
                    if list.lock_required {
                        bail!(
                            "On this computer the secrets must keep their passphrase: an AI program could otherwise read them from Octet's own folder."
                        );
                    }
                    let old = input.line("The secrets' passphrase (not shown): ")?;
                    client.secret_passphrase(Some(&old), None).await?;
                    println!("Removed the passphrase; the secrets are kept without one.");
                }
                (_, false) => {
                    let old = input.line("The secrets' passphrase now (not shown): ")?;
                    let new = input.new_passphrase()?;
                    client.secret_passphrase(Some(&old), Some(&new)).await?;
                    println!("Changed the passphrase. {OPEN_UNTIL}");
                }
            }
            Ok(())
        }
    }
}

/// Before a value is written: a passphrase set where one is needed and
/// there is none (asked twice first), or the lock opened where it is
/// closed. Whether a passphrase was set.
async fn ready_to_write(client: &Client, list: &SecretList, input: &mut Input) -> Result<bool> {
    match list.lock {
        SecretLockState::None if list.lock_required => {
            println!(
                "On this computer secrets need a passphrase: an AI program could otherwise read them from Octet's own folder."
            );
            let new = input.new_passphrase()?;
            client.secret_passphrase(None, Some(&new)).await?;
            Ok(true)
        }
        SecretLockState::Locked => {
            let passphrase = input.line("The secrets are locked. Their passphrase (not shown): ")?;
            client.secret_unlock(&passphrase).await?;
            Ok(false)
        }
        SecretLockState::None | SecretLockState::Open => Ok(false),
    }
}

/// What is typed: hidden at a terminal, else read from the input (a
/// passphrase as one line, a value as all that is left).
struct Input {
    terminal: bool,
}

impl Input {
    fn new() -> Self {
        Input { terminal: std::io::stdin().is_terminal() }
    }

    fn line(&mut self, question: &str) -> Result<Zeroizing<String>> {
        let answer = if self.terminal {
            Zeroizing::new(rpassword::prompt_password(question)?)
        } else {
            let mut line = Zeroizing::new(String::new());
            std::io::stdin().lock().read_line(&mut line)?;
            line
        };
        let answer = Zeroizing::new(answer.trim_end_matches(['\r', '\n']).to_string());
        if answer.is_empty() {
            bail!("No passphrase was given.");
        }
        Ok(answer)
    }

    /// A new passphrase, asked twice.
    fn new_passphrase(&mut self) -> Result<Zeroizing<String>> {
        let first = self.line(&format!(
            "A new passphrase for the secrets, at least {} characters (not shown): ",
            server_key::PASSPHRASE_MIN
        ))?;
        let again = self.line("The same passphrase again: ")?;
        if first != again {
            bail!("The two passphrases differ, so nothing was changed.");
        }
        server_key::check_passphrase(&first)?;
        Ok(first)
    }

    /// A secret's value: one hidden line at a terminal, else everything
    /// left on the input. One line end at its end (a typed line's) goes;
    /// every other byte is kept.
    fn value(&mut self, name: &str) -> Result<Zeroizing<String>> {
        let mut value = if self.terminal {
            Zeroizing::new(rpassword::prompt_password(format!("The value of {name} (not shown): "))?)
        } else {
            let mut bytes = Zeroizing::new(Vec::new());
            std::io::stdin().lock().read_to_end(&mut bytes)?;
            match String::from_utf8(bytes.to_vec()) {
                Ok(text) => Zeroizing::new(text),
                Err(_) => bail!("A secret's value must be text."),
            }
        };
        let end = value.strip_suffix("\r\n").or_else(|| value.strip_suffix('\n')).map(str::len);
        if let Some(end) = end {
            value.truncate(end);
        }
        if value.is_empty() {
            bail!("No value was given.");
        }
        secrets::check_secret_value(&value)?;
        Ok(value)
    }
}

fn listed(list: &SecretList) -> String {
    let mut text = String::new();
    if list.secrets.is_empty() {
        text.push_str("No secrets yet. Add one with: octet secret add <name>\n");
    }
    for secret in &list.secrets {
        // The window's words.
        let rule = match secret.rule {
            ServerRule::Ask => "asks every time",
            ServerRule::Thread => "asks once per thread",
        };
        let note = if secret.note.is_empty() { String::new() } else { format!("  — {}", secret.note) };
        text.push_str(&format!(
            "{}  {rule}  changed {}{note}\n",
            secret.name,
            secret.changed.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M")
        ));
    }
    text.push_str(match list.lock {
        SecretLockState::None => "The secrets have no passphrase.\n",
        SecretLockState::Locked => "The secrets are locked. Unlock them with: octet secret unlock\n",
        SecretLockState::Open => "The secrets are unlocked.\n",
    });
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use octet_core::proto::SecretInfo;

    #[test]
    fn only_what_carries_a_value_or_a_passphrase_is_tied_to_this_computer() {
        let add = SecretAction::Add { name: "x".into(), note: String::new(), ask: Ask::Every };
        assert_eq!(here_only(&add), Some("secret add"));
        assert_eq!(here_only(&SecretAction::Set { name: "x".into() }), Some("secret set"));
        assert_eq!(here_only(&SecretAction::Unlock), Some("secret unlock"));
        assert_eq!(here_only(&SecretAction::Passphrase { remove: true }), Some("secret passphrase"));
        assert_eq!(here_only(&SecretAction::List), None);
        assert_eq!(here_only(&SecretAction::Lock), None);
        assert_eq!(here_only(&SecretAction::Remove { name: "x".into() }), None);
        assert_eq!(here_only(&SecretAction::Change { name: "x".into(), note: None, ask: None }), None);
        let tighter = SecretAction::Change { name: "x".into(), note: None, ask: Some(Ask::Every) };
        assert_eq!(here_only(&tighter), None);
        // Asking only once per thread may need the passphrase.
        let looser =
            SecretAction::Change { name: "x".into(), note: Some("n".into()), ask: Some(Ask::Thread) };
        assert_eq!(here_only(&looser), Some("secret change --ask thread"));
    }

    #[test]
    fn secrets_are_listed_one_to_a_line_with_the_lock_last() {
        let list = SecretList {
            secrets: vec![SecretInfo {
                name: "api-token".into(),
                note: "the staging API".into(),
                rule: ServerRule::Thread,
                changed: chrono::Utc::now(),
            }],
            lock: SecretLockState::Locked,
            lock_required: true,
        };
        let text = listed(&list);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(lines[0].starts_with("api-token  asks once per thread  changed "), "{text}");
        assert!(lines[0].ends_with("  — the staging API"), "{text}");
        assert_eq!(lines[1], "The secrets are locked. Unlock them with: octet secret unlock");
        let every = SecretList {
            secrets: vec![SecretInfo { rule: ServerRule::Ask, ..list.secrets[0].clone() }],
            ..list.clone()
        };
        assert!(listed(&every).starts_with("api-token  asks every time  changed "), "{}", listed(&every));
        assert!(listed(&SecretList::default()).starts_with("No secrets yet."));
    }
}
