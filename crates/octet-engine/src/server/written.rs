//! Names and texts written by a small model of the thread's own account
//! (the switch `written-names`).
//!
//! A new thread is named after the first line of its first message at
//! once, as always. Once its first answer has come, the smallest model of
//! the account the thread is on may write a better name from what was said
//! (`title_auto` says the name is still Octet's). On request it also
//! suggests a commit message or a pull request's title and text from what
//! the thread changed (`Request::Propose`): only ever shown to be edited,
//! never used unseen.
//!
//! Everything here runs off the engine's loop, through
//! `octet_backend::one_answer`, never through a runner: these runs are not
//! in the usage totals, and a slow or failed one changes nothing.

use octet_backend::one_answer::{self, OneAccount};
use octet_core::proto::{DiffView, Proposal};

use super::*;

/// The longest a one-off run may take. A debug build takes another from
/// `OCTET_WRITTEN_WAIT_MS`, so the tests need not wait that long.
fn wait() -> Duration {
    wait_or(Duration::from_secs(20))
}

/// The longest a dictation cleanup run may take (10 s; overridable via
/// `OCTET_WRITTEN_WAIT_MS` in debug builds).
fn cleanup_wait() -> Duration {
    wait_or(Duration::from_secs(10))
}

fn wait_or(default: Duration) -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("OCTET_WRITTEN_WAIT_MS").ok().and_then(|ms| ms.parse().ok()) {
        return Duration::from_millis(ms);
    }
    default
}

/// Maximum characters of dictated text accepted for grammar/spelling cleanup.
const CLEANUP_MAX_CHARS: usize = 8_000;
/// Maximum custom words included in a dictation cleanup prompt.
const CLEANUP_WORDS_MAX: usize = 200;
/// Maximum characters per custom word in a dictation cleanup prompt.
const CLEANUP_WORD_CHARS: usize = 60;

/// The longest a written thread name may be.
const TITLE_MOST: usize = 50;
/// How much of the first message and of the first answer a name is written from.
const MESSAGE_SHOWN: usize = 2000;
const ANSWER_SHOWN: usize = 1500;
/// How much of the diff a suggestion is written from (the diff the Changes
/// pane shows, cut at a line).
const DIFF_SHOWN: usize = 6000;
/// The most changed files named, and commits read, for a suggestion.
const FILES_NAMED: usize = 100;
const COMMITS_READ: usize = 30;
/// A commit message's first line, and its other lines.
const LINE_MOST: usize = 72;
const BODY_LINES: usize = 5;
/// The most a pull request's text may be.
const PR_BODY_MOST: usize = 1200;

#[derive(Default)]
pub(super) struct Written {
    /// Threads that were just named after their first message: once their
    /// first answer has come, a small model may write the name. Tried once.
    to_name: HashSet<String>,
}

/// Who is asked: the thread's own account, and its smallest model.
struct Asker {
    account: Account,
    model: String,
    /// The program is counted as in use while the asker lives (its update
    /// waits).
    _using: super::provider_updates::Using,
}

impl Engine {
    /// The thread was just named after the first line of its first message.
    /// Sub-agents and automations' threads have names of their own, and
    /// are never named again.
    pub(super) fn named_from_first_line(&mut self, thread: &str) {
        let Some(snapshot) = self.threads.get(thread) else { return };
        if snapshot.meta.parent.is_none() && snapshot.meta.automation.is_none() {
            self.written.to_name.insert(thread.to_string());
        }
    }

    /// The thread was deleted: it is not named any more.
    pub(super) fn written_forget(&mut self, thread: &str) {
        self.written.to_name.remove(thread);
    }

    /// Set a thread's name: the person's own (which ends Octet's naming of
    /// it for good), or one Octet wrote (which stays Octet's). Either way
    /// every window hears of it as of any change to the thread.
    pub(super) fn retitle(&mut self, thread: &str, title: &str, by_person: bool) -> Result<()> {
        let snapshot = self.thread_mut(thread)?;
        snapshot.meta.title = title.to_string();
        if by_person {
            snapshot.meta.title_auto = false;
            self.written.to_name.remove(thread);
        }
        self.saved(thread);
        Ok(())
    }

    /// A turn of the thread ended: when it is the first answer of a thread
    /// named after its first line, a small model may write a better name.
    pub(super) fn name_after_first_answer(&mut self, thread: &str, stop: StopReason) {
        // A turn that failed or was stopped has no answer to go by: the
        // next one that comes is still the first.
        if stop != StopReason::Completed || !self.written.to_name.remove(thread) {
            return;
        }
        let Some(meta) = self.threads.get(thread).map(|snapshot| snapshot.meta.clone()) else { return };
        if !meta.title_auto {
            return;
        }
        let Some(asker) = self.asker(&meta) else { return };
        let first_line = meta.title.clone();
        let events_file = self.paths.events_file(thread);
        let thread = thread.to_string();
        let paths = self.paths.clone();
        let inbox = self.inbox.clone();
        tokio::spawn(async move {
            let said = tokio::task::spawn_blocking(move || first_exchange(&events_file)).await.ok().flatten();
            let Some((message, answer)) = said else { return };
            let question = title_question(&message, &answer);
            let written =
                ask(&paths, asker, &question, TITLE_MOST, false).await.and_then(|text| as_title(&text));
            let Some(title) = written else { return };
            let _ = inbox.send(Msg::Then(Box::new(move |engine: &mut Engine| {
                // Only over the name Octet gave it, never over the person's.
                let still_octets = engine
                    .threads
                    .get(&thread)
                    .is_some_and(|snapshot| snapshot.meta.title_auto && snapshot.meta.title == first_line);
                if still_octets {
                    let _ = engine.retitle(&thread, &title, false);
                }
            })));
        });
    }

    /// `Request::Propose`: a suggestion from what the thread changed,
    /// answered once it is written (an empty title when there is none).
    pub(super) fn propose(&mut self, reply: Reply, thread: &str, what: Proposal) -> Result<Option<Response>> {
        let meta = self.thread(thread)?.meta.clone();
        let none = || Response::Proposed { title: String::new(), body: String::new() };
        let Some(asker) = self.asker(&meta) else { return Ok(Some(none())) };
        let commits = if what == Proposal::PullRequest { COMMITS_READ } else { 0 };
        let Ok(changes) = self.changes_job(thread, commits) else {
            return Ok(Some(none()));
        };
        let title = meta.title.clone();
        self.off_loop(changes, move |engine, changes| {
            // Nothing to go by (not a repository, nothing changed): no suggestion.
            let Ok((diff, commits)) = changes else { return engine.answer(reply, Ok(none())) };
            if diff.files.is_empty() && commits.is_empty() {
                return engine.answer(reply, Ok(none()));
            }
            let question = match what {
                Proposal::Commit => commit_question(&title, &diff),
                Proposal::PullRequest => pull_request_question(&title, &diff, &commits),
            };
            let (paths, inbox) = (engine.paths.clone(), engine.inbox.clone());
            tokio::spawn(async move {
                let written = ask(&paths, asker, &question, 2000, true).await;
                let (title, body) = written.map(|text| shaped(&text, what)).unwrap_or_default();
                let _ = inbox.send(Msg::Then(Box::new(move |engine: &mut Engine| {
                    engine.answer(reply, Ok(Response::Proposed { title, body }));
                })));
            });
        });
        Ok(None)
    }

    /// `Request::DictationCleanup`: clean up punctuation, capitalization and
    /// technical terms in dictated text off the engine's loop using a small
    /// model, falling back to the original text on any error, timeout or
    /// hallucinated expansion. Never logs the text.
    pub(super) fn dictation_cleanup(
        &mut self,
        reply: Reply,
        text: String,
        thread: Option<String>,
        words: Vec<String>,
    ) -> Result<Option<Response>> {
        if text.trim().is_empty() || text.chars().count() > CLEANUP_MAX_CHARS {
            return Ok(Some(Response::Text { text }));
        }
        let Some(asker) = self.cleanup_asker(thread.as_deref()) else {
            return Ok(Some(Response::Text { text }));
        };
        let question = cleanup_question(&text, &words);
        let most = text.len().saturating_mul(2).saturating_add(200);
        let (paths, inbox) = (self.paths.clone(), self.inbox.clone());
        tokio::spawn(async move {
            let written = ask_with_limit(&paths, asker, &question, most, true, cleanup_wait()).await;
            let cleaned = accept_cleanup(&text, written);
            let _ = inbox.send(Msg::Then(Box::new(move |engine: &mut Engine| {
                engine.answer(reply, Ok(Response::Text { text: cleaned }));
            })));
        });
        Ok(None)
    }

    /// An account and its smallest model, if usable for a one-off run right now.
    fn account_asker(&self, account: &Account, now: DateTime<Utc>) -> Option<Asker> {
        if !account.is_available(now)
            || account.signed_out
            || !one_answer::can_ask(&account.provider)
            || self.held_by_update(&account.provider)
        {
            return None;
        }
        let catalog = self.provider_catalog(&account.provider);
        let ids: Vec<&str> = catalog.models.iter().map(|model| model.id.as_str()).collect();
        let model = one_answer::smallest_model(&account.provider, &ids)?;
        Some(Asker { account: account.clone(), model, _using: self.using(&account.provider) })
    }

    /// The small-model asker for `Request::DictationCleanup`: independent of
    /// `settings.written_names`, preferring the thread's own account, then an
    /// account on the default target's provider, then any usable account.
    fn cleanup_asker(&self, thread: Option<&str>) -> Option<Asker> {
        let now = Utc::now();
        if let Some(id) =
            thread.and_then(|tid| self.threads.get(tid)).and_then(|snapshot| snapshot.meta.account.as_deref())
        {
            if let Some(account) = self.accounts.iter().find(|account| account.id == id) {
                if let Some(asker) = self.account_asker(account, now) {
                    return Some(asker);
                }
            }
        }
        let preferred = self.default_target().provider;
        if let Some(asker) = self
            .accounts
            .iter()
            .filter(|account| account.provider == preferred)
            .find_map(|account| self.account_asker(account, now))
        {
            return Some(asker);
        }
        self.accounts.iter().find_map(|account| self.account_asker(account, now))
    }

    /// The account the thread is on and its smallest model, when the switch
    /// is on and that account can be asked at all. Never another account
    /// (no surprise spending), never the thread's own large model.
    fn asker(&self, meta: &ThreadMeta) -> Option<Asker> {
        if !self.settings.written_names {
            return None;
        }
        let account = self.accounts.iter().find(|account| Some(&account.id) == meta.account.as_ref())?;
        // (Not while its program is being updated.)
        if !one_answer::can_ask(&account.provider) || self.held_by_update(&account.provider) {
            return None;
        }
        let catalog = self.provider_catalog(&account.provider);
        let ids: Vec<&str> = catalog.models.iter().map(|model| model.id.as_str()).collect();
        let model = one_answer::smallest_model(&account.provider, &ids)?;
        Some(Asker { account: account.clone(), model, _using: self.using(&account.provider) })
    }
}

/// Ask the account's small model, in a folder of its own that is removed
/// afterwards. The key of an API-key account is read here, off the loop,
/// and goes no further than the request.
async fn ask(paths: &Paths, asker: Asker, question: &str, most: usize, keep_lines: bool) -> Option<String> {
    ask_with_limit(paths, asker, question, most, keep_lines, wait()).await
}

async fn ask_with_limit(
    paths: &Paths,
    asker: Asker,
    question: &str,
    most: usize,
    keep_lines: bool,
    limit: Duration,
) -> Option<String> {
    let scratch = paths.one_answer_dir().join(octet_core::new_id());
    tokio::fs::create_dir_all(&scratch).await.ok()?;
    let api = match asker.account.kind {
        AccountKind::ApiKey => {
            let (paths, id) = (paths.clone(), asker.account.id.clone());
            let key = tokio::task::spawn_blocking(move || octet_accounts::secrets::api_key(&paths, &id))
                .await
                .ok()
                .flatten();
            Some(octet_backend::ApiAccess {
                key: key.unwrap_or_default(),
                base_url: asker.account.base_url.clone(),
            })
        }
        AccountKind::Subscription => None,
    };
    let account = OneAccount {
        provider: asker.account.provider.clone(),
        profile_dir: asker.account.profile_dir.clone(),
        api,
        scratch: scratch.clone(),
    };
    let answer = one_answer::one_answer(&account, &asker.model, question, most, keep_lines, limit).await;
    // A program that was just ended may hold its folder a moment longer.
    for _ in 0..10 {
        if tokio::fs::remove_dir_all(&scratch).await.is_ok() || !scratch.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    answer
}

/// The first message of the person's in a thread's log and the answer to
/// it (the text the AI said in that turn), each cut to what is shown.
fn first_exchange(events_file: &Path) -> Option<(String, String)> {
    let events = eventlog::read(events_file, 0).ok()?;
    let mut message = None;
    let mut answer = String::new();
    for event in events {
        match event.kind {
            EventKind::UserMessage { text, by_octet: false, .. } if message.is_none() => message = Some(text),
            EventKind::AssistantMessage { text } if message.is_some() => {
                if !answer.is_empty() {
                    answer.push('\n');
                }
                answer.push_str(&text);
            }
            EventKind::TurnCompleted { .. } if message.is_some() => break,
            _ => {}
        }
    }
    let message = message?;
    Some((first_chars(&message, MESSAGE_SHOWN), first_chars(&answer, ANSWER_SHOWN)))
}

fn first_chars(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

/// A text between two marks, so that what it says is read as material.
fn quoted(text: &str) -> String {
    format!("<<<\n{}\n>>>", text.trim())
}

fn cleanup_question(text: &str, words: &[String]) -> String {
    let mut terms: Vec<String> = Vec::new();
    for raw in words {
        let word: String = raw.trim().chars().take(CLEANUP_WORD_CHARS).collect::<String>().trim_end().into();
        if !word.is_empty() && !terms.contains(&word) {
            terms.push(word);
            if terms.len() >= CLEANUP_WORDS_MAX {
                break;
            }
        }
    }
    let glossary = if terms.is_empty() {
        String::new()
    } else {
        format!(
            "\n\nPreferred technical terms and custom words (use these spellings when phonetically close):\n{}",
            terms.join(", ")
        )
    };
    format!(
        "Clean up this speech-to-text transcript. Fix ONLY punctuation, capitalization, sentence boundaries, \
         and obvious speech-to-text misspellings. Preserve the exact meaning, wording, code identifiers, and \
         language. Do not rephrase, summarize, expand, or answer the text. Output ONLY the cleaned text with \
         no quotes, preamble, or explanation.{glossary}\n\nDictated text:\n{}",
        quoted(text)
    )
}

/// Sanity-check a small model's dictation cleanup answer: empty or expanded
/// beyond twice the original length falls back to the original text unchanged.
fn accept_cleanup(original: &str, candidate: Option<String>) -> String {
    let Some(candidate) = candidate else {
        return original.to_string();
    };
    let trimmed = candidate.trim();
    let orig_chars = original.trim().chars().count();
    if trimmed.is_empty() || trimmed.chars().count() > orig_chars.saturating_mul(2) {
        return original.to_string();
    }
    trimmed.to_string()
}

fn title_question(message: &str, answer: &str) -> String {
    format!(
        "Write a short name for this conversation between a person and an AI coding assistant. \
         At most {TITLE_MOST} characters, in the language of the person's message, with no quotes \
         and no full stop at the end. Answer with the name only.\n\n\
         The person's first message:\n{}\n\nThe start of the AI's answer:\n{}",
        quoted(message),
        quoted(answer)
    )
}

/// The changed files and the diff, cut at a line.
fn changes_text(diff: &DiffView) -> String {
    let mut files: Vec<String> =
        diff.files.iter().take(FILES_NAMED).map(|file| format!("{} ({})", file.path, file.status)).collect();
    if diff.files.len() > FILES_NAMED {
        files.push(format!("and {} more", diff.files.len() - FILES_NAMED));
    }
    let mut patch = String::new();
    for line in diff.patch.lines() {
        if patch.chars().count() + line.chars().count() + 1 > DIFF_SHOWN {
            patch.push_str("[the rest of the changes is left out]\n");
            break;
        }
        patch.push_str(line);
        patch.push('\n');
    }
    format!("The changed files:\n{}\n\nThe changes:\n{}", quoted(&files.join("\n")), quoted(&patch))
}

fn commit_question(title: &str, diff: &DiffView) -> String {
    format!(
        "Write a git commit message for these changes. The first line says what the change does in at \
         most {LINE_MOST} characters, with no full stop at the end. If more needs saying, add an empty \
         line and at most {BODY_LINES} short lines. Write it in the language of the thread's name. \
         Answer with the message only.\n\n\
         The thread's name: {}\n\n{}",
        title.trim(),
        changes_text(diff)
    )
}

fn pull_request_question(title: &str, diff: &DiffView, commits: &[String]) -> String {
    let commits = if commits.is_empty() { "(none yet)".to_string() } else { commits.join("\n---\n") };
    format!(
        "Write the title and the description of a pull request for these changes. On the first line the \
         title, at most {LINE_MOST} characters, with no full stop at the end; then an empty line; then a \
         description of a few sentences saying what changed and why. Write it in the language of the \
         thread's name. Answer with the title and the description only.\n\n\
         The thread's name: {}\n\nThe messages of its commits:\n{}\n\n{}",
        title.trim(),
        quoted(&commits),
        changes_text(diff)
    )
}

/// A written name made fit to be a thread's: one line, no full stop.
fn as_title(text: &str) -> Option<String> {
    let title = one_answer::clean(text, TITLE_MOST, false)?;
    let title = without_full_stop(&title);
    (!title.is_empty()).then_some(title)
}

fn without_full_stop(line: &str) -> String {
    match line.strip_suffix('.') {
        Some(rest) if !rest.ends_with('.') => rest.trim_end().to_string(),
        _ => line.to_string(),
    }
}

/// A suggestion in its two parts: the first line (at most 72 characters),
/// and the rest (for a commit at most five lines of at most 72 characters
/// each; for a pull request its text).
fn shaped(text: &str, what: Proposal) -> (String, String) {
    let mut lines = text.lines();
    let title = lines.by_ref().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    let title = without_full_stop(&one_answer::cut_at_word(title, LINE_MOST));
    let rest: Vec<&str> = lines.collect();
    let body = match what {
        Proposal::Commit => rest
            .iter()
            .map(|line| line.trim_end())
            .filter(|line| !line.trim().is_empty())
            .take(BODY_LINES)
            .map(|line| one_answer::cut_at_word(line, LINE_MOST))
            .collect::<Vec<_>>()
            .join("\n"),
        Proposal::PullRequest => one_answer::cut_at_word(rest.join("\n").trim(), PR_BODY_MOST),
    };
    if title.is_empty() {
        return (String::new(), String::new());
    }
    (title, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use octet_core::proto::FileChange;

    #[test]
    fn a_written_name_is_one_line_with_no_full_stop() {
        assert_eq!(as_title("Title: Fixing the login page.").as_deref(), Some("Fixing the login page"));
        assert_eq!(as_title("\"Wait for it...\"").as_deref(), Some("Wait for it..."));
        assert_eq!(as_title("A name\nand more").as_deref(), Some("A name"));
        assert_eq!(as_title("."), None);
        assert_eq!(as_title("   "), None);
        let long = as_title(&"word ".repeat(30)).unwrap();
        assert!(long.chars().count() <= TITLE_MOST && !long.ends_with(' '), "{long}");
    }

    #[test]
    fn suggestions_are_shaped() {
        let (title, body) = shaped(
            "Add a guard against deleting the home folder.\n\nIt refuses rm -rf ~.\n\n- one\n- two\n- three\n- four\n- five\n- six",
            Proposal::Commit,
        );
        assert_eq!(title, "Add a guard against deleting the home folder");
        assert_eq!(body, "It refuses rm -rf ~.\n- one\n- two\n- three\n- four");
        let (title, _) = shaped(&"long ".repeat(40), Proposal::Commit);
        assert!(title.chars().count() <= LINE_MOST);
        let (title, body) = shaped("Guard\n\nThis adds a guard.\nIt is small.", Proposal::PullRequest);
        assert_eq!((title.as_str(), body.as_str()), ("Guard", "This adds a guard.\nIt is small."));
        assert_eq!(shaped("", Proposal::Commit), (String::new(), String::new()));
    }

    #[test]
    fn the_question_carries_the_files_and_a_cut_of_the_diff() {
        let diff = DiffView {
            files: vec![FileChange { path: "src/a.rs".into(), status: "modified".into() }],
            patch: "+line\n".repeat(5000),
            truncated: false,
            work_dir: PathBuf::from("/work"),
            branch: None,
            base: None,
            uncommitted: true,
            ..DiffView::default()
        };
        let question = commit_question("Fix the login", &diff);
        assert!(question.contains("src/a.rs (modified)") && question.contains("Fix the login"));
        assert!(question.contains("[the rest of the changes is left out]"));
        assert!(question.chars().count() < DIFF_SHOWN + 2000, "{}", question.chars().count());
        let pr = pull_request_question("Fix", &diff, &["Add a".to_string(), "Add b".to_string()]);
        assert!(pr.contains("Add a\n---\nAdd b"));
    }

    #[test]
    fn the_first_exchange_is_read_from_the_log() {
        let dir = std::env::temp_dir().join(format!("octet-written-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("events.jsonl");
        let _ = std::fs::remove_file(&file);
        let mut log = eventlog::EventLog::open(&file).unwrap();
        log.append(EventKind::said("Fix the login page", false, Vec::new())).unwrap();
        log.append(EventKind::AssistantMessage { text: "Looking.".into() }).unwrap();
        log.append(EventKind::AssistantMessage { text: "Done.".into() }).unwrap();
        log.append(EventKind::TurnCompleted { stop: StopReason::Completed, usage: None }).unwrap();
        log.append(EventKind::AssistantMessage { text: "Later.".into() }).unwrap();
        assert_eq!(
            first_exchange(&file),
            Some(("Fix the login page".to_string(), "Looking.\nDone.".to_string()))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cleanup_prompt_and_sanity_checks_guard_against_hallucinations() {
        let q = cleanup_question(
            "check octect proto dot rs and fix the bug",
            &["Octet".into(), "  proto.rs  ".into(), "".into(), "Octet".into()],
        );
        assert!(q.contains("Preferred technical terms"));
        assert!(q.contains("Octet, proto.rs"));
        assert!(q.contains("Fix ONLY punctuation, capitalization"));
        assert!(q.contains("<<<\ncheck octect proto dot rs and fix the bug\n>>>"));

        let bare = cleanup_question("hello world", &[]);
        assert!(!bare.contains("Preferred technical terms"));

        // Sanity checks: normal cleanup passes, empty / None / >2x falls back.
        assert_eq!(
            accept_cleanup("check octet proto", Some("Check Octet proto.".into())),
            "Check Octet proto."
        );
        assert_eq!(accept_cleanup("ok", Some("OK.".into())), "OK.");
        assert_eq!(accept_cleanup("check octet", None), "check octet");
        assert_eq!(accept_cleanup("check octet", Some("   ".into())), "check octet");
        assert_eq!(
            accept_cleanup("use rust", Some("Sure! Here is the cleaned up version: Use Rust.".into())),
            "use rust"
        );
    }

    #[tokio::test]
    async fn cleanup_asker_ignores_written_names_and_falls_back_gracefully() {
        let dir = std::env::temp_dir().join(format!("octet-written-cleanup-{}", octet_core::new_id()));
        let paths = Paths::at(&dir);
        paths.ensure().unwrap();
        let (inbox, _rx) = mpsc::unbounded_channel();
        let mut engine = Engine::load(paths, inbox).unwrap();
        // Explicitly turn written_names OFF: DictationCleanup must still work.
        engine.settings.written_names = false;

        // No accounts -> immediate graceful fallback returning original text.
        assert!(engine.cleanup_asker(None).is_none());
        let reply = Reply { conn: 1, id: 1, token: 0 };
        let res = engine
            .dictation_cleanup(reply, "raw dictated words".into(), None, vec![])
            .unwrap()
            .expect("no-account fallback returns synchronously");
        assert!(matches!(res, Response::Text { ref text } if text == "raw dictated words"));

        // Empty and > 8_000 char inputs also short-circuit synchronously.
        let empty = engine
            .dictation_cleanup(reply, "   ".into(), None, vec![])
            .unwrap()
            .expect("empty text returns synchronously");
        assert!(matches!(empty, Response::Text { ref text } if text == "   "));
        let huge = "a".repeat(CLEANUP_MAX_CHARS + 1);
        let huge_res = engine
            .dictation_cleanup(reply, huge.clone(), None, vec![])
            .unwrap()
            .expect("overlong text returns synchronously");
        assert!(matches!(huge_res, Response::Text { ref text } if text == &huge));

        // Add paused claude account and active claude account + unsupported antigravity account.
        let now = Utc::now();
        let mk = |id: &str, provider: &str, paused: bool| Account {
            id: id.into(),
            provider: provider.into(),
            kind: AccountKind::Subscription,
            label: id.into(),
            profile_dir: None,
            identity: None,
            usage: Vec::new(),
            exhausted_until: None,
            paused,
            base_url: None,
            created_at: now,
            limit_resets_at: None,
            sharing: None,
            usage_checked_at: None,
            usage_check: false,
            plan: None,
            spend: None,
            signed_out: false,
            usage_check_failed: false,
        };
        engine.accounts = vec![
            mk("a-agy", "antigravity", false),
            mk("a-paused", "claude", true),
            mk("a-claude", "claude", false),
        ];
        let asker = engine.cleanup_asker(None).expect("active claude account is picked");
        assert_eq!(asker.account.id, "a-claude");
        assert_eq!(asker.model, "haiku");

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
