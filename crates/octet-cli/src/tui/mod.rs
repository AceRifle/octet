//! The interactive terminal screen.
//!
//! The screen is only a window onto the engine: closing it stops nothing, and
//! it can be reopened (or replaced by a newer version of itself) at any time.

mod app;
mod input;
mod menu;
mod text;
mod transcript;
mod view;

use std::io::{self, IsTerminal, Stdout, Write};
use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use crossterm::event::{DisableBracketedPaste, EnableBracketedPaste, Event as TermEvent, EventStream};
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen, SetTitle,
};
use crossterm::{cursor, execute};
use futures::{FutureExt, StreamExt};
use octet_core::paths::Paths;
use octet_core::proto::Notification;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use tokio::sync::mpsc;

use self::app::{Action, App};
use crate::account::{self, AccountAction};
use crate::{update, Outcome};

/// How much is handled between two redraws at most, so that a flood of
/// output never makes the keyboard feel stuck.
const BATCH: usize = 2000;

/// Results of work done off to the side.
enum Background {
    UpdateAvailable(String),
    UpdateInstalled(Result<String, String>),
}

pub async fn run(paths: &Paths, cwd: &Path) -> Result<Outcome> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        bail!("The interactive screen needs a terminal. For scripts use: octet run \"your task\"");
    }
    // With `--on` the screen shows another computer's Octet: the folder is
    // one of that computer's and is not looked up here, and nothing this
    // screen does touches this computer (no update, no account sign-in).
    let far = crate::reach::machine().is_some();
    let cwd = match far {
        true => cwd.to_path_buf(),
        false => {
            let cwd =
                cwd.canonicalize().with_context(|| format!("cannot open the folder {}", cwd.display()))?;
            plain_path(&cwd)
        }
    };
    let (client, mut notifications) = crate::reach::connect(paths).await?;
    let mut app = App::start(&cwd, client).await?;

    let mut side = app.side_results();

    let (background_tx, mut background) = mpsc::unbounded_channel();
    if !far {
        let (paths, tx) = (paths.clone(), background_tx.clone());
        tokio::task::spawn_blocking(move || {
            if let Some(version) = update::check_quietly(&paths) {
                let _ = tx.send(Background::UpdateAvailable(version));
            }
        });
    }

    let mut screen = Screen::open()?;
    let mut keys = EventStream::new();
    let mut ticker = tokio::time::interval(Duration::from_millis(100));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // Why the engine said it is stopping, if it did.
    let mut stopping: Option<bool> = None;
    let mut updating = false;
    let mut dirty = true;

    loop {
        if dirty {
            screen.terminal.draw(|frame| view::draw(frame, &mut app))?;
            dirty = false;
        }
        tokio::select! {
            event = keys.next() => {
                let mut events = match event {
                    Some(Ok(event)) => vec![event],
                    Some(Err(err)) => return Err(err).context("cannot read the keyboard"),
                    None => return Ok(Outcome::Exit(0)),
                };
                // Take everything that is already waiting in one go: pasted
                // text arrives as a burst of keys.
                while events.len() < BATCH {
                    match keys.next().now_or_never() {
                        Some(Some(Ok(event))) => events.push(event),
                        _ => break,
                    }
                }
                dirty = events.iter().any(|event| !matches!(event, TermEvent::Key(key) if key.kind == crossterm::event::KeyEventKind::Release));
                app.on_terminal(events).await;
            }
            notification = notifications.recv() => {
                let mut next = notification;
                let mut gone = false;
                for _ in 0..BATCH {
                    match next.take() {
                        Some(Notification::Stopping { for_update }) => stopping = Some(for_update),
                        // Octet is being removed from the computer: leave,
                        // and do not start the engine again.
                        Some(Notification::Quitting {}) if !far => {
                            drop(screen);
                            println!("Octet is being removed from this computer.");
                            return Ok(Outcome::Exit(0));
                        }
                        Some(notification) => app.on_notification(notification).await,
                        None => {
                            gone = true;
                            break;
                        }
                    }
                    match notifications.try_recv() {
                        Ok(notification) => next = Some(notification),
                        Err(mpsc::error::TryRecvError::Empty) => break,
                        Err(mpsc::error::TryRecvError::Disconnected) => {}
                    }
                }
                dirty = true;
                if gone {
                    // Connect's copy was read and the machine can answer
                    // itself again (or is gone for good): open it again,
                    // once, and carry on with what answers now.
                    if crate::reach::copy().is_some() {
                        if let Ok((client, fresh)) = crate::reach::connect(paths).await {
                            notifications = fresh;
                            app.reattach(client).await?;
                            continue;
                        }
                    }
                    // The other computer cannot be reached any more (or its
                    // engine stopped): this screen does not reopen it.
                    if let Some(lost) = crate::reach::lost() {
                        drop(screen);
                        bail!(lost);
                    }
                    // The engine went away.
                    match stopping.take() {
                        // A newer version took over: reopen as that version.
                        Some(true) => {
                            app.remember_for_reopen();
                            drop(screen);
                            return Ok(Outcome::Reopen);
                        }
                        // Someone stopped it on purpose.
                        Some(false) => {
                            drop(screen);
                            println!("Octet's engine was stopped. Threads that were working carry on; run `octet` to come back.");
                            return Ok(Outcome::Exit(0));
                        }
                        // It crashed or was killed: start it again and catch up.
                        None => {
                            let (client, fresh) = crate::reach::connect(paths).await?;
                            notifications = fresh;
                            app.reattach(client).await?;
                        }
                    }
                }
            }
            _ = ticker.tick() => dirty |= app.on_tick(),
            Some(result) = side.recv() => {
                app.on_side(result).await;
                dirty = true;
            }
            Some(result) = background.recv() => {
                match result {
                    Background::UpdateAvailable(version) => app.update = Some(version),
                    Background::UpdateInstalled(Ok(version)) => {
                        app.announce(format!("Octet {version} is installed. Switching over…"), false);
                    }
                    Background::UpdateInstalled(Err(message)) => {
                        updating = false;
                        app.announce(message, true);
                    }
                }
                dirty = true;
            }
        }

        if std::mem::take(&mut app.bell) {
            // The terminal's own sound (or its flashing tab).
            let _ = io::stdout().write_all(b"\x07").and_then(|()| io::stdout().flush());
        }
        match app.action.take() {
            None => {}
            Some(Action::Quit) => return Ok(Outcome::Exit(0)),
            Some(Action::Update) if far => {
                if let Err(refused) = crate::reach::here_only("update") {
                    app.announce(refused.to_string(), true);
                }
                dirty = true;
            }
            Some(Action::AddAccount(_)) if far => {
                if let Err(refused) = crate::reach::here_only("account add") {
                    app.announce(refused.to_string(), true);
                }
                dirty = true;
            }
            Some(Action::Update) if updating => {}
            Some(Action::Update) => {
                updating = true;
                app.announce("Downloading the newest Octet… you can keep working.", false);
                let (paths, tx) = (paths.clone(), background_tx.clone());
                tokio::spawn(async move {
                    let for_install = paths.clone();
                    let installed =
                        tokio::task::spawn_blocking(move || update::install_latest(&for_install)).await;
                    let result = match installed {
                        Ok(Ok(version)) => update::finish(&paths).await.map(|()| version),
                        Ok(Err(err)) => Err(err),
                        Err(err) => Err(err.into()),
                    };
                    let _ = tx.send(Background::UpdateInstalled(result.map_err(|err| format!("{err:#}"))));
                });
                dirty = true;
            }
            Some(Action::AddAccount(provider)) => {
                // The provider's own sign-in runs in the plain terminal. It
                // must have the keyboard to itself.
                drop(keys);
                screen.suspend();
                println!("Connecting a {provider} account. Octet comes back when this is done.\n");
                let action = AccountAction::Add {
                    provider,
                    label: None,
                    key_stdin: false,
                    base_url: None,
                    no_check: false,
                    existing: false,
                    device: false,
                    terminal: false,
                    // It says how it went and waits for Enter itself, so
                    // that nothing of it still reads the keyboard after.
                    pause: true,
                    account: None,
                    // A program that is not installed: it asks first, here.
                    install: false,
                };
                let _ = account::run(paths, action).await;
                screen.resume()?;
                keys = EventStream::new();
                dirty = true;
            }
        }
    }
}

/// Windows' `canonicalize` answers in the `\\?\C:\…` form, which other
/// programs (the AI's tools among them) handle badly.
fn plain_path(path: &Path) -> std::path::PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => rest.into(),
        _ => path.to_path_buf(),
    }
}

/// The terminal while Octet draws on it. Gives it back in its normal state
/// when dropped, also when Octet stops because of an error.
struct Screen {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl Screen {
    fn open() -> Result<Self> {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            leave();
            previous(info);
        }));
        enter()?;
        let terminal =
            Terminal::new(CrosstermBackend::new(io::stdout())).context("cannot draw on this terminal")?;
        Ok(Self { terminal })
    }

    /// Hand the terminal to another program for a while.
    fn suspend(&mut self) {
        leave();
    }

    fn resume(&mut self) -> Result<()> {
        enter()?;
        self.terminal.clear()?;
        Ok(())
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        leave();
    }
}

fn enter() -> Result<()> {
    enable_raw_mode().context("cannot take over the terminal")?;
    execute!(io::stdout(), EnterAlternateScreen)?;
    // Not every terminal can mark pasted text; typing works either way.
    let _ = execute!(io::stdout(), EnableBracketedPaste, SetTitle("Octet"));
    // Some terminals turn the mouse wheel into arrow keys on a full-screen
    // program, which would flip through earlier messages. Ask them not to.
    let _ = io::stdout().write_all(b"\x1b[?1007l").and_then(|()| io::stdout().flush());
    Ok(())
}

fn leave() {
    let _ = execute!(io::stdout(), DisableBracketedPaste);
    let _ = execute!(io::stdout(), LeaveAlternateScreen, cursor::Show);
    let _ = disable_raw_mode();
}
