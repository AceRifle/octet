//! Dictation, on the program's side of the app.
//!
//! The page records; this hands the sound to the speech helper
//! (`octet __transcribe`, through `octet_speech::client`) and gives the page
//! the text. **This computer's own dictation goes nowhere else**: not to
//! the engine, not into a file, not into a log. (Only a window that cannot
//! turn speech into text itself, a phone, hands its recording to an engine,
//! through Connect: `octet-engine`'s dictation. This app never does.) Speech
//! models are fetched and removed here too, from the fixed list in
//! `octet_speech::models`.
//!
//! A person who chose a service on the internet instead (OpenAI, Grok,
//! OpenRouter) has the recording sent there, and only there, with the API
//! key of one of their own API-key accounts (`octet_speech::cloud`). The key
//! is read from the key store here and never reaches the page.
//!
//! What an engine does the same way for a phone (unpacking the recording,
//! the list of models, which account a service may be given) is in
//! `octet_speech`, once.
//!
//! - `octet:voice-download` — how far the download of a model has come

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use octet_core::paths::Paths;
use octet_speech::client::{Helper, Request, Stopper, STOPPED};
use octet_speech::cloud::{self, CloudModel, NO_KEY};
use octet_speech::download::{self, Fetch};
use octet_speech::models::{self, SpeechModelInfo};
use octet_speech::recording;
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::bridge::Bridge;

const DOWNLOADING: &str = "Another speech model is being downloaded. Wait for it to finish.";

/// What the app keeps for dictation while it is open.
pub struct Voice {
    /// The speech helper. Whoever holds this is having something written down.
    helper: Arc<Mutex<Helper>>,
    /// Stops the helper without waiting for the lock above.
    stopper: Stopper,
    /// The switch that stops the download that is running, while one is.
    downloading: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    /// How often dictation was given up (`voice_stop`). A service on the
    /// internet cannot be stopped half-way; its answer is dropped when this
    /// moved while it was awaited.
    stops: Arc<AtomicU64>,
}

impl Voice {
    /// `program`: the `octet` program; `home`: Octet's home folder.
    pub fn new(program: PathBuf, home: PathBuf) -> Self {
        let helper = Helper::new(program, Some(home));
        let stopper = helper.stopper();
        Self {
            helper: Arc::new(Mutex::new(helper)),
            stopper,
            downloading: Arc::default(),
            stops: Arc::default(),
        }
    }
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn told(err: impl std::fmt::Display) -> String {
    format!("{err:#}")
}

#[tauri::command]
pub fn voice_models(bridge: State<'_, Arc<Bridge>>) -> Vec<SpeechModelInfo> {
    models::listed(&bridge.paths)
}

/// How far a download has come (the event `octet:voice-download`).
#[derive(Serialize, Clone)]
struct Progress {
    id: &'static str,
    have: u64,
    of: u64,
}

/// One download at a time: taking the place fails while another has it,
/// and the place is given back when this is dropped.
struct Place {
    downloading: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    cancel: Arc<AtomicBool>,
}

impl Place {
    fn take(downloading: &Arc<Mutex<Option<Arc<AtomicBool>>>>) -> Result<Self, String> {
        let mut running = lock(downloading);
        if running.is_some() {
            return Err(DOWNLOADING.into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *running = Some(cancel.clone());
        Ok(Self { downloading: downloading.clone(), cancel })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        *lock(&self.downloading) = None;
    }
}

/// Fetch a speech model. Answers `done`, or `cancelled` when it was stopped
/// (what arrived is kept, and the next download carries on from there).
#[tauri::command]
pub async fn voice_download(
    app: AppHandle,
    bridge: State<'_, Arc<Bridge>>,
    voice: State<'_, Arc<Voice>>,
    id: String,
) -> Result<&'static str, String> {
    let model = models::known(&id)?;
    let place = Place::take(&voice.downloading)?;
    let paths = bridge.paths.clone();
    tokio::task::spawn_blocking(move || {
        let fetched = download::download(&paths, model, &place.cancel, &mut |have, of| {
            let _ = app.emit("octet:voice-download", Progress { id: &model.id, have, of });
        });
        drop(place);
        match fetched? {
            Fetch::Done => Ok("done"),
            Fetch::Cancelled => Ok("cancelled"),
        }
    })
    .await
    .map_err(told)?
}

/// Stop the download that is running, if one is.
#[tauri::command]
pub fn voice_cancel_download(voice: State<'_, Arc<Voice>>) {
    if let Some(cancel) = lock(&voice.downloading).as_ref() {
        cancel.store(true, Ordering::Relaxed);
    }
}

/// Delete a speech model from this computer (and what an unfinished
/// download left of it).
#[tauri::command]
pub fn voice_remove(
    bridge: State<'_, Arc<Bridge>>,
    voice: State<'_, Arc<Voice>>,
    id: String,
) -> Result<(), String> {
    let model = models::known(&id)?;
    // The helper may have the file open, and Windows deletes no open file.
    voice.stopper.stop();
    remove(&bridge.paths, model)
}

fn remove(paths: &Paths, model: &models::Model) -> Result<(), String> {
    models::remove(paths, model)
        .map_err(|err| format!("Octet could not remove the speech model {}: {err}", model.name))
}

/// Turn a recording into text. Rejects with `Stopped.` when it was stopped
/// on purpose (`voice_stop`), and with a sentence for anything else.
#[tauri::command]
pub async fn voice_transcribe(
    voice: State<'_, Arc<Voice>>,
    model: String,
    language: Option<String>,
    words: Vec<String>,
    audio: String,
) -> Result<String, String> {
    let helper = voice.helper.clone();
    tokio::task::spawn_blocking(move || {
        let samples = recording::from_base64(&audio)?;
        drop(audio);
        if samples.is_empty() {
            return Ok(String::new());
        }
        let request =
            Request { model: &model, language: language.as_deref(), words: &words, samples: &samples };
        lock(&helper).transcribe(&request, Helper::limit_for(samples.len()))
    })
    .await
    .map_err(told)?
}

/// Give up the dictation that is being written down, on this computer or
/// by a service on the internet.
#[tauri::command]
pub fn voice_stop(voice: State<'_, Arc<Voice>>) {
    voice.stops.fetch_add(1, Ordering::SeqCst);
    voice.stopper.stop();
}

/// The speech models OpenRouter offers (its public list; no key is sent).
#[tauri::command]
pub async fn voice_cloud_models() -> Result<Vec<CloudModel>, String> {
    tokio::task::spawn_blocking(|| cloud::models(cloud::stand_in().as_deref())).await.map_err(told)?
}

/// What the page gets of a service's answer: nothing of it once dictation
/// was given up (`stops` moved on from `ticket`) while it was awaited.
fn unless_stopped(answer: Result<String, String>, stops: &AtomicU64, ticket: u64) -> Result<String, String> {
    if stops.load(Ordering::SeqCst) == ticket {
        answer
    } else {
        Err(STOPPED.into())
    }
}

/// Turn a recording into text with a service on the internet, using the
/// key of one of the person's API-key accounts. Rejects with `Stopped.`
/// when it was stopped on purpose (`voice_stop`; the request is left to end
/// by itself and its answer is dropped), and with a sentence for anything
/// else. Neither the key nor the text is logged or kept.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn voice_transcribe_cloud(
    bridge: State<'_, Arc<Bridge>>,
    voice: State<'_, Arc<Voice>>,
    provider: String,
    account: String,
    model: Option<String>,
    language: Option<String>,
    words: Vec<String>,
    audio: String,
) -> Result<String, String> {
    let service = cloud::service(&provider)?;
    // From here on a `voice_stop` counts, also while the engine is asked.
    let ticket = voice.stops.load(Ordering::SeqCst);
    let accounts = bridge.client().await?.accounts().await.map_err(told)?;
    cloud::usable(&accounts, &account, service)?;
    let key = octet_accounts::secrets::api_key(&bridge.paths, &account).ok_or_else(|| NO_KEY.to_string())?;
    let answer = tokio::task::spawn_blocking(move || {
        let samples = recording::from_base64(&audio)?;
        drop(audio);
        if samples.is_empty() {
            return Ok(String::new());
        }
        let ask = cloud::Ask {
            key: &key,
            model: model.as_deref(),
            language: language.as_deref(),
            words: &words,
            samples: &samples,
        };
        cloud::transcribe(service, cloud::stand_in().as_deref(), &ask)
    })
    .await
    .map_err(told)?;
    unless_stopped(answer, &voice.stops, ticket)
}

/// Whether an address is a page of the app itself (the page Tauri serves
/// from inside the program), and not something from elsewhere.
#[cfg(any(windows, test))]
fn own_page(uri: &str) -> bool {
    ["http://tauri.localhost", "https://tauri.localhost", "tauri://localhost"].iter().any(|origin| {
        uri.strip_prefix(origin).is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?', '#']))
    })
}

/// Answer the question "… wants to use your microphone" for the app's own
/// page. The person chose in Settings → Voice where speech is turned into
/// text, and that choice is the permission. Every other question, and the
/// microphone for any other page, is left to the page engine as before.
#[cfg(windows)]
pub fn allow_own_microphone(window: &tauri::WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_KIND_MICROPHONE,
        COREWEBVIEW2_PERMISSION_STATE_ALLOW,
    };
    use webview2_com::{take_pwstr, PermissionRequestedEventHandler};
    use windows::core::PWSTR;

    // (Should this not work out, the page engine asks with its own
    // question, as it would have.)
    let _ = window.with_webview(|webview| unsafe {
        let Ok(page) = webview.controller().CoreWebView2() else { return };
        let mut token = 0i64;
        let _ = page.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                args.PermissionKind(&mut kind)?;
                if kind != COREWEBVIEW2_PERMISSION_KIND_MICROPHONE {
                    return Ok(());
                }
                let mut uri = PWSTR::null();
                args.Uri(&mut uri)?;
                if own_page(&take_pwstr(uri)) {
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW)?;
                }
                Ok(())
            })),
            &mut token,
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    // (How a recording is unpacked, the list of models and which account a
    // service may be given are `octet_speech`'s, and tested there.)

    #[test]
    fn an_answer_that_comes_after_stopping_is_dropped() {
        let stops = AtomicU64::new(7);
        let ticket = stops.load(Ordering::SeqCst);
        assert_eq!(unless_stopped(Ok("heard".into()), &stops, ticket), Ok("heard".into()));
        assert_eq!(unless_stopped(Err("No.".into()), &stops, ticket), Err("No.".into()));
        // `voice_stop` in between: neither the text nor the sentence lands.
        stops.fetch_add(1, Ordering::SeqCst);
        assert_eq!(unless_stopped(Ok("heard".into()), &stops, ticket), Err(STOPPED.into()));
        assert_eq!(unless_stopped(Err("No.".into()), &stops, ticket), Err(STOPPED.into()));
        // The next dictation starts from where the count is now.
        let ticket = stops.load(Ordering::SeqCst);
        assert_eq!(unless_stopped(Ok("again".into()), &stops, ticket), Ok("again".into()));
        assert_eq!(STOPPED, "Stopped.");
    }

    #[test]
    fn only_one_model_is_downloaded_at_a_time() {
        let downloading = Arc::default();
        let first = Place::take(&downloading).unwrap();
        assert_eq!(Place::take(&downloading).err().as_deref(), Some(DOWNLOADING));
        // Cancelling reaches the one that runs.
        lock(&downloading).as_ref().unwrap().store(true, Ordering::Relaxed);
        assert!(first.cancel.load(Ordering::Relaxed));
        drop(first);
        let next = Place::take(&downloading).expect("the place is free again");
        assert!(!next.cancel.load(Ordering::Relaxed), "a new download starts without the old cancel");
    }

    #[test]
    fn the_page_gets_the_list_as_before() {
        let root = std::env::temp_dir().join(format!("octet-desktop-voice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths::at(root.clone());
        let list = models::listed(&paths);
        // The twelve fields the page reads, for every model.
        let written = serde_json::to_value(&list).unwrap();
        for model in written.as_array().unwrap() {
            let fields: Vec<&str> = model.as_object().unwrap().keys().map(String::as_str).collect();
            assert_eq!(fields.len(), 12, "{fields:?}");
            for field in [
                "id",
                "name",
                "about",
                "bytes",
                "only",
                "licence",
                "languages",
                "detects",
                "wrong",
                "seconds",
                "downloaded",
                "partly",
            ] {
                assert!(fields.contains(&field), "{field}");
            }
        }
        assert!(remove(&paths, models::model("canary-1b-v2").unwrap()).is_ok(), "nothing to remove is fine");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_the_apps_own_page_is_its_own() {
        for own in [
            "http://tauri.localhost",
            "http://tauri.localhost/",
            "https://tauri.localhost/index.html",
            "tauri://localhost/",
            "http://tauri.localhost/#settings",
        ] {
            assert!(own_page(own), "{own}");
        }
        for other in [
            "",
            "https://example.com/",
            "http://tauri.localhost.example.com/",
            "http://tauri.localhost:8080/",
            "http://tauri.localhostx/",
            "http://localhost/",
            "https://example.com/?next=http://tauri.localhost/",
            "http://evil@tauri.localhost/",
        ] {
            assert!(!own_page(other), "{other}");
        }
    }
}
