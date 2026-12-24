//! What the web page can ask the program to do.
//!
//! Almost everything goes straight to the engine through [`request`], in the
//! engine's own vocabulary. The rest are the few things only a program on
//! this computer can do: choosing a folder, starting a sign-in, updating.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine;
use octet_accounts::{secrets, sign_in_providers};
use octet_backend::provider::{api_provider, API_PROVIDERS};
use octet_backend::ApiAccess;
use octet_connect::Device;
use octet_core::model::{Account, AccountKind};
use octet_core::proto::{Request, Response};
use octet_engine::NewAccount;
use octet_update::release::Source;
use octet_window::{Connect, ConnectInfo, Gate, Pairing, SharedOverview};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::bridge::Bridge;

type Shared<'a> = State<'a, Arc<Bridge>>;
type Linked<'a> = State<'a, Connect>;

fn told(err: impl std::fmt::Display) -> String {
    format!("{err:#}")
}

/// Ask an engine something and wait for its answer: this computer's own
/// (no `machine`, or this computer's own id in its Connect), or the one of
/// another computer in the Connect.
#[tauri::command]
pub async fn request(
    connect: Linked<'_>,
    req: Request,
    machine: Option<String>,
    request_id: Option<String>,
) -> Result<Response, String> {
    connect.request_with_id(req, machine, request_id).await
}

/// What an engine can do, by name: the one that is running here, or a
/// machine's. The page offers only what is listed
/// (`octet_core::proto::CAPABILITIES`).
#[tauri::command]
pub async fn capabilities(connect: Linked<'_>, machine: Option<String>) -> Result<Vec<String>, String> {
    connect.capabilities(machine).await
}

/// Start (or reuse) a local `127.0.0.1:<local_port>` loopback forwarder to
/// `port` on remote Connect machine `machine`.
#[tauri::command]
pub async fn port_forward_start(connect: Linked<'_>, machine: String, port: u16) -> Result<u16, String> {
    connect.port_forward_start(&machine, port).await
}

/// Stop forwarding `port` on remote Connect machine `machine`.
#[tauri::command]
pub async fn port_forward_stop(connect: Linked<'_>, machine: String, port: u16) -> Result<(), String> {
    connect.port_forward_stop(&machine, port);
    Ok(())
}

// ───────────────────────── Connect ─────────────────────────

/// What the app knows about Connect right now. Changes arrive as the
/// event `octet:connect`.
#[tauri::command]
pub async fn connect_info(connect: Linked<'_>) -> Result<ConnectInfo, String> {
    Ok(connect.info().await)
}

/// Join the Connect a pairing link leads to. `name`: what this computer is
/// called there; none, the computer's own name. The link is used once and
/// kept nowhere.
#[tauri::command]
pub async fn connect_join(
    connect: Linked<'_>,
    link: String,
    name: Option<String>,
) -> Result<ConnectInfo, String> {
    connect.join(link, name).await
}

/// Take this computer out of its Connect. Threads stay. Refused on the
/// computer Connect itself runs on.
#[tauri::command]
pub async fn connect_leave(connect: Linked<'_>) -> Result<ConnectInfo, String> {
    connect.leave().await
}

/// The devices that may come into the Connect.
#[tauri::command]
pub async fn connect_devices(connect: Linked<'_>) -> Result<Vec<Device>, String> {
    connect.devices().await
}

/// Remove a device from the Connect: it is cut off at once. Answers with
/// the devices that are left.
#[tauri::command]
pub async fn connect_remove_device(connect: Linked<'_>, id: String) -> Result<Vec<Device>, String> {
    connect.remove_device(id).await
}

/// Let in a device that waits to be let in (by id). Answers with the
/// devices as they are then.
#[tauri::command]
pub async fn connect_let_in(connect: Linked<'_>, id: String) -> Result<Vec<Device>, String> {
    connect.let_in(id).await
}

/// Refuse a device that waits to be let in (by id). Answers with the
/// devices as they are then.
#[tauri::command]
pub async fn connect_refuse(connect: Linked<'_>, id: String) -> Result<Vec<Device>, String> {
    connect.refuse(id).await
}

/// How new devices come into the Connect, as far as this computer knows:
/// whether they have to be let in, and the refused tries of the last day.
#[tauri::command]
pub async fn connect_gate(connect: Linked<'_>) -> Result<Gate, String> {
    connect.gate().await
}

/// Draw the person's attention while the window is not in front: the
/// window's button in the taskbar flashes, and the notification the alerts
/// use says `text` (the page sends it only while notifications are on).
#[tauri::command]
pub fn draw_attention(app: AppHandle, text: String) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
    }
    octet_engine::show_notification("Octet", &text);
}

/// A pairing link for a new device (`look`: it may only look), as text and
/// as the squares of its QR code, for a device that may do everything (the
/// others get Connect's sentence). It is handed to the page and kept
/// nowhere here: not in a file, not in a log.
#[tauri::command]
pub async fn connect_pair(connect: Linked<'_>, look: bool) -> Result<Pairing, String> {
    connect.pair(look).await
}

/// The window came to the front, or the network changed: check the
/// connection to Connect now.
#[tauri::command]
pub fn connect_probe(connect: Linked<'_>) {
    connect.probe();
}

/// What the person's computers have in common, as Connect holds it: every
/// item, and the versions kept beside one after two changes met.
#[tauri::command]
pub async fn connect_shared(connect: Linked<'_>) -> Result<SharedOverview, String> {
    connect.shared().await
}

/// Use a kept version (by its id) on all the person's computers. Answers
/// with the set as it is then.
#[tauri::command]
pub async fn connect_shared_use(connect: Linked<'_>, id: String) -> Result<SharedOverview, String> {
    connect.shared_use(id).await
}

/// Throw a kept version away. Answers with the set as it is then.
#[tauri::command]
pub async fn connect_shared_drop(connect: Linked<'_>, id: String) -> Result<SharedOverview, String> {
    connect.shared_drop(id).await
}

#[derive(Serialize)]
pub struct AppInfo {
    version: &'static str,
    /// The user's home folder, for showing paths as `~/…`.
    home: Option<PathBuf>,
    providers: Vec<ProviderInfo>,
    /// The services an account can be added for with an API key.
    api_providers: Vec<ApiProviderInfo>,
    /// Octet's own folder (`~/.octet`), for showing paths under it.
    octet_home: PathBuf,
    /// What this computer calls itself: the name it gets in a Connect when
    /// none is given (the one `octet connect join` would use).
    computer_name: String,
}

#[derive(Serialize)]
pub struct ApiProviderInfo {
    /// Also the `provider` of its accounts and of its catalog entry.
    id: &'static str,
    name: &'static str,
    /// Whether an account of it needs the address of the service.
    needs_base_url: bool,
}

#[derive(Serialize)]
pub struct ProviderInfo {
    id: &'static str,
    name: &'static str,
    /// Whether more than one account of it can be connected.
    several_accounts: bool,
    /// Octet has not been tried with the real program yet.
    untried: bool,
    /// Its sign-in can be followed inside the app; the others' sign-in
    /// programs talk in a window of their own.
    guided_sign_in: bool,
}

#[tauri::command]
pub fn app_info(bridge: Shared<'_>) -> AppInfo {
    AppInfo {
        version: octet_core::version(),
        home: std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from),
        providers: sign_in_providers()
            .into_iter()
            .map(|spec| ProviderInfo {
                id: spec.id,
                name: spec.name,
                several_accounts: spec.has_profiles(),
                untried: spec.untried,
                guided_sign_in: spec.guided_sign_in,
            })
            .collect(),
        api_providers: API_PROVIDERS
            .iter()
            .map(|spec| ApiProviderInfo {
                id: spec.id,
                name: spec.name,
                needs_base_url: spec.needs_base_url(),
            })
            .collect(),
        octet_home: bridge.paths.root().to_path_buf(),
        computer_name: octet_accounts::connect::computer_name(),
    }
}

/// Connect an account that works with an API key: check the key by asking
/// the service for its models, keep it in this computer's key store, and
/// have the engine register the account. The key goes nowhere else: not to
/// the engine, not into the database, not into a log.
#[tauri::command]
pub async fn add_api_account(
    bridge: Shared<'_>,
    provider: String,
    label: String,
    key: String,
    base_url: Option<String>,
) -> Result<Account, String> {
    let Some(spec) = api_provider(&provider) else {
        return Err(format!("Octet cannot use an API key for `{provider}`."));
    };
    let key = key.trim().to_string();
    if key.is_empty() {
        return Err("Enter the key first.".to_string());
    }
    let base_url = base_url.map(|url| url.trim().to_string()).filter(|url| !url.is_empty());
    if spec.needs_base_url() && base_url.is_none() {
        return Err(format!("{} needs the address of the service.", spec.name));
    }
    let access = ApiAccess { key: key.clone(), base_url: base_url.clone() };
    octet_backend::api::models::list(spec, &access).await.map_err(told)?;

    let client = bridge.client().await?;
    let label = match label.trim() {
        "" => spec.name.to_string(),
        label => label.to_string(),
    };
    // Stored first, under the id the account is about to get, so the
    // engine finds the key the moment the account exists.
    let id = octet_core::new_id();
    let (paths, store_id) = (bridge.paths.clone(), id.clone());
    tokio::task::spawn_blocking(move || secrets::set_api_key(&paths, &store_id, &key))
        .await
        .map_err(told)?
        .map_err(|err| format!("The key could not be stored on this computer: {err:#}"))?;
    let added = client
        .add_account(NewAccount {
            provider: spec.id.to_string(),
            kind: AccountKind::ApiKey,
            label,
            id: Some(id.clone()),
            profile_dir: None,
            identity: None,
            base_url,
        })
        .await;
    if added.is_err() {
        let _ = secrets::clear_api_key(&bridge.paths, &id);
    }
    added.map_err(told)
}

/// Add a GitHub account by a pasted token: kept in this computer's key
/// store first, under the id the account is about to get; then the engine
/// checks it with GitHub and keeps the account (`GithubAccountAdd`). The
/// token never goes to the engine, into a request, a file or a log; a token
/// GitHub refuses is removed again. (A `gh` login is added with a plain
/// `GithubAccountAdd` through [`request`].)
#[tauri::command]
pub async fn add_github_token_account(
    bridge: Shared<'_>,
    label: String,
    host: Option<String>,
    token: String,
) -> Result<octet_core::proto::GithubAccount, String> {
    let token = token.trim().to_string();
    if token.is_empty() {
        return Err("Paste the token first.".to_string());
    }
    let label = label.trim().to_string();
    if label.is_empty() {
        return Err("A GitHub account needs a name.".to_string());
    }
    let host = host
        .map(|host| host.trim().to_string())
        .filter(|host| !host.is_empty())
        .unwrap_or_else(|| octet_core::proto::GITHUB_COM.to_string());
    let client = bridge.client().await?;
    let id = octet_core::new_id();
    let (paths, store_id) = (bridge.paths.clone(), id.clone());
    tokio::task::spawn_blocking(move || secrets::set_github_token(&paths, &store_id, &token))
        .await
        .map_err(told)?
        .map_err(|err| format!("The token could not be stored on this computer: {err:#}"))?;
    let added =
        client.github_account_add(&id, &label, &host, "", octet_core::proto::GithubAccountKind::Token).await;
    if added.is_err() {
        let _ = secrets::clear_github_token(&bridge.paths, &id);
    }
    added.map_err(told)
}

// ───────────────────────── a project's servers ─────────────────────────

/// Add a server to a project of this computer. Its SSH key is made here, or
/// read here from `key_file` (OpenSSH's format; `key_file_passphrase` opens
/// it when it is locked), locked with `passphrase` (at least 8 characters),
/// written into this computer's key store, and only then is the engine told
/// the server with the key's public half; the key is opened at once with
/// the same passphrase. Without a passphrase and a key file, the engine
/// makes an unlocked key itself, which only Windows' own key store allows.
/// Neither a key nor a passphrase goes into a request but `ServerUnlock`'s
/// (to this computer's engine, never kept), a file in the clear or a log.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn server_add(
    bridge: Shared<'_>,
    project: PathBuf,
    name: String,
    host: String,
    port: Option<u16>,
    user: String,
    note: Option<String>,
    rule: Option<octet_core::proto::ServerRule>,
    passphrase: Option<String>,
    key_file: Option<PathBuf>,
    key_file_passphrase: Option<String>,
) -> Result<octet_core::proto::ServerInfo, String> {
    use octet_accounts::server_key::{self, Zeroizing};
    let passphrase = passphrase.filter(|text| !text.is_empty()).map(Zeroizing::new);
    let opened_with = key_file_passphrase.filter(|text| !text.is_empty()).map(Zeroizing::new);
    let server = octet_engine::client::NewServer {
        project,
        name: name.trim().to_string(),
        host,
        port: port.unwrap_or(22),
        user,
        note: note.unwrap_or_default(),
        rule: rule.unwrap_or_default(),
    };
    let client = bridge.client().await?;
    if passphrase.is_none() && key_file.is_none() {
        return client.server_add_made(&server).await.map_err(told);
    }
    let made_for = server.name.clone();
    let lock_with = passphrase.clone();
    let kept = tokio::task::spawn_blocking(move || -> anyhow::Result<server_key::Kept> {
        let lock_with = lock_with.as_deref().map(String::as_str);
        match key_file {
            Some(file) => {
                let size = std::fs::metadata(&file)
                    .map_err(|_| anyhow::anyhow!("There is no file {}.", file.display()))?
                    .len();
                if size > 64 * 1024 {
                    anyhow::bail!("{} is too large to be a private key.", file.display());
                }
                let text = Zeroizing::new(std::fs::read_to_string(&file)?);
                if server_key::is_locked(&text)? && opened_with.is_none() {
                    anyhow::bail!("That key file is locked: type its passphrase too.");
                }
                server_key::import(&made_for, &text, opened_with.as_deref().map(String::as_str), lock_with)
            }
            None => server_key::make(&made_for, lock_with),
        }
    })
    .await
    .map_err(told)?
    .map_err(told)?;
    let added = client.server_add_kept(&bridge.paths, &server, kept).await.map_err(told)?;
    match passphrase {
        // Typed here already: the key is opened now, for this engine's life.
        Some(passphrase) if added.locked => client.server_unlock(&added.id, &passphrase).await.map_err(told),
        _ => Ok(added),
    }
}

/// Open a server's locked key with its passphrase, on this computer's
/// engine (never kept, never logged).
#[tauri::command]
pub async fn server_unlock(
    bridge: Shared<'_>,
    id: String,
    passphrase: String,
) -> Result<octet_core::proto::ServerInfo, String> {
    let passphrase = octet_accounts::server_key::Zeroizing::new(passphrase);
    let client = bridge.client().await?;
    client.server_unlock(&id, &passphrase).await.map_err(told)
}

// ───────────────────────── the named secrets ─────────────────────────
//
// A secret's value and the secrets' passphrase go from here straight to
// this computer's engine (`SecretAdd`, `SecretSet`, `SecretUnlock`,
// `SecretPassphrase`: never kept, never logged), never as a page request.
// Each answers with the secrets' list (never a value).

/// Keep a new secret on this computer. `rule` is `"ask"` (every use) or
/// `"thread"` (once per thread); left out, every use is asked.
#[tauri::command]
pub async fn secret_add(
    bridge: Shared<'_>,
    name: String,
    note: Option<String>,
    rule: Option<octet_core::proto::ServerRule>,
    value: String,
) -> Result<octet_core::proto::SecretList, String> {
    let value = octet_accounts::server_key::Zeroizing::new(value);
    let client = bridge.client().await?;
    client
        .secret_add(name.trim(), note.as_deref().unwrap_or_default(), rule.unwrap_or_default(), &value)
        .await
        .map_err(told)
}

/// Replace a secret's value.
#[tauri::command]
pub async fn secret_set(
    bridge: Shared<'_>,
    name: String,
    value: String,
) -> Result<octet_core::proto::SecretList, String> {
    let value = octet_accounts::server_key::Zeroizing::new(value);
    let client = bridge.client().await?;
    client.secret_set(name.trim(), &value).await.map_err(told)
}

/// Open the secrets' lock with its passphrase.
#[tauri::command]
pub async fn secret_unlock(
    bridge: Shared<'_>,
    passphrase: String,
) -> Result<octet_core::proto::SecretList, String> {
    let passphrase = octet_accounts::server_key::Zeroizing::new(passphrase);
    let client = bridge.client().await?;
    client.secret_unlock(&passphrase).await.map_err(told)
}

/// Ask about a secret only once per thread: where the secrets have a
/// passphrase, that needs it (the lock stays open or closed as it was).
#[tauri::command]
pub async fn secret_ask_once(
    bridge: Shared<'_>,
    name: String,
    passphrase: String,
) -> Result<octet_core::proto::SecretList, String> {
    let passphrase = octet_accounts::server_key::Zeroizing::new(passphrase);
    let client = bridge.client().await?;
    client.secret_ask_once(name.trim(), &passphrase).await.map_err(told)
}

/// The secrets' passphrase: `new` alone sets one, `old` and `new` change
/// it, `old` alone removes it (refused where the key store is files). An
/// empty text counts as left out.
#[tauri::command]
pub async fn secret_passphrase(
    bridge: Shared<'_>,
    old: Option<String>,
    new: Option<String>,
) -> Result<octet_core::proto::SecretList, String> {
    use octet_accounts::server_key::Zeroizing;
    let old = old.filter(|text| !text.is_empty()).map(Zeroizing::new);
    let new = new.filter(|text| !text.is_empty()).map(Zeroizing::new);
    let client = bridge.client().await?;
    client
        .secret_passphrase(old.as_deref().map(String::as_str), new.as_deref().map(String::as_str))
        .await
        .map_err(told)
}

/// Let the person choose a private key file of their own for a server.
/// Only its path comes back; the file is read by [`server_add`].
#[tauri::command]
pub async fn pick_key_file(app: AppHandle) -> Result<Option<PathBuf>, String> {
    let (answer, answered) = tokio::sync::oneshot::channel();
    app.dialog().file().set_title("Choose the server's private key file").pick_file(move |file| {
        let _ = answer.send(file);
    });
    match answered.await.map_err(told)? {
        Some(file) => file.into_path().map(Some).map_err(told),
        None => Ok(None),
    }
}

/// The page has drawn itself: show the window (it starts hidden so that no
/// empty white window flashes up first). Once per start, the window's own
/// web view then forgets what it kept of typed text (`typed`).
#[tauri::command]
pub fn ready(app: AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
        #[cfg(windows)]
        {
            static FORGOTTEN: std::sync::Once = std::sync::Once::new();
            FORGOTTEN.call_once(|| crate::typed::forget(&window));
        }
    }
}

/// Whether the page draws the window's own buttons (minimize, maximize or
/// restore, close) over its top right: on Windows the window has no title
/// bar of the system's (`main.rs` takes it away). Elsewhere the system's
/// title bar stays and the page draws none.
#[tauri::command]
pub fn window_buttons() -> bool {
    cfg!(windows)
}

/// Let the user choose a project folder. `None` when they cancel.
#[tauri::command]
pub async fn pick_folder(app: AppHandle) -> Result<Option<PathBuf>, String> {
    let (answer, answered) = tokio::sync::oneshot::channel();
    app.dialog().file().set_title("Choose a project folder").pick_folder(move |folder| {
        let _ = answer.send(folder);
    });
    match answered.await.map_err(told)? {
        Some(folder) => folder.into_path().map(Some).map_err(told),
        None => Ok(None),
    }
}

/// Dropped paths split into existing files and existing folders.
#[derive(Serialize)]
pub struct ClassifiedPaths {
    pub files: Vec<String>,
    pub dirs: Vec<String>,
}

/// Split local paths into existing files and existing directories (ignoring nonexistent paths).
#[tauri::command]
pub fn classify_paths(paths: Vec<String>) -> ClassifiedPaths {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for path in paths {
        let candidate = std::path::Path::new(&path);
        if !candidate.exists() {
            continue;
        }
        if candidate.is_dir() {
            dirs.push(path);
        } else {
            files.push(path);
        }
    }
    ClassifiedPaths { files, dirs }
}

/// Start a provider's own sign-in in a small window of its own, where the
/// provider's sign-in program talks through a terminal; the account shows
/// up in the app when it is done. This is how the programs sign in whose
/// sign-in the engine cannot follow (see `Request::SignInStart`), and what
/// is left to fall back on for those it can.
#[tauri::command]
pub fn sign_in(bridge: Shared<'_>, provider: String) -> Result<(), String> {
    let known = sign_in_providers();
    let Some(spec) = known.into_iter().find(|spec| spec.id == provider) else {
        return Err(format!("Octet cannot sign in to `{provider}` yet."));
    };
    let octet = octet_core::proc::current_binary(&bridge.paths);
    #[cfg(target_os = "macos")]
    {
        let mut command = std::process::Command::new("/usr/bin/osascript");
        command
            .args([
                "-e",
                r#"tell application "Terminal"
                     activate
                     do script "OCTET_HOME=" & quoted form of (system attribute "OCTET_HOME") & " " & quoted form of (system attribute "OCTET_BIN") & " account add " & quoted form of (system attribute "OCTET_PROVIDER") & " --terminal --pause"
                   end tell"#,
            ])
            .env("OCTET_HOME", bridge.paths.root())
            .env("OCTET_BIN", &octet)
            .env("OCTET_PROVIDER", spec.id);
        command.spawn().map_err(|err| format!("could not open Terminal for sign-in: {err}"))?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut command = std::process::Command::new(&octet);
        command
            .args(["account", "add", spec.id, "--terminal", "--pause"])
            .env("OCTET_HOME", bridge.paths.root());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
            command.creation_flags(CREATE_NEW_CONSOLE);
        }
        command.spawn().map_err(|err| format!("could not start {}: {err}", octet.display()))?;
        Ok(())
    }
}

/// Open a web link in the user's browser. The app's own window never
/// navigates anywhere.
#[tauri::command]
pub fn open_external(app: AppHandle, url: String) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://") || url.starts_with("mailto:")) {
        return Err("Octet only opens web links.".to_string());
    }
    app.opener().open_url(url, None::<&str>).map_err(told)
}

/// Show a folder in the file manager.
#[tauri::command]
pub fn open_folder(app: AppHandle, path: PathBuf) -> Result<(), String> {
    if !path.is_dir() {
        return Err(format!("{} is not a folder on this computer.", path.display()));
    }
    app.opener().open_path(path.to_string_lossy(), None::<&str>).map_err(told)
}

/// Kinds of file that do something when opened instead of being shown: a
/// program, a script, an installer, a shortcut. By extension, lower case.
const RUNNABLE: [&str; 29] = [
    "exe",
    "com",
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "wsh",
    "msi",
    "msp",
    "scr",
    "lnk",
    "hta",
    "cpl",
    "reg",
    "jar",
    "pif",
    "scf",
    "url",
    "appref-ms",
    "command",
    "pkg",
    "dmg",
    "app",
    "scpt",
];

/// Whether opening `path` would run it. `also` is what this computer adds
/// to the list itself (Windows' `PATHEXT`: ".COM;.EXE;.PY").
pub(crate) fn is_runnable(path: &Path, also: &str) -> bool {
    let Some(extension) = path.extension().map(|ext| ext.to_string_lossy().to_lowercase()) else {
        return false;
    };
    RUNNABLE.contains(&extension.as_str())
        || also.split(';').any(|listed| listed.trim().trim_start_matches('.').to_lowercase() == extension)
}

/// What this computer itself counts as a program, when it says.
pub(crate) fn runnable_here() -> String {
    if cfg!(windows) {
        std::env::var("PATHEXT").unwrap_or_default()
    } else {
        String::new()
    }
}

/// How `open_path` handles a path once verified to exist on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OpenAction {
    Open(PathBuf),
    Reveal(PathBuf),
}

/// Decide whether `path` should be opened with the system default handler or
/// revealed in its folder (for runnable scripts/programs), failing with a
/// plain-language error if `path` does not exist.
pub(crate) fn resolve_open_path(path: &Path, also: &str) -> Result<OpenAction, String> {
    let real = path.canonicalize().map_err(|_| format!("{} could not be found.", path.display()))?;
    // Judged by the name it was asked for and by where that really points.
    if !real.is_dir() && (is_runnable(path, also) || is_runnable(&real, also)) {
        return Ok(OpenAction::Reveal(path.to_path_buf()));
    }
    Ok(OpenAction::Open(path.to_path_buf()))
}

/// Open a file or folder with the program this computer uses for it. A file
/// that would run when opened (a script, a program) is never started this
/// way: it is shown, selected, in its folder instead.
#[tauri::command]
pub async fn open_path(app: AppHandle, path: PathBuf) -> Result<(), String> {
    let also = runnable_here();
    match resolve_open_path(&path, &also)? {
        OpenAction::Reveal(target) => app.opener().reveal_item_in_dir(&target).map_err(told),
        OpenAction::Open(target) => {
            app.opener().open_path(target.to_string_lossy(), None::<&str>).map_err(told)
        }
    }
}

/// Let the user save a piece of text (a conversation written out) as a
/// file: the system's "Save as" window opens on `suggested_name`, reduced
/// to what a file name can hold. Answers with where it was written, or
/// `None` when the user cancelled.
#[tauri::command]
pub async fn save_text_file(
    app: AppHandle,
    suggested_name: String,
    text: String,
) -> Result<Option<PathBuf>, String> {
    save_as(&app, "Save the conversation", &suggested_name, text.as_bytes(), |ending| {
        if ending.eq_ignore_ascii_case("md") {
            "Markdown"
        } else {
            "File"
        }
    })
    .await
}

/// The system's "Save as" window on `suggested_name` (reduced to what a file
/// name can hold), offering the kind of file its ending says (`kind` names
/// it); then `bytes` are written where the user chose. `None`: cancelled.
async fn save_as(
    app: &AppHandle,
    title: &str,
    suggested_name: &str,
    bytes: &[u8],
    kind: impl Fn(&str) -> &'static str,
) -> Result<Option<PathBuf>, String> {
    let name = octet_core::paths::safe_file_name(suggested_name);
    let (answer, answered) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().file().set_title(title).set_file_name(&name);
    if let Some(ending) = Path::new(&name).extension().and_then(|ending| ending.to_str()) {
        dialog = dialog.add_filter(kind(ending), &[ending]);
    }
    dialog.save_file(move |file| {
        let _ = answer.send(file);
    });
    let Some(file) = answered.await.map_err(told)? else { return Ok(None) };
    let path = file.into_path().map_err(told)?;
    tokio::fs::write(&path, bytes)
        .await
        .map_err(|err| format!("Could not write {}: {err}", path.display()))?;
    Ok(Some(path))
}

// ───────────────────────── a picture: saved, or copied ─────────────────────────

/// The most a picture handed over to be saved or copied may be (its data).
const MOST_PICTURE_BYTES: usize = 48 * 1024 * 1024;

/// The most pixels a picture put on the clipboard may have (6000 × 6000):
/// the clipboard holds it unpacked, four bytes a pixel.
const MOST_PICTURE_PIXELS: u64 = 36_000_000;

/// The bytes of a picture the page hands over in base64.
fn picture_data(data_base64: &str) -> Result<Vec<u8>, String> {
    // Four characters carry three bytes: no need to unpack what is too large.
    if data_base64.len() > MOST_PICTURE_BYTES / 3 * 4 + 8 {
        return Err("The picture is too large to be handed over.".to_string());
    }
    base64::engine::general_purpose::STANDARD
        .decode(data_base64.trim())
        .map_err(|_| "The picture did not arrive whole.".to_string())
}

/// Let the user save a picture shown in the app ("Save image…"): the
/// system's "Save as" window opens on its own name. Answers with where it
/// was written, or `None` when the user cancelled.
#[tauri::command]
pub async fn save_image(
    app: AppHandle,
    suggested_name: String,
    data_base64: String,
) -> Result<Option<PathBuf>, String> {
    let bytes = picture_data(&data_base64)?;
    save_as(&app, "Save image", &suggested_name, &bytes, |_| "Image").await
}

/// Put a picture on the clipboard as a picture ("Copy image"), so that it
/// pastes into another program as one. The page hands it over as PNG.
#[tauri::command]
pub async fn copy_image(app: AppHandle, png_base64: String) -> Result<(), String> {
    let png = picture_data(&png_base64)?;
    // The clipboard is opened for the window, which becomes its owner.
    let owner = window_handle(&app);
    tokio::task::spawn_blocking(move || {
        let (width, height, rgba) = rgba_of_png(&png)?;
        write_picture(owner, &dib_v5(width, height, &rgba), &png)
    })
    .await
    .map_err(told)?
}

// ───────────────────────── a screenshot of the browser pane's page ─────────────────────────

/// How every PNG begins.
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Save a picture of the browser pane's page ("Screenshot") in the person's
/// Pictures folder, in `Octet`, under the name the page suggests (made
/// safe, always `.png`), never over another file: a name already taken gets
/// " (2)", " (3)", …. Answers with where it was written.
#[tauri::command]
pub async fn save_screenshot(app: AppHandle, name: String, png_base64: String) -> Result<PathBuf, String> {
    let png = picture_data(&png_base64)?;
    if !png.starts_with(&PNG_SIGNATURE) {
        return Err("The picture did not arrive whole.".to_string());
    }
    let folder = screenshots_folder(&app)?;
    let name = screenshot_name(&name);
    let into = folder.clone();
    tokio::task::spawn_blocking(move || write_new(&into, &name, &png))
        .await
        .map_err(told)?
        .map_err(|err| format!("Could not save the screenshot in {}: {err}", folder.display()))
}

/// "Show in folder" for a screenshot saved by `save_screenshot`: the file,
/// selected in the file manager. Only a file in the screenshots' folder.
#[tauri::command]
pub fn show_screenshot(app: AppHandle, path: PathBuf) -> Result<(), String> {
    let folder = screenshots_folder(&app)?;
    let real = |path: &Path| path.canonicalize().ok();
    let inside =
        path.is_file() && path.parent().and_then(real).is_some_and(|parent| Some(parent) == real(&folder));
    if !inside {
        return Err(format!("{} is not a screenshot Octet saved.", path.display()));
    }
    app.opener().reveal_item_in_dir(&path).map_err(told)
}

/// Where screenshots go: `Octet` in the person's Pictures folder. A scratch
/// home (`OCTET_USER_HOME`, as the engine's `octet_core::paths::user_home`
/// reads it, and as tests and trials set it) has its own `Pictures`;
/// otherwise the system's own Pictures folder (wherever the person moved
/// it), else `Pictures` in the home folder.
fn screenshots_folder(app: &AppHandle) -> Result<PathBuf, String> {
    let scratch = std::env::var_os("OCTET_USER_HOME").filter(|home| !home.is_empty()).map(PathBuf::from);
    let system = if scratch.is_none() { app.path().picture_dir().ok() } else { None };
    pictures_octet(scratch, system, octet_core::paths::user_home())
        .ok_or_else(|| "This computer has no Pictures folder to save the screenshot in.".to_string())
}

/// The rule of `screenshots_folder`, given what it found.
pub(crate) fn pictures_octet(
    scratch_home: Option<PathBuf>,
    system_pictures: Option<PathBuf>,
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(home) = scratch_home {
        return Some(home.join("Pictures").join("Octet"));
    }
    system_pictures.or_else(|| home.map(|home| home.join("Pictures"))).map(|pictures| pictures.join("Octet"))
}

/// The name a screenshot is saved under: the page's suggestion, only as a
/// name (no folder survives), what a file name cannot hold made blanks,
/// never one of Windows' device names, and always ending in `.png`; `page`
/// when nothing is left of it.
pub(crate) fn screenshot_name(suggested: &str) -> String {
    let trimmed = suggested.trim();
    let stem = match trimmed.len().checked_sub(4).and_then(|at| trimmed.get(at..).map(|end| (at, end))) {
        Some((at, end)) if end.eq_ignore_ascii_case(".png") => &trimmed[..at],
        _ => trimmed,
    };
    let something =
        stem.chars().any(|c| !(c.is_control() || c.is_whitespace() || r#"<>:"/\|?*."#.contains(c)));
    if !something {
        return "page.png".to_string();
    }
    format!("{}.png", octet_core::paths::safe_file_name(stem))
}

/// Write `bytes` as a new file `name` in `folder` (made when missing), never
/// over a file there: when the name is taken, `name (2).png`, `(3)`, ….
pub(crate) fn write_new(folder: &Path, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::{ErrorKind, Write};
    std::fs::create_dir_all(folder)?;
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() => (stem, format!(".{ending}")),
        _ => (name, String::new()),
    };
    for count in 1..=999u32 {
        let candidate = if count == 1 { name.to_string() } else { format!("{stem} ({count}){ending}") };
        let path = folder.join(candidate);
        // Made only if it is not there (no race with another save of the same second).
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(err) = file.write_all(bytes).and_then(|()| file.flush()) {
                    drop(file);
                    let _ = std::fs::remove_file(&path);
                    return Err(err);
                }
                return Ok(path);
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::new(ErrorKind::AlreadyExists, "too many screenshots have this name"))
}

/// The main window's handle, as a number (it crosses into another thread).
#[cfg(windows)]
fn window_handle(app: &AppHandle) -> Option<isize> {
    let window = app.get_webview_window("main")?;
    window.hwnd().ok().map(|hwnd| hwnd.0 as isize)
}

#[cfg(not(windows))]
fn window_handle(_app: &AppHandle) -> Option<isize> {
    None
}

/// A PNG's pixels as red, green, blue and alpha, a byte each, row by row
/// from the top: `(width, height, pixels)`.
fn rgba_of_png(png: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let unreadable = || "The picture could not be read.".to_string();
    let limits = png::Limits { bytes: (MOST_PICTURE_PIXELS * 4) as usize + (1 << 20) };
    let mut decoder = png::Decoder::new_with_limits(std::io::Cursor::new(png), limits);
    // Eight bits a channel, palettes unpacked, and always an alpha channel.
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().map_err(|_| unreadable())?;
    let (width, height) = reader.info().size();
    if width == 0 || height == 0 {
        return Err(unreadable());
    }
    if u64::from(width) * u64::from(height) > MOST_PICTURE_PIXELS {
        return Err("The picture is too large to be put on the clipboard.".to_string());
    }
    let mut buffer = vec![0; reader.output_buffer_size().ok_or_else(unreadable)?];
    let frame = reader.next_frame(&mut buffer).map_err(|_| unreadable())?;
    buffer.truncate(frame.buffer_size());
    let rgba = match frame.color_type {
        png::ColorType::Rgba => buffer,
        png::ColorType::Rgb => {
            buffer.as_chunks::<3>().0.iter().flat_map(|&[r, g, b]| [r, g, b, 255]).collect()
        }
        png::ColorType::GrayscaleAlpha => {
            buffer.as_chunks::<2>().0.iter().flat_map(|&[g, a]| [g, g, g, a]).collect()
        }
        png::ColorType::Grayscale => buffer.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err(unreadable()),
    };
    if rgba.len() != width as usize * height as usize * 4 {
        return Err(unreadable());
    }
    Ok((width, height, rgba))
}

/// A picture as Windows keeps one on the clipboard (`CF_DIBV5`): a
/// `BITMAPV5HEADER` of 124 bytes, then the pixels as blue, green, red and
/// alpha, the bottom row first. Windows makes the older forms from it.
fn dib_v5(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    const HEADER: u32 = 124;
    const BI_BITFIELDS: u32 = 3;
    const LCS_SRGB: u32 = 0x7352_4742;
    const LCS_GM_IMAGES: u32 = 4;
    let row = width as usize * 4;
    let mut dib = Vec::with_capacity(HEADER as usize + rgba.len());
    let mut put = |value: u32| dib.extend_from_slice(&value.to_le_bytes());
    put(HEADER);
    put(width);
    put(height); // positive: the bottom row comes first
    put(1 | (32 << 16)); // one plane, 32 bits a pixel
    put(BI_BITFIELDS);
    put(rgba.len() as u32);
    put(2835); // 72 dots an inch, both ways
    put(2835);
    put(0); // no palette
    put(0);
    put(0x00FF_0000); // red, green, blue and alpha masks
    put(0x0000_FF00);
    put(0x0000_00FF);
    put(0xFF00_0000);
    put(LCS_SRGB);
    for _ in 0..9 {
        put(0); // the endpoints, unused with sRGB
    }
    for _ in 0..3 {
        put(0); // the gamma, unused with sRGB
    }
    put(LCS_GM_IMAGES);
    put(0); // no profile
    put(0);
    put(0);
    for line in rgba.chunks_exact(row).rev() {
        for &[red, green, blue, alpha] in line.as_chunks::<4>().0 {
            dib.extend_from_slice(&[blue, green, red, alpha]);
        }
    }
    dib
}

/// Put the picture on the clipboard, replacing what is there: as a bitmap
/// (`dib`) and as PNG (`png`, for the programs that keep its transparency).
#[cfg(windows)]
fn write_picture(owner: Option<isize>, dib: &[u8], png: &[u8]) -> Result<(), String> {
    use windows::core::w;
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    const CF_DIBV5: u32 = 17;

    /// Hand `bytes` to the clipboard as `format`; the clipboard owns the memory once it took it.
    unsafe fn put(format: u32, bytes: &[u8]) -> bool {
        let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { return false };
        let data = GlobalLock(memory) as *mut u8;
        if data.is_null() {
            let _ = GlobalFree(Some(memory));
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
        let _ = GlobalUnlock(memory);
        if SetClipboardData(format, Some(HANDLE(memory.0))).is_err() {
            let _ = GlobalFree(Some(HGLOBAL(memory.0)));
            return false;
        }
        true
    }

    let owner = owner.map(|handle| HWND(handle as *mut std::ffi::c_void));
    // SAFETY: the clipboard is opened before it is emptied and written, and
    // closed on every way out; each piece of memory handed to it is filled
    // while it is locked, no further than its size, and freed only when the
    // clipboard did not take it.
    unsafe {
        // Another program may have it open for a moment.
        let mut opened = OpenClipboard(owner).is_ok();
        for _ in 0..10 {
            if opened {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
            opened = OpenClipboard(owner).is_ok();
        }
        if !opened {
            return Err("Octet could not reach the clipboard just now. Try again.".into());
        }
        let written = EmptyClipboard().is_ok() && put(CF_DIBV5, dib);
        if written {
            let format = RegisterClipboardFormatW(w!("PNG"));
            if format != 0 {
                put(format, png);
            }
        }
        let _ = CloseClipboard();
        if written {
            Ok(())
        } else {
            Err("Octet could not put the picture on the clipboard.".into())
        }
    }
}

#[cfg(target_os = "macos")]
fn write_picture(_owner: Option<isize>, _dib: &[u8], png: &[u8]) -> Result<(), String> {
    let temp = std::env::temp_dir().join(format!("octet-clip-{}.png", octet_core::new_id()));
    octet_core::paths::write_private(&temp, png)
        .map_err(|_| "Octet could not put the picture on the clipboard.".to_string())?;
    let status = std::process::Command::new("/usr/bin/osascript")
        .args([
            "-e",
            r#"set the clipboard to (read (POSIX file (system attribute "OCTET_CLIP_PNG")) as «class PNGf»)"#,
        ])
        .env("OCTET_CLIP_PNG", &temp)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    let _ = std::fs::remove_file(&temp);
    if status.is_ok_and(|s| s.success()) {
        Ok(())
    } else {
        Err("Octet could not put the picture on the clipboard.".into())
    }
}

/// Elsewhere the page copies the picture itself, as far as its web view lets it.
#[cfg(not(any(windows, target_os = "macos")))]
fn write_picture(_owner: Option<isize>, _dib: &[u8], _png: &[u8]) -> Result<(), String> {
    Err("Copying a picture is left to the page here.".into())
}

// ───────────────────────── the clipboard ─────────────────────────

/// The text on the clipboard, for "Paste" in the page's own right-click
/// menu (a page may not read the clipboard by itself; Ctrl+V needs no
/// help). `None` when it holds no text. Line ends come as the page's own
/// (`\n`), as a paste with Ctrl+V gives them.
#[tauri::command]
pub async fn clipboard_text() -> Result<Option<String>, String> {
    let text = tokio::task::spawn_blocking(read_clipboard).await.map_err(told)??;
    Ok(text.map(|text| text.replace("\r\n", "\n")))
}

#[cfg(windows)]
fn read_clipboard() -> Result<Option<String>, String> {
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    /// Text as Windows keeps it: UTF-16, ending in a zero.
    const CF_UNICODETEXT: u32 = 13;

    // SAFETY: the clipboard is opened before its data is asked for and
    // closed on every way out; the memory it hands over is read only while
    // it is locked, and no further than its size says.
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() {
            return Ok(None);
        }
        // Another program may have it open for a moment.
        let mut opened = OpenClipboard(None).is_ok();
        for _ in 0..10 {
            if opened {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
            opened = OpenClipboard(None).is_ok();
        }
        if !opened {
            return Err("Octet could not read the clipboard just now. Try again, or press Ctrl+V.".into());
        }
        let text = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let memory = HGLOBAL(handle.0);
            let data = GlobalLock(memory) as *const u16;
            if data.is_null() {
                return None;
            }
            let units = std::slice::from_raw_parts(data, GlobalSize(memory) / 2);
            let end = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
            let text = String::from_utf16_lossy(&units[..end]);
            let _ = GlobalUnlock(memory);
            Some(text)
        })();
        let _ = CloseClipboard();
        Ok(text)
    }
}

#[cfg(target_os = "macos")]
fn read_clipboard() -> Result<Option<String>, String> {
    let output =
        std::process::Command::new("/usr/bin/pbpaste").stdin(std::process::Stdio::null()).output().map_err(
            |_| "Octet could not read the clipboard just now. Try again, or press Cmd+V.".to_string(),
        )?;
    if !output.status.success() {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    Ok((!text.is_empty()).then_some(text))
}

/// Elsewhere the page reads the clipboard itself (`clipboardText` in the
/// page's bridge), as far as its web view lets it.
#[cfg(not(any(windows, target_os = "macos")))]
fn read_clipboard() -> Result<Option<String>, String> {
    Err("Reading the clipboard is left to the page here.".into())
}

// ───────────────────────── updates ─────────────────────────

fn source() -> Source {
    Source::new(None)
}

/// A newer version that can be installed, if there is one. Asks GitHub at
/// most every few hours unless `now` is set.
#[tauri::command]
pub async fn update_check(bridge: Shared<'_>, now: bool) -> Result<Option<String>, String> {
    let bridge = bridge.inner().clone();
    tokio::task::spawn_blocking(move || {
        let source = source();
        if !now {
            return Ok(octet_update::release::check_if_due(&bridge.paths, &source));
        }
        let release = source.latest().map_err(told)?;
        let newer = octet_update::is_newer(release.version(), octet_core::version());
        Ok(newer.then(|| release.version().to_string()))
    })
    .await
    .map_err(told)?
}

/// Download and install the newest version. Threads keep working; the window
/// reopens on the new version by itself (see `bridge::start`).
#[tauri::command]
pub async fn update_install(bridge: Shared<'_>) -> Result<String, String> {
    let bridge = bridge.inner().clone();
    let for_install = bridge.clone();
    let version = tokio::task::spawn_blocking(move || {
        let source = source();
        let release = source.latest().map_err(told)?;
        if !octet_update::is_newer(release.version(), octet_core::version()) {
            return Err("Octet is already up to date.".to_string());
        }
        source.download_and_install(&for_install.paths, &release).map_err(told)?;
        Ok(release.version().to_string())
    })
    .await
    .map_err(told)??;
    // Restart the coordinator on the new version. Threads are not touched.
    if octet_engine::stop_engine(&bridge.paths, true).await.map_err(told)? {
        octet_engine::client::start_engine(&bridge.paths).map_err(told)?;
    }
    Ok(version)
}

/// Remove Octet from this computer; with `everything`, the chats, accounts
/// and settings too. Everything that is running is stopped, and this
/// window closes by itself a moment later.
#[tauri::command]
pub fn uninstall(bridge: Shared<'_>, everything: bool) -> Result<(), String> {
    crate::setup::start_uninstall(&bridge.paths, everything).map_err(told)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_would_run_is_shown_not_opened() {
        let runs = |name: &str| is_runnable(Path::new(name), "");
        // Opened as before.
        assert!(!runs("Notes.TXT"));
        assert!(!runs("src/main.rs"));
        assert!(!runs("Makefile"), "no extension");
        assert!(!runs(".gitignore"));
        assert!(!runs("exe"), "a name is not an extension");
        // Shown in their folder, however the extension is written.
        for name in [
            "run.BAT",
            "setup.exe",
            "a.ps1",
            "tools/Go.Cmd",
            "page.JS",
            "Octet.lnk",
            "app.appref-ms",
            "start.command",
            "Installer.pkg",
            "Disk.dmg",
        ] {
            assert!(runs(name), "{name}");
        }
        // And what this computer itself lists as a program.
        assert!(!runs("job.py"));
        assert!(is_runnable(Path::new("job.PY"), ".COM;.EXE; .py"));
        assert!(!is_runnable(Path::new("notes.txt"), ".COM;.EXE;.PY;;"));
        assert!(!is_runnable(Path::new("Makefile"), ".COM;;"));
    }

    /// A PNG of `width` × `height` in `color`, from `pixels` as that color type has them.
    fn png_of(width: u32, height: u32, color: png::ColorType, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(pixels).unwrap();
        writer.finish().unwrap();
        out
    }

    #[test]
    fn a_png_is_read_as_red_green_blue_and_alpha() {
        // Two pixels side by side: half-see-through red, then opaque blue.
        let png = png_of(2, 1, png::ColorType::Rgba, &[255, 0, 0, 128, 0, 0, 255, 255]);
        assert_eq!(rgba_of_png(&png).unwrap(), (2, 1, vec![255, 0, 0, 128, 0, 0, 255, 255]));
        // Without alpha, and in grey: made opaque, the grey in all three.
        let rgb = png_of(1, 1, png::ColorType::Rgb, &[1, 2, 3]);
        assert_eq!(rgba_of_png(&rgb).unwrap().2, vec![1, 2, 3, 255]);
        let grey = png_of(1, 1, png::ColorType::Grayscale, &[7]);
        assert_eq!(rgba_of_png(&grey).unwrap().2, vec![7, 7, 7, 255]);
        // Not a PNG, or cut short.
        assert!(rgba_of_png(b"GIF89a").is_err());
        assert!(rgba_of_png(&png[..png.len() / 2]).is_err());
    }

    #[test]
    fn a_picture_goes_on_the_clipboard_as_windows_keeps_one() {
        // Two rows: the top one red, the bottom one green, half see-through.
        let rgba = [255, 0, 0, 255, 0, 255, 0, 128];
        let dib = dib_v5(1, 2, &rgba);
        assert_eq!(dib.len(), 124 + 8);
        let word = |at: usize| u32::from_le_bytes(dib[at..at + 4].try_into().unwrap());
        assert_eq!(word(0), 124, "the header's own size");
        assert_eq!((word(4), word(8)), (1, 2), "width, and a positive height: bottom row first");
        assert_eq!(word(12), 1 | (32 << 16), "one plane, 32 bits a pixel");
        assert_eq!(word(16), 3, "the colours are where the masks say");
        assert_eq!(word(20), 8, "the size of the pixels");
        assert_eq!([word(40), word(44), word(48), word(52)], [0xFF_0000, 0xFF00, 0xFF, 0xFF00_0000]);
        assert_eq!(word(56), 0x7352_4742, "sRGB");
        assert_eq!(word(108), 4, "meant for pictures");
        // The bottom row (green) first, each pixel as blue, green, red, alpha.
        assert_eq!(&dib[124..], &[0, 255, 0, 128, 0, 0, 255, 255]);
    }

    #[test]
    fn a_screenshot_is_named_after_its_page_and_never_names_a_folder() {
        // The page's name as it suggests it.
        assert_eq!(
            screenshot_name("example.com 2026-12-01 14.05.09.png"),
            "example.com 2026-12-01 14.05.09.png"
        );
        assert_eq!(
            screenshot_name("localhost-3000 2026-12-01 14.05.09"),
            "localhost-3000 2026-12-01 14.05.09.png"
        );
        assert_eq!(screenshot_name("Shop.PNG"), "Shop.png", "one .png, however written");
        // No folder survives, and nothing a file name cannot hold.
        for asked in ["../../Windows/evil.png", "a/b\\c:d*?.png", "C:\\Users\\x\\y.png", "x\u{0}y.png"] {
            let name = screenshot_name(asked);
            assert!(!name.contains(['/', '\\', ':', '*', '?', '\u{0}']), "{asked} → {name}");
            assert!(!name.starts_with('.'), "{asked} → {name}");
            assert!(name.ends_with(".png"), "{asked} → {name}");
        }
        // Nothing left: "page".
        for asked in ["", "   ", ".png", "...", "//\\\\", ":*?.png"] {
            assert_eq!(screenshot_name(asked), "page.png", "{asked:?}");
        }
        // Never a device of Windows', never too long.
        assert_ne!(screenshot_name("CON"), "CON.png");
        assert!(screenshot_name(&"a".repeat(500)).chars().count() <= 120);
    }

    #[test]
    fn screenshots_go_to_the_scratch_homes_pictures_when_there_is_one() {
        let (scratch, system, home) = (
            PathBuf::from("S:/scratch"),
            PathBuf::from("D:/OneDrive/Pictures"),
            PathBuf::from("C:/Users/pat"),
        );
        assert_eq!(
            pictures_octet(Some(scratch.clone()), Some(system.clone()), Some(home.clone())),
            Some(scratch.join("Pictures").join("Octet")),
            "a scratch home never writes into the real Pictures"
        );
        assert_eq!(
            pictures_octet(None, Some(system.clone()), Some(home.clone())),
            Some(system.join("Octet"))
        );
        assert_eq!(pictures_octet(None, None, Some(home.clone())), Some(home.join("Pictures").join("Octet")));
        assert_eq!(pictures_octet(None, None, None), None);
    }

    #[test]
    fn a_screenshot_never_overwrites_another() {
        let folder = std::env::temp_dir()
            .join(format!("octet-desktop-shots-{}", std::process::id()))
            .join("Pictures")
            .join("Octet");
        let _ = std::fs::remove_dir_all(&folder);
        let name = "example.com 2026-12-01 14.05.09.png";
        let first = write_new(&folder, name, b"one").unwrap();
        let second = write_new(&folder, name, b"two").unwrap();
        let third = write_new(&folder, name, b"three").unwrap();
        assert_eq!(first, folder.join(name), "the folder is made when missing");
        assert_eq!(second, folder.join("example.com 2026-12-01 14.05.09 (2).png"));
        assert_eq!(third, folder.join("example.com 2026-12-01 14.05.09 (3).png"));
        assert_eq!(std::fs::read(&first).unwrap(), b"one", "the first is left as it was");
        assert_eq!(std::fs::read(&second).unwrap(), b"two");
        assert_eq!(std::fs::read(&third).unwrap(), b"three");
        // A name without an ending too.
        write_new(&folder, "page", b"a").unwrap();
        assert_eq!(write_new(&folder, "page", b"b").unwrap(), folder.join("page (2)"));
        let _ = std::fs::remove_dir_all(folder.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_picture_handed_over_must_arrive_whole_and_not_too_large() {
        assert_eq!(picture_data("AAEC").unwrap(), vec![0, 1, 2]);
        assert!(picture_data("not base64!").is_err());
        assert!(picture_data(&"A".repeat(MOST_PICTURE_BYTES / 3 * 4 + 12)).is_err());
    }

    /// WebView2's own "Suggestions" kept what was typed into a secret's
    /// several-lines box on disk despite `autocomplete="off"`: the window
    /// must have that autofill off.
    #[test]
    fn the_window_keeps_nothing_typed_for_suggestions() {
        let config: tauri::utils::config::Config =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let window = &config.app.windows[0];
        assert_eq!(window.label, "main");
        assert!(!window.general_autofill_enabled);
    }

    #[test]
    fn resolve_open_path_opens_files_and_folders_anywhere_reveals_runnables_and_rejects_missing() {
        let dir = std::env::temp_dir().join(format!("octet-open-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let md = dir.join("notes.md");
        let ps1 = dir.join("deploy.ps1");
        let exe = dir.join("tool.exe");
        let missing = dir.join("does-not-exist.md");
        std::fs::write(&md, "# notes\n").unwrap();
        std::fs::write(&ps1, "Write-Host hi\n").unwrap();
        std::fs::write(&exe, b"MZ").unwrap();

        assert_eq!(resolve_open_path(&md, ""), Ok(OpenAction::Open(md.clone())));
        assert_eq!(resolve_open_path(&dir, ""), Ok(OpenAction::Open(dir.clone())));
        assert_eq!(resolve_open_path(&ps1, ""), Ok(OpenAction::Reveal(ps1.clone())));
        assert_eq!(resolve_open_path(&exe, ""), Ok(OpenAction::Reveal(exe.clone())));

        let err = resolve_open_path(&missing, "").unwrap_err();
        assert_eq!(err, format!("{} could not be found.", missing.display()));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
