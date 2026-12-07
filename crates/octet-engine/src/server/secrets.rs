//! The person's named secrets on this computer (capability `secrets`;
//! `Request::Secrets`, `SecretAdd`, `SecretSet`, `SecretChange`,
//! `SecretRemove`, `SecretUnlock`, `SecretLock`, `SecretPassphrase`,
//! `Notification::Secrets`).
//!
//! The list (name, note, rule, when it changed, which of its two places in
//! the key store is in use) is the setting `secrets`, never with a value. A
//! value is in the key store (`secrets::named_secret`), sealed with the
//! secrets' lock wherever there is one (`octet_accounts::secret_lock`); a
//! lock is required where the store is plain files. The lock is opened with
//! the passphrase the person types at this computer (`SecretUnlock`, never
//! written down) and its data key held **in memory only**, until the engine
//! stops, `SecretLock`, or 12 hours without a use. A value is read only for
//! the engine's own use ([`Engine::secret_for_use`]); no request, answer,
//! notice, event, log line, setting or error text holds one.
//!
//! **A change completes, or leaves everything as it was.** Each value and
//! the lock have two places (`Slot`); a change writes into the places not
//! in use, and only then names them in the setting (one write of the
//! engine's database, which is the moment the change happens). Before
//! anything is written, the places about to be written are noted in the
//! setting as untidy; after the change, so are the places it no longer
//! uses. Untidy places not in use are cleared from the key store right
//! after, and at the next start if the engine stopped first. So a change
//! stopped at any point leaves either the old state or the new one, and
//! nothing of the other behind for long.
//!
//! Changes are done one at a time, in the order they came (`busy`,
//! `waiting`); listing and locking never wait.
//!
//! **The AI's tools** (`Request::SecretTool`, from Octet's tool server):
//! `secret_list` answers the names, notes and rules, and whether the lock is
//! closed. `secret_run` goes in steps on the loop, without waiting there:
//! the thread must be working, may do more than look and not be planning;
//! the command must name at least one secret that exists, never inside
//! single quotes (`secret_use::read`); the guard looks at it as the AI wrote
//! it; the lock must be open; the person is asked as the secrets' rules say
//! (also in Full auto), once for all of a command's secrets; the values are
//! read, the command is rewritten to refer to variables that hold them
//! (`secret_use::rewrite`) and run in the thread's folder behind the walls
//! an API-key thread's command gets, with the values in its environment
//! and nowhere else; and what it printed is cleaned of every value before
//! anything of it leaves the engine (`secret_use::clean`).

use std::collections::VecDeque;

use octet_accounts::secret_lock::{self, DataKey};
use octet_accounts::secrets::{self, Slot};
use octet_accounts::server_key;
use octet_backend::api::command::{self as command_run, End, Printed, Ran};
use octet_backend::api::Cancel;
use octet_core::event::ApprovalDecision;
use octet_core::proto::{SecretInfo, SecretList, SecretLockState, ServerRule, SECRET_NOTE_MAX};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::secret_use::{self, Named, Shell};
use super::*;

/// Where the list is kept (never a value).
const SETTING: &str = "secrets";
/// How long an opened lock is held without a use.
const OPEN_FOR: Duration = Duration::from_secs(12 * 60 * 60);
/// Wrong passphrases in a row before asking stops for a while, and how long
/// (the rule of servers' keys).
const TRIES: u32 = 5;
const TRIES_WAIT: Duration = Duration::from_secs(60);

const NO_SUCH: &str = "There is no such secret.";
const LOCKED: &str = "The secrets are locked. Unlock them first.";
const NEEDS_LOCK: &str =
    "On this computer secrets need a passphrase first: an AI program could otherwise read them \
                          from Octet's own folder.";
const KEEPS_LOCK: &str =
    "On this computer the secrets must keep their passphrase: an AI program could otherwise \
                          read them from Octet's own folder.";
const WAIT_A_MINUTE: &str = "Five wrong passphrases in a row: try again in a minute.";
const OLD_NEEDED: &str = "Type the passphrase the secrets have now, too.";
const NONE_TO_REMOVE: &str = "The secrets have no passphrase to remove.";
const ASK_ONCE_NEEDS_PASSPHRASE: &str =
    "Asking only once per thread needs the secrets' passphrase, typed at the computer itself.";

fn missing(name: &str) -> anyhow::Error {
    anyhow!("The value of {name} is not in this computer's key store. Remove the secret and add it again.")
}

// The AI's tools: what it is told (the contract's sentences).
/// The ids of Octet's own questions about a secret.
const ASK_PREFIX: &str = "octet-secret-";
const NOT_WORKING: &str = "The secret tools work only while this thread's AI is working.";
const READ_ONLY: &str = "This thread may only look, so it cannot use a secret.";
const PLANNING: &str = "This thread is planning, so it cannot use a secret.";
const LOCKED_FOR_AI: &str = "The secrets are locked. The person has to unlock them at this computer first.";
const NONE_NAMED: &str =
    "The command names no secret. Write $secret(name) where the value belongs, or use your own shell.";
const SAID_NO: &str = "The person said no.";
const NO_COMMAND: &str = "Say the command to run: `command`.";

fn no_such_secret(name: &str, names: &[String]) -> String {
    if names.is_empty() {
        return "There are no secrets on this computer yet.".to_string();
    }
    format!("There is no secret called {name}. The secrets here are: {}.", names.join(", "))
}

fn quoted_sentence(name: &str) -> String {
    format!(
        "$secret({name}) stands inside single quotes, where the shell would not fill it in. Use double quotes."
    )
}

/// What a tool says to the AI: its text, and whether it could not be done.
type SecretDone = Box<dyn FnOnce(&mut Engine, String, bool) + Send>;
type SecretThen = Box<dyn FnOnce(&mut Engine, bool) + Send>;
type Values = Vec<(String, Zeroizing<String>)>;

/// What is done with the values read, or why one could not be had.
type ValuesThen = Box<dyn FnOnce(&mut Engine, std::result::Result<Values, String>) + Send>;

/// One of Octet's questions about a secret, not answered yet.
struct Asked {
    thread: String,
    then: SecretThen,
}

/// `secret_run`'s input: the command and its time.
fn run_input(input: &Value) -> std::result::Result<(String, u64), String> {
    let command = input["command"].as_str().filter(|command| !command.trim().is_empty());
    let command = command.ok_or(NO_COMMAND)?.to_string();
    let most = command_run::MAX_TIMEOUT;
    let seconds = match &input["timeout_secs"] {
        Value::Null => command_run::DEFAULT_TIMEOUT,
        value => match value.as_u64() {
            Some(seconds) if (1..=most).contains(&seconds) => seconds,
            _ => return Err(format!("`timeout_secs` is a number of seconds from 1 to {most}.")),
        },
    };
    Ok((command, seconds))
}

/// One output of a command, as the AI is given it: cleaned of every used
/// value, then cut (the start and the end of a long one); whether anything
/// was left out. Where the command printed more than was kept, `more` bytes
/// beyond each cut were kept too, so that a value standing across a cut is
/// whole there: it is cleaned, and the edge where a piece of one might
/// stand is left out (`secret_use::cleaned_start`, `cleaned_end`).
fn shown(printed: &Printed, used: &Values, more: usize) -> (String, bool) {
    let (text, mut cut) = if printed.dropped == 0 {
        let mut whole = printed.head.clone();
        whole.extend_from_slice(&printed.tail);
        let text = secret_use::clean(&String::from_utf8_lossy(&whole), used);
        whole.iter_mut().for_each(|byte| *byte = 0);
        (text, false)
    } else {
        let keep = command_run::KEEP_BYTES;
        let start = secret_use::clean(&String::from_utf8_lossy(&printed.head), used);
        let end = secret_use::clean(&String::from_utf8_lossy(&printed.tail), used);
        let start = secret_use::cleaned_start(&start, more, keep);
        let end = secret_use::cleaned_end(&end, more, keep);
        (format!("{start}\n… (the middle was left out) …\n{end}"), true)
    };
    let capped = command_run::cap_output(&text, command_run::OUTPUT_MAX);
    if capped != text {
        cut = true;
    }
    (capped, cut)
}

/// What a command with secrets came to, as the AI is told it (the JSON a
/// server's command answers), every text of it cleaned; and whether the
/// tool could not be done.
fn ran_said(
    ran: std::io::Result<Ran>,
    used: &Values,
    seconds: u64,
    more: usize,
    unheld: Option<&str>,
) -> (String, bool) {
    let mut ran = match ran {
        Ok(ran) => ran,
        Err(err) => {
            return (secret_use::clean(&format!("The command could not be started: {err}"), used), true)
        }
    };
    let (stdout, out_cut) = shown(&ran.stdout, used, more);
    let (stderr, err_cut) = shown(&ran.stderr, used, more);
    // What it printed as it was is wiped once it was cleaned.
    for printed in [&mut ran.stdout, &mut ran.stderr] {
        printed.head.iter_mut().chain(printed.tail.iter_mut()).for_each(|byte| *byte = 0);
    }
    let cut = out_cut || err_cut;
    let mut notes = Vec::new();
    let (exit_code, timed_out, failed) = match &ran.end {
        End::Exited(code) => (*code, false, false),
        End::TimedOut => {
            notes.push(format!("The command was still running after {seconds} seconds; Octet ended it."));
            (None, true, true)
        }
        End::Stopped => {
            notes.push("The turn was stopped, so Octet ended the command.".to_string());
            (None, false, true)
        }
        End::Lost(why) => {
            notes.push(secret_use::clean(&format!("Octet lost track of the command: {why}."), used));
            (None, false, true)
        }
    };
    if cut {
        notes.push("Only the start and the end of a long output are shown.".to_string());
    }
    if let Some(why) = unheld {
        notes.push(format!("It was not held to this thread's folder: {}", why.trim()));
    }
    let mut said = json!({
        "exit_code": exit_code,
        "stdout": stdout,
        "stderr": stderr,
        "cut": cut,
        "timed_out": timed_out,
    });
    if !notes.is_empty() {
        said["note"] = json!(notes.join(" "));
    }
    (said.to_string(), failed)
}

/// A secret as it is kept: never a value.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct Kept {
    name: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    rule: ServerRule,
    changed: DateTime<Utc>,
    /// Which of its two places in the key store holds its value.
    slot: Slot,
}

/// A place in the key store.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Place {
    Value { name: String, slot: Slot },
    Lock { slot: Slot },
}

/// The setting `secrets`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
struct Stored {
    #[serde(default)]
    secrets: Vec<Kept>,
    /// Where the lock is, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lock: Option<Slot>,
    /// Places that may hold something not in use (see the top of this file).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    untidy: Vec<Place>,
}

impl Stored {
    fn in_use(&self, place: &Place) -> bool {
        match place {
            Place::Value { name, slot } => {
                self.secrets.iter().any(|kept| &kept.name == name && kept.slot == *slot)
            }
            Place::Lock { slot } => self.lock == Some(*slot),
        }
    }

    fn untidy(&mut self, place: Place) {
        if !self.untidy.contains(&place) {
            self.untidy.push(place);
        }
    }

    fn find(&self, name: &str) -> Result<&Kept> {
        self.secrets.iter().find(|kept| kept.name == name).ok_or_else(|| anyhow!(NO_SUCH))
    }

    fn find_mut(&mut self, name: &str) -> Result<&mut Kept> {
        self.secrets.iter_mut().find(|kept| kept.name == name).ok_or_else(|| anyhow!(NO_SUCH))
    }
}

/// The lock held open, and when it was last used.
struct Opened {
    key: DataKey,
    used: Instant,
}

type Waiting = Box<dyn FnOnce(&mut Engine) + Send>;

/// What the engine keeps for the secrets.
#[derive(Default)]
pub(super) struct Secrets {
    stored: Stored,
    /// The connections that asked for the secrets: only they are told.
    asked: HashSet<u64>,
    /// The lock, opened. In memory only.
    open: Option<Opened>,
    /// Wrong passphrases in a row, and until when asking waits.
    wrong: u32,
    wait_until: Option<Instant>,
    /// A change is under way; the others wait their turn.
    busy: bool,
    waiting: VecDeque<Waiting>,
    /// (thread, secret): a yes for a secret of rule "once per thread", for
    /// the value it had then (`changed`). In memory only.
    allowed: HashMap<(String, String), DateTime<Utc>>,
    /// The threads whose person was told the secrets are locked.
    told: HashSet<String>,
    /// Octet's questions about a secret, by id.
    questions: HashMap<String, Asked>,
    /// The commands with secrets running now: (thread, its stop), by run.
    running: HashMap<String, (String, Cancel)>,
}

impl Secrets {
    pub(super) fn load(store: &Store) -> Secrets {
        Secrets { stored: store.setting(SETTING).unwrap_or_default(), ..Default::default() }
    }
}

/// Why a secret's value cannot be had for the engine's own use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NotUsable {
    /// There is no secret of that name.
    NoSuch,
    /// The secrets are locked.
    Locked,
    /// It could not be read (never holds the value).
    Failed(String),
}

fn tidy_note(note: &str) -> Result<String> {
    let note = note.trim();
    if note.contains(['\n', '\r']) {
        bail!("A secret's note is one line.");
    }
    if note.chars().count() > SECRET_NOTE_MAX {
        bail!("A secret's note can be at most {SECRET_NOTE_MAX} characters.");
    }
    Ok(note.to_string())
}

impl Engine {
    // ───────────────────────── the list ─────────────────────────

    fn secrets_listed(&self) -> SecretList {
        let lock = match (self.secrets.stored.lock, &self.secrets.open) {
            (None, _) => SecretLockState::None,
            (Some(_), None) => SecretLockState::Locked,
            (Some(_), Some(_)) => SecretLockState::Open,
        };
        SecretList {
            secrets: self
                .secrets
                .stored
                .secrets
                .iter()
                .map(|kept| SecretInfo {
                    name: kept.name.clone(),
                    note: kept.note.clone(),
                    rule: kept.rule,
                    changed: kept.changed,
                })
                .collect(),
            lock,
            lock_required: secrets::store_is_files(),
        }
    }

    /// The secrets or their lock changed: the connections that asked are told.
    fn secrets_changed(&mut self) {
        let frame = EngineFrame::Notify(Notification::Secrets(self.secrets_listed()));
        let uis = &self.uis;
        self.secrets.asked.retain(|conn| uis.contains_key(conn));
        for conn in &self.secrets.asked {
            if let Some(ui) = self.uis.get(conn) {
                push(&ui.tx, &frame);
            }
        }
    }

    fn secrets_keep(&mut self, stored: Stored) -> Result<()> {
        self.store
            .set_setting(SETTING, &stored)
            .map_err(|err| anyhow!("Octet could not keep that: {err:#}"))?;
        self.secrets.stored = stored;
        Ok(())
    }

    /// `Request::Secrets`.
    pub(super) fn secrets_list(&mut self, reply: Reply) -> Result<Option<Response>> {
        self.secrets.asked.insert(reply.conn);
        Ok(Some(Response::Secrets(self.secrets_listed())))
    }

    // ───────────────────────── one change at a time ─────────────────────────

    /// Run `op` once no other change is under way. An error it returns is
    /// the request's answer; otherwise `op` answers (or a change it started
    /// does).
    fn secrets_when_free(
        &mut self,
        reply: Reply,
        op: impl FnOnce(&mut Engine) -> Result<()> + Send + 'static,
    ) {
        let run = move |engine: &mut Engine| {
            if let Err(err) = op(engine) {
                engine.answer(reply, Err(err));
            }
            engine.secrets_next();
        };
        if self.secrets.busy {
            self.secrets.waiting.push_back(Box::new(run));
        } else {
            run(self);
        }
    }

    fn secrets_next(&mut self) {
        while !self.secrets.busy {
            let Some(next) = self.secrets.waiting.pop_front() else { break };
            next(self);
        }
    }

    fn secrets_free(&mut self) {
        self.secrets.busy = false;
        self.secrets_next();
    }

    /// One change of the key store (see the top of this file): `places` are
    /// noted as untidy, `write` writes them off the loop (in order with all
    /// other key-store work), `commit` makes the new list from what it gave
    /// (noting the places no longer in use as untidy), and once those are
    /// cleared `reply` is answered with the list.
    fn secrets_change<T: Send + 'static>(
        &mut self,
        reply: Reply,
        places: Vec<Place>,
        write: impl FnOnce() -> Result<T> + Send + 'static,
        commit: impl FnOnce(&mut Engine, T) -> Result<Stored> + Send + 'static,
    ) -> Result<()> {
        let mut noted = self.secrets.stored.clone();
        for place in places {
            noted.untidy(place);
        }
        self.secrets_keep(noted)?;
        self.secrets.busy = true;
        self.key_work(write, move |engine, written| {
            let outcome = match written {
                Ok(written) => commit(engine, written).and_then(|stored| engine.secrets_keep(stored)),
                Err(err) => {
                    if err.to_string() == secret_lock::WRONG_PASSPHRASE {
                        engine.secrets_wrong();
                    }
                    Err(err)
                }
            };
            if outcome.is_ok() {
                engine.secrets_changed();
            }
            engine.secrets_tidy(move |engine| {
                let answer = outcome.map(|()| Response::Secrets(engine.secrets_listed()));
                engine.answer(reply, answer);
                engine.secrets_free();
            });
        });
        Ok(())
    }

    /// Clear the untidy places that are not in use, then `then`.
    fn secrets_tidy(&mut self, then: impl FnOnce(&mut Engine) + Send + 'static) {
        let stored = &self.secrets.stored;
        let garbage: Vec<Place> =
            stored.untidy.iter().filter(|place| !stored.in_use(place)).cloned().collect();
        let paths = self.paths.clone();
        self.key_work(
            move || {
                garbage
                    .into_iter()
                    .filter(|place| {
                        let cleared = match place {
                            Place::Value { name, slot } => secrets::clear_named_secret(&paths, name, *slot),
                            Place::Lock { slot } => secrets::clear_secrets_lock(&paths, *slot),
                        };
                        if let Err(err) = &cleared {
                            eprintln!(
                                "[{}] could not clear a secret's old place in the key store: {err:#}",
                                Utc::now()
                            );
                        }
                        cleared.is_err()
                    })
                    .collect::<Vec<Place>>()
            },
            move |engine, failed| {
                let mut stored = engine.secrets.stored.clone();
                // What is in use stays where it is; what could not be
                // cleared is tried again at the next start.
                stored.untidy.retain(|place| failed.contains(place));
                if stored != engine.secrets.stored {
                    if let Err(err) = engine.secrets_keep(stored) {
                        eprintln!("[{}] {err:#}", Utc::now());
                    }
                }
                then(engine);
            },
        );
    }

    /// At the start: what a change the last engine did not finish left in
    /// the key store is cleared.
    pub(super) fn secrets_start(&mut self) {
        if self.secrets.stored.untidy.is_empty() {
            return;
        }
        self.secrets.busy = true;
        self.secrets_tidy(|engine| engine.secrets_free());
    }

    /// The data key a new value is sealed with: `None` without a lock.
    fn secrets_key_for_writing(&mut self) -> Result<Option<DataKey>> {
        match (self.secrets.stored.lock, &mut self.secrets.open) {
            (None, _) if secrets::store_is_files() => bail!(NEEDS_LOCK),
            (None, _) => Ok(None),
            (Some(_), Some(opened)) => {
                opened.used = Instant::now();
                Ok(Some(opened.key.clone()))
            }
            (Some(_), None) => bail!(LOCKED),
        }
    }

    // ───────────────────────── adding and changing ─────────────────────────

    /// `Request::SecretAdd`.
    pub(super) fn secret_add(
        &mut self,
        reply: Reply,
        name: String,
        note: String,
        rule: ServerRule,
        value: String,
    ) -> Result<Option<Response>> {
        let value = Zeroizing::new(value);
        self.secrets_when_free(reply, move |engine| {
            secrets::check_secret_name(&name)?;
            let note = tidy_note(&note)?;
            secrets::check_secret_value(&value)?;
            if engine.secrets.stored.find(&name).is_ok() {
                bail!("There is already a secret called {name}.");
            }
            let key = engine.secrets_key_for_writing()?;
            let slot = Slot::A;
            let (paths, written_as) = (engine.paths.clone(), name.clone());
            engine.secrets_change(
                reply,
                vec![Place::Value { name: name.clone(), slot }],
                move || {
                    let text = match &key {
                        Some(key) => secret_lock::seal(key, &written_as, &value)?,
                        None => secret_lock::plain(&value),
                    };
                    secrets::set_named_secret(&paths, &written_as, slot, &text)
                },
                move |engine, ()| {
                    let mut stored = engine.secrets.stored.clone();
                    if stored.find(&name).is_ok() {
                        bail!("There is already a secret called {name}.");
                    }
                    stored.secrets.push(Kept { name, note, rule, changed: Utc::now(), slot });
                    eprintln!("[{}] a secret was added", Utc::now());
                    Ok(stored)
                },
            )
        });
        Ok(None)
    }

    /// `Request::SecretSet`: the new value goes into the secret's other
    /// place; the old one is cleared once the list names the new.
    pub(super) fn secret_set(
        &mut self,
        reply: Reply,
        name: String,
        value: String,
    ) -> Result<Option<Response>> {
        let value = Zeroizing::new(value);
        self.secrets_when_free(reply, move |engine| {
            let slot = engine.secrets.stored.find(&name)?.slot;
            secrets::check_secret_value(&value)?;
            let key = engine.secrets_key_for_writing()?;
            let (paths, written_as, new) = (engine.paths.clone(), name.clone(), slot.other());
            engine.secrets_change(
                reply,
                vec![Place::Value { name: name.clone(), slot: new }],
                move || {
                    let text = match &key {
                        Some(key) => secret_lock::seal(key, &written_as, &value)?,
                        None => secret_lock::plain(&value),
                    };
                    secrets::set_named_secret(&paths, &written_as, new, &text)
                },
                move |engine, ()| {
                    let mut stored = engine.secrets.stored.clone();
                    let kept = stored.find_mut(&name)?;
                    kept.slot = new;
                    kept.changed = Utc::now();
                    // A replaced value is asked about again.
                    engine.secrets_forget(&name);
                    stored.untidy(Place::Value { name, slot });
                    eprintln!("[{}] a secret's value was replaced", Utc::now());
                    Ok(stored)
                },
            )
        });
        Ok(None)
    }

    /// `Request::SecretChange`.
    pub(super) fn secret_change(
        &mut self,
        reply: Reply,
        name: String,
        note: Option<String>,
        rule: Option<ServerRule>,
    ) -> Result<Option<Response>> {
        self.secrets_when_free(reply, move |engine| {
            let mut stored = engine.secrets.stored.clone();
            let has_lock = stored.lock.is_some();
            let kept = stored.find_mut(&name)?;
            // Loosening a rule where there is a passphrase needs it
            // (`SecretAskOnce`): any program of the person's could send this.
            if has_lock && kept.rule == ServerRule::Ask && rule == Some(ServerRule::Thread) {
                bail!(ASK_ONCE_NEEDS_PASSPHRASE);
            }
            if let Some(note) = note {
                kept.note = tidy_note(&note)?;
            }
            let ruled = rule.is_some_and(|rule| rule != kept.rule);
            if let Some(rule) = rule {
                kept.rule = rule;
            }
            engine.secrets_keep(stored)?;
            // A changed rule is asked about again.
            if ruled {
                engine.secrets_forget(&name);
            }
            engine.secrets_changed();
            let listed = engine.secrets_listed();
            engine.answer(reply, Ok(Response::Secrets(listed)));
            Ok(())
        });
        Ok(None)
    }

    /// `Request::SecretAskOnce`: the secret is asked about once per thread
    /// from now on, which needs the passphrase where the secrets have one.
    /// The passphrase is checked against the lock off the loop and dropped
    /// (and wiped) with the key it opened: the lock stays open or closed as
    /// it was. A wrong one counts toward the wait as `SecretUnlock`'s does.
    pub(super) fn secret_ask_once(
        &mut self,
        reply: Reply,
        name: String,
        passphrase: String,
    ) -> Result<Option<Response>> {
        let passphrase = Zeroizing::new(passphrase);
        self.secrets_when_free(reply, move |engine| {
            let asks_every = engine.secrets.stored.find(&name)?.rule == ServerRule::Ask;
            let Some(slot) = engine.secrets.stored.lock.filter(|_| asks_every) else {
                // No passphrase, or asked once per thread already.
                return engine.secrets_ask_once_done(reply, &name);
            };
            engine.secrets_waits()?;
            engine.secrets.busy = true;
            let paths = engine.paths.clone();
            engine.key_work(
                move || secrets::secrets_lock(&paths, slot),
                move |engine, text| {
                    let text = match text {
                        Ok(Some(text)) => text,
                        Ok(None) => {
                            engine.answer(
                                reply,
                                Err(anyhow!("The secrets' lock is not in this computer's key store.")),
                            );
                            return engine.secrets_free();
                        }
                        Err(err) => {
                            engine.answer(reply, Err(anyhow!("The key store could not be read: {err:#}")));
                            return engine.secrets_free();
                        }
                    };
                    engine.off_loop(
                        // Only whether it opens: the key is dropped here.
                        move || secret_lock::unlock(&text, &passphrase).map(drop),
                        move |engine, checked| {
                            match checked {
                                Ok(()) => {
                                    engine.secrets.wrong = 0;
                                    engine.secrets.wait_until = None;
                                    if let Err(err) = engine.secrets_ask_once_done(reply, &name) {
                                        engine.answer(reply, Err(err));
                                    }
                                }
                                Err(err) => {
                                    if err.to_string() == secret_lock::WRONG_PASSPHRASE {
                                        engine.secrets_wrong();
                                    }
                                    engine.answer(reply, Err(err));
                                }
                            }
                            engine.secrets_free();
                        },
                    );
                },
            );
            Ok(())
        });
        Ok(None)
    }

    /// The rule of `name` becomes "once per thread" (the yeses for it are
    /// forgotten, as at any change of a rule), and the windows are told.
    fn secrets_ask_once_done(&mut self, reply: Reply, name: &str) -> Result<()> {
        let mut stored = self.secrets.stored.clone();
        let kept = stored.find_mut(name)?;
        if kept.rule != ServerRule::Thread {
            kept.rule = ServerRule::Thread;
            self.secrets_keep(stored)?;
            self.secrets_forget(name);
            eprintln!("[{}] a secret is asked about once per thread now", Utc::now());
            self.secrets_changed();
        }
        let listed = self.secrets_listed();
        self.answer(reply, Ok(Response::Secrets(listed)));
        Ok(())
    }

    /// `Request::SecretRemove`: the secret goes from the list, then its
    /// value from the key store.
    pub(super) fn secret_remove(&mut self, reply: Reply, name: String) -> Result<Option<Response>> {
        self.secrets_when_free(reply, move |engine| {
            engine.secrets.stored.find(&name)?;
            engine.secrets_change(
                reply,
                Vec::new(),
                || Ok(()),
                move |engine, ()| {
                    let mut stored = engine.secrets.stored.clone();
                    let slot = stored.find(&name)?.slot;
                    stored.secrets.retain(|kept| kept.name != name);
                    engine.secrets_forget(&name);
                    stored.untidy(Place::Value { name, slot });
                    eprintln!("[{}] a secret was removed", Utc::now());
                    Ok(stored)
                },
            )
        });
        Ok(None)
    }

    // ───────────────────────── the lock ─────────────────────────

    /// `Request::SecretLock`.
    pub(super) fn secret_lock(&mut self) -> Result<Option<Response>> {
        if self.secrets.open.take().is_some() {
            self.secrets_changed();
        }
        Ok(Some(Response::Secrets(self.secrets_listed())))
    }

    fn secrets_wrong(&mut self) {
        self.secrets.wrong += 1;
        if self.secrets.wrong >= TRIES {
            self.secrets.wrong = 0;
            self.secrets.wait_until = Some(Instant::now() + TRIES_WAIT);
        }
    }

    fn secrets_waits(&self) -> Result<()> {
        if self.secrets.wait_until.is_some_and(|until| Instant::now() < until) {
            bail!(WAIT_A_MINUTE);
        }
        Ok(())
    }

    fn secrets_opened(&mut self, key: DataKey) {
        self.secrets.wrong = 0;
        self.secrets.wait_until = None;
        self.secrets.open = Some(Opened { key, used: Instant::now() });
    }

    /// `Request::SecretUnlock`: the lock is read from the key store and
    /// opened off the loop with the passphrase, which is then dropped (and
    /// wiped); it is never written down nor logged.
    pub(super) fn secret_unlock(&mut self, reply: Reply, passphrase: String) -> Result<Option<Response>> {
        let passphrase = Zeroizing::new(passphrase);
        self.secrets_when_free(reply, move |engine| {
            let Some(slot) = engine.secrets.stored.lock else {
                engine.answer(reply, Ok(Response::Secrets(engine.secrets_listed())));
                return Ok(());
            };
            if engine.secrets.open.is_some() {
                engine.answer(reply, Ok(Response::Secrets(engine.secrets_listed())));
                return Ok(());
            }
            engine.secrets_waits()?;
            engine.secrets.busy = true;
            let paths = engine.paths.clone();
            engine.key_work(
                move || secrets::secrets_lock(&paths, slot),
                move |engine, text| {
                    let text = match text {
                        Ok(Some(text)) => text,
                        Ok(None) => {
                            engine.answer(
                                reply,
                                Err(anyhow!("The secrets' lock is not in this computer's key store.")),
                            );
                            return engine.secrets_free();
                        }
                        Err(err) => {
                            engine.answer(reply, Err(anyhow!("The key store could not be read: {err:#}")));
                            return engine.secrets_free();
                        }
                    };
                    engine.off_loop(
                        move || secret_lock::unlock(&text, &passphrase),
                        move |engine, opened| {
                            let answer = match opened {
                                Ok(key) => {
                                    engine.secrets_opened(key);
                                    eprintln!("[{}] the secrets were unlocked", Utc::now());
                                    engine.secrets_changed();
                                    Ok(Response::Secrets(engine.secrets_listed()))
                                }
                                Err(err) => {
                                    if err.to_string() == secret_lock::WRONG_PASSPHRASE {
                                        engine.secrets_wrong();
                                    }
                                    Err(err)
                                }
                            };
                            engine.answer(reply, answer);
                            engine.secrets_free();
                        },
                    );
                },
            );
            Ok(())
        });
        Ok(None)
    }

    /// `Request::SecretPassphrase`: set (every value sealed), change (the
    /// data key wrapped anew), or remove (every value kept without a lock).
    pub(super) fn secret_passphrase(
        &mut self,
        reply: Reply,
        old: Option<String>,
        new: Option<String>,
    ) -> Result<Option<Response>> {
        let (old, new) = (old.map(Zeroizing::new), new.map(Zeroizing::new));
        self.secrets_when_free(reply, move |engine| {
            let lock = engine.secrets.stored.lock;
            let paths = engine.paths.clone();
            let kept: Vec<(String, Slot)> =
                engine.secrets.stored.secrets.iter().map(|kept| (kept.name.clone(), kept.slot)).collect();
            match (lock, old, new) {
                (None, _, None) => bail!(NONE_TO_REMOVE),
                // Set: a new data key; every value sealed into its other place.
                (None, _, Some(new)) => {
                    server_key::check_passphrase(&new)?;
                    let mut places: Vec<Place> = kept
                        .iter()
                        .map(|(name, slot)| Place::Value { name: name.clone(), slot: slot.other() })
                        .collect();
                    places.push(Place::Lock { slot: Slot::A });
                    engine.secrets_change(
                        reply,
                        places,
                        move || -> Result<DataKey> {
                            let key = DataKey::new();
                            let text = secret_lock::lock(&key, &new)?;
                            for (name, slot) in &kept {
                                let was = secrets::named_secret(&paths, name, *slot)?
                                    .ok_or_else(|| missing(name))?;
                                let value = secret_lock::open(None, name, &was)?;
                                let sealed = secret_lock::seal(&key, name, &value)?;
                                secrets::set_named_secret(&paths, name, slot.other(), &sealed)?;
                            }
                            secrets::set_secrets_lock(&paths, Slot::A, &text)?;
                            Ok(key)
                        },
                        move |engine, key| {
                            let mut stored = engine.secrets.stored.clone();
                            stored.lock = Some(Slot::A);
                            for kept in &mut stored.secrets {
                                let was = kept.slot;
                                kept.slot = was.other();
                                stored.untidy.push(Place::Value { name: kept.name.clone(), slot: was });
                            }
                            // Typed just now: the lock is open.
                            engine.secrets_opened(key);
                            eprintln!("[{}] the secrets were given a passphrase", Utc::now());
                            Ok(stored)
                        },
                    )
                }
                (Some(_), None, _) => bail!(OLD_NEEDED),
                // Change: the same data key, wrapped anew in the lock's other place.
                (Some(slot), Some(old), Some(new)) => {
                    server_key::check_passphrase(&new)?;
                    engine.secrets_waits()?;
                    engine.secrets_change(
                        reply,
                        vec![Place::Lock { slot: slot.other() }],
                        move || -> Result<DataKey> {
                            let text = secrets::secrets_lock(&paths, slot)?.ok_or_else(|| {
                                anyhow!("The secrets' lock is not in this computer's key store.")
                            })?;
                            let key = secret_lock::unlock(&text, &old)?;
                            secrets::set_secrets_lock(&paths, slot.other(), &secret_lock::lock(&key, &new)?)?;
                            Ok(key)
                        },
                        move |engine, key| {
                            let mut stored = engine.secrets.stored.clone();
                            stored.lock = Some(slot.other());
                            stored.untidy(Place::Lock { slot });
                            engine.secrets_opened(key);
                            eprintln!("[{}] the secrets' passphrase was changed", Utc::now());
                            Ok(stored)
                        },
                    )
                }
                // Remove: every value kept as it is, in its other place.
                (Some(slot), Some(old), None) => {
                    if secrets::store_is_files() {
                        bail!(KEEPS_LOCK);
                    }
                    engine.secrets_waits()?;
                    let places: Vec<Place> = kept
                        .iter()
                        .map(|(name, slot)| Place::Value { name: name.clone(), slot: slot.other() })
                        .collect();
                    engine.secrets_change(
                        reply,
                        places,
                        move || -> Result<()> {
                            let text = secrets::secrets_lock(&paths, slot)?.ok_or_else(|| {
                                anyhow!("The secrets' lock is not in this computer's key store.")
                            })?;
                            let key = secret_lock::unlock(&text, &old)?;
                            for (name, at) in &kept {
                                let was =
                                    secrets::named_secret(&paths, name, *at)?.ok_or_else(|| missing(name))?;
                                let value = secret_lock::open(Some(&key), name, &was)?;
                                secrets::set_named_secret(
                                    &paths,
                                    name,
                                    at.other(),
                                    &secret_lock::plain(&value),
                                )?;
                            }
                            Ok(())
                        },
                        move |engine, ()| {
                            let mut stored = engine.secrets.stored.clone();
                            stored.lock = None;
                            stored.untidy(Place::Lock { slot });
                            for kept in &mut stored.secrets {
                                let was = kept.slot;
                                kept.slot = was.other();
                                stored.untidy.push(Place::Value { name: kept.name.clone(), slot: was });
                            }
                            engine.secrets.open = None;
                            engine.secrets.wrong = 0;
                            engine.secrets.wait_until = None;
                            eprintln!("[{}] the secrets' passphrase was removed", Utc::now());
                            Ok(stored)
                        },
                    )
                }
            }
        });
        Ok(None)
    }

    /// Each second: a lock held 12 hours without a use is closed; what was
    /// allowed or told in a thread that is archived or gone is forgotten.
    pub(super) fn check_secrets(&mut self, now: Instant) {
        if self.secrets.open.as_ref().is_some_and(|opened| now.duration_since(opened.used) >= OPEN_FOR) {
            self.secrets.open = None;
            eprintln!("[{}] the secrets were locked after 12 hours without a use", Utc::now());
            self.secrets_changed();
        }
        let threads = &self.threads;
        let live = |thread: &String| threads.get(thread).is_some_and(|snapshot| !snapshot.meta.archived);
        self.secrets.allowed.retain(|(thread, _), _| live(thread));
        self.secrets.told.retain(|thread| live(thread));
    }

    /// Every yes for the secret `name` is forgotten: its next use is asked.
    fn secrets_forget(&mut self, name: &str) {
        self.secrets.allowed.retain(|(_, allowed), _| allowed != name);
    }

    // ───────────────────────── the engine's own use ─────────────────────────

    /// The value of a named secret, for the engine's own use only, or why
    /// not; read from the key store off the loop, then `then`. A use keeps
    /// an open lock open for another 12 hours.
    pub(super) fn secret_for_use(
        &mut self,
        name: &str,
        then: impl FnOnce(&mut Engine, std::result::Result<Zeroizing<String>, NotUsable>) + Send + 'static,
    ) {
        let Ok(kept) = self.secrets.stored.find(name) else {
            return then(self, Err(NotUsable::NoSuch));
        };
        let (name, slot) = (kept.name.clone(), kept.slot);
        let key = match (self.secrets.stored.lock, &mut self.secrets.open) {
            (None, _) => None,
            (Some(_), Some(opened)) => {
                opened.used = Instant::now();
                Some(opened.key.clone())
            }
            (Some(_), None) => return then(self, Err(NotUsable::Locked)),
        };
        let paths = self.paths.clone();
        self.key_work(
            move || -> Result<Zeroizing<String>> {
                let text = secrets::named_secret(&paths, &name, slot)?.ok_or_else(|| missing(&name))?;
                secret_lock::open(key.as_ref(), &name, &text)
            },
            move |engine, value| then(engine, value.map_err(|err| NotUsable::Failed(format!("{err:#}")))),
        );
    }

    // ───────────────────────── the AI's tools ─────────────────────────

    /// Whether there is a lock and it is closed.
    fn secrets_locked(&self) -> bool {
        self.secrets.stored.lock.is_some() && self.secrets.open.is_none()
    }

    fn secret_names(&self) -> Vec<String> {
        self.secrets.stored.secrets.iter().map(|kept| kept.name.clone()).collect()
    }

    /// `secret_list`, as the AI is given it: never a value.
    fn secrets_for_ai(&self) -> String {
        let listed: Vec<Value> = self
            .secrets
            .stored
            .secrets
            .iter()
            .map(|kept| {
                let ask = match kept.rule {
                    ServerRule::Ask => "every",
                    ServerRule::Thread => "thread",
                };
                json!({ "name": kept.name, "note": kept.note, "ask": ask })
            })
            .collect();
        json!({ "secrets": listed, "locked": self.secrets_locked() }).to_string()
    }

    /// `Request::SecretTool`: answered once the tool has been done.
    pub(super) fn secret_tool(
        &mut self,
        reply: Reply,
        thread: String,
        tool: String,
        input: Value,
    ) -> Result<Option<Response>> {
        let done: SecretDone = Box::new(move |engine, text, error| {
            engine.answer(reply, Ok(Response::ServerTool { text, error }));
        });
        let snapshot = self.thread(&thread)?;
        let working = snapshot.meta.status.is_busy() || self.turn_started.contains_key(&thread);
        if !working
            || !matches!(self.runners.get(&thread).map(|slot| &slot.phase), Some(Phase::Connected { .. }))
        {
            bail!(NOT_WORKING);
        }
        let meta = snapshot.meta.clone();
        let refused = |engine: &mut Engine, done: SecretDone, text: String| {
            done(engine, text, true);
            Ok(None)
        };
        match tool.as_str() {
            "secret_list" => {
                let listed = self.secrets_for_ai();
                done(self, listed, false);
                return Ok(None);
            }
            "secret_run" => {}
            other => return refused(self, done, format!("Octet has no secret tool called {other}.")),
        }
        if meta.read_only {
            return refused(self, done, READ_ONLY.to_string());
        }
        if meta.permission == PermissionMode::Plan {
            return refused(self, done, PLANNING.to_string());
        }
        let (command, seconds) = match run_input(&input) {
            Ok(read) => read,
            Err(sentence) => return refused(self, done, sentence),
        };
        let found = secret_use::read(&command, Shell::here());
        if found.is_empty() {
            return refused(self, done, NONE_NAMED.to_string());
        }
        let names = secret_use::names(&found);
        if let Some(name) = names.iter().find(|name| self.secrets.stored.find(name).is_err()) {
            let sentence = no_such_secret(name, &self.secret_names());
            return refused(self, done, sentence);
        }
        if let Some(named) = found.iter().find(|named| named.quoted) {
            return refused(self, done, quoted_sentence(&named.name));
        }
        // The guard, on the command as the AI wrote it (as an API-key
        // thread's command gets it).
        let guard = octet_backend::Guard {
            program: proc::current_binary(&self.paths),
            switch: self.paths.guard_off_file(),
        };
        if let Some(refusal) = octet_backend::guard_refusal(Some(&guard), &command, Some(meta.work_dir())) {
            return refused(self, done, refusal);
        }
        if self.secrets_locked() {
            self.secrets_locked_told(&thread);
            return refused(self, done, LOCKED_FOR_AI.to_string());
        }
        self.secret_decide(thread, command, seconds, found, names, done);
        Ok(None)
    }

    /// Tell the person once in the thread that the secrets are locked, and
    /// where they are unlocked.
    fn secrets_locked_told(&mut self, thread: &str) {
        if !self.secrets.told.insert(thread.to_string()) {
            return;
        }
        let text = format!(
            "The AI asked to use a secret, but the secrets are locked. Unlock them on {}: in Settings → \
             Secrets, or with `octet secret unlock` in a terminal.",
            super::project_servers::computer()
        );
        let _ = self.command_runner(thread, RunnerCommand::Say { text }, false);
    }

    /// Ask the person as the secrets' rules say, then go on: without asking
    /// only when every secret of the command is "once per thread" and was
    /// allowed in this thread for the value it has now.
    fn secret_decide(
        &mut self,
        thread: String,
        command: String,
        seconds: u64,
        found: Vec<Named>,
        names: Vec<String>,
        done: SecretDone,
    ) {
        let allowed = names.iter().all(|name| {
            self.secrets.stored.find(name).is_ok_and(|kept| {
                kept.rule == ServerRule::Thread
                    && self.secrets.allowed.get(&(thread.clone(), name.clone())) == Some(&kept.changed)
            })
        });
        if allowed {
            return self.secret_go(thread, command, seconds, found, names, done);
        }
        let summary = secret_use::summary(&names);
        let detail = Value::String(command.clone());
        let of = thread.clone();
        let then: SecretThen = Box::new(move |engine, yes| {
            if !yes {
                return done(engine, SAID_NO.to_string(), true);
            }
            // Any yes is one yes: each secret's rule says how long it holds.
            for name in &names {
                let Ok(kept) = engine.secrets.stored.find(name) else {
                    let sentence = no_such_secret(name, &engine.secret_names());
                    return done(engine, sentence, true);
                };
                if kept.rule == ServerRule::Thread {
                    let changed = kept.changed;
                    engine.secrets.allowed.insert((thread.clone(), name.clone()), changed);
                }
            }
            engine.secret_go(thread, command, seconds, found, names, done);
        });
        let id = format!("{ASK_PREFIX}{}", octet_core::new_id());
        self.secrets.questions.insert(id.clone(), Asked { thread: of.clone(), then });
        let ask = RunnerCommand::Ask { id: id.clone(), tool: "secret_run".to_string(), summary, detail };
        if self.command_runner(&of, ask, false).is_err() {
            self.secret_answered(&of, &id, ApprovalDecision::Deny);
        }
    }

    /// Whether an answer is to one of Octet's questions about a secret.
    pub(super) fn is_secret_question(id: &str) -> bool {
        id.starts_with(ASK_PREFIX)
    }

    /// The person answered a question about a secret (`RunnerMessage::Answered`),
    /// or it was answered no because its runner went.
    pub(super) fn secret_answered(&mut self, thread: &str, id: &str, decision: ApprovalDecision) {
        let Some(asked) = self.secrets.questions.remove(id) else { return };
        if asked.thread != thread {
            self.secrets.questions.insert(id.to_string(), asked);
            return;
        }
        (asked.then)(self, decision != ApprovalDecision::Deny);
    }

    /// The thread's turn is over (or was stopped): its commands with
    /// secrets are ended, everything they started with them.
    pub(super) fn secrets_stop(&mut self, thread: &str) {
        for (of, cancel) in self.secrets.running.values() {
            if of == thread {
                cancel.cancel();
            }
        }
    }

    /// The thread's runner went: nobody can answer its questions any more,
    /// and its commands are ended.
    pub(super) fn secrets_runner_gone(&mut self, thread: &str) {
        let mut open: Vec<String> = self
            .secrets
            .questions
            .iter()
            .filter(|(_, asked)| asked.thread == thread)
            .map(|(id, _)| id.clone())
            .collect();
        open.sort();
        for id in open {
            self.secret_answered(thread, &id, ApprovalDecision::Deny);
        }
        self.secrets_stop(thread);
    }

    /// The person said yes (or did before): the values are read, one after
    /// the other, then the command runs.
    fn secret_go(
        &mut self,
        thread: String,
        command: String,
        seconds: u64,
        found: Vec<Named>,
        names: Vec<String>,
        done: SecretDone,
    ) {
        let Some(cwd) = self.threads.get(&thread).map(|snapshot| snapshot.meta.work_dir().to_path_buf())
        else {
            return done(self, NOT_WORKING.to_string(), true);
        };
        self.secret_values(
            thread.clone(),
            names.into(),
            Vec::new(),
            Box::new(move |engine, values| match values {
                Err(sentence) => done(engine, sentence, true),
                Ok(values) => engine.secret_run(thread, cwd, command, seconds, found, values, done),
            }),
        );
    }

    /// Read the values of `left` into `got`, then `then` (or why one could
    /// not be had).
    fn secret_values(
        &mut self,
        thread: String,
        mut left: VecDeque<String>,
        mut got: Values,
        then: ValuesThen,
    ) {
        let Some(name) = left.pop_front() else { return then(self, Ok(got)) };
        let asked = name.clone();
        self.secret_for_use(&asked, move |engine, value| match value {
            Ok(value) => {
                got.push((name, value));
                engine.secret_values(thread, left, got, then);
            }
            Err(NotUsable::Locked) => {
                engine.secrets_locked_told(&thread);
                then(engine, Err(LOCKED_FOR_AI.to_string()));
            }
            Err(NotUsable::NoSuch) => {
                let sentence = no_such_secret(&name, &engine.secret_names());
                then(engine, Err(sentence));
            }
            Err(NotUsable::Failed(why)) => {
                then(engine, Err(format!("Octet could not read the secret {name}: {why}")));
            }
        });
    }

    /// Run the command, rewritten to refer to the values' variables, in the
    /// thread's folder behind walls, with the values in its environment
    /// only; what it printed is cleaned off the loop, before anything of it
    /// comes back here.
    #[allow(clippy::too_many_arguments)]
    fn secret_run(
        &mut self,
        thread: String,
        cwd: PathBuf,
        command: String,
        seconds: u64,
        found: Vec<Named>,
        values: Values,
        done: SecretDone,
    ) {
        let rewritten = secret_use::rewrite(&command, &found, Shell::here());
        let launcher = proc::current_binary(&self.paths);
        let scratch = self.paths.root().join("sandbox").join(&thread);
        let cancel = Cancel::default();
        let run = octet_core::new_id();
        self.secrets.running.insert(run.clone(), (thread, cancel.clone()));
        eprintln!("[{}] the AI ran a command with secrets", Utc::now());
        let inbox = self.inbox.clone();
        tokio::spawn(async move {
            let walled = cwd.clone();
            let built = tokio::task::spawn_blocking(move || {
                octet_backend::Confine::build(launcher, scratch, &walled, octet_workspace::git_dir)
            })
            .await
            .unwrap_or_else(|err| Err(err.to_string()));
            let (held, unheld) = match built {
                Ok(confine) => (Some(confine.held(&cwd, false)), None),
                Err(why) => (None, Some(why)),
            };
            let more =
                values.iter().map(|(_, value)| secret_use::longest_form(value.len())).max().unwrap_or(0);
            let variables: Vec<String> = values.iter().map(|(name, _)| secret_use::variable(name)).collect();
            let env: Vec<(&str, &str)> = variables
                .iter()
                .zip(&values)
                .map(|(variable, (_, value))| (variable.as_str(), value.as_str()))
                .collect();
            let ran = command_run::run_apart(
                &cwd,
                &rewritten,
                seconds,
                &cancel,
                held.as_ref(),
                &env,
                command_run::KEEP_BYTES + more,
            )
            .await;
            drop(env);
            let (text, error) = ran_said(ran, &values, seconds, more, unheld.as_deref());
            drop(values);
            let _ = inbox.send(Msg::Then(Box::new(move |engine| {
                engine.secrets.running.remove(&run);
                done(engine, text, error);
            })));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Inbox = mpsc::UnboundedReceiver<Msg>;

    fn engine_at(home: &Path) -> (Engine, Inbox) {
        let paths = Paths::at(home.to_path_buf());
        paths.ensure().unwrap();
        let (inbox, rx) = mpsc::unbounded_channel();
        (Engine::load(paths, inbox).unwrap(), rx)
    }

    fn scratch_home() -> PathBuf {
        std::env::temp_dir().join(format!("octet-secrets-{}", octet_core::new_id()))
    }

    /// Carry on with work done off the loop until `done` says so.
    async fn settle_until(engine: &mut Engine, rx: &mut Inbox, done: impl Fn(&Engine) -> bool) {
        while !done(engine) {
            match tokio::time::timeout(Duration::from_secs(60), rx.recv()).await {
                Ok(Some(Msg::Then(then))) => then(engine),
                Ok(Some(_)) => panic!("something else came back"),
                _ => panic!("no work came back"),
            }
        }
    }

    /// A window that sees what the engine says to it.
    fn window(engine: &mut Engine, conn: u64) -> mpsc::UnboundedReceiver<String> {
        let (tx, rx) = mpsc::unbounded_channel();
        engine.uis.insert(conn, Ui { tx, subscriptions: HashSet::new(), background: false });
        rx
    }

    fn reply(id: u64) -> Reply {
        Reply { conn: 1, id, token: 0 }
    }

    /// The answer to request `id`, once it came: `Ok(list)` or `Err(text)`.
    fn answered(
        seen: &mut mpsc::UnboundedReceiver<String>,
        id: u64,
    ) -> Option<std::result::Result<SecretList, String>> {
        while let Ok(line) = seen.try_recv() {
            let frame: serde_json::Value = serde_json::from_str(&line).unwrap();
            if frame["response"]["id"] != id {
                continue;
            }
            if let Some(err) = frame["response"]["err"].as_str() {
                return Some(Err(err.to_string()));
            }
            return Some(Ok(serde_json::from_value(frame["response"]["ok"]["secrets"].clone()).unwrap()));
        }
        None
    }

    async fn ask(
        engine: &mut Engine,
        rx: &mut Inbox,
        seen: &mut mpsc::UnboundedReceiver<String>,
        id: u64,
        request: Request,
    ) -> std::result::Result<SecretList, String> {
        engine.dispatch(reply(id), request);
        let mut found = answered(seen, id);
        while found.is_none() {
            match tokio::time::timeout(Duration::from_secs(60), rx.recv()).await {
                Ok(Some(Msg::Then(then))) => then(engine),
                _ => panic!("no answer to {id}"),
            }
            found = answered(seen, id);
        }
        found.unwrap()
    }

    async fn for_use(
        engine: &mut Engine,
        rx: &mut Inbox,
        name: &str,
    ) -> std::result::Result<String, NotUsable> {
        let got = Arc::new(std::sync::Mutex::new(None));
        let put = got.clone();
        engine.secret_for_use(name, move |_, value| {
            *put.lock().unwrap() = Some(value.map(|value| value.to_string()));
        });
        settle_until(engine, rx, |_| got.lock().unwrap().is_some()).await;
        let value = got.lock().unwrap().take().unwrap();
        value
    }

    fn passphrase(text: &str) -> octet_core::proto::Passphrase {
        octet_core::proto::Passphrase(text.to_string())
    }

    /// The value for the engine's own use: there under the files store
    /// (the fence) once a lock is set and open; "locked" when closed;
    /// "no such" for a name not kept; a use keeps the lock open longer.
    #[tokio::test]
    async fn the_engines_own_use_reads_a_value_only_while_the_lock_is_open() {
        assert!(secrets::store_is_files(), "the fence: the store is files");
        let home = scratch_home();
        let (mut engine, mut rx) = engine_at(&home);
        let mut seen = window(&mut engine, 1);
        let value = "not-a-real-secret-for-the-engine\nsecond line";
        let add = || Request::SecretAdd {
            name: "api-token".into(),
            note: "the staging API".into(),
            rule: ServerRule::Thread,
            value: octet_core::proto::SecretValue(value.into()),
        };
        // No lock yet, and the store is files: refused, nothing kept.
        let refused = ask(&mut engine, &mut rx, &mut seen, 1, add()).await.unwrap_err();
        assert_eq!(refused, NEEDS_LOCK);
        assert_eq!(for_use(&mut engine, &mut rx, "api-token").await, Err(NotUsable::NoSuch));
        let set = Request::SecretPassphrase { old: None, new: Some(passphrase("not-a-real-passphrase")) };
        let listed = ask(&mut engine, &mut rx, &mut seen, 2, set).await.unwrap();
        assert_eq!((listed.lock, listed.lock_required), (SecretLockState::Open, true));
        let listed = ask(&mut engine, &mut rx, &mut seen, 3, add()).await.unwrap();
        assert_eq!(listed.secrets.len(), 1);
        assert_eq!(for_use(&mut engine, &mut rx, "api-token").await.unwrap(), value);
        assert_eq!(for_use(&mut engine, &mut rx, "other").await, Err(NotUsable::NoSuch));

        // A use counts: an open lock last used 11 hours ago and used now stays.
        engine.secrets.open.as_mut().unwrap().used = Instant::now() - Duration::from_secs(11 * 3600);
        for_use(&mut engine, &mut rx, "api-token").await.unwrap();
        engine.check_secrets(Instant::now() + Duration::from_secs(2 * 3600));
        assert!(engine.secrets.open.is_some(), "a use keeps it open");
        // 12 hours without one closes it.
        engine.check_secrets(Instant::now() + OPEN_FOR);
        assert!(engine.secrets.open.is_none());
        assert_eq!(for_use(&mut engine, &mut rx, "api-token").await, Err(NotUsable::Locked));

        // Opened again; locked by hand.
        let unlock = |text: &str| Request::SecretUnlock { passphrase: passphrase(text) };
        let listed = ask(&mut engine, &mut rx, &mut seen, 4, unlock("not-a-real-passphrase")).await.unwrap();
        assert_eq!(listed.lock, SecretLockState::Open);
        assert_eq!(for_use(&mut engine, &mut rx, "api-token").await.unwrap(), value);
        let listed = ask(&mut engine, &mut rx, &mut seen, 5, Request::SecretLock {}).await.unwrap();
        assert_eq!(listed.lock, SecretLockState::Locked);
        assert_eq!(for_use(&mut engine, &mut rx, "api-token").await, Err(NotUsable::Locked));
        let _ = std::fs::remove_dir_all(&home);
    }

    /// Five wrong passphrases make asking wait a minute; once the minute
    /// has passed, the right one opens.
    #[tokio::test]
    async fn five_wrong_passphrases_wait_a_minute_then_the_right_one_opens() {
        let home = scratch_home();
        let (mut engine, mut rx) = engine_at(&home);
        let mut seen = window(&mut engine, 1);
        let set = Request::SecretPassphrase { old: None, new: Some(passphrase("not-a-real-passphrase")) };
        ask(&mut engine, &mut rx, &mut seen, 1, set).await.unwrap();
        ask(&mut engine, &mut rx, &mut seen, 2, Request::SecretLock {}).await.unwrap();
        let unlock = |text: &str| Request::SecretUnlock { passphrase: passphrase(text) };
        for id in 10..15 {
            let refused =
                ask(&mut engine, &mut rx, &mut seen, id, unlock("not-the-passphrase")).await.unwrap_err();
            assert_eq!(refused, secret_lock::WRONG_PASSPHRASE);
        }
        let waited =
            ask(&mut engine, &mut rx, &mut seen, 20, unlock("not-a-real-passphrase")).await.unwrap_err();
        assert_eq!(waited, WAIT_A_MINUTE);
        // The minute is over.
        engine.secrets.wait_until = Some(Instant::now() - Duration::from_secs(1));
        let listed = ask(&mut engine, &mut rx, &mut seen, 21, unlock("not-a-real-passphrase")).await.unwrap();
        assert_eq!(listed.lock, SecretLockState::Open);
        assert_eq!(engine.secrets.wrong, 0);
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A change stopped half-way: the places it was about to write are
    /// noted first, so the next start clears them and the old state stands.
    #[tokio::test]
    async fn what_a_change_stopped_half_way_wrote_is_cleared_at_the_next_start() {
        let home = scratch_home();
        let (mut engine, mut rx) = engine_at(&home);
        let mut seen = window(&mut engine, 1);
        let set = Request::SecretPassphrase { old: None, new: Some(passphrase("not-a-real-passphrase")) };
        ask(&mut engine, &mut rx, &mut seen, 1, set).await.unwrap();
        let add = Request::SecretAdd {
            name: "kept".into(),
            note: String::new(),
            rule: ServerRule::Ask,
            value: octet_core::proto::SecretValue("not-a-real-secret-kept".into()),
        };
        ask(&mut engine, &mut rx, &mut seen, 2, add).await.unwrap();
        let before = engine.secrets.stored.clone();
        assert!(before.untidy.is_empty(), "{before:?}");
        // As a replacing of the value that wrote its new place and stopped
        // before the list named it.
        let mut noted = before.clone();
        noted.untidy(Place::Value { name: "kept".into(), slot: Slot::B });
        engine.secrets_keep(noted).unwrap();
        let key = engine.secrets.open.as_ref().unwrap().key.clone();
        let half = secret_lock::seal(&key, "kept", "not-a-real-secret-half").unwrap();
        secrets::set_named_secret(&engine.paths, "kept", Slot::B, &half).unwrap();
        drop(engine);

        let (mut engine, mut rx) = engine_at(&home);
        assert_eq!(engine.secrets.stored.untidy.len(), 1);
        engine.secrets_start();
        settle_until(&mut engine, &mut rx, |engine| !engine.secrets.busy).await;
        assert_eq!(engine.secrets.stored, before);
        assert_eq!(secrets::named_secret(&engine.paths, "kept", Slot::B).unwrap(), None);
        // The old value stands, and opens after an unlock.
        assert!(engine.secrets.open.is_none(), "a new engine starts locked");
        let mut seen = window(&mut engine, 1);
        let unlock = Request::SecretUnlock { passphrase: passphrase("not-a-real-passphrase") };
        ask(&mut engine, &mut rx, &mut seen, 3, unlock).await.unwrap();
        assert_eq!(for_use(&mut engine, &mut rx, "kept").await.unwrap(), "not-a-real-secret-kept");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_note_is_one_line() {
        assert_eq!(tidy_note("  the staging API ").unwrap(), "the staging API");
        assert!(tidy_note("two\nlines").is_err());
        assert!(tidy_note(&"x".repeat(SECRET_NOTE_MAX + 1)).is_err());
    }
}
