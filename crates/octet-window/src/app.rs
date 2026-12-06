//! The phone app Connect keeps for the user's phones (`octet_connect::app`):
//! what it holds, and fetching that file from it in pieces.
//!
//! The file comes in pieces into a part file beside where it goes
//! (`<file>.part`, with `<file>.part.for` saying which file it is a part
//! of, by its SHA-256). A fetch that breaks off goes on where it stopped
//! the next time; a part of another file is thrown away first. At the end
//! the size and the SHA-256 must be the ones Connect said, or the part is
//! thrown away; only then is it renamed to the file. Whether the file is
//! genuine (Octet's release signature) is not checked here: the phone does
//! that with `octet_connect::app::verify_release` before Android sees it.

use std::io::Write;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use octet_connect::app::AppRecord;
use octet_connect::wire as connect_wire;
use octet_connect::{Answer, Ask};

use crate::{told, Connect, NOT_CONNECTED};

/// Said when what came was not the file Connect described.
pub const NOT_WHOLE: &str =
    "The phone app that came from Connect was not the file Connect described, so it was thrown away. Try again.";

/// Said when the fetch broke off; `why` is what went wrong.
pub fn broke_off(why: &str) -> String {
    format!("The phone app stopped coming from Connect: {why} Try again; it goes on where it stopped.")
}

/// Said when the part file cannot be written.
fn cannot_write(err: impl std::fmt::Display) -> String {
    format!("The phone app could not be written on this device: {err}")
}

/// The part file a fetch of `file` writes into.
pub fn part_file(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

/// The note beside the part file: the SHA-256 of the file it is a part of.
pub fn part_note(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".part.for");
    PathBuf::from(name)
}

impl Connect {
    /// The phone app Connect keeps now. `None`: it keeps none, or it is a
    /// Connect from before it kept one (it does not say `app` when the
    /// session arrives; then nothing is asked).
    pub async fn app_held(&self) -> Result<Option<AppRecord>, String> {
        self.started().await;
        let (joined, session) = {
            let view = self.view.lock().unwrap();
            (view.info.joined.is_some(), view.session.clone())
        };
        match session.and_then(|session| session.hub_capabilities()) {
            None if !joined => return Err(self.this.not_joined().to_string()),
            None => return Err(NOT_CONNECTED.to_string()),
            Some(capabilities) if !capabilities.iter().any(|name| name == connect_wire::APP) => {
                return Ok(None)
            }
            Some(_) => {}
        }
        match self.ask(Ask::App).await? {
            Answer::App(record) => Ok(record),
            _ => Err("Connect gave an answer Octet did not expect.".to_string()),
        }
    }

    /// Fetch the file of `record` from Connect into `file`, in pieces, and
    /// tell `progress(how far, of how much)` after each. Only a file whose
    /// size and SHA-256 are the record's ends up at `file`.
    pub async fn app_fetch(
        &self,
        record: &AppRecord,
        file: &Path,
        progress: impl Fn(u64, u64),
    ) -> Result<(), String> {
        let (part, note) = (part_file(file), part_note(file));
        let mut offset = resume_from(&part, &note, record).map_err(cannot_write)?;
        progress(offset, record.size);
        let mut out =
            std::fs::OpenOptions::new().append(true).create(true).open(&part).map_err(cannot_write)?;
        while offset < record.size {
            let asked = Ask::AppPiece { version: record.version.clone(), offset };
            let (data, last) = match self.ask(asked).await {
                Ok(Answer::AppPiece { data, last }) => (data, last),
                Ok(_) => return Err(broke_off("Connect gave an answer Octet did not expect.")),
                Err(why) => return Err(broke_off(&why)),
            };
            let bytes = B64.decode(data.as_bytes()).map_err(|_| broke_off("a piece of it was garbled."))?;
            if bytes.is_empty() && !last {
                return Err(broke_off("Connect sent an empty piece."));
            }
            out.write_all(&bytes).map_err(cannot_write)?;
            offset += bytes.len() as u64;
            progress(offset.min(record.size), record.size);
            if last {
                break;
            }
        }
        out.flush().map_err(cannot_write)?;
        drop(out);
        let (whole, expected) = (part.clone(), record.clone());
        let fits = tokio::task::spawn_blocking(move || {
            std::fs::metadata(&whole).is_ok_and(|meta| meta.len() == expected.size)
                && octet_connect::app::sha256_file(&whole)
                    .is_ok_and(|sha| sha.eq_ignore_ascii_case(&expected.sha256))
        })
        .await
        .map_err(told)?;
        if !fits {
            let _ = std::fs::remove_file(&part);
            let _ = std::fs::remove_file(&note);
            return Err(NOT_WHOLE.to_string());
        }
        let _ = std::fs::remove_file(file);
        std::fs::rename(&part, file).map_err(cannot_write)?;
        let _ = std::fs::remove_file(&note);
        Ok(())
    }
}

/// How much of `record`'s file the part file already holds: its length, if
/// it is a part of that very file and not longer than it; else 0, and the
/// part file starts anew.
fn resume_from(part: &Path, note: &Path, record: &AppRecord) -> std::io::Result<u64> {
    if let Some(folder) = part.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let same =
        std::fs::read_to_string(note).is_ok_and(|said| said.trim().eq_ignore_ascii_case(&record.sha256));
    let held = std::fs::metadata(part).map(|meta| meta.len()).unwrap_or(0);
    if same && held <= record.size {
        return Ok(held);
    }
    match std::fs::remove_file(part) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    std::fs::write(note, &record.sha256)?;
    Ok(0)
}
