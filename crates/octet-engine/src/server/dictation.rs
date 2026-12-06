//! Dictation for a window that cannot turn speech into text itself: the
//! phone app. The phone records; its recording comes here through Connect,
//! in pieces (`Request::DictationPut`), and this computer writes it down
//! (`Request::DictationWrite`) with its own speech helper (`octet
//! __transcribe`, the same as the Windows app's) or with a service on the
//! internet and the key of one of this computer's API-key accounts.
//!
//! The rules (`octet_speech`'s, for a phone):
//!
//! - **The recording is held in memory only**, here beside the engine's
//!   loop: the loop hands each piece on at once to a queue of its own and
//!   keeps nothing of it. It never goes to the disk, a log, the event log or
//!   the mirror.
//! - **It is dropped** when it was handed to the helper or the service and
//!   answered, whatever the answer; when it was given up
//!   (`Request::DictationStop`); and after two minutes in which nothing was
//!   heard of it.
//! - **The text goes back as the answer to that one request** and is kept
//!   nowhere.
//! - **A key is read for the one request, on this computer, after the
//!   account was found to be one the service may be given**
//!   (`octet_speech::cloud::usable`), and never leaves this computer.
//! - This computer's own app never comes this way: its own dictation keeps
//!   to the app and the helper.
//!
//! Nothing here writes anything of a recording, a text or a key into a
//! sentence or a log line.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};

use base64::Engine as _;
use octet_core::attachments::is_plain;
use octet_core::proto::{DictationPlace, ATTACHMENT_PUT_PIECE};
use octet_speech::client::{Helper, Request as Recording, Stopper, STOPPED};
use octet_speech::{cloud, models, recording};

use super::*;

/// How long a recording may go quiet before it is dropped.
const QUIET: Duration = Duration::from_secs(120);
/// Tests say a shorter time.
const QUIET_SECS: &str = "OCTET_DICTATION_QUIET_SECS";
/// The most recordings in memory at once: those whose pieces are still
/// coming and those being written down, together. A new one beyond that is
/// refused; one already held takes its pieces as before.
const MOST_HELD: usize = 4;

const NO_NAME: &str = "A recording needs a name of 1 to 64 letters, digits, - and _.";
const PIECE_TOO_LARGE: &str =
    "A piece of the recording was larger than 256 KB, so the recording was not taken. Record it again.";
const PIECE_MISSING: &str =
    "A piece of the recording did not arrive, so the recording was not taken. Record it again.";
const TOO_MANY: &str =
    "This computer is taking several recordings at once already. Wait a moment, then try again.";
const GONE: &str = "That recording is not here any more. Record it again.";
const NO_MODEL: &str =
    "There is no speech model on this computer yet. Download one in Octet on this computer, under Settings → Voice.";

/// A recording whose pieces are coming in.
struct Held {
    /// The sound so far: signed 16-bit samples, low byte first.
    bytes: Vec<u8>,
    /// The number of the piece that comes next.
    next: u32,
    heard: Instant,
}

#[derive(Default)]
struct State {
    held: HashMap<String, Held>,
    /// Taken out of `held`, and being written down now.
    writing: HashSet<String>,
    /// Given up, and when: a piece or a "write it down" for it gets `Stopped.`.
    given_up: HashMap<String, Instant>,
    /// Written down and answered, and when: a piece sent again is nothing.
    done: HashMap<String, Instant>,
    /// The recording the speech helper is writing down right now.
    on_helper: Option<String>,
}

impl State {
    fn quiet_since(&self, before: Instant) -> bool {
        self.held.values().any(|held| held.heard < before)
            || self.given_up.values().any(|at| *at < before)
            || self.done.values().any(|at| *at < before)
    }
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Take one piece of a recording.
fn put(state: &mut State, id: &str, index: u32, data: &str, now: Instant) -> Result<(), String> {
    if !is_plain(id) {
        return Err(NO_NAME.into());
    }
    if state.given_up.contains_key(id) {
        state.held.remove(id);
        return Err(STOPPED.into());
    }
    // Sent again after it was taken whole (a connection that was lost).
    if state.writing.contains(id) || state.done.contains_key(id) {
        return Ok(());
    }
    if data.len() > ATTACHMENT_PUT_PIECE {
        state.held.remove(id);
        return Err(PIECE_TOO_LARGE.into());
    }
    let next = state.held.get(id).map_or(0, |held| held.next);
    if index < next {
        // Taken already: sent again after a connection was lost.
        if let Some(held) = state.held.get_mut(id) {
            held.heard = now;
        }
        return Ok(());
    }
    if index > next {
        state.held.remove(id);
        return Err(PIECE_MISSING.into());
    }
    if !state.held.contains_key(id) && state.held.len() + state.writing.len() >= MOST_HELD {
        return Err(TOO_MANY.into());
    }
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data.trim()) else {
        state.held.remove(id);
        return Err(recording::NOT_WHOLE.into());
    };
    let size = state.held.get(id).map_or(0, |held| held.bytes.len()) + bytes.len();
    if size as u64 > recording::MOST_BYTES {
        state.held.remove(id);
        return Err(recording::TOO_LONG.into());
    }
    let held =
        state.held.entry(id.to_string()).or_insert_with(|| Held { bytes: Vec::new(), next: 0, heard: now });
    held.bytes.extend_from_slice(&bytes);
    held.next = index + 1;
    held.heard = now;
    Ok(())
}

/// Drop the recordings nothing was heard of since `before`, and forget the
/// old ones that were given up or answered.
fn sweep(state: &mut State, before: Instant) {
    state.held.retain(|_, held| held.heard >= before);
    state.given_up.retain(|_, at| *at >= before);
    state.done.retain(|_, at| *at >= before);
}

/// Take a recording out to write it down: from here on it is this
/// request's, and nothing else holds it.
fn take(state: &mut State, id: &str) -> Result<Vec<u8>, String> {
    if state.given_up.contains_key(id) {
        state.held.remove(id);
        return Err(STOPPED.into());
    }
    let held = state.held.remove(id).ok_or_else(|| GONE.to_string())?;
    state.writing.insert(id.to_string());
    Ok(held.bytes)
}

/// The recording was written down (or not): what the window is answered.
fn finished(
    state: &mut State,
    id: &str,
    answer: Result<String, String>,
    now: Instant,
) -> Result<String, String> {
    state.writing.remove(id);
    state.done.insert(id.to_string(), now);
    if state.given_up.contains_key(id) {
        return Err(STOPPED.into());
    }
    answer
}

/// Give a recording up. Answers whether the speech helper is writing it
/// down right now (and is to be stopped).
fn give_up(state: &mut State, id: &str, now: Instant) -> bool {
    state.held.remove(id);
    if !state.done.contains_key(id) {
        state.given_up.insert(id.to_string(), now);
    }
    state.on_helper.as_deref() == Some(id)
}

/// What a "write it down" needs off the loop.
struct Job {
    id: String,
    place: DictationPlace,
    language: Option<String>,
    words: Vec<String>,
    paths: Paths,
    accounts: Vec<Account>,
    state: Arc<Mutex<State>>,
    helper: Arc<Mutex<Helper>>,
}

/// Write a recording down. Runs on a thread of its own: it may take as long
/// as the helper or the service does.
fn write(job: Job) -> Result<String, String> {
    let Job { id, place, language, words, paths, accounts, state, helper } = job;
    let bytes = take(&mut lock(&state), &id)?;
    let answer = (|| {
        let samples = recording::samples(&bytes)?;
        drop(bytes);
        match place {
            DictationPlace::Computer { model } => {
                let model = match model.as_deref().map(str::trim).filter(|model| !model.is_empty()) {
                    Some(id) => models::known(id)?,
                    None => models::all()
                        .iter()
                        .find(|model| models::downloaded(&paths, model))
                        .ok_or_else(|| NO_MODEL.to_string())?,
                };
                if samples.is_empty() {
                    return Ok(String::new());
                }
                let mut helper = lock(&helper);
                // (Marked once the helper is this one's: giving it up from
                // here on stops the helper; before, it is not started.)
                {
                    let mut state = lock(&state);
                    if state.given_up.contains_key(&id) {
                        return Err(STOPPED.to_string());
                    }
                    state.on_helper = Some(id.clone());
                }
                let asked = Recording {
                    model: &model.id,
                    language: language.as_deref(),
                    words: &words,
                    samples: &samples,
                };
                let answer = helper.transcribe(&asked, Helper::limit_for(samples.len()));
                lock(&state).on_helper = None;
                answer
            }
            DictationPlace::Service { provider, account, model } => {
                let service = cloud::service(&provider)?;
                // Which account may be given to the service is settled
                // before any key is read.
                cloud::usable(&accounts, &account, service)?;
                if samples.is_empty() {
                    return Ok(String::new());
                }
                let key = octet_accounts::secrets::api_key(&paths, &account)
                    .ok_or_else(|| cloud::NO_KEY.to_string())?;
                let ask = cloud::Ask {
                    key: &key,
                    model: model.as_deref(),
                    language: language.as_deref(),
                    words: &words,
                    samples: &samples,
                };
                cloud::transcribe(service, cloud::stand_in().as_deref(), &ask)
            }
        }
    })();
    let mut now = lock(&state);
    finished(&mut now, &id, answer, Instant::now())
}

/// The speech helper's program: the `octet` this engine is. (A build for
/// development takes a stand-in from `OCTET_TRANSCRIBE_BIN`, for the tests;
/// a release build never reads it.)
fn helper_program(paths: &Paths) -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(program) = std::env::var_os("OCTET_TRANSCRIBE_BIN").filter(|program| !program.is_empty()) {
        return PathBuf::from(program);
    }
    proc::current_binary(paths)
}

/// What the engine keeps for dictation.
pub(super) struct Dictation {
    state: Arc<Mutex<State>>,
    /// Takes the pieces, in the order they arrived, off the loop.
    jobs: mpsc::UnboundedSender<Box<dyn FnOnce() + Send>>,
    helper: Arc<Mutex<Helper>>,
    /// Stops the helper without waiting for the lock above.
    stopper: Stopper,
    quiet: Duration,
    /// The windows waiting for a recording to be written down, by its id
    /// (the same request sent again after a connection was lost waits too).
    waiting: HashMap<String, Vec<Reply>>,
}

impl Dictation {
    pub fn start(paths: &Paths) -> Self {
        let (jobs, mut queued) = mpsc::unbounded_channel::<Box<dyn FnOnce() + Send>>();
        tokio::spawn(async move {
            while let Some(job) = queued.recv().await {
                // (A job that panics is that job's end, not the queue's.)
                let _ = tokio::task::spawn_blocking(job).await;
            }
        });
        let quiet = std::env::var(QUIET_SECS)
            .ok()
            .and_then(|secs| secs.parse::<u64>().ok())
            .map(Duration::from_secs)
            .unwrap_or(QUIET);
        let helper = Helper::new(helper_program(paths), Some(paths.root().to_path_buf()));
        let stopper = helper.stopper();
        Self {
            state: Arc::default(),
            jobs,
            helper: Arc::new(Mutex::new(helper)),
            stopper,
            quiet,
            waiting: HashMap::new(),
        }
    }

    fn queue(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }
}

fn refused(sentence: String) -> anyhow::Error {
    anyhow!(sentence)
}

impl Engine {
    /// Take one piece of a recording. Answered once the queue has taken it.
    pub(super) fn dictation_put(
        &mut self,
        reply: Reply,
        id: String,
        index: u32,
        data: String,
    ) -> Result<Option<Response>> {
        let state = self.dictation.state.clone();
        let inbox = self.inbox.clone();
        self.dictation.queue(move || {
            let taken = put(&mut lock(&state), &id, index, &data, Instant::now());
            drop(data);
            let answer = taken.map(|()| Response::Ok).map_err(refused);
            let _ = inbox.send(Msg::Then(Box::new(move |engine| engine.answer(reply, answer))));
        });
        Ok(None)
    }

    /// Write a recording down, off the loop; answered with the text.
    pub(super) fn dictation_write(
        &mut self,
        reply: Reply,
        id: String,
        place: DictationPlace,
        language: Option<String>,
        words: Vec<String>,
    ) -> Result<Option<Response>> {
        if !is_plain(&id) {
            bail!(NO_NAME);
        }
        // Asked again while it is written down: answered with the rest.
        if let Some(waiting) = self.dictation.waiting.get_mut(&id) {
            waiting.push(reply);
            return Ok(None);
        }
        self.dictation.waiting.insert(id.clone(), vec![reply]);
        let job = Job {
            id: id.clone(),
            place,
            language,
            words,
            paths: self.paths.clone(),
            accounts: self.accounts.clone(),
            state: self.dictation.state.clone(),
            helper: self.dictation.helper.clone(),
        };
        let inbox = self.inbox.clone();
        // Through the queue, so that the pieces sent before are taken first;
        // then on a thread of its own, so that the queue goes on meanwhile.
        self.dictation.queue(move || {
            std::thread::spawn(move || {
                let answer = write(job);
                let _ = inbox.send(Msg::Then(Box::new(move |engine| engine.dictation_written(&id, answer))));
            });
        });
        Ok(None)
    }

    fn dictation_written(&mut self, id: &str, answer: Result<String, String>) {
        for reply in self.dictation.waiting.remove(id).unwrap_or_default() {
            let result = answer.clone().map(|text| Response::Text { text }).map_err(refused);
            self.answer(reply, result);
        }
    }

    /// Give a recording up; the helper is stopped when it is writing it.
    pub(super) fn dictation_stop(&mut self, reply: Reply, id: String) -> Result<Option<Response>> {
        if !is_plain(&id) {
            bail!(NO_NAME);
        }
        let state = self.dictation.state.clone();
        let stopper = self.dictation.stopper.clone();
        self.later(
            reply,
            move || {
                if give_up(&mut lock(&state), &id, Instant::now()) {
                    stopper.stop();
                }
                Ok(())
            },
            |_, done| done.map(|()| Response::Ok),
        );
        Ok(None)
    }

    /// The speech models Octet knows, and which are on this computer.
    pub(super) fn speech_models(&mut self, reply: Reply) -> Result<Option<Response>> {
        let paths = self.paths.clone();
        self.later(reply, move || Ok(models::listed(&paths)), |_, list| list.map(Response::SpeechModels));
        Ok(None)
    }

    /// OpenRouter's public list of speech models (no key is sent).
    pub(super) fn cloud_speech_models(&mut self, reply: Reply) -> Result<Option<Response>> {
        self.later(
            reply,
            || cloud::models(cloud::stand_in().as_deref()).map_err(refused),
            |_, list| list.map(Response::CloudSpeechModels),
        );
        Ok(None)
    }

    /// Ask the queue to drop recordings that went quiet. Only looks at the
    /// clock here; a moment when the state is busy is simply skipped.
    pub(super) fn check_dictations(&mut self, now: Instant) {
        let Some(before) = now.checked_sub(self.dictation.quiet) else { return };
        let quiet = match self.dictation.state.try_lock() {
            Ok(state) => state.quiet_since(before),
            Err(_) => false,
        };
        if quiet {
            let state = self.dictation.state.clone();
            self.dictation.queue(move || sweep(&mut lock(&state), before));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packed(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    #[test]
    fn pieces_add_up_and_a_piece_sent_again_is_nothing() {
        let mut state = State::default();
        let now = Instant::now();
        assert_eq!(put(&mut state, "r1", 0, &packed(&[1, 0, 2, 0]), now), Ok(()));
        // The first piece again (a connection was lost): nothing changes.
        assert_eq!(put(&mut state, "r1", 0, &packed(&[9, 9, 9, 9]), now), Ok(()));
        assert_eq!(put(&mut state, "r1", 1, &packed(&[3, 0]), now), Ok(()));
        assert_eq!(state.held["r1"].bytes, [1, 0, 2, 0, 3, 0]);
        assert_eq!(state.held["r1"].next, 2);

        let bytes = take(&mut state, "r1").unwrap();
        assert_eq!(recording::samples(&bytes).unwrap(), [1, 2, 3]);
        assert!(state.held.is_empty() && state.writing.contains("r1"));
        // A piece sent again while it is written down, or after: nothing.
        assert_eq!(put(&mut state, "r1", 1, &packed(&[3, 0]), now), Ok(()));
        assert_eq!(finished(&mut state, "r1", Ok("hello".into()), now), Ok("hello".into()));
        assert_eq!(put(&mut state, "r1", 0, &packed(&[1, 0]), now), Ok(()));
        assert!(state.held.is_empty() && state.writing.is_empty(), "nothing is held again");
        // Asked to write it down again: it is gone.
        assert_eq!(take(&mut state, "r1"), Err(GONE.to_string()));
    }

    #[test]
    fn what_cannot_be_taken_is_refused_and_nothing_is_held() {
        let mut state = State::default();
        let now = Instant::now();
        assert_eq!(put(&mut state, "../x", 0, "", now), Err(NO_NAME.into()));
        assert_eq!(put(&mut state, "", 0, "", now), Err(NO_NAME.into()));
        assert_eq!(put(&mut state, &"a".repeat(65), 0, "", now), Err(NO_NAME.into()));
        // A piece that did not arrive.
        assert_eq!(put(&mut state, "r1", 1, &packed(&[1, 0]), now), Err(PIECE_MISSING.into()));
        put(&mut state, "r1", 0, &packed(&[1, 0]), now).unwrap();
        assert_eq!(put(&mut state, "r1", 2, &packed(&[1, 0]), now), Err(PIECE_MISSING.into()));
        assert!(state.held.is_empty(), "what came of it is dropped");
        // Not base64.
        put(&mut state, "r1", 0, &packed(&[1, 0]), now).unwrap();
        assert_eq!(put(&mut state, "r1", 1, "not base64!", now), Err(recording::NOT_WHOLE.into()));
        assert!(state.held.is_empty());
        // A piece larger than a piece may be.
        let big = "A".repeat(ATTACHMENT_PUT_PIECE + 4);
        assert_eq!(put(&mut state, "r1", 0, &big, now), Err(PIECE_TOO_LARGE.into()));
        assert!(state.held.is_empty());
    }

    #[test]
    fn more_than_ten_minutes_of_sound_is_refused() {
        let mut state = State::default();
        let now = Instant::now();
        // Whole pieces of the largest size, up to just under the limit.
        let piece_bytes = ATTACHMENT_PUT_PIECE / 4 * 3;
        let piece = packed(&vec![0u8; piece_bytes]);
        let whole = (recording::MOST_BYTES as usize) / piece_bytes;
        for index in 0..whole {
            put(&mut state, "long", index as u32, &piece, now).unwrap();
        }
        let have = state.held["long"].bytes.len();
        assert!(have as u64 <= recording::MOST_BYTES);
        // What is left fits exactly; one sample more does not.
        let left = recording::MOST_BYTES as usize - have;
        assert_eq!(put(&mut state, "long", whole as u32, &packed(&vec![0u8; left]), now), Ok(()));
        assert_eq!(
            put(&mut state, "long", whole as u32 + 1, &packed(&[0, 0]), now),
            Err(recording::TOO_LONG.into())
        );
        assert!(state.held.is_empty(), "the whole recording is dropped");
    }

    #[test]
    fn only_a_few_recordings_are_held_at_once() {
        let mut state = State::default();
        let now = Instant::now();
        for index in 0..MOST_HELD {
            put(&mut state, &format!("r{index}"), 0, &packed(&[0, 0]), now).unwrap();
        }
        assert_eq!(put(&mut state, "more", 0, &packed(&[0, 0]), now), Err(TOO_MANY.into()));
        // The ones held go on.
        assert_eq!(put(&mut state, "r0", 1, &packed(&[0, 0]), now), Ok(()));
        // Taken out to be written down, they are still in memory: no room yet,
        // also when all of them wait for the helper.
        for index in 0..MOST_HELD {
            take(&mut state, &format!("r{index}")).unwrap();
        }
        assert!(state.held.is_empty());
        assert_eq!(put(&mut state, "more", 0, &packed(&[0, 0]), now), Err(TOO_MANY.into()));
        // Room once one was answered.
        assert_eq!(finished(&mut state, "r0", Ok(String::new()), now), Ok(String::new()));
        assert_eq!(put(&mut state, "more", 0, &packed(&[0, 0]), now), Ok(()));
        assert_eq!(put(&mut state, "more-again", 0, &packed(&[0, 0]), now), Err(TOO_MANY.into()));
    }

    #[test]
    fn a_recording_nobody_finished_is_dropped_after_its_time() {
        let mut state = State::default();
        let start = Instant::now();
        put(&mut state, "quiet", 0, &packed(&[1, 0]), start).unwrap();
        put(&mut state, "busy", 0, &packed(&[1, 0]), start).unwrap();
        let later = start + QUIET;
        put(&mut state, "busy", 1, &packed(&[2, 0]), later).unwrap();
        give_up(&mut state, "old", start);
        finished(&mut state, "answered", Ok(String::new()), start).unwrap();

        // Two minutes on from the first piece: the quiet one is gone, the
        // one still heard of stays.
        let before = (later + Duration::from_secs(1)).checked_sub(QUIET).unwrap();
        assert!(state.quiet_since(before));
        sweep(&mut state, before);
        assert!(!state.held.contains_key("quiet"));
        assert_eq!(state.held["busy"].bytes, [1, 0, 2, 0]);
        assert!(state.given_up.is_empty() && state.done.is_empty());
        assert!(!state.quiet_since(before));
        // Asked for later, it is not here any more.
        assert_eq!(take(&mut state, "quiet"), Err(GONE.to_string()));
        assert_eq!(QUIET, Duration::from_secs(120));
    }

    #[test]
    fn a_recording_given_up_is_dropped_and_answers_stopped() {
        let mut state = State::default();
        let now = Instant::now();
        // Given up while its pieces came: dropped, and the rest refused.
        put(&mut state, "r1", 0, &packed(&[1, 0]), now).unwrap();
        assert!(!give_up(&mut state, "r1", now), "the helper is not writing it");
        assert!(state.held.is_empty());
        assert_eq!(put(&mut state, "r1", 1, &packed(&[1, 0]), now), Err(STOPPED.into()));
        assert_eq!(take(&mut state, "r1"), Err(STOPPED.into()));

        // Given up while it is written down: the helper is to be stopped,
        // and whatever comes back is not handed on.
        put(&mut state, "r2", 0, &packed(&[1, 0]), now).unwrap();
        take(&mut state, "r2").unwrap();
        state.on_helper = Some("r2".into());
        assert!(give_up(&mut state, "r2", now));
        assert_eq!(finished(&mut state, "r2", Ok("the text".into()), now), Err(STOPPED.into()));
        assert_eq!(finished(&mut state, "r2", Err("No.".into()), now), Err(STOPPED.into()));
        // Another one on the helper is not stopped for it.
        state.on_helper = Some("other".into());
        assert!(!give_up(&mut state, "r3", now));

        // Given up after it was answered: nothing more to do.
        put(&mut state, "r4", 0, &packed(&[1, 0]), now).unwrap();
        take(&mut state, "r4").unwrap();
        finished(&mut state, "r4", Ok("done".into()), now).unwrap();
        state.on_helper = None;
        assert!(!give_up(&mut state, "r4", now));
        assert!(!state.given_up.contains_key("r4"));
    }

    #[test]
    fn a_wrong_account_is_refused_before_any_key_is_read() {
        let paths = Paths::at(std::env::temp_dir().join(format!("octet-dictation-{}", octet_core::new_id())));
        let state: Arc<Mutex<State>> = Arc::default();
        let job = |id: &str, provider: &str, account: &str| {
            put(&mut lock(&state), id, 0, &packed(&[1, 0]), Instant::now()).unwrap();
            Job {
                id: id.into(),
                place: DictationPlace::Service {
                    provider: provider.into(),
                    account: account.into(),
                    model: None,
                },
                language: None,
                words: Vec::new(),
                paths: paths.clone(),
                // No accounts at all: whatever is asked for is not one.
                accounts: Vec::new(),
                state: state.clone(),
                helper: Arc::new(Mutex::new(Helper::new(PathBuf::from("no-such-program"), None))),
            }
        };
        assert_eq!(
            write(job("w1", "openai", "acct-api-a")),
            Err("That account cannot be used for dictation with OpenAI. Choose another in Settings → Voice."
                .into())
        );
        assert_eq!(
            write(job("w2", "azure", "acct-api-a")),
            Err("Octet does not know a speech service called \"azure\".".into())
        );
        // Either way the recording is gone.
        assert!(lock(&state).held.is_empty() && lock(&state).writing.is_empty());
        assert!(!paths.root().exists(), "nothing was written for it");
    }
}
