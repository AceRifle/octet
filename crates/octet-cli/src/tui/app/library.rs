//! `/search`, `/pin`, `/unpin`, `/export`, `/usage` and `/import`.

use octet_core::proto::{ImportableChat, SearchHit};

use super::*;
use crate::library::{export_file, source_name, usage_cells};

impl App {
    pub(super) async fn library_command(&mut self, name: &str, rest: &str) -> Result<()> {
        match name {
            "search" => {
                if rest.is_empty() {
                    bail!("Say what to look for: /search login page");
                }
                let (client, query) = (self.client.clone(), rest.to_string());
                self.aside("Searching…", async move {
                    let found = client.search(&query, false).await;
                    Side::Found(found.map(|hits| (query, hits)).map_err(|err| format!("{err:#}")))
                });
            }
            "pin" | "unpin" => {
                let id = self.started_thread()?;
                let pinned = name == "pin";
                self.client.pin(&id, pinned).await?;
                self.say(if pinned {
                    "Pinned: this thread stays at the top of the list. Undo with /unpin"
                } else {
                    "This thread is no longer pinned."
                });
            }
            "export" => {
                // (It writes into the project folder, which with `--on` is
                // a folder of another computer.)
                if let Some(name) = crate::reach::machine() {
                    anyhow::bail!(
                        "The conversation would be saved on this computer, and the thread is on {name}. Use: \
                         octet --on {name} export <thread> --output <file>"
                    );
                }
                let id = self.started_thread()?;
                let title = self.thread().map(|thread| thread.meta.title.clone()).unwrap_or_default();
                let project_dir = self.project_dir().to_path_buf();
                let file = match rest {
                    "" => export_file(&project_dir, &title),
                    // A name alone means a file in the project folder.
                    named => project_dir.join(named),
                };
                let client = self.client.clone();
                self.aside("Writing the conversation out…", async move {
                    let written = match client.export(&id).await {
                        Ok(text) => tokio::fs::write(&file, text)
                            .await
                            .map_err(|err| format!("Could not write {}: {err}", file.display())),
                        Err(err) => Err(format!("{err:#}")),
                    };
                    Side::Told(written.map(|()| format!("Saved the conversation as {}", file.display())))
                });
            }
            "usage" => {
                let days = match rest {
                    "" => 30,
                    text => match text.parse::<u32>() {
                        Ok(days) if days > 0 => days,
                        _ => bail!("Say how many days back: /usage 7"),
                    },
                };
                let history = self.client.usage_history(days).await?;
                let mut rows = Vec::new();
                if history.totals.is_empty() {
                    rows.push(Row::new("Nothing was used in that time.", "", Mark::None, Choice::Nothing));
                }
                for used in usage_cells(&history.totals, &self.accounts) {
                    let detail = format!(
                        "{} · {} turns · {} in · {} out · {}",
                        used.account, used.turns, used.input, used.output, used.cost
                    );
                    let label = format!("{} · {}", used.provider, used.model);
                    rows.push(Row::new(label, detail, Mark::None, Choice::Nothing));
                }
                if !self.accounts.is_empty() {
                    rows.push(Row::heading("Accounts now"));
                }
                for account in &self.accounts {
                    let label = format!("{} · {}", account.provider, account.label);
                    rows.push(Row::new(label, usage_summary(account), Mark::None, Choice::Nothing));
                }
                let title = if days == 1 {
                    "Used today".to_string()
                } else {
                    format!("Used in the last {days} days")
                };
                let hint = "↑↓ move · Esc close · tokens in and out; cost only where the provider says it";
                self.menu = Some(Menu::new(title, hint, rows, None));
            }
            "import" => {
                let client = self.client.clone();
                let source = match rest {
                    "" => None,
                    source => Some(source.to_ascii_lowercase()),
                };
                self.aside("Looking for Claude Code and Codex chats…", async move {
                    Side::Chats(client.importable(source.as_deref()).await.map_err(|err| format!("{err:#}")))
                });
            }
            _ => {}
        }
        Ok(())
    }

    /// The outcome of a search, a look for old chats, or bringing one in.
    pub(super) async fn on_library_side(&mut self, side: Side) {
        match side {
            Side::Found(Ok((query, hits))) if hits.is_empty() => {
                self.say(format!("Nothing found for “{query}”."));
            }
            Side::Found(Ok((query, hits))) => {
                self.notice = None;
                let rows = hits.into_iter().map(hit_row).collect();
                let hint = "↑↓ move · Enter open the thread · Esc cancel";
                self.menu = Some(Menu::new(format!("Found for “{query}”"), hint, rows, None));
            }
            Side::Chats(Ok(chats)) if chats.is_empty() => {
                self.say("No Claude Code or Codex chats were found on this computer.");
            }
            Side::Chats(Ok(chats)) => {
                self.notice = None;
                let rows = chats.into_iter().map(chat_row).collect();
                let hint = "↑↓ move · Enter bring it in as a thread · Esc cancel";
                self.menu = Some(Menu::new("Bring in a chat", hint, rows, None));
            }
            Side::Imported(Ok(thread)) => {
                let (id, title) = (thread.meta.id.clone(), thread.meta.title.clone());
                self.upsert(*thread);
                match self.open(&id).await {
                    Ok(()) => self.say(format!("Brought in: {title}. Your next message continues it here.")),
                    Err(err) => self.fail(err),
                }
            }
            Side::Found(Err(err)) | Side::Chats(Err(err)) | Side::Imported(Err(err)) => self.fail(err),
            _ => {}
        }
    }

    /// A row of the search results or of the chats was picked.
    pub(super) async fn library_choice(&mut self, choice: Choice) {
        match choice {
            Choice::OpenThread(id) => {
                self.focus = Focus::Input;
                if let Err(err) = self.open(&id).await {
                    self.fail(err);
                }
            }
            Choice::ImportChat { source, id } => {
                let client = self.client.clone();
                self.aside("Bringing the chat in…", async move {
                    let made = client.import(&source, &id).await;
                    Side::Imported(made.map(Box::new).map_err(|err| format!("{err:#}")))
                });
            }
            _ => {}
        }
    }
}

fn folder(dir: &Path) -> String {
    dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

fn hit_row(hit: SearchHit) -> Row {
    // The words were found in the title itself: say where the thread is.
    let detail = match hit.seq {
        None => format!("{} · {}", folder(&hit.project_dir), ago(hit.ts)),
        Some(_) => hit.snippet,
    };
    Row::new(hit.title, detail, Mark::None, Choice::OpenThread(hit.thread))
}

fn chat_row(chat: ImportableChat) -> Row {
    let mut detail = format!("{} · {}", source_name(&chat.source), ago(chat.updated_at));
    if let Some(dir) = &chat.project_dir {
        detail.push_str(&format!(" · {}", folder(dir)));
    }
    if chat.messages > 0 {
        detail.push_str(&format!(" · {} messages", chat.messages));
    }
    Row::new(chat.title, detail, Mark::None, Choice::ImportChat { source: chat.source, id: chat.id })
}
