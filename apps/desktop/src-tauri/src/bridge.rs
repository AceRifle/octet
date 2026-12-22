//! The app's connection to the engine.
//!
//! The web page asks through [`Bridge::client`]; what the engine says without
//! being asked is passed on to the page as events:
//!
//! - `octet:connected` — a connection is up (again); the page reloads its state
//! - `octet:notify` — a batch of engine notifications, in order
//! - `octet:disconnected` — the engine went away; a new connection follows

use std::sync::Arc;
use std::time::Duration;

use octet_core::paths::Paths;
use octet_core::proto::{Notification, Request, Response};
use octet_engine::Client;
use tauri::{AppHandle, Emitter};
use tokio::sync::{mpsc, watch};

/// How many notifications are passed to the page in one go at most.
const BATCH: usize = 500;
/// How long a request waits for the engine to come up.
const PATIENCE: Duration = Duration::from_secs(30);

pub struct Bridge {
    pub paths: Paths,
    client: watch::Sender<Option<Client>>,
}

impl Bridge {
    pub fn new(paths: Paths) -> Self {
        Self { paths, client: watch::channel(None).0 }
    }

    /// The connection, waiting a moment for it when the engine is starting.
    pub async fn client(&self) -> Result<Client, String> {
        let mut current = self.client.subscribe();
        let connected = tokio::time::timeout(PATIENCE, current.wait_for(Option::is_some)).await;
        match connected {
            Ok(Ok(client)) => Ok(client.clone().expect("checked by wait_for")),
            _ => Err("Octet's engine is not answering. Close Octet and open it again.".to_string()),
        }
    }
}

/// This computer's own engine, for the part of the app that also reaches
/// the engines of other computers (`octet-window`).
impl octet_window::Local for Bridge {
    fn request(&self, request: Request) -> octet_window::Later<'_, Response> {
        Box::pin(async move { self.client().await?.request(request).await.map_err(|err| format!("{err:#}")) })
    }

    fn request_with_id(
        &self,
        request: Request,
        request_id: Option<String>,
    ) -> octet_window::Later<'_, Response> {
        Box::pin(async move {
            let client = self.client().await?;
            let result = match request_id.filter(|id| !id.is_empty() && client.can("request_ids")) {
                Some(id) => client.request_as(&id, request).await,
                None => client.request(request).await,
            };
            result.map_err(|err| format!("{err:#}"))
        })
    }

    fn capabilities(&self) -> octet_window::Later<'_, Vec<String>> {
        Box::pin(async move { Ok(self.client().await?.capabilities().to_vec()) })
    }
}

/// Keep a connection to the engine for as long as the app is open.
pub fn start(app: AppHandle, bridge: Arc<Bridge>) {
    tauri::async_runtime::spawn(async move {
        loop {
            match octet_engine::connect(&bridge.paths).await {
                Ok((client, notifications)) => {
                    let version = client.engine_version().to_string();
                    bridge.client.send_replace(Some(client));
                    let _ = app.emit("octet:connected", version);
                    let end = forward(&app, notifications).await;
                    bridge.client.send_replace(None);
                    if end == End::Quit {
                        // Octet is being removed from the computer: close,
                        // and do not start the engine again.
                        app.exit(0);
                        return;
                    }
                    let _ = app.emit("octet:disconnected", ());
                    // A newer Octet took over: this window reopens as that
                    // version. Threads are not touched by any of this.
                    if end == End::ForUpdate && newer_installed(&bridge.paths) {
                        restart(&app);
                        return;
                    }
                }
                Err(err) => {
                    let _ = app.emit("octet:engine-error", format!("{err:#}"));
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
    });
}

/// Why the engine went away.
#[derive(PartialEq, Eq)]
enum End {
    /// It did not say (it was stopped, or it crashed).
    Lost,
    /// A newer version is taking over.
    ForUpdate,
    /// Everything is being stopped for good.
    Quit,
}

/// Pass notifications on until the engine goes away (or says that Octet is
/// being removed). Returns what it said about why.
async fn forward(app: &AppHandle, mut notifications: mpsc::UnboundedReceiver<Notification>) -> End {
    let mut end = End::Lost;
    while let Some(first) = notifications.recv().await {
        // Take what is already waiting in one go: an answer being written
        // arrives as a flood of small pieces.
        let mut batch = vec![first];
        while batch.len() < BATCH {
            match notifications.try_recv() {
                Ok(next) => batch.push(next),
                Err(_) => break,
            }
        }
        for notification in &batch {
            match notification {
                Notification::Stopping { for_update: true } => end = End::ForUpdate,
                Notification::Stopping { for_update: false } => end = End::Lost,
                Notification::Quitting {} => return End::Quit,
                _ => {}
            }
        }
        let _ = app.emit("octet:notify", &batch);
    }
    end
}

fn newer_installed(paths: &Paths) -> bool {
    octet_core::proc::current_version(paths)
        .is_some_and(|installed| octet_update::is_newer(&installed, octet_core::version()))
}

/// Close this window and open the installed app in its place.
pub fn restart(app: &AppHandle) {
    let Some(bridge) = tauri::Manager::try_state::<Arc<Bridge>>(app) else { return };
    let program = bridge.paths.app_exe();
    let program = if program.is_file() { Ok(program) } else { std::env::current_exe() };
    if let Ok(program) = program {
        let me = std::process::id().to_string();
        let _ = std::process::Command::new(program).args([crate::AFTER, &me]).spawn();
    }
    app.exit(0);
}
