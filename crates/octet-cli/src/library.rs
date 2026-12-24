//! Finding and keeping threads, what was used, and bringing in old chats:
//! `octet search`, `octet pin`, `octet unpin`, `octet export`, `octet usage`
//! and `octet import`. The terminal screen uses the same wording.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Result};
use clap::Subcommand;
use octet_core::model::Account;
use octet_core::paths::{safe_file_name, Paths};
use octet_core::proto::{ImportableChat, SearchHit, UsageHistory, UsageTotal};

use crate::common::{ago, find_thread, short_id, usage_summary};

/// The sign in front of a pinned thread, wherever threads are listed.
pub const PIN: &str = "★";

#[derive(Subcommand)]
pub enum LibraryCommand {
    /// Look for words in your threads: their titles and what was said.
    Search {
        /// The words to look for; all of them must be in the same message.
        #[arg(required = true)]
        words: Vec<String>,
        /// Look in archived threads too.
        #[arg(long)]
        all: bool,
        /// Look on all your computers of your Connect, not only this one:
        /// on each that is on, and in Connect's copy of the conversations
        /// of each that is off.
        #[arg(long)]
        everywhere: bool,
    },
    /// Write a thread's conversation out as a Markdown document.
    Export {
        /// The thread: its id (as `octet threads` shows it) or its title.
        thread: String,
        /// Write to this file instead of printing the document.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Keep a thread at the top of the thread list.
    Pin {
        /// The thread: its id or its title.
        thread: String,
    },
    /// Let a pinned thread go back among the others.
    Unpin {
        /// The thread: its id or its title.
        thread: String,
    },
    /// Put a thread away in the archive.
    Archive {
        /// The thread: its id or its title.
        thread: String,
    },
    /// Bring an archived thread back to the thread list.
    Unarchive {
        /// The thread: its id or its title.
        thread: String,
    },
    /// Show what was used lately, per model and account.
    Usage {
        /// How many days back, today included.
        #[arg(long, default_value_t = 30)]
        days: u32,
        /// Print usage data as JSON.
        #[arg(long)]
        json: bool,
    },
    /// List your chats from supported AI tools (Claude Code, Codex, Cursor,
    /// OpenCode, Antigravity, Pi, T3 Code), or bring one in as a thread:
    /// `octet import <id>`.
    Import {
        /// The chat to bring in: its id. For a chat the list shows, the
        /// start of the id is enough. Leave out to see the chats.
        id: Option<String>,
        /// Only the chats of one program: claude, codex, cursor, opencode,
        /// antigravity, pi, or t3code.
        #[arg(long)]
        from: Option<String>,
    },
}

pub async fn run(paths: &Paths, command: LibraryCommand) -> Result<()> {
    if let LibraryCommand::Search { words, all, everywhere: true } = command {
        return everywhere(paths, &words.join(" "), all).await;
    }
    let (client, _) = crate::reach::connect(paths).await?;
    let thread = |wanted: String| {
        let client = client.clone();
        async move {
            let threads = client.threads(true).await?;
            find_thread(&threads, &wanted).cloned()
        }
    };
    match command {
        LibraryCommand::Search { words, all, .. } => {
            let query = words.join(" ");
            let hits = client.search(&query, all).await?;
            if hits.is_empty() {
                println!(
                    "Nothing found for “{query}”.{}",
                    if all { "" } else { " (Archived threads: --all)" }
                );
            }
            for hit in &hits {
                println!("{}", hit_line(hit));
            }
        }
        LibraryCommand::Export { thread: wanted, output } => {
            let text = client.export(&thread(wanted).await?.meta.id).await?;
            match output {
                Some(file) => {
                    std::fs::write(&file, text)
                        .map_err(|err| anyhow::anyhow!("Could not write {}: {err}", file.display()))?;
                    println!("Wrote {}", file.display());
                }
                None => print!("{text}"),
            }
        }
        LibraryCommand::Pin { thread: wanted } => {
            let found = thread(wanted).await?;
            client.pin(&found.meta.id, true).await?;
            println!("Pinned “{}”. It stays at the top of the thread list.", found.meta.title);
        }
        LibraryCommand::Unpin { thread: wanted } => {
            let found = thread(wanted).await?;
            client.pin(&found.meta.id, false).await?;
            println!("“{}” is no longer pinned.", found.meta.title);
        }
        LibraryCommand::Archive { thread: wanted } => {
            let found = thread(wanted).await?;
            client.archive(&found.meta.id, true).await?;
            println!(
                "Archived “{}”. Bring it back with: octet unarchive {}",
                found.meta.title,
                short_id(&found.meta.id)
            );
        }
        LibraryCommand::Unarchive { thread: wanted } => {
            let found = thread(wanted).await?;
            client.archive(&found.meta.id, false).await?;
            println!("Unarchived “{}”.", found.meta.title);
        }
        LibraryCommand::Usage { days, json } => {
            let history = client.usage_history(days).await?;
            let accounts = client.accounts().await?;
            if json {
                let payload = serde_json::json!({
                    "days": days,
                    "history": history,
                    "accounts": accounts,
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                print!("{}", usage_text(&history, &accounts, days));
            }
        }
        LibraryCommand::Import { id: None, from } => {
            let chats = client.importable(from.as_deref()).await?;
            if chats.is_empty() {
                println!(
                    "No chats from Claude Code, Codex, Cursor, OpenCode, Antigravity, Pi, or T3 Code were found on this computer."
                );
                return Ok(());
            }
            for chat in &chats {
                println!("{}", chat_line(chat));
            }
            println!("\nBring one in as a thread with: octet import <id>   (the start of the id is enough)");
        }
        LibraryCommand::Import { id: Some(id), from } => {
            let chats = client.importable(from.as_deref()).await?;
            let thread = match find_chat(&chats, &id) {
                Ok(chat) => client.import(&chat.source, &chat.id).await?,
                // The list holds only the newest chats: an older one is
                // asked for by its whole id.
                Err(not_listed) => {
                    let sources = match from.as_deref() {
                        Some(source) => vec![source],
                        None => vec!["claude", "codex", "cursor", "opencode", "antigravity", "pi", "t3code"],
                    };
                    let mut found = None;
                    for source in sources {
                        match client.import(source, id.trim()).await {
                            Ok(thread) => {
                                found = Some(thread);
                                break;
                            }
                            Err(err) if err.to_string().starts_with("There is no such") => {}
                            // It is there, and cannot be brought in: say why.
                            Err(err) => return Err(err),
                        }
                    }
                    match found {
                        Some(thread) => thread,
                        None => return Err(not_listed),
                    }
                }
            };
            println!("{}  {}", thread.meta.id, thread.meta.title);
            println!("Its next message continues the chat here: octet run --thread {} \"…\"", thread.meta.id);
        }
    }
    Ok(())
}

fn folder(dir: &Path) -> String {
    dir.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| dir.display().to_string())
}

/// How long `search --everywhere` waits for one computer.
const ASKING: Duration = Duration::from_secs(15);

/// What one computer found, or why it could not be asked.
struct Found {
    machine: String,
    /// Read from Connect's copy: it is off (`Some(false)`), or closed to
    /// other devices (`Some(true)`).
    copy: Option<bool>,
    hits: std::result::Result<Vec<SearchHit>, String>,
}

/// `octet search --everywhere`: this computer, then every other computer of
/// the Connect it joined: its engine when it is on, Connect's copy of its
/// conversations when it is off. Each hit is named by its computer; those
/// that could not be asked are named at the end, with why.
async fn everywhere(paths: &Paths, query: &str, all: bool) -> Result<()> {
    let joined = octet_connect::files::read_joined(paths)?;
    let here_name =
        joined.as_ref().map(|joined| joined.name.clone()).unwrap_or_else(|| "This computer".into());
    let mut found = Vec::new();
    let here = async {
        let (client, _) = octet_engine::connect(paths).await?;
        client.search(query, all).await
    };
    found.push(Found { machine: here_name, copy: None, hits: here.await.map_err(|err| format!("{err:#}")) });
    let mut not_asked: Vec<String> = Vec::new();
    match joined {
        None => not_asked.push(
            "Your other computers: this computer has not joined a Connect, so only it was asked.".into(),
        ),
        Some(joined) => match crate::reach::arrive(paths).await {
            Err(err) => not_asked.push(format!("Your other computers: {err:#}")),
            Ok(arrived) => {
                let session = std::sync::Arc::new(arrived.session);
                let others: Vec<_> =
                    arrived.machines.iter().filter(|machine| machine.id != joined.device).cloned().collect();
                let asking = others.iter().map(|machine| ask_one(session.clone(), machine, query, all));
                found.extend(futures::future::join_all(asking).await);
            }
        },
    }
    let mut any = false;
    let mut from_copies = Vec::new();
    for one in &found {
        match &one.hits {
            Ok(hits) => {
                for hit in hits {
                    any = true;
                    println!("{}  {}", one.machine, hit_line(hit));
                }
                if let Some(closed) = one.copy {
                    from_copies.push(match closed {
                        true => format!("{} is closed to other devices right now", one.machine),
                        false => format!("{} is off", one.machine),
                    });
                }
            }
            Err(why) => not_asked.push(format!("{}: {why}", one.machine)),
        }
    }
    if !any {
        println!(
            "Nothing found for “{query}” on the computers that were asked.{}",
            if all { "" } else { " (Archived threads: --all)" }
        );
    }
    if !from_copies.is_empty() {
        println!();
    }
    for state in from_copies {
        println!("{state}: what was found there is from Connect's copy of its conversations.");
    }
    if !not_asked.is_empty() {
        println!("\nNot asked:");
        for line in not_asked {
            println!("  {line}");
        }
    }
    Ok(())
}

/// Search on one other computer, through a channel of `session`.
async fn ask_one(
    session: std::sync::Arc<octet_connect::Session>,
    machine: &octet_connect::Machine,
    query: &str,
    all: bool,
) -> Found {
    let name = machine.name.clone();
    if !machine.online && !machine.copy {
        let why = "it is off, and Connect keeps no copy of its conversations.".to_string();
        return Found { machine: name, copy: None, hits: Err(why) };
    }
    let asking = async {
        let channel = session.open(&machine.id).await.map_err(|err| format!("{err:#}"))?;
        let welcome = channel.welcome.clone();
        if welcome.protocol != octet_core::PROTOCOL {
            return Err(octet_accounts::connect::too_far_apart(&name, &welcome.version));
        }
        // (A machine that is on and answered by the copy is closed.)
        let copy = crate::reach::is_copy(&welcome).then_some(machine.online);
        let (client, _) = crate::reach::over(session.clone(), channel, &name);
        let hits = client.search(query, all).await.map_err(|err| format!("{err:#}"))?;
        Ok((copy, hits))
    };
    match tokio::time::timeout(ASKING, asking).await {
        Ok(Ok((copy, hits))) => Found { machine: name, copy, hits: Ok(hits) },
        Ok(Err(why)) => Found { machine: name, copy: None, hits: Err(why) },
        Err(_) => Found { machine: name, copy: None, hits: Err("it did not answer in time.".into()) },
    }
}

/// `id  title · project · snippet`. The id comes first, so that it can be
/// handed to other commands.
pub fn hit_line(hit: &SearchHit) -> String {
    format!("{}  {} · {} · {}", short_id(&hit.thread), hit.title, folder(&hit.project_dir), hit.snippet)
}

pub fn source_name(source: &str) -> &'static str {
    match source {
        "codex" => "Codex",
        "cursor" => "Cursor",
        "opencode" => "OpenCode",
        "antigravity" => "Antigravity",
        "pi" => "Pi",
        "t3code" => "T3 Code",
        _ => "Claude Code",
    }
}

/// `id · when · project · title`.
pub fn chat_line(chat: &ImportableChat) -> String {
    let project = chat.project_dir.as_deref().map(folder).unwrap_or_else(|| "-".to_string());
    format!("{} · {} · {} · {}", chat.id, ago(chat.updated_at), project, chat.title)
}

/// The chat whose id is `wanted`, or the only one whose id starts with it.
pub fn find_chat<'a>(chats: &'a [ImportableChat], wanted: &str) -> Result<&'a ImportableChat> {
    let wanted = wanted.trim();
    if let Some(exact) = chats.iter().find(|chat| chat.id == wanted) {
        return Ok(exact);
    }
    let matches: Vec<&ImportableChat> =
        chats.iter().filter(|chat| !wanted.is_empty() && chat.id.starts_with(wanted)).collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => bail!("No chat's id starts with `{wanted}`. See them with: octet import"),
        _ => bail!("More than one chat's id starts with `{wanted}`. Give more of the id."),
    }
}

/// The file a thread's conversation is saved as when none is named:
/// `<title>.md` in the project folder.
pub fn export_file(project_dir: &Path, title: &str) -> PathBuf {
    project_dir.join(safe_file_name(&format!("{title}.md")))
}

/// A count with its thousands apart: `1,234,567`.
fn number(n: u64) -> String {
    let digits = n.to_string();
    let threes: Vec<&str> = digits
        .as_bytes()
        .rchunks(3)
        .rev()
        .map(|three| std::str::from_utf8(three).unwrap_or_default())
        .collect();
    threes.join(",")
}

fn cost(cost: Option<f64>) -> String {
    match cost {
        // Octet does not guess prices: nothing is shown unless a vendor said.
        None => "-".to_string(),
        Some(cost) if cost > 0.0 && cost < 0.01 => format!("${cost:.4}"),
        Some(cost) => format!("${cost:.2}"),
    }
}

/// One group of turns, in words: what `octet usage` and `/usage` show.
pub struct UsageCells {
    pub provider: String,
    pub model: String,
    /// The account's name.
    pub account: String,
    pub turns: String,
    pub input: String,
    pub output: String,
    pub cost: String,
}

/// One entry per provider, model and account. `accounts` gives the accounts
/// their names.
pub fn usage_cells(totals: &[UsageTotal], accounts: &[Account]) -> Vec<UsageCells> {
    let name = |id: &Option<String>| match id {
        None => "-".to_string(),
        Some(id) => match accounts.iter().find(|account| &account.id == id) {
            Some(account) => account.label.clone(),
            None => "(removed)".to_string(),
        },
    };
    totals
        .iter()
        .map(|total| UsageCells {
            provider: total.provider.clone(),
            model: total.model.clone(),
            account: name(&total.account),
            turns: total.turns.to_string(),
            input: number(total.input_tokens),
            output: number(total.output_tokens),
            cost: cost(total.cost_usd),
        })
        .collect()
}

/// What `octet usage` prints and `/usage` shows: the period's totals, then
/// where each account's limits stand now.
pub fn usage_text(history: &UsageHistory, accounts: &[Account], days: u32) -> String {
    let days = days.max(1);
    let period = if days == 1 { "today".to_string() } else { format!("in the last {days} days") };
    let mut out = String::new();
    if history.totals.is_empty() {
        out.push_str(&format!("Nothing was used {period}.\n"));
    } else {
        out.push_str(&format!("Used {period}\n"));
        out.push_str(&format!(
            "{:<14} {:<26} {:<16} {:>5} {:>13} {:>12} {:>9}\n",
            "provider", "model", "account", "turns", "tokens in", "tokens out", "cost"
        ));
        for row in usage_cells(&history.totals, accounts) {
            out.push_str(&format!(
                "{:<14} {:<26} {:<16} {:>5} {:>13} {:>12} {:>9}\n",
                row.provider, row.model, row.account, row.turns, row.input, row.output, row.cost
            ));
        }
    }
    if !accounts.is_empty() {
        out.push_str("\nAccounts now\n");
        for account in accounts {
            out.push_str(&format!(
                "{:<14} {:<26} {}\n",
                account.provider,
                account.label,
                usage_summary(account)
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use octet_core::model::AccountKind;

    use super::*;

    fn chat(id: &str) -> ImportableChat {
        ImportableChat {
            source: "claude".into(),
            id: id.into(),
            title: "Fix the login".into(),
            project_dir: Some("/work/app".into()),
            updated_at: Utc::now(),
            messages: 2,
        }
    }

    #[test]
    fn a_chat_is_found_by_the_start_of_its_id() {
        let chats = [chat("abc-123"), chat("abd-456"), chat("abc")];
        assert_eq!(find_chat(&chats, "abd").unwrap().id, "abd-456");
        assert_eq!(find_chat(&chats, "abc").unwrap().id, "abc", "the whole id wins over a start");
        assert_eq!(find_chat(&chats, " abc-1 ").unwrap().id, "abc-123");
        assert!(find_chat(&chats, "ab").unwrap_err().to_string().contains("More than one"));
        assert!(find_chat(&chats, "x").unwrap_err().to_string().contains("No chat"));
        assert!(find_chat(&chats, "").is_err());
        assert_eq!(chat_line(&chats[0]), "abc-123 · just now · app · Fix the login");
    }

    #[test]
    fn usage_is_shown_as_a_small_table() {
        let account = Account {
            id: "a1".into(),
            provider: "claude".into(),
            kind: AccountKind::Subscription,
            label: "work".into(),
            profile_dir: None,
            identity: None,
            usage: Vec::new(),
            exhausted_until: None,
            paused: false,
            base_url: None,
            created_at: Utc::now(),
            limit_resets_at: None,
            sharing: None,
            usage_checked_at: None,
            usage_check: false,
            plan: None,
            spend: None,
            signed_out: false,
            usage_check_failed: false,
        };
        let total = |provider: &str, account: Option<&str>, cost_usd| UsageTotal {
            provider: provider.into(),
            model: "opus".into(),
            account: account.map(str::to_string),
            turns: 2,
            input_tokens: 1_234_567,
            output_tokens: 80,
            cost_usd,
        };
        let history = UsageHistory {
            days: Vec::new(),
            totals: vec![
                total("claude", Some("a1"), Some(1.5)),
                total("openai-api", Some("gone"), Some(0.002)),
                total("codex", None, None),
            ],
        };
        let text = usage_text(&history, std::slice::from_ref(&account), 30);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "Used in the last 30 days");
        assert!(lines[1].starts_with("provider") && lines[1].ends_with("cost"), "{}", lines[1]);
        let words = |line: &str| line.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        assert_eq!(words(lines[2]), ["claude", "opus", "work", "2", "1,234,567", "80", "$1.50"]);
        assert_eq!(words(lines[3]), ["openai-api", "opus", "(removed)", "2", "1,234,567", "80", "$0.0020"]);
        assert_eq!(words(lines[4]), ["codex", "opus", "-", "2", "1,234,567", "80", "-"]);
        assert_eq!(lines[6], "Accounts now");
        assert_eq!(words(lines[7]), ["claude", "work", "no", "usage", "reported", "yet"]);

        let nothing = usage_text(&UsageHistory::default(), &[], 1);
        assert_eq!(nothing, "Nothing was used today.\n");
        assert_eq!((number(0), number(999), number(1000)), ("0".into(), "999".into(), "1,000".into()));
    }

    #[test]
    fn a_conversation_is_saved_under_its_title() {
        let file = export_file(Path::new("/work/app"), "What is a/b?");
        assert_eq!(file, Path::new("/work/app").join("What is a b.md"));
        assert_eq!(export_file(Path::new("/w"), "").file_name().unwrap(), "untitled.md");
    }
}
