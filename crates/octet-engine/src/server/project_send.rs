//! Taking a project copied from another computer in pieces (`Request::ProjectTake`)
//! and unpacking it into a folder on this computer, and packing a folder of this
//! computer into one file to copy elsewhere (`Request::ProjectPack`).
//!
//! Pieces arrive in order from 0, handled off the engine's loop by a queue of
//! their own (as `attachments` does). Once the last piece is written, unpacking
//! runs through `octet_workspace::unpack` as an entry in `Engine::clones`, so
//! windows follow and stop it exactly like a clone. Packing runs off the loop
//! through `octet_workspace::pack`, keeping the file under `project-send/out`
//! until dropped (`Request::ProjectPackDrop`) or for an hour at most.

use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use octet_core::attachments::is_plain;
use octet_core::paths::safe_file_name;
use octet_core::proto::{ProjectSent, ATTACHMENT_PUT_PIECE, PROJECT_SEND_MOST};
use octet_workspace::{check_place, pack, unpack, Cloned, Packing, Unpacking};

use super::*;

/// How long an arriving copy may go quiet before what it brought is deleted.
const QUIET: Duration = Duration::from_secs(600);
/// Tests say a shorter time (shared with uploads).
const QUIET_SECS: &str = "OCTET_UPLOAD_QUIET_SECS";
/// How long a finished pack is kept before it is deleted.
const PACK_KEEP: Duration = Duration::from_secs(3600);
/// Tests say a shorter keep time for finished packs.
const PACK_KEEP_SECS: &str = "OCTET_PACK_KEEP_SECS";
/// How long packs get to stop when the engine leaves.
const PACK_STOP_LIMIT: Duration = Duration::from_secs(10);

/// A project being packed on this computer, or a finished pack waiting to be
/// read and dropped (`Request::ProjectPack`).
pub(super) struct Pack {
    folder_key: String,
    /// Set to stop git.
    stop: Arc<AtomicBool>,
    /// Set once `pack` has returned (and its temporary folder is gone).
    over: Arc<AtomicBool>,
    /// When packing ended well (`None` while it is still under way).
    done: Option<Instant>,
}

/// One piece of a project copy, as it arrived.
pub(super) struct Piece {
    pub id: String,
    pub index: u32,
    pub last: bool,
    pub data: String,
    pub about: Option<ProjectSent>,
    pub into: Option<PathBuf>,
}

/// A copy being put together in `project-send/in/<id>`.
struct Arriving {
    about: ProjectSent,
    into: PathBuf,
    into_key: String,
    file: PathBuf,
    /// The number of the piece that comes next.
    next: u32,
    size: u64,
    heard: Instant,
}

/// A copy that has arrived whole: where it goes and the number of its last
/// piece, so that the last piece sent again is answered the same without
/// starting a second unpack.
struct Done {
    into: PathBuf,
    last: u32,
    heard: Instant,
}

#[derive(Default)]
struct State {
    open: HashMap<String, Arriving>,
    done: HashMap<String, Done>,
}

impl State {
    fn quiet_since(&self, before: Instant) -> bool {
        self.open.values().any(|arriving| arriving.heard < before)
            || self.done.values().any(|done| done.heard < before)
    }

    /// Forget an arriving copy and delete what it brought so far.
    fn drop_take(&mut self, id: &str) {
        if let Some(arriving) = self.open.remove(id) {
            let _ = std::fs::remove_file(&arriving.file);
        }
    }
}

/// What taking a piece produced.
enum Taken {
    /// Piece taken (or already taken earlier); more pieces to come, or already whole.
    Part(PathBuf),
    /// The last piece was taken for the first time: start unpacking.
    Whole(Box<ReadyToUnpack>),
}

struct ReadyToUnpack {
    id: String,
    file: PathBuf,
    about: ProjectSent,
    into: PathBuf,
}

/// The project copies arriving, and the queue that takes their pieces in order.
pub(super) struct Takes {
    state: Arc<Mutex<State>>,
    jobs: tokio::sync::mpsc::UnboundedSender<Box<dyn FnOnce() + Send>>,
    quiet: Duration,
    pack_keep: Duration,
}

impl Takes {
    /// Start the queue. What an earlier engine left under `project-send` (both
    /// `in` and `out`) is deleted first: nothing remembers it any more.
    pub fn start(paths: &Paths) -> Self {
        let (jobs, mut waiting) = tokio::sync::mpsc::unbounded_channel::<Box<dyn FnOnce() + Send>>();
        tokio::spawn(async move {
            while let Some(job) = waiting.recv().await {
                let _ = tokio::task::spawn_blocking(job).await;
            }
        });
        let quiet = std::env::var(QUIET_SECS)
            .ok()
            .and_then(|secs| secs.parse::<u64>().ok())
            .map(Duration::from_secs)
            .unwrap_or(QUIET);
        let pack_keep = std::env::var(PACK_KEEP_SECS)
            .ok()
            .and_then(|secs| secs.parse::<u64>().ok())
            .map(Duration::from_secs)
            .unwrap_or(PACK_KEEP);
        let takes = Self { state: Arc::default(), jobs, quiet, pack_keep };
        let send_dir = paths.project_send_dir();
        takes.queue(move || {
            let _ = std::fs::remove_dir_all(send_dir);
        });
        takes
    }

    fn queue(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }

    pub(super) fn under_way(&self) -> bool {
        self.state.lock().map(|state| !state.open.is_empty()).unwrap_or(false)
    }
}

/// Take one piece of a project copy.
fn take(
    paths: &Paths,
    state: &mut State,
    piece: Piece,
    projects_dir: Option<PathBuf>,
    cloning: &[String],
    now: Instant,
) -> Result<Taken> {
    let Piece { id, index, last, data, about, into } = piece;
    if !is_plain(&id) {
        bail!("A copy needs a name of 1 to 64 letters, digits, - and _.");
    }
    if let Some(done) = state.done.get_mut(&id) {
        done.heard = now;
        if index <= done.last {
            return Ok(Taken::Part(done.into.clone()));
        }
        bail!("That copy has been received whole already.");
    }
    let shown = state
        .open
        .get(&id)
        .map(|arriving| arriving.about.name.clone())
        .or_else(|| {
            (index == 0)
                .then(|| about.as_ref().map(|a| a.name.trim()).filter(|n| !n.is_empty()).map(str::to_string))
                .flatten()
        })
        .unwrap_or_else(|| "the copy".to_string());
    if data.len() > ATTACHMENT_PUT_PIECE {
        state.drop_take(&id);
        bail!("A piece of {shown} was larger than 256 KB, so nothing was copied.");
    }
    let next = state.open.get(&id).map_or(0, |arriving| arriving.next);
    if index < next {
        // Taken already: sent again after a connection was lost.
        let arriving = state.open.get_mut(&id).expect("next > 0 implies open");
        arriving.heard = now;
        return Ok(Taken::Part(arriving.into.clone()));
    }
    if index > next {
        state.drop_take(&id);
        bail!("A piece of {shown} did not arrive, so nothing was copied. Send it again from the start.");
    }

    // For piece 0, validate metadata and destination before writing anything.
    let first = if index == 0 {
        let Some(about) = about.filter(|about| !about.name.trim().is_empty()) else {
            bail!("The copy did not say what it is, so nothing was taken.");
        };
        let name = about.name.trim();
        if about.size > PROJECT_SEND_MOST {
            bail!("{name} is larger than 2 GB, which is the most that can be copied to this computer.");
        }
        let into = match into {
            Some(into) if into.is_absolute() => into,
            Some(into) => bail!("{} is not the whole path of a folder.", into.display()),
            None => {
                let projects = projects_dir
                    .ok_or_else(|| anyhow!("Octet could not find the home folder on this computer."))?;
                projects.join(safe_file_name(&about.name))
            }
        };
        if into.file_name().is_none() {
            bail!("{} cannot be a project's folder.", into.display());
        }
        let into_key = ready::folder_key(&into);
        let in_use = state.open.values().any(|other| other.into_key == into_key)
            || cloning.iter().any(|key| key == &into_key);
        if in_use {
            bail!("Another project is being put into {} right now.", into.display());
        }
        check_place(&into)?;
        Some((about, into, into_key))
    } else {
        None
    };

    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data.trim()) else {
        state.drop_take(&id);
        bail!(
            "A piece of {shown} did not arrive whole, so nothing was copied. Send it again from the start."
        );
    };
    let (expected_size, so_far) = match &first {
        Some((about, _, _)) => (about.size, 0u64),
        None => {
            let arriving = &state.open[&id];
            (arriving.about.size, arriving.size)
        }
    };
    let new_size = so_far.saturating_add(bytes.len() as u64);
    if new_size > expected_size || (last && new_size != expected_size) {
        state.drop_take(&id);
        bail!("{shown} did not arrive whole, so nothing was copied. Send it again from the start.");
    }

    let file = match &first {
        Some(_) => paths.project_send_in_dir().join(&id),
        None => state.open[&id].file.clone(),
    };
    let written = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(paths.project_send_in_dir())?;
        let mut out = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            // The first piece starts the file afresh.
            .truncate(index == 0)
            .append(index != 0)
            .open(&file)?;
        out.write_all(&bytes)?;
        out.flush()
    })();
    if let Err(err) = written {
        state.drop_take(&id);
        if index == 0 {
            let _ = std::fs::remove_file(&file);
        }
        bail!("Octet could not save {shown}: {err}");
    }

    if let Some((about, into, into_key)) = first {
        state.open.insert(
            id.clone(),
            Arriving { about, into, into_key, file, next: 1, size: new_size, heard: now },
        );
    } else if let Some(arriving) = state.open.get_mut(&id) {
        arriving.next = index + 1;
        arriving.size = new_size;
        arriving.heard = now;
    }

    if !last {
        let into = state.open[&id].into.clone();
        return Ok(Taken::Part(into));
    }

    let arriving = state.open.remove(&id).expect("just inserted or updated");
    state.done.insert(id.clone(), Done { into: arriving.into.clone(), last: index, heard: now });
    Ok(Taken::Whole(Box::new(ReadyToUnpack {
        id,
        file: arriving.file,
        about: arriving.about,
        into: arriving.into,
    })))
}

/// Delete arriving copies nothing was heard of since `before`, and forget
/// finished ones as old.
fn sweep(state: &mut State, before: Instant) {
    let quiet: Vec<String> =
        state.open.iter().filter(|(_, arriving)| arriving.heard < before).map(|(id, _)| id.clone()).collect();
    for id in quiet {
        state.drop_take(&id);
    }
    state.done.retain(|_, done| done.heard >= before);
}

impl Engine {
    /// Take one piece of a project copied from another computer. Answered once
    /// the queue has taken it; with the last piece, unpacking begins before
    /// the piece is answered.
    pub(super) fn project_take(&mut self, reply: Reply, piece: Piece) -> Result<Option<Response>> {
        let (projects_dir, cloning) = if piece.index == 0 {
            (self.projects_dir(), self.clones.values().map(|clone| ready::folder_key(&clone.path)).collect())
        } else {
            (None, Vec::new())
        };
        let paths = self.paths.clone();
        let state = self.takes.state.clone();
        let inbox = self.inbox.clone();
        self.takes.queue(move || {
            let taken = {
                let mut state = state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                take(&paths, &mut state, piece, projects_dir, &cloning, Instant::now())
            };
            let _ = inbox.send(Msg::Then(Box::new(move |engine| match taken {
                Ok(Taken::Part(path)) => engine.answer(reply, Ok(Response::ProjectTake { path })),
                Ok(Taken::Whole(ready)) => {
                    let path = ready.into.clone();
                    engine.start_unpack(*ready);
                    engine.answer(reply, Ok(Response::ProjectTake { path }));
                }
                Err(err) => engine.answer(reply, Err(err)),
            })));
        });
        Ok(None)
    }

    fn start_unpack(&mut self, ready: ReadyToUnpack) {
        let ReadyToUnpack { id, file, about, into } = ready;
        if self.clones.contains_key(&id) {
            return;
        }
        let name = into
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| safe_file_name(&about.name));
        let (scratch, note) = projects::clone_scratch(&self.paths, &into, &name, &id, &octet_core::new_id());
        let stop = Arc::new(AtomicBool::new(false));
        let over = Arc::new(AtomicBool::new(false));
        let inbox = self.inbox.clone();
        let work = {
            let (id, into, stop, over) = (id.clone(), into.clone(), stop.clone(), over.clone());
            move || {
                let said = |text: &str| {
                    let (id, text) = (id.clone(), text.to_string());
                    let _ = inbox.send(Msg::Then(Box::new(move |engine| engine.clone_said(&id, text))));
                };
                let job = Unpacking { file: &file, about: &about, into: &into, scratch: &scratch };
                let unpacked = unpack(&job, &stop, said);
                let _ = std::fs::remove_file(&file);
                over.store(true, Ordering::SeqCst);
                unpacked.map(|()| Cloned::Fresh)
            }
        };
        self.off_loop(work, {
            let id = id.clone();
            move |engine, unpacked| engine.clone_ended(&id, unpacked)
        });
        self.clones.insert(
            id.clone(),
            projects::Clone { address: format!("copy:{id}"), path: into, stop, over, note, github: None },
        );
    }

    /// Drop a copy that is still arriving (state and file).
    pub(super) fn project_take_cancel(&mut self, id: &str) {
        let state = self.takes.state.clone();
        let id = id.to_string();
        self.takes.queue(move || {
            let mut state = state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            state.drop_take(&id);
        });
    }

    /// Ask the queue to delete copies that went quiet. Only looks at the clock
    /// here; a moment when the queue is busy is simply skipped.
    pub(super) fn check_takes(&mut self, now: Instant) {
        let Some(before) = now.checked_sub(self.takes.quiet) else { return };
        let quiet = match self.takes.state.try_lock() {
            Ok(state) => state.quiet_since(before),
            Err(_) => false,
        };
        if quiet {
            let state = self.takes.state.clone();
            self.takes.queue(move || {
                let mut state = state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                sweep(&mut state, before);
            });
        }
    }

    /// Pack the project in `cwd` into one file under `project-send/out/<id>`,
    /// answered at once with the id; progress and the end come as notices.
    pub(super) fn project_pack(&mut self, cwd: PathBuf) -> Result<Response> {
        if !cwd.is_absolute() {
            bail!("{} is not the whole path of a folder.", cwd.display());
        }
        let folder_key = ready::folder_key(&cwd);
        // The same folder asked for again while it is being packed: one pack.
        if let Some((id, _)) =
            self.packs.iter().find(|(_, pack)| pack.done.is_none() && pack.folder_key == folder_key)
        {
            return Ok(Response::ProjectPack { id: id.clone() });
        }
        let raw: String = octet_core::new_id().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let id = format!("pk{raw}");
        let out = self.paths.project_pack_file(&id);
        let work = self.paths.project_send_out_dir().join(format!("{id}.work"));
        let stop = Arc::new(AtomicBool::new(false));
        let over = Arc::new(AtomicBool::new(false));
        let inbox = self.inbox.clone();
        let run = {
            let (id, stop, over) = (id.clone(), stop.clone(), over.clone());
            move || {
                let said = |text: &str| {
                    let (id, text) = (id.clone(), text.to_string());
                    let _ = inbox.send(Msg::Then(Box::new(move |engine| engine.pack_said(&id, text))));
                };
                let job = Packing { folder: &cwd, work: &work, out: &out, most: PROJECT_SEND_MOST };
                let packed = pack(&job, &stop, said);
                over.store(true, Ordering::SeqCst);
                packed
            }
        };
        self.packs.insert(id.clone(), Pack { folder_key, stop, over, done: None });
        self.off_loop(run, {
            let id = id.clone();
            move |engine, packed| engine.pack_ended(&id, packed)
        });
        Ok(Response::ProjectPack { id })
    }

    fn pack_said(&mut self, id: &str, text: String) {
        let Some(pack) = self.packs.get(id) else { return };
        if pack.stop.load(Ordering::SeqCst) {
            return;
        }
        self.broadcast(&Notification::ProjectPackSaid { id: id.to_string(), text });
    }

    fn pack_ended(&mut self, id: &str, packed: Result<ProjectSent>) {
        let Some(pack) = self.packs.get_mut(id) else {
            // Dropped while under way: delete the file to be sure and tell nothing.
            let file = self.paths.project_pack_file(id);
            self.takes.queue(move || {
                let _ = std::fs::remove_file(file);
            });
            return;
        };
        match packed {
            Ok(about) => {
                pack.done = Some(Instant::now());
                self.broadcast(&Notification::ProjectPackDone {
                    id: id.to_string(),
                    about: Some(about),
                    error: None,
                });
            }
            Err(err) => {
                self.packs.remove(id);
                self.broadcast(&Notification::ProjectPackDone {
                    id: id.to_string(),
                    about: None,
                    error: Some(format!("{err:#}")),
                });
            }
        }
    }

    /// Give a pack up or away: stop it if it is under way, or delete its file
    /// if it is finished. Unknown or non-plain ids are ignored.
    pub(super) fn project_pack_drop(&mut self, id: &str) -> Response {
        if !is_plain(id) {
            return Response::Ok;
        }
        if let Some(pack) = self.packs.remove(id) {
            if pack.done.is_none() {
                pack.stop.store(true, Ordering::SeqCst);
            } else {
                let file = self.paths.project_pack_file(id);
                self.takes.queue(move || {
                    let _ = std::fs::remove_file(file);
                });
            }
        }
        Response::Ok
    }

    /// Whether any pack is still under way.
    pub(super) fn packs_under_way(&self) -> bool {
        self.packs.values().any(|pack| pack.done.is_none())
    }

    /// Drop finished packs older than the keep time and delete their files.
    pub(super) fn check_packs(&mut self, now: Instant) {
        let Some(before) = now.checked_sub(self.takes.pack_keep) else { return };
        let expired: Vec<String> = self
            .packs
            .iter()
            .filter(|(_, pack)| pack.done.is_some_and(|at| at < before))
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            self.packs.remove(&id);
            let file = self.paths.project_pack_file(&id);
            self.takes.queue(move || {
                let _ = std::fs::remove_file(file);
            });
        }
    }

    /// The engine is leaving: every pack under way is stopped, and what it
    /// made is removed before the engine goes.
    pub(super) async fn packs_stop(&mut self) {
        for pack in self.packs.values() {
            if pack.done.is_none() {
                pack.stop.store(true, Ordering::SeqCst);
            }
        }
        let deadline = Instant::now() + PACK_STOP_LIMIT;
        while Instant::now() < deadline
            && self.packs.values().any(|pack| pack.done.is_none() && !pack.over.load(Ordering::SeqCst))
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        for (id, pack) in self.packs.drain() {
            if pack.done.is_none() {
                eprintln!("[{}] the pack {id} was stopped because Octet stopped", Utc::now());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> Paths {
        let root = std::env::temp_dir().join(format!("octet-takes-{name}-{}", octet_core::new_id()));
        Paths::at(root)
    }

    fn about(name: &str, size: u64) -> ProjectSent {
        ProjectSent { name: name.into(), git: true, size, ..Default::default() }
    }

    fn piece(
        id: &str,
        index: u32,
        last: bool,
        bytes: &[u8],
        about: Option<ProjectSent>,
        into: Option<PathBuf>,
    ) -> Piece {
        Piece {
            id: id.into(),
            index,
            last,
            data: base64::engine::general_purpose::STANDARD.encode(bytes),
            about,
            into,
        }
    }

    fn incoming_count(paths: &Paths) -> usize {
        std::fs::read_dir(paths.project_send_in_dir()).map(|d| d.count()).unwrap_or(0)
    }

    #[test]
    fn pieces_make_a_file_and_repeating_one_changes_nothing() {
        let paths = scratch("put");
        let projects = paths.root().join("projects");
        let mut state = State::default();
        let now = Instant::now();
        let meta = about("myproj", 11);

        let first = take(
            &paths,
            &mut state,
            piece("c1", 0, false, b"hello ", Some(meta.clone()), None),
            Some(projects.clone()),
            &[],
            now,
        )
        .unwrap();
        assert!(matches!(first, Taken::Part(ref p) if p == &projects.join("myproj")));

        // Repeating piece 0 changes nothing.
        let again0 = take(
            &paths,
            &mut state,
            piece("c1", 0, false, b"XXXXXX", Some(meta.clone()), None),
            Some(projects.clone()),
            &[],
            now,
        )
        .unwrap();
        assert!(matches!(again0, Taken::Part(ref p) if p == &projects.join("myproj")));

        // Last piece completes the file and returns Whole.
        let whole =
            take(&paths, &mut state, piece("c1", 1, true, b"world", None, None), None, &[], now).unwrap();
        let ready = match whole {
            Taken::Whole(ready) => ready,
            Taken::Part(_) => panic!("expected Whole"),
        };
        assert_eq!(ready.into, projects.join("myproj"));
        assert_eq!(std::fs::read(&ready.file).unwrap(), b"hello world");
        assert!(state.open.is_empty());

        // Repeating the last piece or an earlier one answers the same without starting a second unpack.
        let again_last =
            take(&paths, &mut state, piece("c1", 1, true, b"world", None, None), None, &[], now).unwrap();
        assert!(matches!(again_last, Taken::Part(ref p) if p == &projects.join("myproj")));
        let again_prev = take(
            &paths,
            &mut state,
            piece("c1", 0, false, b"hello ", Some(meta.clone()), None),
            Some(projects.clone()),
            &[],
            now,
        )
        .unwrap();
        assert!(matches!(again_prev, Taken::Part(ref p) if p == &projects.join("myproj")));
        // A piece beyond the last is refused.
        let err = take(&paths, &mut state, piece("c1", 2, true, b"more", None, None), None, &[], now)
            .err()
            .expect("refused")
            .to_string();
        assert_eq!(err, "That copy has been received whole already.");

        // Quiet copies are swept with their files; done entries that old are forgotten.
        take(
            &paths,
            &mut state,
            piece("c2", 0, false, b"half", Some(about("other", 10)), None),
            Some(projects.clone()),
            &[],
            now,
        )
        .unwrap();
        assert_eq!(incoming_count(&paths), 2);
        sweep(&mut state, now + Duration::from_secs(1));
        assert!(state.open.is_empty() && state.done.is_empty());
        assert_eq!(incoming_count(&paths), 1); // c1's arrived file is owned by unpack, not open
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn what_cannot_be_taken_is_refused_and_leaves_nothing() {
        let paths = scratch("refuse");
        let projects = paths.root().join("projects");
        let mut state = State::default();
        let now = Instant::now();

        let refused = |state: &mut State, p: Piece, pd: Option<PathBuf>, cl: &[String]| {
            take(&paths, state, p, pd, cl, now).err().expect("refused").to_string()
        };

        // Bad id.
        assert_eq!(
            refused(
                &mut state,
                piece("../x", 0, true, b"a", Some(about("app", 1)), None),
                Some(projects.clone()),
                &[],
            ),
            "A copy needs a name of 1 to 64 letters, digits, - and _."
        );

        // Piece > 0 for an id that is not arriving.
        assert_eq!(
            refused(&mut state, piece("c1", 1, true, b"a", None, None), None, &[]),
            "A piece of the copy did not arrive, so nothing was copied. Send it again from the start."
        );

        // Missing or blank `about`.
        assert_eq!(
            refused(&mut state, piece("c1", 0, true, b"a", None, None), Some(projects.clone()), &[]),
            "The copy did not say what it is, so nothing was taken."
        );
        assert_eq!(
            refused(
                &mut state,
                piece("c1", 0, true, b"a", Some(about("   ", 1)), None),
                Some(projects.clone()),
                &[],
            ),
            "The copy did not say what it is, so nothing was taken."
        );

        // Relative `into`.
        assert_eq!(
            refused(
                &mut state,
                piece("c1", 0, true, b"a", Some(about("app", 1)), Some(PathBuf::from("rel/app"))),
                Some(projects.clone()),
                &[],
            ),
            "rel/app is not the whole path of a folder."
        );

        // No home / projects folder when `into` is omitted.
        assert_eq!(
            refused(&mut state, piece("c1", 0, true, b"a", Some(about("app", 1)), None), None, &[]),
            "Octet could not find the home folder on this computer."
        );

        // Larger than 2 GB by `about.size`.
        assert_eq!(
            refused(
                &mut state,
                piece("c1", 0, true, b"a", Some(about("big", PROJECT_SEND_MOST + 1)), None),
                Some(projects.clone()),
                &[],
            ),
            "big is larger than 2 GB, which is the most that can be copied to this computer."
        );

        // Destination already holds something (`check_place`).
        let full_dir = paths.root().join("occupied");
        std::fs::create_dir_all(&full_dir).unwrap();
        std::fs::write(full_dir.join("keep.txt"), "hi").unwrap();
        assert!(refused(
            &mut state,
            piece("c1", 0, true, b"a", Some(about("occupied", 1)), Some(full_dir.clone())),
            Some(projects.clone()),
            &[],
        )
        .contains("is already there and holds something"));

        // Clone already under way into the same destination.
        let target = projects.join("busy");
        assert_eq!(
            refused(
                &mut state,
                piece("c1", 0, true, b"a", Some(about("busy", 1)), None),
                Some(projects.clone()),
                &[ready::folder_key(&target)],
            ),
            format!("Another project is being put into {} right now.", target.display())
        );

        // Another copy arriving for the same destination.
        take(
            &paths,
            &mut state,
            piece("c-a", 0, false, b"a", Some(about("same", 2)), None),
            Some(projects.clone()),
            &[],
            now,
        )
        .unwrap();
        assert_eq!(
            refused(
                &mut state,
                piece("c-b", 0, false, b"a", Some(about("same", 2)), None),
                Some(projects.clone()),
                &[],
            ),
            format!("Another project is being put into {} right now.", projects.join("same").display())
        );
        // Skipped piece drops the arriving copy and its file.
        assert_eq!(
            refused(&mut state, piece("c-a", 2, true, b"b", None, None), None, &[]),
            "A piece of same did not arrive, so nothing was copied. Send it again from the start."
        );
        assert!(state.open.is_empty());
        assert_eq!(incoming_count(&paths), 0);

        // Oversized piece drops the arriving copy.
        take(
            &paths,
            &mut state,
            piece("c-big", 0, false, b"a", Some(about("app", 10)), None),
            Some(projects.clone()),
            &[],
            now,
        )
        .unwrap();
        let mut huge = piece("c-big", 1, true, b"", None, None);
        huge.data = "A".repeat(ATTACHMENT_PUT_PIECE + 4);
        assert_eq!(
            refused(&mut state, huge, None, &[]),
            "A piece of app was larger than 256 KB, so nothing was copied."
        );
        assert!(state.open.is_empty());
        assert_eq!(incoming_count(&paths), 0);

        // Bad base64 drops the arriving copy.
        take(
            &paths,
            &mut state,
            piece("c-b64", 0, false, b"a", Some(about("app", 10)), None),
            Some(projects.clone()),
            &[],
            now,
        )
        .unwrap();
        let mut odd = piece("c-b64", 1, true, b"", None, None);
        odd.data = "not base64!".into();
        assert_eq!(
            refused(&mut state, odd, None, &[]),
            "A piece of app did not arrive whole, so nothing was copied. Send it again from the start."
        );
        assert!(state.open.is_empty());
        assert_eq!(incoming_count(&paths), 0);

        // Total differs from `about.size` (too short on last, or too long).
        assert_eq!(
            refused(
                &mut state,
                piece("c-short", 0, true, b"ab", Some(about("app", 5)), None),
                Some(projects.clone()),
                &[],
            ),
            "app did not arrive whole, so nothing was copied. Send it again from the start."
        );
        take(
            &paths,
            &mut state,
            piece("c-long", 0, false, b"ab", Some(about("app", 3)), None),
            Some(projects.clone()),
            &[],
            now,
        )
        .unwrap();
        assert_eq!(
            refused(&mut state, piece("c-long", 1, true, b"cd", None, None), None, &[]),
            "app did not arrive whole, so nothing was copied. Send it again from the start."
        );
        assert!(state.open.is_empty());
        assert_eq!(incoming_count(&paths), 0);

        let _ = std::fs::remove_dir_all(paths.root());
    }
}
