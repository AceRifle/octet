//! Files for a thread that is driven from another machine.
//!
//! A message's attachments travel as paths on the machine that runs the
//! thread. A window somewhere else therefore first puts a file here, in
//! pieces (`Request::AttachmentPut`), and then names the path it was given
//! in `send` like any other. And it fetches a file that a thread's history
//! names (`Request::AttachmentGet`) to show it; no other file of this
//! computer can be read that way.
//!
//! All file work is done off the engine's loop. The pieces of uploads are
//! taken one after the other, in the order they arrived, by a queue of
//! their own; the loop only looks at the clock now and then and asks that
//! queue to delete uploads that went quiet.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use octet_core::attachments::{is_plain, may_hand_out, named_in, new_place};
use octet_core::paths::safe_file_name;
use octet_core::proto::{ATTACHMENT_GET_PIECE, ATTACHMENT_MOST, ATTACHMENT_PUT_PIECE};

use super::*;

/// How long an upload may go quiet before what it brought is deleted.
const QUIET: Duration = Duration::from_secs(600);
/// Tests say a shorter time.
const QUIET_SECS: &str = "OCTET_UPLOAD_QUIET_SECS";
/// The most threads whose named files are kept in mind between pieces.
const NAMED_KEPT: usize = 64;

const NOT_PART: &str = "That file is not part of this thread.";

/// Per thread: how long its log was, and the files it named then.
type Named = Mutex<HashMap<String, (u64, HashSet<PathBuf>)>>;

/// One piece of an upload, as it arrived.
pub(super) struct Piece {
    pub id: String,
    pub name: String,
    pub index: u32,
    pub last: bool,
    pub data: String,
}

/// An upload being put together in `attachments/.incoming/<id>`.
struct Upload {
    /// The file's name, made safe.
    name: String,
    file: PathBuf,
    /// The number of the piece that comes next.
    next: u32,
    size: u64,
    heard: Instant,
}

/// An upload that is whole: where the file went, and the number of its
/// last piece, so that the last piece sent again is answered the same.
struct Done {
    path: PathBuf,
    last: u32,
    heard: Instant,
}

#[derive(Default)]
struct State {
    open: HashMap<String, Upload>,
    done: HashMap<String, Done>,
}

impl State {
    fn quiet_since(&self, before: Instant) -> bool {
        self.open.values().any(|upload| upload.heard < before)
            || self.done.values().any(|done| done.heard < before)
    }

    /// Forget an upload and delete what it brought so far.
    fn drop_upload(&mut self, id: &str) {
        if let Some(upload) = self.open.remove(id) {
            let _ = std::fs::remove_file(&upload.file);
        }
    }
}

/// The uploads under way, the queue that takes their pieces, and what the
/// threads' histories were last found to name.
pub(super) struct Uploads {
    state: Arc<Mutex<State>>,
    jobs: tokio::sync::mpsc::UnboundedSender<Box<dyn FnOnce() + Send>>,
    quiet: Duration,
    /// Per thread: how long its log was, and the files it named then.
    named: Arc<Named>,
}

impl Uploads {
    /// Start the queue. What an earlier engine left half put together is
    /// deleted first: nothing remembers it any more.
    pub fn start(paths: &Paths) -> Self {
        let (jobs, mut waiting) = tokio::sync::mpsc::unbounded_channel::<Box<dyn FnOnce() + Send>>();
        tokio::spawn(async move {
            while let Some(job) = waiting.recv().await {
                // (A job that panics is that job's end, not the queue's.)
                let _ = tokio::task::spawn_blocking(job).await;
            }
        });
        let quiet = std::env::var(QUIET_SECS)
            .ok()
            .and_then(|secs| secs.parse::<u64>().ok())
            .map(Duration::from_secs)
            .unwrap_or(QUIET);
        let uploads = Self { state: Arc::default(), jobs, quiet, named: Arc::default() };
        let incoming = paths.attachments_incoming_dir();
        uploads.queue(move || {
            let _ = std::fs::remove_dir_all(incoming);
        });
        uploads
    }

    fn queue(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }

    /// The thread was deleted: what its history was found to name is
    /// forgotten. (An upload belongs to no thread until a message names
    /// it; one that is never sent goes after its quiet time, as always.)
    pub(super) fn forget_thread(&self, thread: &str) {
        if let Ok(mut named) = self.named.lock() {
            named.remove(thread);
        }
    }
}

/// Take one piece. `Ok(Some(path))`: the file is whole and now there.
fn put(paths: &Paths, state: &mut State, piece: Piece, now: Instant) -> Result<Option<PathBuf>> {
    let Piece { id, name, index, last, data } = piece;
    if !is_plain(&id) {
        bail!("An upload needs a name of 1 to 64 letters, digits, - and _.");
    }
    if let Some(done) = state.done.get_mut(&id) {
        done.heard = now;
        if index < done.last {
            return Ok(None);
        }
        if index == done.last {
            return Ok(Some(done.path.clone()));
        }
        bail!("That file has been received whole already.");
    }
    let shown =
        state.open.get(&id).map(|upload| upload.name.clone()).unwrap_or_else(|| safe_file_name(&name));
    if data.len() > ATTACHMENT_PUT_PIECE {
        state.drop_upload(&id);
        bail!("A piece of {shown} was larger than 256 KB, so the file was not taken.");
    }
    let next = state.open.get(&id).map_or(0, |upload| upload.next);
    if index < next {
        // Taken already: sent again after a connection was lost.
        if let Some(upload) = state.open.get_mut(&id) {
            upload.heard = now;
        }
        return Ok(None);
    }
    if index > next {
        state.drop_upload(&id);
        bail!("A piece of {shown} did not arrive, so the file was not taken. Send it again from the start.");
    }
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data.trim()) else {
        state.drop_upload(&id);
        bail!("A piece of {shown} did not arrive whole, so the file was not taken. Send it again from the start.");
    };
    let size = next_size(state, &id) + bytes.len() as u64;
    if size > ATTACHMENT_MOST {
        state.drop_upload(&id);
        bail!("{shown} is larger than 25 MB, which is the most that can be sent to this computer.");
    }
    let upload = state.open.entry(id.clone()).or_insert_with(|| Upload {
        name: shown.clone(),
        file: paths.attachments_incoming_dir().join(&id),
        next: 0,
        size: 0,
        heard: now,
    });
    let written = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(paths.attachments_incoming_dir())?;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            // The first piece starts the file afresh.
            .truncate(index == 0)
            .append(index != 0)
            .open(&upload.file)?;
        file.write_all(&bytes)?;
        file.flush()
    })();
    if let Err(err) = written {
        state.drop_upload(&id);
        bail!("Octet could not save {shown}: {err}");
    }
    upload.next = index + 1;
    upload.size = size;
    upload.heard = now;
    if !last {
        return Ok(None);
    }
    // Whole: it moves to where `send` takes it from.
    let place = new_place(paths, &upload.name);
    let moved = place
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::rename(&upload.file, &place));
    if let Err(err) = moved {
        state.drop_upload(&id);
        bail!("Octet could not save {shown}: {err}");
    }
    state.open.remove(&id);
    state.done.insert(id, Done { path: place.clone(), last: index, heard: now });
    Ok(Some(place))
}

fn next_size(state: &State, id: &str) -> u64 {
    state.open.get(id).map_or(0, |upload| upload.size)
}

/// Delete the uploads nothing was heard of since `before`, and forget the
/// finished ones as old (their files stay: they are attachments now).
fn sweep(state: &mut State, before: Instant) {
    let quiet: Vec<String> =
        state.open.iter().filter(|(_, upload)| upload.heard < before).map(|(id, _)| id.clone()).collect();
    for id in quiet {
        state.drop_upload(&id);
    }
    state.done.retain(|_, done| done.heard >= before);
}

/// The files `thread`'s history names: read again only when its log has
/// grown since it was last read.
fn names_of(paths: &Paths, kept: &Named, thread: &str) -> HashSet<PathBuf> {
    let length = std::fs::metadata(paths.events_file(thread)).map(|about| about.len()).unwrap_or(0);
    let mut kept = kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((was, named)) = kept.get(thread) {
        if *was == length {
            return named.clone();
        }
    }
    let named = named_in(paths, thread);
    if kept.len() >= NAMED_KEPT {
        kept.clear();
    }
    kept.insert(thread.to_string(), (length, named.clone()));
    named
}

/// A piece of a file `thread` names, from `offset` on.
fn fetch(paths: &Paths, kept: &Named, thread: &str, path: &Path, offset: u64) -> Result<Response> {
    if !may_hand_out(&names_of(paths, kept, thread), path) {
        bail!(NOT_PART);
    }
    let shown = octet_core::model::Attachment::of(path).name;
    let Ok(about) = std::fs::metadata(path) else {
        bail!("{shown} is no longer on this computer.");
    };
    if !about.is_file() {
        bail!(NOT_PART);
    }
    let size = about.len();
    if size > ATTACHMENT_MOST {
        bail!("{shown} is larger than 25 MB, which is the most that can be fetched from this computer.");
    }
    if offset > size {
        bail!("{shown} is shorter than that: it has {size} bytes.");
    }
    let mut file =
        std::fs::File::open(path).map_err(|_| anyhow!("Octet cannot read {shown} on this computer."))?;
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.take(ATTACHMENT_GET_PIECE as u64).read_to_end(&mut bytes)?;
    let last = offset + bytes.len() as u64 >= size;
    Ok(Response::AttachmentPiece {
        data: base64::engine::general_purpose::STANDARD.encode(&bytes),
        size,
        last,
    })
}

impl Engine {
    /// Take one piece of a file put here from elsewhere. Answered once the
    /// queue has taken it; the pieces before it are taken first.
    pub(super) fn attachment_put(&mut self, reply: Reply, piece: Piece) -> Result<Option<Response>> {
        let paths = self.paths.clone();
        let state = self.uploads.state.clone();
        let inbox = self.inbox.clone();
        self.uploads.queue(move || {
            let taken = {
                let mut state = state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                put(&paths, &mut state, piece, Instant::now())
            };
            let answer = taken.map(|path| Response::AttachmentPut { path });
            let _ = inbox.send(Msg::Then(Box::new(move |engine| engine.answer(reply, answer))));
        });
        Ok(None)
    }

    /// A piece of a file the history of `thread` names. Read off the loop.
    pub(super) fn attachment_get(
        &mut self,
        reply: Reply,
        thread: String,
        path: PathBuf,
        offset: u64,
    ) -> Result<Option<Response>> {
        if !self.threads.contains_key(&thread) {
            bail!(NOT_PART);
        }
        let paths = self.paths.clone();
        let kept = self.uploads.named.clone();
        self.later(reply, move || fetch(&paths, &kept, &thread, &path, offset), |_, piece| piece);
        Ok(None)
    }

    /// Ask the queue to delete uploads that went quiet. Only looks at the
    /// clock here; a moment when the queue is busy is simply skipped.
    pub(super) fn check_uploads(&mut self, now: Instant) {
        let Some(before) = now.checked_sub(self.uploads.quiet) else { return };
        let quiet = match self.uploads.state.try_lock() {
            Ok(state) => state.quiet_since(before),
            Err(_) => false,
        };
        if quiet {
            let state = self.uploads.state.clone();
            self.uploads.queue(move || {
                let mut state = state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                sweep(&mut state, before);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> Paths {
        let root = std::env::temp_dir().join(format!("octet-uploads-{name}-{}", octet_core::new_id()));
        Paths::at(root)
    }

    fn piece(id: &str, index: u32, last: bool, bytes: &[u8]) -> Piece {
        Piece {
            id: id.into(),
            name: "notes.txt".into(),
            index,
            last,
            data: base64::engine::general_purpose::STANDARD.encode(bytes),
        }
    }

    #[test]
    fn pieces_make_a_file_and_repeating_one_changes_nothing() {
        let paths = scratch("put");
        let mut state = State::default();
        let now = Instant::now();
        assert_eq!(put(&paths, &mut state, piece("u1", 0, false, b"hello "), now).unwrap(), None);
        assert_eq!(put(&paths, &mut state, piece("u1", 0, false, b"XXXXXX"), now).unwrap(), None);
        let whole = put(&paths, &mut state, piece("u1", 1, true, b"world"), now).unwrap().unwrap();
        assert_eq!(std::fs::read(&whole).unwrap(), b"hello world");
        assert!(
            whole.starts_with(paths.attachments_dir()) && whole.to_string_lossy().ends_with("-notes.txt")
        );
        // The last piece again: the same place; an earlier one: nothing.
        assert_eq!(
            put(&paths, &mut state, piece("u1", 1, true, b"world"), now).unwrap(),
            Some(whole.clone())
        );
        assert_eq!(put(&paths, &mut state, piece("u1", 0, false, b"hello "), now).unwrap(), None);
        assert!(put(&paths, &mut state, piece("u1", 2, true, b"more"), now).is_err());
        assert_eq!(std::fs::read_dir(paths.attachments_incoming_dir()).unwrap().count(), 0);

        // Quiet ones go; a whole file stays where it is.
        put(&paths, &mut state, piece("u2", 0, false, b"half"), now).unwrap();
        assert_eq!(std::fs::read_dir(paths.attachments_incoming_dir()).unwrap().count(), 1);
        sweep(&mut state, now + Duration::from_secs(1));
        assert!(state.open.is_empty() && state.done.is_empty());
        assert_eq!(std::fs::read_dir(paths.attachments_incoming_dir()).unwrap().count(), 0);
        assert!(whole.is_file());
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn what_cannot_be_taken_is_refused_and_leaves_nothing() {
        let paths = scratch("refuse");
        let mut state = State::default();
        let now = Instant::now();
        let refused =
            |state: &mut State, piece: Piece| put(&paths, state, piece, now).unwrap_err().to_string();
        assert!(refused(&mut state, piece("../x", 0, true, b"a")).starts_with("An upload needs a name"));
        assert!(refused(&mut state, piece("u1", 1, true, b"a")).contains("did not arrive"));
        put(&paths, &mut state, piece("u1", 0, false, b"a"), now).unwrap();
        assert!(refused(&mut state, piece("u1", 2, true, b"a")).contains("did not arrive"));
        assert!(state.open.is_empty());
        put(&paths, &mut state, piece("u1", 0, false, b"a"), now).unwrap();
        let mut odd = piece("u1", 1, true, b"");
        odd.data = "not base64!".into();
        assert!(refused(&mut state, odd).contains("did not arrive whole"));
        let mut big = piece("u1", 0, true, b"");
        big.data = "A".repeat(ATTACHMENT_PUT_PIECE + 4);
        assert!(refused(&mut state, big).contains("larger than 256 KB"));
        assert!(state.open.is_empty());
        assert_eq!(std::fs::read_dir(paths.attachments_incoming_dir()).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(paths.root());
    }
}
