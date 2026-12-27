//! What the page asks the program for around attached files and the user's
//! own tool servers: saving a pasted picture, choosing files, showing a
//! picture as a thumbnail, and writing the list of tool servers.
//!
//! The care taken here: a file is only ever *read back* to the page as a
//! picture, and only one the user attached; and the secrets of a tool
//! server go from the page into the user's file and nowhere else.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::Engine;
use octet_core::event::EventKind;
use octet_core::model::{extension_of, AttachmentKind, McpServerInfo, IMAGE_EXTENSIONS, MAX_IMAGE_BYTES};
use octet_core::paths::Paths;
use octet_core::proto::ATTACHMENT_MOST;
use octet_routing::mcp::{self, McpServer, McpSource, McpTransport};
use octet_window::elsewhere::{self, picture_type, Pictures};
use octet_window::Connect;
use serde::Deserialize;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::bridge::Bridge;

type Shared<'a> = State<'a, Arc<Bridge>>;

fn told(err: impl std::fmt::Display) -> String {
    format!("{err:#}")
}

/// The files the user handed to this window while it has been open (chosen
/// in the file window, or dropped on it), and the attachments of the
/// threads whose pictures were asked for. Pictures among them may be shown.
#[derive(Default)]
pub struct Handed {
    files: Mutex<HashSet<PathBuf>>,
    /// Per thread: the files named as attachments in its stored messages.
    sent: Mutex<HashMap<String, HashSet<PathBuf>>>,
}

impl Handed {
    /// Remember files the user chose or dropped.
    pub fn note(&self, paths: &[PathBuf]) {
        let mut files = self.files.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        files.extend(paths.iter().cloned());
    }

    fn has(&self, path: &Path) -> bool {
        self.files.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).contains(path)
    }
}

/// Whether a file of this computer lies in Octet's own folder of saved
/// attachments.
fn in_own_folder(paths: &Paths, path: &Path) -> bool {
    match (path.canonicalize(), paths.attachments_dir().canonicalize()) {
        (Ok(real), Ok(folder)) => real.starts_with(folder),
        _ => false,
    }
}

// ───────────────────────── saving what has no file ─────────────────────────

/// What may be saved besides pictures.
const SAVABLE: [&str; 6] = ["txt", "md", "pdf", "json", "csv", "log"];

/// The name a pasted or dropped piece of data is saved under: reduced to
/// letters, digits, `-`, `_` and `.`, with one of the endings Octet saves.
/// `Err` is the sentence for a name that cannot be saved this way.
fn saved_name(name: &str) -> Result<String, String> {
    // No folder, no device name, a sensible length.
    let plain = octet_core::paths::safe_file_name(name);
    let ending = extension_of(Path::new(&plain)).unwrap_or_default();
    if !IMAGE_EXTENSIONS.contains(&ending.as_str()) && !SAVABLE.contains(&ending.as_str()) {
        return Err(format!("{plain} cannot be attached this way. Use the paperclip button to choose it."));
    }
    let stem = &plain[..plain.len() - ending.len() - 1];
    let mut safe: String = stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .take(60)
        .collect();
    let trimmed = safe.trim_matches(['.', '_']).len();
    if trimmed == 0 {
        safe = "pasted".into();
    }
    Ok(format!("{safe}.{ending}"))
}

/// Keep `bytes` as a file of Octet's own, so that it can be attached:
/// `<octet home>/attachments/<YYYY-MM>/<8 random characters>-<name>`.
fn store(paths: &Paths, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let name = saved_name(name)?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(format!("{name} is larger than 10 MB, which is the most that can be saved this way."));
    }
    let folder = paths.attachments_dir().join(chrono::Local::now().format("%Y-%m").to_string());
    std::fs::create_dir_all(&folder).map_err(|err| format!("Octet could not make a folder for it: {err}"))?;
    let id = octet_core::new_id();
    let random: String =
        id.chars().rev().filter(char::is_ascii_alphanumeric).take(8).collect::<String>().to_lowercase();
    let file = folder.join(format!("{random}-{name}"));
    std::fs::write(&file, bytes).map_err(|err| format!("Octet could not save {name}: {err}"))?;
    Ok(file)
}

/// Save data the page was given without a file (a pasted picture, say) so
/// that it can be attached. Answers with where it now is.
#[tauri::command]
pub async fn save_attachment(
    bridge: Shared<'_>,
    name: String,
    data_base64: String,
) -> Result<PathBuf, String> {
    // Four characters carry three bytes: no need to unpack what is too large.
    if data_base64.len() as u64 > MAX_IMAGE_BYTES / 3 * 4 + 8 {
        return Err(format!("{name} is larger than 10 MB, which is the most that can be saved this way."));
    }
    let paths = bridge.paths.clone();
    tokio::task::spawn_blocking(move || {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data_base64.trim())
            .map_err(|_| format!("{name} did not arrive whole, so it was not saved."))?;
        store(&paths, &name, &bytes)
    })
    .await
    .map_err(told)?
}

/// Let the user choose files to attach. Empty when they cancel.
#[tauri::command]
pub async fn pick_files(app: AppHandle, handed: State<'_, Arc<Handed>>) -> Result<Vec<PathBuf>, String> {
    let (answer, answered) = tokio::sync::oneshot::channel();
    app.dialog().file().set_title("Choose files to attach").pick_files(move |files| {
        let _ = answer.send(files);
    });
    let Some(files) = answered.await.map_err(told)? else { return Ok(Vec::new()) };
    let paths: Vec<PathBuf> = files.into_iter().filter_map(|file| file.into_path().ok()).collect();
    handed.note(&paths);
    Ok(paths)
}

// ───────────────────────── showing a picture ─────────────────────────

/// The files named as attachments in the stored messages of a thread.
fn attached_in(paths: &Paths, thread: &str) -> HashSet<PathBuf> {
    // The thread's id becomes part of a path: nothing that could point elsewhere.
    if thread.is_empty() || !thread.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return HashSet::new();
    }
    let events = octet_core::eventlog::read(&paths.events_file(thread), 0).unwrap_or_default();
    events
        .into_iter()
        .filter_map(|event| match event.kind {
            EventKind::UserMessage { attachments, .. } => Some(attachments),
            _ => None,
        })
        .flatten()
        .map(|attachment| attachment.path)
        .collect()
}

/// Whether the page may be shown this file: it lies in Octet's own folder
/// of saved attachments, or the user handed it to this window, or it went
/// with a message of `thread`.
fn may_show(paths: &Paths, handed: &Handed, thread: Option<&str>, path: &Path) -> bool {
    if in_own_folder(paths, path) || handed.has(path) {
        return true;
    }
    let Some(thread) = thread else { return false };
    let mut sent = handed.sent.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if sent.get(thread).is_some_and(|known| known.contains(path)) {
        return true;
    }
    // Not known yet: the thread may have had messages since it was last read.
    let now = attached_in(paths, thread);
    let found = now.contains(path);
    sent.insert(thread.to_string(), now);
    found
}

fn read_picture(paths: &Paths, handed: &Handed, thread: Option<&str>, path: &Path) -> Result<String, String> {
    let refused = || format!("{} is not a picture attached to one of your messages.", path.display());
    if AttachmentKind::of(path) != AttachmentKind::Image || !may_show(paths, handed, thread, path) {
        return Err(refused());
    }
    let meta = std::fs::metadata(path).map_err(|_| format!("{} is no longer there.", path.display()))?;
    if !meta.is_file() {
        return Err(refused());
    }
    if meta.len() > MAX_IMAGE_BYTES {
        return Err(format!("{} is larger than 10 MB, so it is not shown.", path.display()));
    }
    let bytes = std::fs::read(path).map_err(|err| format!("Octet cannot read {}: {err}", path.display()))?;
    // Only ever a picture: a file that is merely called one is not handed over.
    let kind =
        picture_type(&bytes).ok_or_else(|| format!("{} is not a picture Octet can show.", path.display()))?;
    Ok(format!("data:{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

/// Open a file the user attached to a message (`thread`; left out for one
/// not sent yet) with the program this computer uses for it, or with
/// `reveal` show it selected in its folder. Only a file the page may show
/// (`may_show`) is opened; one that would run when opened is shown in its
/// folder instead, as `open_path` does.
#[tauri::command]
pub async fn open_attached(
    app: AppHandle,
    bridge: Shared<'_>,
    handed: State<'_, Arc<Handed>>,
    thread: Option<String>,
    path: PathBuf,
    reveal: bool,
) -> Result<(), String> {
    let (paths, handed) = (bridge.paths.clone(), handed.inner().clone());
    let (asked, thread_id) = (path.clone(), thread.clone());
    let allowed =
        tokio::task::spawn_blocking(move || may_show(&paths, &handed, thread_id.as_deref(), &asked))
            .await
            .map_err(told)?;
    if !allowed || !path.is_file() {
        return Err(format!("{} is not a file attached to one of your messages.", path.display()));
    }
    let also = crate::commands::runnable_here();
    let runs = crate::commands::is_runnable(&path, &also)
        || path.canonicalize().is_ok_and(|real| crate::commands::is_runnable(&real, &also));
    if reveal || runs {
        return app.opener().reveal_item_in_dir(&path).map_err(told);
    }
    app.opener().open_path(path.to_string_lossy(), None::<&str>).map_err(told)
}

/// A picture as a `data:` address, for showing it small next to a message.
/// `thread` is the thread whose message it went with; left out for a file
/// that is attached but not sent yet. `machine`: the computer of the
/// Connect the thread is on, when it is not this one; the picture is
/// fetched from there (and kept for the life of the window).
#[tauri::command]
pub async fn read_image(
    bridge: Shared<'_>,
    handed: State<'_, Arc<Handed>>,
    connect: State<'_, Connect>,
    pictures: State<'_, Arc<Pictures>>,
    thread: Option<String>,
    path: PathBuf,
    machine: Option<String>,
) -> Result<String, String> {
    if let Some(to) = connect.elsewhere(machine).await? {
        let Some(thread) = thread else {
            return Err(format!("{} is not a picture attached to one of your messages.", path.display()));
        };
        return pictures.fetch(&connect, &to, &thread, &path).await;
    }
    let (paths, handed) = (bridge.paths.clone(), handed.inner().clone());
    tokio::task::spawn_blocking(move || read_picture(&paths, &handed, thread.as_deref(), &path))
        .await
        .map_err(told)?
}

// ───────────────────────── files for a thread elsewhere ─────────────────────────

/// A file the page has in hand: a path on this computer (from the file
/// window or a drop), or a name with its data (a pasted picture). `id` is
/// what the page calls it in the progress it is told (`octet:upload`);
/// left out, its place in the list.
#[derive(Deserialize, Clone, Debug, Default)]
pub struct AttachSource {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub path: Option<PathBuf>,
    #[serde(default)]
    pub name: Option<String>,
    /// The data, in base64.
    #[serde(default)]
    pub data: Option<String>,
}

/// One file read here, to be sent.
struct Ready {
    progress: String,
    name: String,
    bytes: Vec<u8>,
}

/// Read what is to be sent: only a file the user handed to this window, or
/// one in Octet's own folder of attachments; never a large one.
fn read_source(paths: &Paths, handed: &Handed, at: usize, source: AttachSource) -> Result<Ready, String> {
    let progress = source.id.clone().filter(|id| !id.trim().is_empty()).unwrap_or_else(|| at.to_string());
    match (source.path, source.data) {
        (Some(path), None) => {
            let shown = path.display().to_string();
            if !handed.has(&path) && !in_own_folder(paths, &path) {
                return Err(format!(
                    "{shown} was not handed to Octet in this window, so it is not sent. Choose it with the paperclip button."
                ));
            }
            let meta = std::fs::metadata(&path).map_err(|_| format!("{shown} is no longer there."))?;
            if !meta.is_file() {
                return Err(format!("{shown} is not a file."));
            }
            let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            if meta.len() > ATTACHMENT_MOST {
                return Err(elsewhere::too_large(&name));
            }
            let bytes = std::fs::read(&path).map_err(|err| format!("Octet cannot read {shown}: {err}"))?;
            Ok(Ready { progress, name, bytes })
        }
        (None, Some(data)) => {
            let name = saved_name(source.name.as_deref().unwrap_or("pasted.png"))?;
            if data.len() as u64 > ATTACHMENT_MOST / 3 * 4 + 8 {
                return Err(elsewhere::too_large(&name));
            }
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data.trim())
                .map_err(|_| format!("{name} did not arrive whole, so it was not sent."))?;
            Ok(Ready { progress, name, bytes })
        }
        _ => Err("Say which file to attach: a path, or a name with its data.".to_string()),
    }
}

/// Make files ready to attach to a message of a thread on `machine`, and
/// give their paths there, in order. For this computer (no machine, or
/// its own id) nothing travels: a path stays as it is, data is saved as
/// `save_attachment` saves it. For another machine each file is read here
/// and sent there in pieces.
pub async fn send_files(
    paths: &Paths,
    handed: &Arc<Handed>,
    connect: &Connect,
    machine: Option<String>,
    files: Vec<AttachSource>,
) -> Result<Vec<PathBuf>, String> {
    let Some(to) = connect.elsewhere(machine.clone()).await? else {
        let mut here = Vec::with_capacity(files.len());
        for source in files {
            match (source.path, source.data) {
                (Some(path), None) => here.push(path),
                (None, Some(data)) => {
                    let name = source.name.unwrap_or_else(|| "pasted.png".to_string());
                    let (paths, at) = (paths.clone(), name.clone());
                    let bytes = base64::engine::general_purpose::STANDARD
                        .decode(data.trim())
                        .map_err(|_| format!("{name} did not arrive whole, so it was not saved."))?;
                    here.push(
                        tokio::task::spawn_blocking(move || store(&paths, &at, &bytes))
                            .await
                            .map_err(told)??,
                    );
                }
                _ => return Err("Say which file to attach: a path, or a name with its data.".to_string()),
            }
        }
        return Ok(here);
    };
    // (A copy only reads: it says so itself, with its own sentence.)
    if !to.copy && !elsewhere::takes_files(&connect.capabilities(machine).await?) {
        return Err(elsewhere::too_old(&to.name));
    }
    let mut there = Vec::with_capacity(files.len());
    for (at, source) in files.into_iter().enumerate() {
        let (paths, handed) = (paths.clone(), handed.clone());
        let ready = tokio::task::spawn_blocking(move || read_source(&paths, &handed, at, source))
            .await
            .map_err(told)??;
        there.push(elsewhere::upload(connect, &to, &ready.progress, &ready.name, &ready.bytes).await?);
    }
    Ok(there)
}

/// Files to attach to a message of a thread on `machine`: their paths
/// there, in order (see [`send_files`]). How far each is arrives as the
/// event `octet:upload`.
#[tauri::command]
pub async fn attach_to(
    bridge: Shared<'_>,
    handed: State<'_, Arc<Handed>>,
    connect: State<'_, Connect>,
    machine: Option<String>,
    files: Vec<AttachSource>,
) -> Result<Vec<PathBuf>, String> {
    send_files(&bridge.paths, handed.inner(), &connect, machine, files).await
}

// ───────────────────────── the user's tool servers ─────────────────────────

/// Add a tool server to the user's list, or replace the whole entry of that
/// name: a program (`command`, `args`, `env`) or a web address (`url`,
/// `headers`). The values go into the user's file and nowhere else; the
/// answer is the list as the engine tells it, without them.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn save_mcp_server(
    bridge: Shared<'_>,
    name: String,
    command: Option<String>,
    args: Option<Vec<String>>,
    env: Option<BTreeMap<String, String>>,
    eager: Option<bool>,
    url: Option<String>,
    headers: Option<BTreeMap<String, String>>,
) -> Result<Vec<McpServerInfo>, String> {
    let filled = |text: Option<String>| text.filter(|text| !text.trim().is_empty());
    let transport = match (filled(url), filled(command)) {
        (Some(url), None) => McpTransport::Http { url, headers: headers.unwrap_or_default() },
        (None, Some(command)) => {
            McpTransport::Stdio { command, args: args.unwrap_or_default(), env: env.unwrap_or_default() }
        }
        (Some(_), Some(_)) => return Err("A tool server is a program or a web address, not both.".into()),
        (None, None) => {
            return Err("Say which program starts the tool server, or give its web address.".into())
        }
    };
    let eager = matches!(transport, McpTransport::Stdio { .. }) && eager.unwrap_or(false);
    let server = McpServer { name: name.trim().to_string(), source: McpSource::User, transport, eager };
    let paths = bridge.paths.clone();
    tokio::task::spawn_blocking(move || mcp::save_user_server(&paths, &server))
        .await
        .map_err(told)?
        .map_err(told)?;
    bridge.client().await?.mcp_servers(None).await.map_err(told)
}

/// Take a tool server off the user's list. Answers with the list that is left.
#[tauri::command]
pub async fn remove_mcp_server(bridge: Shared<'_>, name: String) -> Result<Vec<McpServerInfo>, String> {
    let paths = bridge.paths.clone();
    let wanted = name.clone();
    let removed = tokio::task::spawn_blocking(move || mcp::remove_user_server(&paths, &wanted))
        .await
        .map_err(told)?
        .map_err(told)?;
    if !removed {
        return Err(format!("You have no tool server called {name}."));
    }
    bridge.client().await?.mcp_servers(None).await.map_err(told)
}

#[cfg(test)]
mod tests {
    use super::*;
    use octet_core::event::Event;
    use octet_core::model::Attachment;

    const PNG: [u8; 12] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D];

    fn scratch(name: &str) -> (Paths, PathBuf) {
        let root = std::env::temp_dir().join(format!("octet-desktop-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("elsewhere")).unwrap();
        (Paths::at(root.join("home")), root.join("elsewhere"))
    }

    #[test]
    fn a_saved_name_is_made_safe_and_only_some_kinds_are_saved() {
        assert_eq!(
            saved_name("Screenshot 2026-11-17 at 10.02.png").unwrap(),
            "Screenshot_2026-11-17_at_10.02.png"
        );
        assert_eq!(saved_name("..\\..\\Windows\\evil.PNG").unwrap(), "Windows_evil.png");
        assert_eq!(saved_name("../../etc/notes.txt").unwrap(), "etc_notes.txt");
        assert_eq!(saved_name("Grüße 你好.jpg").unwrap(), "Gr__e___.jpg");
        assert_eq!(saved_name("???.png").unwrap(), "untitled.png");
        assert_eq!(saved_name(".png").unwrap(), "untitled.png");
        assert_eq!(saved_name("__.md").unwrap(), "pasted.md");
        assert_eq!(saved_name("data.CSV").unwrap(), "data.csv");
        for refused in ["run.exe", "page.html", "script.ps1", "noending", "archive.png.zip", "a.svg"] {
            let told = saved_name(refused).unwrap_err();
            assert!(told.contains("cannot be attached this way"), "{refused}: {told}");
        }
    }

    #[test]
    fn data_is_saved_in_the_months_folder_under_a_name_of_its_own() {
        let (paths, _) = scratch("store");
        let first = store(&paths, "shot.png", &PNG).unwrap();
        let second = store(&paths, "shot.png", &PNG).unwrap();
        assert_ne!(first, second, "two pastes of the same name do not collide");
        let month = chrono::Local::now().format("%Y-%m").to_string();
        assert_eq!(first.parent().unwrap(), paths.attachments_dir().join(&month));
        let name = first.file_name().unwrap().to_string_lossy().into_owned();
        let (random, rest) = name.split_once('-').unwrap();
        assert_eq!((random.len(), rest), (8, "shot.png"));
        assert!(random.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_eq!(std::fs::read(&first).unwrap(), PNG);

        let too_big = vec![0u8; MAX_IMAGE_BYTES as usize + 1];
        assert!(store(&paths, "big.png", &too_big).unwrap_err().contains("larger than 10 MB"));
        assert!(store(&paths, "run.bat", &PNG).unwrap_err().contains("cannot be attached this way"));
        // Whatever the name tries, the file lands in the attachments folder.
        let sly = store(&paths, "..\\..\\..\\outside.png", &PNG).unwrap();
        assert!(sly.starts_with(paths.attachments_dir()), "{}", sly.display());
    }

    #[test]
    fn only_pictures_the_user_attached_are_read_back() {
        let (paths, elsewhere) = scratch("read");
        let handed = Handed::default();
        let saved = store(&paths, "pasted.png", &PNG).unwrap();
        let read = |thread: Option<&str>, path: &Path| read_picture(&paths, &handed, thread, path);

        // One Octet saved itself.
        let url = read(None, &saved).unwrap();
        assert_eq!(url, "data:image/png;base64,iVBORw0KGgoAAAAN");

        // One somewhere else on the computer: not unless the user handed it over.
        let shot = elsewhere.join("shot.png");
        std::fs::write(&shot, PNG).unwrap();
        assert!(read(None, &shot).unwrap_err().contains("not a picture attached"));
        handed.note(std::slice::from_ref(&shot));
        assert!(read(None, &shot).unwrap().starts_with("data:image/png;base64,"));

        // One that went with a message of a thread.
        let sent = elsewhere.join("sent.jpg");
        std::fs::write(&sent, [0xFF, 0xD8, 0xFF, 0xE0, 0, 0]).unwrap();
        assert!(read(Some("t1"), &sent).is_err());
        let events_file = paths.events_file("t1");
        std::fs::create_dir_all(events_file.parent().unwrap()).unwrap();
        let event = Event {
            seq: Some(1),
            ts: chrono::Utc::now(),
            kind: EventKind::UserMessage {
                text: "look".into(),
                steer: false,
                attachments: vec![Attachment::of(&sent)],
                by_octet: false,
                from_thread: None,
                from_title: None,
            },
        };
        std::fs::write(&events_file, format!("{}\n", serde_json::to_string(&event).unwrap())).unwrap();
        assert!(read(Some("t1"), &sent).unwrap().starts_with("data:image/jpeg;base64,"));
        assert!(read(Some("t2"), &sent).is_err(), "another thread's picture");
        assert!(read(Some("../t1"), &sent).is_err());
        assert!(read(None, &sent).is_err());

        // Never anything but a picture: not by its name, not by its content.
        let secret = elsewhere.join("id_rsa");
        std::fs::write(&secret, "a private key").unwrap();
        handed.note(std::slice::from_ref(&secret));
        assert!(read(None, &secret).unwrap_err().contains("not a picture attached"));
        let disguised = elsewhere.join("key.png");
        std::fs::write(&disguised, "a private key").unwrap();
        handed.note(std::slice::from_ref(&disguised));
        assert!(read(None, &disguised).unwrap_err().contains("not a picture Octet can show"));
        // And not a large one.
        let big = elsewhere.join("big.png");
        std::fs::File::create(&big).unwrap().set_len(MAX_IMAGE_BYTES + 1).unwrap();
        handed.note(std::slice::from_ref(&big));
        assert!(read(None, &big).unwrap_err().contains("larger than 10 MB"));
    }
}
