//! The Octet app for Android.
//!
//! A phone runs no engine. The program is the page (the Windows app's page,
//! `apps/desktop/dist`, which lays itself out for a phone), the window's side
//! of Octet Connect (`octet-window`, with [`NoEngine`] and the phone's words)
//! and the phone's own place in the Connect ([`phone::Phone`]: `joined.json`
//! under the app's private data folder, the device's key sealed by Android's
//! key store).
//!
//! The commands are the ones the page calls on a phone, under the Windows
//! app's names and with its arguments and answers (`bridge.ts`,
//! `tauriBackend`); a command the page never calls on a phone is not here.
//! The page is told through the events `octet:connect`, `octet:remote` and
//! `octet:upload`, as the Windows app tells it, and how far a newer Octet
//! for the phone has come from Connect through `octet:app-update`
//! ([`update`]). Nothing that is asked or answered is logged.
//!
//! *Stay connected for notifications* (Settings → General, kept on the
//! phone) is a foreground service of the Kotlin side (`ConnectService`, in a
//! process of its own) that runs a quiet line to Connect through this same
//! library (`listen`, JNI) and shows each alert as a notification; a tap
//! comes back to the page as `notification_opened`.
//!
//! Tauri is a dependency for Windows, macOS, Android, and iOS: on Windows and
//! macOS this is compiled with the workspace's checks (and never run); on Linux
//! the crate is empty.
#![cfg(any(windows, target_os = "macos", target_os = "android", target_os = "ios"))]

#[cfg(target_os = "android")]
mod android;
#[cfg(any(target_os = "ios", test))]
mod ios;
#[cfg(target_os = "android")]
mod listen;
mod phone;
mod program;
mod started;
mod update;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use octet_connect::Device;
use octet_core::proto::{Request, Response};
use octet_window::elsewhere::Pictures;
use octet_window::{
    Connect, ConnectInfo, Gate, NoEngine, Options, Pairing, SharedOverview, ThisDevice, Told,
};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use crate::phone::{Phone, Seal};
use crate::program::{AppInfo, AttachSource};
use crate::started::Started;

/// What the commands use: the window's side of Connect and the pictures it
/// has fetched. Registered before any window exists and filled by `start`:
/// a command that arrives earlier waits for it (see [`started`]).
struct Program {
    connect: Connect,
    pictures: Pictures,
    /// The app's cache folder (Android's `cacheDir`): the update is in
    /// `update/` there.
    cache: PathBuf,
}

type Linked<'a> = State<'a, Started<Program>>;

// ───────────────────────── the engines of the machines ─────────────────────────

/// Ask a machine's engine something and wait for its answer. A phone has no
/// engine: without a machine (or with the phone's own id) the answer is
/// "This device runs no threads itself."
#[tauri::command]
async fn request(
    connect: Linked<'_>,
    req: Request,
    machine: Option<String>,
    request_id: Option<String>,
) -> Result<Response, String> {
    connect.get().await?.connect.request_with_id(req, machine, request_id).await
}

/// What a machine's engine can do, by name.
#[tauri::command]
async fn capabilities(connect: Linked<'_>, machine: Option<String>) -> Result<Vec<String>, String> {
    connect.get().await?.connect.capabilities(machine).await
}

// ───────────────────────── Connect ─────────────────────────

#[tauri::command]
async fn connect_info(connect: Linked<'_>) -> Result<ConnectInfo, String> {
    Ok(connect.get().await?.connect.info().await)
}

/// Join the Connect a pairing link leads to, as a device that is not a
/// machine. The link is used once and kept nowhere.
#[tauri::command]
async fn connect_join(
    connect: Linked<'_>,
    link: String,
    name: Option<String>,
) -> Result<ConnectInfo, String> {
    connect.get().await?.connect.join(link, name).await
}

/// Take the phone out of its Connect: Connect is asked to forget it, and
/// its place and key are removed. Its quiet line for notifications stops,
/// and the switch is off.
#[tauri::command]
async fn connect_leave<R: Runtime>(app: AppHandle<R>, connect: Linked<'_>) -> Result<ConnectInfo, String> {
    let info = connect.get().await?.connect.leave().await?;
    if info.joined.is_none() {
        let _ = set_stay(&app, false, None).await;
    }
    Ok(info)
}

#[tauri::command]
async fn connect_devices(connect: Linked<'_>) -> Result<Vec<Device>, String> {
    connect.get().await?.connect.devices().await
}

#[tauri::command]
async fn connect_remove_device(connect: Linked<'_>, id: String) -> Result<Vec<Device>, String> {
    connect.get().await?.connect.remove_device(id).await
}

/// A pairing link for another device, handed to the page and kept nowhere.
#[tauri::command]
async fn connect_pair(connect: Linked<'_>, look: bool) -> Result<Pairing, String> {
    connect.get().await?.connect.pair(look).await
}

/// Let in a device that waits to be let in (by id).
#[tauri::command]
async fn connect_let_in(connect: Linked<'_>, id: String) -> Result<Vec<Device>, String> {
    connect.get().await?.connect.let_in(id).await
}

/// Refuse a device that waits to be let in (by id).
#[tauri::command]
async fn connect_refuse(connect: Linked<'_>, id: String) -> Result<Vec<Device>, String> {
    connect.get().await?.connect.refuse(id).await
}

/// How new devices come into the Connect, as far as the phone knows: the
/// refused tries of the last day (whether they have to be let in is only
/// known on the computer Connect runs on).
#[tauri::command]
async fn connect_gate(connect: Linked<'_>) -> Result<Gate, String> {
    connect.get().await?.connect.gate().await
}

/// The app came to the front, or the network changed: check now.
#[tauri::command]
async fn connect_probe(connect: Linked<'_>) -> Result<(), String> {
    connect.get().await?.connect.probe();
    Ok(())
}

#[tauri::command]
async fn connect_shared(connect: Linked<'_>) -> Result<SharedOverview, String> {
    connect.get().await?.connect.shared().await
}

#[tauri::command]
async fn connect_shared_use(connect: Linked<'_>, id: String) -> Result<SharedOverview, String> {
    connect.get().await?.connect.shared_use(id).await
}

#[tauri::command]
async fn connect_shared_drop(connect: Linked<'_>, id: String) -> Result<SharedOverview, String> {
    connect.get().await?.connect.shared_drop(id).await
}

// ───────────────────────── files and pictures of a machine ─────────────────────────

/// Files to attach to a message of a thread on `machine`, as data only:
/// their paths there. How far each is arrives as `octet:upload`.
#[tauri::command]
async fn attach_to(
    connect: Linked<'_>,
    machine: Option<String>,
    files: Vec<AttachSource>,
) -> Result<Vec<PathBuf>, String> {
    program::attach_to(&connect.get().await?.connect, machine, files).await
}

/// A picture a thread on `machine` names, as a `data:` address (kept for
/// the life of the app).
#[tauri::command]
async fn read_image(
    connect: Linked<'_>,
    thread: Option<String>,
    path: PathBuf,
    machine: Option<String>,
) -> Result<String, String> {
    let program = connect.get().await?;
    program::read_image(&program.connect, &program.pictures, thread, path, machine).await
}

// ───────────────────────── the app ─────────────────────────

/// What Android says about the phone and the app (its model name, the
/// app's `versionName`), asked of it once. (Registered on the builder: it
/// needs nothing of `start`.)
#[derive(Default)]
struct About(OnceLock<Android>);

#[derive(Clone, Default)]
struct Android {
    model: Option<String>,
    version: Option<String>,
}

async fn about<R: Runtime>(app: &AppHandle<R>, known: &About) -> Android {
    match known.0.get() {
        Some(said) => said.clone(),
        None => {
            let said = android_says(app).await;
            known.0.get_or_init(|| said).clone()
        }
    }
}

#[tauri::command]
async fn app_info<R: Runtime>(app: AppHandle<R>, known: State<'_, About>) -> Result<AppInfo, String> {
    let said = about(&app, &known).await;
    Ok(program::app_info(said.model.as_deref(), said.version.as_deref()))
}

// ───────────────────────── a newer Octet for the phone ─────────────────────────

/// The version of the phone app Connect keeps, when it is newer than this
/// app; `None` when it is not, or the Connect keeps none (one from before
/// it did says nothing).
#[tauri::command]
async fn app_update_held<R: Runtime>(
    app: AppHandle<R>,
    known: State<'_, About>,
    connect: Linked<'_>,
) -> Result<Option<String>, String> {
    if cfg!(target_os = "ios") {
        let _ = (app, known, connect);
        return Ok(None);
    }
    let own = program::own_version(about(&app, &known).await.version.as_deref());
    let program = connect.get().await?;
    update::newer_held(&program.connect, &program.cache, &own).await
}

/// Fetch it from Connect into the app's cache and check it (Octet's
/// release signature, here on the phone). How far it is goes to the page
/// as `octet:app-update`. Gives its version.
#[tauri::command]
async fn app_update_fetch<R: Runtime>(
    app: AppHandle<R>,
    known: State<'_, About>,
    connect: Linked<'_>,
) -> Result<String, String> {
    if cfg!(target_os = "ios") {
        let _ = (app, known, connect);
        return Err("Updates on iOS are installed through TestFlight or Xcode.".to_string());
    }
    let own = program::own_version(about(&app, &known).await.version.as_deref());
    let program = connect.get().await?;
    let told = app.clone();
    let progress = move |done: u64, size: u64| {
        let _ = told.emit("octet:app-update", serde_json::json!({ "done": done, "size": size }));
    };
    update::fetch(&program.connect, &program.cache, &own, update::release_key(), progress).await
}

/// Whether Android lets this app hand an update to its installer without
/// first asking the person to allow it (`canRequestPackageInstalls`).
#[tauri::command]
async fn app_update_can_install<R: Runtime>(app: AppHandle<R>) -> Result<bool, String> {
    can_install(&app).await
}

/// Hand the fetched update (checked once more) to Android's installer, which
/// asks the person. Nothing of a name or a path comes from the page.
#[tauri::command]
async fn app_update_install<R: Runtime>(app: AppHandle<R>, connect: Linked<'_>) -> Result<(), String> {
    let program = connect.get().await?;
    update::check(&program.cache, update::release_key()).await?;
    install_apk(&app).await
}

// ───────────────────────── notifications while Octet is not on the screen ─────────────────────────

/// Whether the phone stays connected for notifications (`on`), and, when
/// turning it on was asked, whether Android refused notifications
/// (`refused`: the switch stays off).
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub struct StayConnected {
    #[serde(default)]
    pub on: bool,
    #[serde(default)]
    pub refused: bool,
}

/// What a tap on one of the phone's notifications asked for: that thread
/// (none: the alert named none) of that machine.
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct Tap {
    pub machine: String,
    pub thread: Option<String>,
}

#[tauri::command]
async fn stay_connected<R: Runtime>(app: AppHandle<R>) -> Result<StayConnected, String> {
    stay_now(&app).await
}

/// Switch *Stay connected for notifications* on or off. Only a phone that
/// joined a Connect stays connected to it.
#[tauri::command]
async fn set_stay_connected<R: Runtime>(
    app: AppHandle<R>,
    connect: Linked<'_>,
    on: bool,
) -> Result<StayConnected, String> {
    let dir = app.path().app_data_dir().map_err(|err| format!("{err:#}"))?;
    if on && connect.get().await?.connect.info().await.joined.is_none() {
        return Err(ThisDevice::Phone.not_joined().to_string());
    }
    set_stay(&app, on, Some(dir.to_string_lossy().into_owned())).await
}

/// The thread a tap on a notification asked for, once.
#[tauri::command]
async fn notification_opened<R: Runtime>(app: AppHandle<R>) -> Result<Option<Tap>, String> {
    tapped(&app).await
}

/// The page has drawn itself. (On a phone the app is shown from the start.)
#[tauri::command]
fn ready() {}

/// Open a web link in the phone's own browser. The app never navigates
/// anywhere itself.
#[tauri::command]
fn open_external<R: Runtime>(app: AppHandle<R>, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    program::may_open(&url)?;
    app.opener().open_url(url, None::<&str>).map_err(|err| format!("{err:#}"))
}

/// Back on the first screen: the app goes to the background, as it is.
#[tauri::command]
async fn leave_app<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    leave(&app).await
}

#[cfg(target_os = "android")]
async fn android_says<R: Runtime>(app: &AppHandle<R>) -> Android {
    let kotlin = app.state::<android::Kotlin<R>>().inner().clone();
    let info = tauri::async_runtime::spawn_blocking(move || kotlin.info().ok()).await.ok().flatten();
    match info {
        Some(info) => Android { model: Some(info.model), version: Some(info.version) },
        None => Android::default(),
    }
}

#[cfg(target_os = "ios")]
async fn android_says<R: Runtime>(_app: &AppHandle<R>) -> Android {
    Android { model: Some(ios::device_model()), version: None }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
async fn android_says<R: Runtime>(_app: &AppHandle<R>) -> Android {
    Android::default()
}

#[cfg(target_os = "android")]
async fn can_install<R: Runtime>(app: &AppHandle<R>) -> Result<bool, String> {
    let kotlin = app.state::<android::Kotlin<R>>().inner().clone();
    tauri::async_runtime::spawn_blocking(move || kotlin.can_install())
        .await
        .map_err(|err| format!("{err:#}"))?
}

#[cfg(target_os = "ios")]
async fn can_install<R: Runtime>(_app: &AppHandle<R>) -> Result<bool, String> {
    Ok(false)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
async fn can_install<R: Runtime>(_app: &AppHandle<R>) -> Result<bool, String> {
    Err(ONLY_ANDROID.to_string())
}

#[cfg(target_os = "android")]
async fn install_apk<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let kotlin = app.state::<android::Kotlin<R>>().inner().clone();
    tauri::async_runtime::spawn_blocking(move || kotlin.install_apk())
        .await
        .map_err(|err| format!("{err:#}"))?
}

#[cfg(target_os = "ios")]
async fn install_apk<R: Runtime>(_app: &AppHandle<R>) -> Result<(), String> {
    Err("Updates on iOS are installed through TestFlight or Xcode.".to_string())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
async fn install_apk<R: Runtime>(_app: &AppHandle<R>) -> Result<(), String> {
    Err(ONLY_ANDROID.to_string())
}

#[cfg(target_os = "android")]
async fn leave<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let kotlin = app.state::<android::Kotlin<R>>().inner().clone();
    tauri::async_runtime::spawn_blocking(move || kotlin.leave_app())
        .await
        .map_err(|err| format!("{err:#}"))?
}

#[cfg(target_os = "ios")]
async fn leave<R: Runtime>(_app: &AppHandle<R>) -> Result<(), String> {
    Ok(())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
async fn leave<R: Runtime>(_app: &AppHandle<R>) -> Result<(), String> {
    Err(ONLY_ANDROID.to_string())
}

#[cfg(target_os = "android")]
async fn stay_now<R: Runtime>(app: &AppHandle<R>) -> Result<StayConnected, String> {
    let kotlin = app.state::<android::Kotlin<R>>().inner().clone();
    tauri::async_runtime::spawn_blocking(move || kotlin.stay_connected())
        .await
        .map_err(|err| format!("{err:#}"))?
}

#[cfg(target_os = "ios")]
async fn stay_now<R: Runtime>(_app: &AppHandle<R>) -> Result<StayConnected, String> {
    Ok(StayConnected::default())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
async fn stay_now<R: Runtime>(_app: &AppHandle<R>) -> Result<StayConnected, String> {
    Err(ONLY_ANDROID.to_string())
}

#[cfg(target_os = "android")]
async fn set_stay<R: Runtime>(
    app: &AppHandle<R>,
    on: bool,
    dir: Option<String>,
) -> Result<StayConnected, String> {
    let kotlin = app.state::<android::Kotlin<R>>().inner().clone();
    // (Waits for the person's answer when Android asks about notifications.)
    tauri::async_runtime::spawn_blocking(move || kotlin.set_stay_connected(on, dir.as_deref()))
        .await
        .map_err(|err| format!("{err:#}"))?
}

#[cfg(target_os = "ios")]
async fn set_stay<R: Runtime>(
    _app: &AppHandle<R>,
    on: bool,
    _dir: Option<String>,
) -> Result<StayConnected, String> {
    if on {
        Err("Background notifications are not available on iOS yet.".to_string())
    } else {
        Ok(StayConnected::default())
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
async fn set_stay<R: Runtime>(
    _app: &AppHandle<R>,
    _on: bool,
    _dir: Option<String>,
) -> Result<StayConnected, String> {
    Err(ONLY_ANDROID.to_string())
}

#[cfg(target_os = "android")]
async fn tapped<R: Runtime>(app: &AppHandle<R>) -> Result<Option<Tap>, String> {
    let kotlin = app.state::<android::Kotlin<R>>().inner().clone();
    tauri::async_runtime::spawn_blocking(move || kotlin.notification_opened())
        .await
        .map_err(|err| format!("{err:#}"))?
}

#[cfg(target_os = "ios")]
async fn tapped<R: Runtime>(_app: &AppHandle<R>) -> Result<Option<Tap>, String> {
    Ok(None)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
async fn tapped<R: Runtime>(_app: &AppHandle<R>) -> Result<Option<Tap>, String> {
    Err(ONLY_ANDROID.to_string())
}

#[cfg(target_os = "android")]
fn sealer<R: Runtime>(app: &AppHandle<R>) -> Arc<dyn Seal> {
    Arc::new(app.state::<android::Kotlin<R>>().inner().clone())
}

#[cfg(target_os = "ios")]
fn sealer<R: Runtime>(_app: &AppHandle<R>) -> Arc<dyn Seal> {
    Arc::new(ios::KeychainSeal)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn sealer<R: Runtime>(_app: &AppHandle<R>) -> Arc<dyn Seal> {
    Arc::new(NotHere)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
const ONLY_ANDROID: &str = "This only works on Android.";

/// Where there is no mobile key store (compiled on desktop for workspace
/// checks, never run there): nothing is sealed.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
struct NotHere;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl Seal for NotHere {
    fn seal(&self, _plain: &[u8]) -> Result<Vec<u8>, String> {
        Err(ONLY_ANDROID.to_string())
    }
    fn open(&self, _sealed: &[u8]) -> Result<Vec<u8>, String> {
        Err(ONLY_ANDROID.to_string())
    }
}

// ───────────────────────── the program ─────────────────────────

/// Start the program and fill what the commands wait for. It never fails the
/// app: a start that went wrong is what every command then answers.
fn start<R: Runtime>(app: &tauri::App<R>) {
    let program = begin(app);
    app.state::<Started<Program>>().fill(program);
}

fn begin<R: Runtime>(app: &tauri::App<R>) -> Result<Program, String> {
    let root = app.path().app_data_dir().map_err(|err| format!("{err:#}"))?;
    let cache = app.path().app_cache_dir().map_err(|err| format!("{err:#}"))?;
    let phone = Arc::new(Phone::new(root, sealer(app.handle())));
    let handle = app.handle().clone();
    // What the page is told, as the Windows app tells it.
    let tell: octet_window::Tell = Arc::new(move |told| {
        let _ = match told {
            Told::Connect(info) => handle.emit("octet:connect", *info),
            Told::Remote(said) => handle.emit("octet:remote", said),
            Told::Upload { id, sent, size } => {
                handle.emit("octet:upload", serde_json::json!({ "id": id, "sent": sent, "size": size }))
            }
        };
    });
    let options = Options { this: ThisDevice::Phone, ..Options::default() };
    let (connect, owner) = Connect::new(phone, Arc::new(NoEngine), tell, options);
    tauri::async_runtime::spawn(owner);
    Ok(Program { connect, pictures: Pictures::default(), cache })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default().plugin(tauri_plugin_opener::init());
    #[cfg(target_os = "android")]
    let builder = builder.plugin(android::plugin());
    builder
        // Before any window exists: a command the page calls before `start`
        // has run finds these and waits.
        .manage(Started::<Program>::default())
        .manage(About::default())
        .setup(|app| {
            start(app);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            request,
            capabilities,
            connect_info,
            connect_join,
            connect_leave,
            connect_devices,
            connect_remove_device,
            connect_pair,
            connect_let_in,
            connect_refuse,
            connect_gate,
            connect_probe,
            connect_shared,
            connect_shared_use,
            connect_shared_drop,
            attach_to,
            read_image,
            app_info,
            app_update_held,
            app_update_fetch,
            app_update_can_install,
            app_update_install,
            ready,
            open_external,
            leave_app,
            stay_connected,
            set_stay_connected,
            notification_opened,
        ])
        .run(tauri::generate_context!())
        .expect("the app runs");
}
