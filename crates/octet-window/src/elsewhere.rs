//! Files and another computer of the Connect: a file of this device sent
//! there to be attached to a message of a thread there, and a picture a
//! thread there names, fetched to be shown here.
//!
//! What is sent is bytes with a name ([`upload`]): reading them (from this
//! computer's disk, from a pasted picture, from a phone's file chooser) is
//! the window's own business.
//!
//! Both go through the machine's kept connection ([`Connect::request`]),
//! which repeats a piece safely when the line is cut: the engine there
//! takes a piece it has already once (`Request::AttachmentPut`), and a
//! piece that is read again (`Request::AttachmentGet`) changes nothing.
//! The limits are the engine's ([`ATTACHMENT_PUT_PIECE`],
//! [`ATTACHMENT_MOST`]); a refusal comes back as its sentence.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine;
use octet_core::model::{AttachmentKind, MAX_IMAGE_BYTES};
use octet_core::proto::{
    ProjectSent, Request, Response, ATTACHMENT_MOST, ATTACHMENT_PUT_PIECE, PROJECT_SEND_MOST,
};

use super::{Connect, Elsewhere};

/// The bytes one piece carries: as many as fit the engine's most text in
/// base64 (four characters for three bytes).
pub const PIECE_BYTES: usize = ATTACHMENT_PUT_PIECE / 4 * 3;
/// The most bytes of pictures fetched from other machines that are kept
/// for the life of the window, all together. The oldest go first.
pub const KEPT_MOST: u64 = 64 * 1024 * 1024;

const UNEXPECTED: &str = "That computer gave an answer Octet did not expect.";
/// How often `send_project` checks its stop flag while waiting for a piece's answer.
const STOP_POLL: Duration = Duration::from_millis(100);
/// How long `send_project` waits for the other machine to answer `ProjectCloneCancel`.
const GIVE_UP_WAIT: Duration = Duration::from_secs(3);

/// What a copy that was stopped ends with.
pub const SEND_STOPPED: &str = "The copy was stopped, and nothing of it was kept.";

/// Whether a machine can take files from another computer, by what it
/// said it can do.
pub fn takes_files(capabilities: &[String]) -> bool {
    capabilities.iter().any(|name| name == "attachments")
}

/// Said when a machine's Octet is from before files could be sent to it.
pub fn too_old(name: &str) -> String {
    format!("{name} runs an older Octet that cannot take files from another computer. Update Octet there.")
}

/// Whether a machine can take a project copied from another computer, by
/// what it said it can do.
pub fn takes_projects(capabilities: &[String]) -> bool {
    capabilities.iter().any(|name| name == "project_send")
}

/// Said when a machine's Octet is from before projects could be copied to
/// it.
pub fn too_old_for_projects(name: &str) -> String {
    format!(
        "{name} runs an older Octet that cannot take a project from another computer. Update Octet there."
    )
}

/// Said for a file that is larger than an engine takes this way.
pub fn too_large(name: &str) -> String {
    format!(
        "{name} is larger than {} MB, which is the most that can be sent to another computer.",
        ATTACHMENT_MOST / (1024 * 1024)
    )
}

/// A name for one upload, as the engine takes it: letters and digits.
fn upload_id() -> String {
    let id = octet_core::new_id();
    let plain: String = id.chars().filter(char::is_ascii_alphanumeric).take(40).collect();
    format!("up{plain}")
}

/// Send `bytes` to `to` in pieces, as the file `name`. `progress` is
/// what the page called the file: it is told how far the file is after
/// every piece. Answers with where the file is on that machine.
pub async fn upload(
    connect: &Connect,
    to: &Elsewhere,
    progress: &str,
    name: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    if bytes.len() as u64 > ATTACHMENT_MOST {
        return Err(too_large(name));
    }
    let id = upload_id();
    let size = bytes.len() as u64;
    let mut index: u32 = 0;
    let mut from = 0usize;
    loop {
        let end = (from + PIECE_BYTES).min(bytes.len());
        let last = end == bytes.len();
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes[from..end]);
        let piece = Request::AttachmentPut { id: id.clone(), name: name.to_string(), index, last, data };
        let path = match connect.request(piece, Some(to.id.clone())).await? {
            Response::AttachmentPut { path } => path,
            _ => return Err(UNEXPECTED.to_string()),
        };
        connect.tell_upload(progress, end as u64, size);
        if last {
            return path.ok_or_else(|| UNEXPECTED.to_string());
        }
        from = end;
        index += 1;
    }
}

fn read_piece(path: &Path, offset: u64, want: usize) -> std::io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; want];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

async fn wait_stopped(stop: &AtomicBool) {
    while !stop.load(Ordering::Acquire) {
        tokio::time::sleep(STOP_POLL).await;
    }
}

async fn give_up(connect: &Connect, to: &Elsewhere, take: &str) -> Result<PathBuf, String> {
    let _ = tokio::time::timeout(
        GIVE_UP_WAIT,
        connect.request(Request::ProjectCloneCancel { id: take.to_string() }, Some(to.id.clone())),
    )
    .await;
    Err(SEND_STOPPED.to_string())
}

/// Send the packed project in `file` to `to` in pieces, as the copy `take`
/// (the id its notices there carry). `about` is what the engine that packed
/// it said; `into`: a folder there, or none for that computer's projects
/// folder. Tells the page how far it is after every piece (`tell_upload`,
/// by `take`). Answers with where the project goes there. Setting `stop`
/// gives the copy up there and ends with [`SEND_STOPPED`].
pub async fn send_project(
    connect: &Connect,
    to: &Elsewhere,
    take: &str,
    about: &ProjectSent,
    into: Option<PathBuf>,
    file: &Path,
    stop: &AtomicBool,
) -> Result<PathBuf, String> {
    if about.size > PROJECT_SEND_MOST {
        return Err(format!(
            "{} is larger than 2 GB, which is the most that can be copied to another computer.",
            about.name
        ));
    }
    let changed = || {
        format!(
            "The packed copy of {} is no longer as it was made, so it was not sent. Try again.",
            about.name
        )
    };
    let check_path = file.to_path_buf();
    let expected_len = about.size;
    let meta_ok = tokio::task::spawn_blocking(move || {
        std::fs::metadata(&check_path).ok().is_some_and(|meta| meta.is_file() && meta.len() == expected_len)
    })
    .await
    .unwrap_or(false);
    if !meta_ok {
        return Err(changed());
    }

    let mut index: u32 = 0;
    let mut offset: u64 = 0;
    let mut into = into;
    loop {
        if stop.load(Ordering::Acquire) {
            return give_up(connect, to, take).await;
        }
        let want = (about.size - offset).min(PIECE_BYTES as u64) as usize;
        let end = offset + want as u64;
        let last = end == about.size;
        let chunk = if want == 0 {
            Vec::new()
        } else {
            let read_path = file.to_path_buf();
            tokio::task::spawn_blocking(move || read_piece(&read_path, offset, want))
                .await
                .map_err(|_| changed())?
                .map_err(|_| changed())?
        };
        let data = base64::engine::general_purpose::STANDARD.encode(&chunk);
        let piece = Request::ProjectTake {
            id: take.to_string(),
            index,
            last,
            data,
            about: (index == 0).then(|| about.clone()),
            into: if index == 0 { into.take() } else { None },
        };
        let answered = tokio::select! {
            biased;
            answered = connect.request(piece, Some(to.id.clone())) => answered,
            () = wait_stopped(stop) => return give_up(connect, to, take).await,
        };
        let path = match answered? {
            Response::ProjectTake { path } => path,
            _ => return Err(UNEXPECTED.to_string()),
        };
        connect.tell_upload(take, end, about.size);
        if last {
            return Ok(path);
        }
        offset = end;
        index += 1;
    }
}

/// Said instead of a picture of a machine whose copy is read.
pub fn not_shown_now(to: &Elsewhere) -> String {
    match to.closed {
        false => format!("{} is off, so its files cannot be shown now.", to.name),
        true => {
            format!("{} is closed to other devices right now, so its files cannot be shown now.", to.name)
        }
    }
}

/// What kind of picture these bytes are, from how they begin. `None`: not
/// one of the kinds Octet shows, whatever the file is called.
pub fn picture_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// The pictures fetched from other machines, kept for the life of the
/// window within [`KEPT_MOST`] (by machine, thread and path).
#[derive(Default)]
pub struct Pictures {
    kept: Mutex<Kept>,
}

#[derive(Default)]
struct Kept {
    pictures: HashMap<(String, String, PathBuf), String>,
    /// Oldest first.
    order: VecDeque<(String, String, PathBuf)>,
    bytes: u64,
}

impl Kept {
    fn keep(&mut self, key: (String, String, PathBuf), url: String) {
        let size = url.len() as u64;
        if size > KEPT_MOST {
            return;
        }
        if let Some(old) = self.pictures.insert(key.clone(), url) {
            self.bytes -= old.len() as u64;
            self.order.retain(|known| known != &key);
        }
        self.order.push_back(key);
        self.bytes += size;
        while self.bytes > KEPT_MOST {
            let Some(oldest) = self.order.pop_front() else { break };
            if let Some(gone) = self.pictures.remove(&oldest) {
                self.bytes -= gone.len() as u64;
            }
        }
    }
}

impl Pictures {
    /// A picture `thread` on `to` names, as a `data:` address: kept, or
    /// fetched in pieces. Only ever a picture ([`picture_type`]), and not a
    /// large one.
    pub async fn fetch(
        &self,
        connect: &Connect,
        to: &Elsewhere,
        thread: &str,
        path: &Path,
    ) -> Result<String, String> {
        let key = (to.id.clone(), thread.to_string(), path.to_path_buf());
        if let Some(url) =
            self.kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).pictures.get(&key)
        {
            return Ok(url.clone());
        }
        let shown = path.display();
        if AttachmentKind::of(path) != AttachmentKind::Image {
            return Err(format!("{shown} is not a picture attached to one of your messages."));
        }
        if to.copy {
            return Err(not_shown_now(to));
        }
        let mut bytes: Vec<u8> = Vec::new();
        loop {
            let piece = Request::AttachmentGet {
                thread: thread.to_string(),
                path: path.to_path_buf(),
                offset: bytes.len() as u64,
            };
            let (data, size, last) = match connect.request(piece, Some(to.id.clone())).await? {
                Response::AttachmentPiece { data, size, last } => (data, size, last),
                _ => return Err(UNEXPECTED.to_string()),
            };
            if size > MAX_IMAGE_BYTES {
                return Err(format!("{shown} is larger than 10 MB, so it is not shown."));
            }
            let more = base64::engine::general_purpose::STANDARD
                .decode(data.trim())
                .map_err(|_| format!("{shown} did not arrive whole."))?;
            if more.is_empty() && !last {
                return Err(format!("{shown} did not arrive whole."));
            }
            bytes.extend_from_slice(&more);
            if bytes.len() as u64 > MAX_IMAGE_BYTES {
                return Err(format!("{shown} is larger than 10 MB, so it is not shown."));
            }
            if last {
                break;
            }
        }
        let kind = picture_type(&bytes).ok_or_else(|| format!("{shown} is not a picture Octet can show."))?;
        let url = format!("data:{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(&bytes));
        self.kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).keep(key, url.clone());
        Ok(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_kept_stays_within_its_size_and_the_oldest_go_first() {
        let mut kept = Kept::default();
        let key = |n: u32| ("m".to_string(), "t".to_string(), PathBuf::from(format!("/p{n}.png")));
        let big = "x".repeat((KEPT_MOST / 3) as usize);
        for n in 0..4 {
            kept.keep(key(n), big.clone());
        }
        assert!(kept.bytes <= KEPT_MOST);
        assert!(!kept.pictures.contains_key(&key(0)), "the oldest went");
        assert!(kept.pictures.contains_key(&key(3)));
        // The same again replaces, it is not counted twice.
        let before = kept.bytes;
        kept.keep(key(3), big.clone());
        assert_eq!(kept.bytes, before);
        // Something larger than all of it is not kept at all.
        kept.keep(key(9), "x".repeat(KEPT_MOST as usize + 1));
        assert!(!kept.pictures.contains_key(&key(9)));
    }

    #[test]
    fn a_piece_carries_what_fits_the_engines_most_text() {
        let encoded = base64::engine::general_purpose::STANDARD.encode(vec![0u8; PIECE_BYTES]);
        assert!(encoded.len() <= ATTACHMENT_PUT_PIECE);
        let id = upload_id();
        assert!((1..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric()), "{id}");
    }

    #[test]
    fn pictures_are_told_by_how_they_begin() {
        const PNG: [u8; 12] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D];
        assert_eq!(picture_type(&PNG), Some("image/png"));
        assert_eq!(picture_type(&[0xFF, 0xD8, 0xFF, 0xDB]), Some("image/jpeg"));
        assert_eq!(picture_type(b"GIF89a..."), Some("image/gif"));
        assert_eq!(picture_type(b"RIFF\x10\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(picture_type(b"<svg xmlns"), None);
        assert_eq!(picture_type(b""), None);
    }
}
