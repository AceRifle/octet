//! Small read-only commands: `octet threads`, `octet models`, `octet engine`.

use std::time::Duration;

use anyhow::Result;
use clap::Subcommand;
use octet_core::model::{ProviderCatalog, WaitReason, Waiting};
use octet_core::paths::Paths;
use octet_core::proto::{Notification, ThreadSnapshot};

use crate::common::{ago, project_word, short_id, status_word};

pub async fn threads(paths: &Paths, all: bool, json: bool) -> Result<()> {
    let (client, _) = crate::reach::connect(paths).await?;
    let threads = client.threads(all).await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&threads)?);
        return Ok(());
    }
    if threads.is_empty() {
        println!("No threads yet. Start one with `octet`, or: octet run \"your task\"");
        return Ok(());
    }
    for thread in family_order(&threads) {
        let meta = &thread.meta;
        let folder = project_word(meta);
        let queued =
            if thread.queue.is_empty() { String::new() } else { format!(" +{} queued", thread.queue.len()) };
        // A sub-agent is shown under the thread that started it.
        let title = match (&meta.parent, meta.pinned) {
            (Some(_), _) => format!("↳ {}", meta.title),
            (None, true) => format!("{} {}", crate::library::PIN, meta.title),
            (None, false) => meta.title.clone(),
        };
        // Not looked at yet (see them alone with: octet inbox).
        let title = if meta.unread { format!("{} {title}", crate::automation::UNREAD) } else { title };
        let model = match &meta.profile {
            Some(profile) => format!("{profile}: {}", meta.target.label()),
            None => meta.target.label(),
        };
        let waiting = meta
            .waiting
            .as_ref()
            .map(|waiting| format!("  ({})", waiting_words(waiting)))
            .unwrap_or_default();
        println!(
            "{}  {:<10} {:<44} {:<30} {:<16} {}{}{}{}",
            short_id(&meta.id),
            status_word(meta.status),
            clip(&title, 44),
            clip(&model, 30),
            clip(&folder, 16),
            ago(meta.updated_at),
            queued,
            waiting,
            if meta.archived { "  (archived)" } else { "" },
        );
    }
    Ok(())
}

/// What a thread waits for before Octet carries on with it by itself:
/// "waiting until 14:05", "waiting for the connection".
pub fn waiting_words(waiting: &Waiting) -> String {
    match (waiting.reason, waiting.until) {
        (_, Some(until)) => {
            let local = until.with_timezone(&chrono::Local);
            if until - chrono::Utc::now() < chrono::Duration::hours(20) {
                format!("waiting until {}", local.format("%H:%M"))
            } else {
                format!("waiting until {}", local.format("%A %H:%M"))
            }
        }
        (WaitReason::Offline, None) => "waiting for the connection".to_string(),
        (_, None) => "waiting".to_string(),
    }
}

/// The threads in the order given, with each sub-agent moved to just below
/// the thread that started it.
pub fn family_order(threads: &[ThreadSnapshot]) -> Vec<&ThreadSnapshot> {
    let listed = |id: &str| threads.iter().any(|thread| thread.meta.id == id);
    let mut out = Vec::with_capacity(threads.len());
    for thread in threads {
        // A sub-agent whose parent is not in the list stands on its own.
        if thread.meta.parent.as_deref().is_some_and(listed) {
            continue;
        }
        out.push(thread);
        out.extend(
            threads.iter().filter(|child| child.meta.parent.as_deref() == Some(thread.meta.id.as_str())),
        );
    }
    out
}

fn clip(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let mut out: String = text.chars().take(width.saturating_sub(1)).collect();
    out.push('…');
    out
}

pub async fn models(paths: &Paths, refresh: bool) -> Result<()> {
    let (client, mut notifications) = crate::reach::connect(paths).await?;
    let mut catalog = client.catalog(refresh).await?;
    if refresh {
        // Each connected provider's CLI is asked afresh; wait for them.
        let mut waiting = catalog.len();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        while waiting > 0 {
            match tokio::time::timeout_at(deadline, notifications.recv()).await {
                Ok(Some(Notification::Catalog(fresh))) => {
                    catalog = fresh;
                    waiting -= 1;
                }
                Ok(Some(_)) => {}
                Ok(None) => match crate::reach::lost() {
                    Some(lost) => anyhow::bail!(lost),
                    None => break,
                },
                Err(_) => break,
            }
        }
    }
    if catalog.is_empty() {
        println!(
            "No account is connected yet. Add one{} with: octet account add claude",
            crate::reach::there()
        );
        return Ok(());
    }
    for provider in &catalog {
        print_provider(provider);
    }
    Ok(())
}

fn print_provider(provider: &ProviderCatalog) {
    println!("{} ({})", provider.name, provider.provider);
    for model in &provider.models {
        let mut extras = Vec::new();
        if !model.efforts.is_empty() {
            extras.push(format!("effort: {}", model.efforts.join(", ")));
        }
        if !model.options.is_empty() {
            let options: Vec<&str> = model.options.iter().map(|option| option.key.as_str()).collect();
            extras.push(format!("options: {}", options.join(", ")));
        }
        println!(
            "  {:<24} {}{}{}",
            model.id,
            model.name,
            if model.is_default { "  (default)" } else { "" },
            if extras.is_empty() { String::new() } else { format!("   [{}]", extras.join("; ")) },
        );
    }
}

#[derive(Subcommand)]
pub enum EngineAction {
    /// Show whether the background engine is running and what it is doing.
    Status,
    /// Stop the background engine. Working threads carry on.
    Stop,
    /// Start the background engine now. (It also starts by itself when needed.)
    Start {
        /// Octet's home folder, when it is not the usual one.
        #[arg(long, hide = true)]
        home: Option<std::path::PathBuf>,
    },
}

pub async fn engine(paths: &Paths, action: EngineAction) -> Result<()> {
    match action {
        EngineAction::Status => match octet_engine::connect_existing(paths).await? {
            None => println!("The engine is not running. It starts by itself when needed."),
            Some((client, _)) => {
                let status = client.status().await?;
                println!(
                    "Engine {} (pid {}): {} threads, {} working, {} background workers",
                    status.version,
                    status.pid,
                    status.threads,
                    status.running,
                    status.runners.len()
                );
                for runner in status.runners {
                    println!(
                        "  {}  {:<10} {}",
                        short_id(&runner.thread),
                        status_word(runner.status),
                        runner.version
                    );
                }
            }
        },
        EngineAction::Start { home } => {
            // This is what runs when the computer starts, if that is switched on.
            let paths = home.map_or_else(|| paths.clone(), Paths::at);
            octet_engine::connect(&paths).await?;
            println!("The engine is running.");
        }
        EngineAction::Stop => {
            // With the switch `stay-on`, the system starts it again (Linux).
            let stays = match octet_engine::connect_existing(paths).await? {
                Some((client, _)) => client.settings().await.is_ok_and(|settings| settings.stay_on),
                None => false,
            };
            if octet_engine::stop_engine(paths, false).await? {
                println!("Engine stopped. Threads that were working carry on.");
                if stays && cfg!(target_os = "linux") {
                    println!(
                        "It is set to stay on, so it is started again in a moment. To change that: octet \
                         settings stay-on off"
                    );
                }
            } else {
                println!("The engine was not running.");
            }
        }
    }
    Ok(())
}
