//! Bringing in chats from the vendors' own programs.
//!
//! Claude Code keeps one `.jsonl` file per conversation in
//! `~/.claude/projects/<folder>/<session id>.jsonl`; Codex keeps
//! `rollout-*.jsonl` files under `~/.codex/sessions/YYYY/MM/DD/`. Octet only
//! ever reads them. A chat that is brought in becomes an ordinary thread
//! whose log the engine writes before any runner exists for it (as a fork's
//! is): what the person typed and what the AI answered, in order. No vendor
//! session comes with it, so the first message sent here briefs the model
//! from that conversation, exactly as after a switch of model.
//!
//! The readers are forgiving: a line that does not parse, or that is of a
//! kind they do not know, is skipped.

use std::io::{BufRead, BufReader, Write};
use std::time::SystemTime;

use octet_core::proto::{AdoptedMessage, ImportableChat, ADOPT_MESSAGES, ADOPT_TEXT};
use serde_json::Value;

use super::*;

pub(super) const CLAUDE: &str = "claude";
pub(super) const CODEX: &str = "codex";
/// Tests (and anyone who keeps these folders elsewhere) say where they are.
const CLAUDE_DIR: &str = "OCTET_IMPORT_CLAUDE_DIR";
const CODEX_DIR: &str = "OCTET_IMPORT_CODEX_DIR";

/// The most chats listed.
const LISTED: usize = 200;
/// A file larger than this is listed by its name and time only.
const READ_UP_TO: u64 = 50 * 1024 * 1024;
const TITLE_CHARS: usize = 80;

/// What Claude Code wraps around things the person did not type as a message.
const CLAUDE_NOT_TYPED: [&str; 6] = [
    "<command-name>",
    "<command-message>",
    "<command-args>",
    "<local-command-stdout>",
    "<local-command-stderr>",
    "<system-reminder>",
];
/// What Codex puts in the user's place itself.
const CODEX_NOT_TYPED: [&str; 2] = ["<environment_context>", "<user_instructions>"];

fn source_name(source: &str) -> &'static str {
    if source == CODEX {
        "Codex"
    } else {
        "Claude Code"
    }
}

/// Something that was said in a chat.
#[derive(Debug, PartialEq)]
struct Said {
    user: bool,
    text: String,
    ts: Option<DateTime<Utc>>,
}

/// What a chat's file holds.
#[derive(Debug, Default)]
struct Chat {
    /// The vendor's own id of the conversation, when the file says.
    id: Option<String>,
    /// The vendor's own name for the conversation, when it has one.
    summary: Option<String>,
    /// The first thing the person typed.
    first: Option<String>,
    project_dir: Option<PathBuf>,
    /// The latest moment any line carries.
    latest: Option<DateTime<Utc>>,
    /// How many messages and answers there are.
    count: u32,
    /// The messages and answers themselves, when they were asked for.
    said: Vec<Said>,
}

impl Chat {
    fn note(&mut self, said: Said, keep: bool) {
        self.count += 1;
        if said.user && self.first.is_none() {
            self.first = Some(said.text.clone());
        }
        if keep {
            self.said.push(said);
        }
    }

    /// The vendor's name for the chat, else the start of its first message.
    fn title(&self) -> Option<String> {
        let line = |text: &String| title_line(text);
        self.summary.as_ref().and_then(line).or_else(|| self.first.as_ref().and_then(line))
    }
}

/// The first line of `text` that is not empty, as a title: cut to a
/// sensible length.
fn title_line(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let mut title: String = line.chars().take(TITLE_CHARS).collect();
    if line.chars().count() > TITLE_CHARS {
        title.push('…');
    }
    Some(title)
}

fn moment(value: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value.as_str()?).ok().map(|ts| ts.with_timezone(&Utc))
}

/// The text of a message: a plain string, or the pieces of kind `kinds` of
/// a list, without those that start with one of `not_typed`.
fn text_of(content: &Value, kinds: &[&str], not_typed: &[&str]) -> Option<String> {
    let typed = |text: &str| {
        let text = text.trim();
        (!text.is_empty() && !not_typed.iter().any(|start| text.starts_with(start))).then(|| text.to_string())
    };
    let parts: Vec<String> = match content {
        Value::String(text) => typed(text).into_iter().collect(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|block| block["type"].as_str().is_some_and(|kind| kinds.contains(&kind)))
            .filter_map(|block| block["text"].as_str().and_then(typed))
            .collect(),
        _ => Vec::new(),
    };
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// One line of a Claude Code conversation.
fn claude_line(chat: &mut Chat, line: &Value, keep: bool) {
    // A helper's side conversation, or something Claude Code noted itself.
    if line["isSidechain"].as_bool() == Some(true) || line["isMeta"].as_bool() == Some(true) {
        return;
    }
    let ts = moment(&line["timestamp"]);
    if ts > chat.latest {
        chat.latest = ts;
    }
    if chat.project_dir.is_none() {
        chat.project_dir = line["cwd"].as_str().filter(|cwd| !cwd.is_empty()).map(PathBuf::from);
    }
    if chat.id.is_none() {
        chat.id = line["sessionId"].as_str().map(str::to_string);
    }
    let content = &line["message"]["content"];
    match line["type"].as_str() {
        // A user line that carries only tool results was not typed: it has
        // no text of its own and is skipped.
        Some("user") => {
            if let Some(text) = text_of(content, &["text"], &CLAUDE_NOT_TYPED) {
                chat.note(Said { user: true, text, ts }, keep);
            }
        }
        // Thinking and tool calls are left out; the answer is the text.
        Some("assistant") => {
            if let Some(text) = text_of(content, &["text"], &[]) {
                chat.note(Said { user: false, text, ts }, keep);
            }
        }
        Some("summary") if chat.summary.is_none() => {
            chat.summary = line["summary"].as_str().map(str::to_string).filter(|s| !s.trim().is_empty());
        }
        _ => {}
    }
}

/// One line of a Codex conversation (a "rollout").
fn codex_line(chat: &mut Chat, line: &Value, keep: bool) {
    let ts = moment(&line["timestamp"]);
    if ts > chat.latest {
        chat.latest = ts;
    }
    let payload = &line["payload"];
    match line["type"].as_str() {
        Some("session_meta") => {
            if chat.id.is_none() {
                chat.id = payload["id"].as_str().map(str::to_string);
            }
            if chat.project_dir.is_none() {
                chat.project_dir = payload["cwd"].as_str().filter(|cwd| !cwd.is_empty()).map(PathBuf::from);
            }
        }
        Some("response_item") if payload["type"] == "message" => {
            let content = &payload["content"];
            match payload["role"].as_str() {
                Some("user") => {
                    if let Some(text) = text_of(content, &["input_text"], &CODEX_NOT_TYPED) {
                        chat.note(Said { user: true, text, ts }, keep);
                    }
                }
                Some("assistant") => {
                    if let Some(text) = text_of(content, &["output_text"], &[]) {
                        chat.note(Said { user: false, text, ts }, keep);
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

/// Read a chat, line by line. `keep` says whether the messages themselves
/// are wanted, or only what a list shows.
fn read_chat(source: &str, lines: impl BufRead, keep: bool) -> Chat {
    let mut chat = Chat::default();
    for line in lines.split(b'\n') {
        // Up to the first thing that cannot be read at all.
        let Ok(line) = line else { break };
        let Ok(line) = serde_json::from_slice::<Value>(&line) else { continue };
        if source == CODEX {
            codex_line(&mut chat, &line, keep);
        } else {
            claude_line(&mut chat, &line, keep);
        }
    }
    chat
}

/// A file that holds a chat.
struct Found {
    source: &'static str,
    path: PathBuf,
    modified: SystemTime,
    size: u64,
}

fn found(source: &'static str, path: PathBuf) -> Option<Found> {
    let about = std::fs::metadata(&path).ok()?;
    about.is_file().then(|| Found {
        source,
        path,
        modified: about.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        size: about.len(),
    })
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).map(|all| all.flatten().map(|entry| entry.path()).collect()).unwrap_or_default()
}

fn is_jsonl(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "jsonl")
}

/// `<root>/projects/<folder>/<session id>.jsonl`.
fn claude_files(root: &Path) -> Vec<Found> {
    entries(&root.join("projects"))
        .iter()
        .flat_map(|project| entries(project))
        .filter(|path| is_jsonl(path))
        .filter_map(|path| found(CLAUDE, path))
        .collect()
}

/// `<root>/sessions/YYYY/MM/DD/rollout-*.jsonl`.
fn codex_files(root: &Path) -> Vec<Found> {
    fn walk(dir: &Path, deeper: u8, out: &mut Vec<Found>) {
        for path in entries(dir) {
            let rollout = path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("rollout-") && is_jsonl(&path));
            if rollout {
                out.extend(found(CODEX, path));
            } else if deeper > 0 && path.is_dir() {
                walk(&path, deeper - 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&root.join("sessions"), 3, &mut out);
    out
}

/// Where the two programs keep their chats on this computer.
#[derive(Clone)]
struct Roots {
    claude: Option<PathBuf>,
    codex: Option<PathBuf>,
}

impl Roots {
    fn here() -> Self {
        let root = |variable: &str, folder: &str| match std::env::var_os(variable) {
            Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
            _ => octet_core::paths::user_home().map(|home| home.join(folder)),
        };
        Self { claude: root(CLAUDE_DIR, ".claude"), codex: root(CODEX_DIR, ".codex") }
    }

    /// The chats of `source` (of both when `None`), newest first, each with
    /// the file it is in.
    fn chats(&self, source: Option<&str>) -> Vec<(ImportableChat, PathBuf)> {
        let mut files = self.files(source);
        files.sort_by_key(|file| std::cmp::Reverse(file.modified));
        files.truncate(LISTED);
        let mut chats: Vec<(ImportableChat, PathBuf)> =
            files.into_iter().filter_map(|file| listed(&file).map(|chat| (chat, file.path))).collect();
        chats.sort_by_key(|(chat, _)| std::cmp::Reverse(chat.updated_at));
        chats
    }
}

impl Roots {
    /// Every file of `source` (of both when `None`) that may hold a chat.
    fn files(&self, source: Option<&str>) -> Vec<Found> {
        let mut files = Vec::new();
        if let Some(root) = self.claude.as_ref().filter(|_| source != Some(CODEX)) {
            files.extend(claude_files(root));
        }
        if let Some(root) = self.codex.as_ref().filter(|_| source != Some(CLAUDE)) {
            files.extend(codex_files(root));
        }
        files
    }

    /// The file of the chat `id` of `source`: the one the list shows under
    /// that id, else (the list stops at the newest ones) the one named
    /// after it. Claude Code names a chat's file after its id; Codex puts
    /// the id at the end of the file's name. No file is opened to look.
    fn file_of(&self, source: &str, id: &str) -> Option<PathBuf> {
        let listed =
            self.chats(Some(source)).into_iter().find(|(chat, _)| chat.source == source && chat.id == id);
        if let Some((_, file)) = listed {
            return Some(file);
        }
        if id.trim().is_empty() {
            return None;
        }
        let mut named = self.files(Some(source)).into_iter().filter(|file| {
            let stem =
                file.path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
            if source == CODEX {
                stem.contains(id)
            } else {
                stem == id
            }
        });
        // Two files that both fit say nothing about which one is meant.
        match (named.next(), named.next()) {
            (Some(only), None) => Some(only.path),
            _ => None,
        }
    }
}

/// What a list says about the chat in `file`. `None` for a file without a
/// single message in it.
fn listed(file: &Found) -> Option<ImportableChat> {
    let name = file.path.file_stem()?.to_string_lossy().into_owned();
    let modified = DateTime::<Utc>::from(file.modified);
    if file.size > READ_UP_TO {
        return Some(ImportableChat {
            source: file.source.to_string(),
            id: name.clone(),
            title: name,
            project_dir: None,
            updated_at: modified,
            messages: 0,
        });
    }
    let chat = read_chat(file.source, BufReader::new(std::fs::File::open(&file.path).ok()?), false);
    if chat.count == 0 {
        return None;
    }
    Some(ImportableChat {
        source: file.source.to_string(),
        // Claude Code names the file after the conversation; Codex says
        // the conversation's id inside.
        id: match (file.source, &chat.id) {
            (CODEX, Some(id)) => id.clone(),
            _ => name.clone(),
        },
        title: chat.title().unwrap_or(name),
        project_dir: chat.project_dir,
        updated_at: chat.latest.unwrap_or(modified),
        messages: chat.count,
    })
}

/// The log a brought-in chat starts with: its messages and answers, at the
/// moments they were written where the file says, and a line saying where
/// it came from (`from`: the program's or the machine's name). `fallback`
/// is the moment for what carries none.
fn import_log(from: &str, said: Vec<Said>, fallback: DateTime<Utc>) -> Vec<Event> {
    let count = said.len();
    let mut ts = fallback;
    let mut log: Vec<Event> = said
        .into_iter()
        .map(|said| {
            ts = said.ts.unwrap_or(ts);
            let kind = match said.user {
                true => EventKind::UserMessage {
                    text: said.text,
                    steer: false,
                    attachments: Vec::new(),
                    by_octet: false,
                },
                false => EventKind::AssistantMessage { text: said.text },
            };
            Event { seq: None, ts, kind }
        })
        .collect();
    let messages = if count == 1 { "1 message".to_string() } else { format!("{count} messages") };
    log.push(Event {
        seq: None,
        ts: Utc::now(),
        kind: EventKind::Info {
            text: format!("Brought in from {from} ({messages}). The next message continues it here."),
        },
    });
    for (index, event) in log.iter_mut().enumerate() {
        event.seq = Some(index as u64 + 1);
    }
    log
}

/// A chat read and written down as a thread's log, waiting for its thread.
struct Staged {
    title: String,
    project_dir: PathBuf,
    /// The folder the log was written into.
    dir: PathBuf,
}

/// Find the chat, read it, and write its log into `dir`.
fn stage(roots: &Roots, source: &str, id: &str, dir: PathBuf) -> Result<Staged> {
    let Some(file) = roots.file_of(source, id) else {
        bail!("There is no such {} chat on this computer any more.", source_name(source));
    };
    let modified = std::fs::metadata(&file).and_then(|about| about.modified()).map(DateTime::<Utc>::from);
    let chat = read_chat(source, BufReader::new(std::fs::File::open(&file)?), true);
    if chat.said.is_empty() {
        bail!("That chat has no messages to bring in.");
    }
    let Some(project_dir) = chat.project_dir.clone() else {
        bail!("That chat does not say which folder it was in, so Octet cannot tell where to continue it.");
    };
    if !project_dir.is_dir() {
        bail!(
            "The folder this chat was in ({}) no longer exists, so it cannot be brought in.",
            project_dir.display()
        );
    }
    let title = chat.title().unwrap_or_else(|| id.to_string());
    let log = import_log(source_name(source), chat.said, modified.unwrap_or_else(|_| Utc::now()));
    write_log(&dir, &log)?;
    Ok(Staged { title, project_dir, dir })
}

/// Write a thread's first log into `dir`. Nothing is left behind when it
/// cannot be written.
fn write_log(dir: &Path, log: &[Event]) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let written = (|| -> Result<()> {
        let mut out =
            std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join("events.jsonl"))?;
        for event in log {
            let mut line = serde_json::to_string(event)?;
            line.push('\n');
            out.write_all(line.as_bytes())?;
        }
        out.flush()?;
        Ok(())
    })();
    if written.is_err() {
        let _ = std::fs::remove_dir_all(dir);
    }
    written
}

/// The longest name of the machine a conversation came from.
const FROM_CHARS: usize = 60;

/// Where a conversation came from, as the line in its log names it: one
/// line, of a sensible length.
fn one_line(from: &str) -> String {
    let line = from.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    let plain: String = line.chars().filter(|c| !c.is_control()).take(FROM_CHARS).collect();
    match plain.trim() {
        "" => "another machine".to_string(),
        name => name.to_string(),
    }
}

/// Check a conversation that was read elsewhere and write it down as a
/// thread's log in `dir` (see `Request::ThreadAdopt`).
fn stage_adopted(
    project_dir: PathBuf,
    title: Option<String>,
    from: &str,
    messages: Vec<AdoptedMessage>,
    dir: PathBuf,
) -> Result<Staged> {
    if messages.is_empty() {
        bail!("There are no messages to continue here.");
    }
    if messages.len() > ADOPT_MESSAGES {
        bail!(
            "That conversation has {} messages, and at most {ADOPT_MESSAGES} can be continued on another \
             machine.",
            messages.len()
        );
    }
    let text: usize = messages.iter().map(|message| message.text.len()).sum();
    if text > ADOPT_TEXT {
        bail!("That conversation is longer than 8 MB of text, which is the most that can be continued on another machine.");
    }
    let mut said = Vec::with_capacity(messages.len());
    for (number, message) in messages.into_iter().enumerate() {
        let number = number + 1;
        let user = match message.role.as_str() {
            "user" => true,
            "assistant" => false,
            _ => bail!(
                "Message {number} is neither the person's (`user`) nor the AI's (`assistant`), so the \
                 conversation was not continued here."
            ),
        };
        if message.text.trim().is_empty() {
            bail!("Message {number} has no text, so the conversation was not continued here.");
        }
        said.push(Said { user, text: message.text, ts: message.ts });
    }
    if !project_dir.is_absolute() || !project_dir.is_dir() {
        bail!(
            "The folder {} is not on this computer, so the conversation cannot be continued here.",
            project_dir.display()
        );
    }
    let from = one_line(from);
    let title = title
        .as_deref()
        .and_then(title_line)
        .or_else(|| said.iter().find(|said| said.user).and_then(|said| title_line(&said.text)))
        .unwrap_or_else(|| format!("Continued from {from}"));
    let fallback = said.iter().find_map(|said| said.ts).unwrap_or_else(Utc::now);
    let log = import_log(&from, said, fallback);
    write_log(&dir, &log)?;
    Ok(Staged { title, project_dir, dir })
}

/// A new thread for a log that was staged: made on the loop, and the log
/// moved into its folder. A thread whose log could not be moved there is
/// put away (archived) rather than left without its conversation.
fn take_staged(engine: &mut Engine, conn: u64, staged: Result<Staged>) -> Result<Response> {
    let staged = staged?;
    let created = engine.request(
        conn,
        Request::ThreadCreate {
            project_dir: staged.project_dir,
            target: None,
            account: None,
            permission: None,
            title: Some(staged.title),
            profile: None,
            isolation: None,
        },
    );
    let thread = match created {
        Ok(Response::Thread(thread)) => thread.meta.id,
        Ok(_) => {
            let _ = std::fs::remove_dir_all(&staged.dir);
            bail!("Octet ran into a problem doing that.")
        }
        Err(err) => {
            let _ = std::fs::remove_dir_all(&staged.dir);
            return Err(err);
        }
    };
    // (A move within one folder: nothing the loop waits for.)
    if let Err(err) = std::fs::rename(&staged.dir, engine.paths.thread_dir(&thread)) {
        // A thread without its conversation is of no use.
        let _ = std::fs::remove_dir_all(&staged.dir);
        if let Some(snapshot) = engine.threads.get_mut(&thread) {
            snapshot.meta.archived = true;
        }
        engine.saved(&thread);
        bail!("Octet could not store the chat on this computer: {err}");
    }
    Ok(Response::Thread(engine.thread(&thread)?.clone()))
}

fn known(source: &str) -> Result<()> {
    if source != CLAUDE && source != CODEX {
        bail!("Octet can bring in chats from Claude Code (`claude`) and from Codex (`codex`), not from `{source}`.");
    }
    Ok(())
}

impl Engine {
    /// The chats that can be brought in, newest first.
    pub(super) fn importable(&self, reply: Reply, source: Option<String>) -> Result<Option<Response>> {
        if let Some(source) = &source {
            known(source)?;
        }
        let roots = Roots::here();
        self.later(
            reply,
            move || Ok(roots.chats(source.as_deref())),
            |_, chats| Ok(Response::Importable(chats?.into_iter().map(|(chat, _)| chat).collect())),
        );
        Ok(None)
    }

    /// Turn a chat into a new thread in the chat's project folder, on the
    /// model new threads start on.
    pub(super) fn import(&self, reply: Reply, source: String, id: String) -> Result<Option<Response>> {
        known(&source)?;
        let roots = Roots::here();
        // The log is written next to the threads' folders first, and moved
        // into place once the thread it belongs to exists.
        let staging = self.paths.threads_dir().join(format!("import-{}", octet_core::new_id()));
        self.later(
            reply,
            move || stage(&roots, &source, &id, staging),
            move |engine, staged| take_staged(engine, reply.conn, staged),
        );
        Ok(None)
    }

    /// Continue a conversation that was read elsewhere as a new thread in
    /// `project_dir`, on the model new threads start on.
    pub(super) fn adopt(
        &self,
        reply: Reply,
        project_dir: PathBuf,
        title: Option<String>,
        from: String,
        messages: Vec<AdoptedMessage>,
    ) -> Result<Option<Response>> {
        let staging = self.paths.threads_dir().join(format!("import-{}", octet_core::new_id()));
        self.later(
            reply,
            move || stage_adopted(project_dir, title, &from, messages, staging),
            move |engine, staged| take_staged(engine, reply.conn, staged),
        );
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn jsonl(lines: &[Value]) -> String {
        lines.iter().map(|line| format!("{line}\n")).collect()
    }

    fn brief(chat: &Chat) -> Vec<(bool, &str)> {
        chat.said.iter().map(|said| (said.user, said.text.as_str())).collect()
    }

    fn claude_chat() -> String {
        let user = |content: Value, ts: &str| {
            json!({ "type": "user", "cwd": "/work/app", "sessionId": "s-1", "timestamp": ts,
                    "message": { "role": "user", "content": content } })
        };
        let assistant = |content: Value, ts: &str| {
            json!({ "type": "assistant", "cwd": "/work/app", "sessionId": "s-1", "timestamp": ts,
                    "message": { "role": "assistant", "content": content } })
        };
        let mut side = user(json!("a helper's own question"), "2026-03-01T10:00:30Z");
        side["isSidechain"] = json!(true);
        let mut meta = user(json!("Caveat: noted by the program"), "2026-03-01T10:00:31Z");
        meta["isMeta"] = json!(true);
        let mut text = jsonl(&[
            json!({ "type": "summary", "summary": "Fixing the login page", "leafUuid": "x" }),
            json!({ "type": "file-history-snapshot", "snapshot": {} }),
            user(json!("<command-name>/clear</command-name>"), "2026-03-01T09:59:00Z"),
            user(json!("<local-command-stdout>done</local-command-stdout>"), "2026-03-01T09:59:01Z"),
            user(json!("Fix the login page\nplease"), "2026-03-01T10:00:00Z"),
            assistant(
                json!([{ "type": "thinking", "thinking": "hm" }, { "type": "text", "text": "Looking at it." }]),
                "2026-03-01T10:00:05Z",
            ),
            assistant(
                json!([{ "type": "tool_use", "id": "t1", "name": "Read", "input": {} }]),
                "2026-03-01T10:00:06Z",
            ),
            user(
                json!([{ "type": "tool_result", "tool_use_id": "t1", "content": "file text" }]),
                "2026-03-01T10:00:07Z",
            ),
            side,
            meta,
            assistant(json!([{ "type": "text", "text": "It is fixed." }]), "2026-03-01T10:00:20Z"),
            user(
                json!([{ "type": "text", "text": "<system-reminder>be nice</system-reminder>" },
                       { "type": "text", "text": "Thanks, and the tests?" }]),
                "2026-03-01T10:01:00Z",
            ),
        ]);
        // Lines that are not what they should be.
        text.push_str("this is not json\n{\"type\":\"user\",\"message\":\n\n[1,2,3]\n\"just text\"\n");
        text.push_str(&jsonl(&[
            json!({ "type": "user", "message": { "content": 7 } }),
            json!({ "type": "assistant", "message": {} }),
            json!({ "type": "from-the-future", "message": { "content": "?" } }),
            assistant(json!("They pass."), "not a time"),
        ]));
        text
    }

    #[test]
    fn reads_what_was_typed_and_answered_in_claude_code() {
        let chat = read_chat(CLAUDE, claude_chat().as_bytes(), true);
        assert_eq!(
            brief(&chat),
            [
                (true, "Fix the login page\nplease"),
                (false, "Looking at it."),
                (false, "It is fixed."),
                (true, "Thanks, and the tests?"),
                (false, "They pass."),
            ]
        );
        assert_eq!(chat.count, 5);
        assert_eq!(chat.id.as_deref(), Some("s-1"));
        assert_eq!(chat.project_dir.as_deref(), Some(Path::new("/work/app")));
        assert_eq!(chat.title().as_deref(), Some("Fixing the login page"));
        assert_eq!(chat.latest, Some("2026-03-01T10:01:00Z".parse().unwrap()));
        assert_eq!(chat.said[0].ts, Some("2026-03-01T10:00:00Z".parse().unwrap()));
        assert_eq!(chat.said[4].ts, None, "a time that cannot be read is no time");

        // For a list: the same facts, without keeping the messages.
        let cheap = read_chat(CLAUDE, claude_chat().as_bytes(), false);
        assert!(cheap.said.is_empty());
        assert_eq!((cheap.count, cheap.title()), (5, chat.title()));

        // Without a summary the first typed message names the chat.
        let unnamed = claude_chat().replace("\"summary\"", "\"other\"");
        assert_eq!(
            read_chat(CLAUDE, unnamed.as_bytes(), false).title().as_deref(),
            Some("Fix the login page")
        );
        let long = json!({ "type": "user", "message": { "content": "é".repeat(200) } }).to_string();
        let title = read_chat(CLAUDE, long.as_bytes(), false).title().unwrap();
        assert_eq!(title.chars().count(), TITLE_CHARS + 1);
        assert!(title.ends_with('…'));
        assert!(read_chat(CLAUDE, "".as_bytes(), true).title().is_none());
    }

    fn codex_chat() -> String {
        let message = |role: &str, kind: &str, text: &str, ts: &str| {
            json!({ "timestamp": ts, "type": "response_item",
                    "payload": { "type": "message", "role": role, "content": [{ "type": kind, "text": text }] } })
        };
        let mut text = jsonl(&[
            json!({ "timestamp": "2026-03-02T08:00:00Z", "type": "session_meta",
                    "payload": { "id": "0199-abc", "cwd": "/work/api", "originator": "codex_cli_rs" } }),
            message(
                "user",
                "input_text",
                "<environment_context>\n<cwd>/work/api</cwd>\n</environment_context>",
                "2026-03-02T08:00:01Z",
            ),
            message(
                "user",
                "input_text",
                "<user_instructions>be brief</user_instructions>",
                "2026-03-02T08:00:01Z",
            ),
            message("user", "input_text", "Add a health check", "2026-03-02T08:00:02Z"),
            json!({ "timestamp": "2026-03-02T08:00:02Z", "type": "event_msg",
                    "payload": { "type": "user_message", "message": "Add a health check" } }),
            json!({ "timestamp": "2026-03-02T08:00:03Z", "type": "response_item",
                    "payload": { "type": "reasoning", "summary": [] } }),
            json!({ "timestamp": "2026-03-02T08:00:04Z", "type": "response_item",
                    "payload": { "type": "function_call", "name": "shell", "arguments": "{}" } }),
            message("assistant", "output_text", "Added /health.", "2026-03-02T08:00:09Z"),
            message("developer", "input_text", "not for the user", "2026-03-02T08:00:10Z"),
            json!({ "timestamp": "2026-03-02T08:00:11Z", "type": "turn_context", "payload": {} }),
        ]);
        text.push_str(
            "{ broken\n\n{\"type\":\"response_item\"}\n{\"type\":\"response_item\",\"payload\":7}\n",
        );
        text
    }

    #[test]
    fn reads_what_was_typed_and_answered_in_codex() {
        let chat = read_chat(CODEX, codex_chat().as_bytes(), true);
        assert_eq!(brief(&chat), [(true, "Add a health check"), (false, "Added /health.")]);
        assert_eq!(chat.id.as_deref(), Some("0199-abc"));
        assert_eq!(chat.project_dir.as_deref(), Some(Path::new("/work/api")));
        assert_eq!(chat.title().as_deref(), Some("Add a health check"));
        assert_eq!(chat.latest, Some("2026-03-02T08:00:11Z".parse().unwrap()));
        assert_eq!(chat.said[1].ts, Some("2026-03-02T08:00:09Z".parse().unwrap()));
        // Each program's files are read as its own: the other reader finds nothing.
        assert_eq!(read_chat(CLAUDE, codex_chat().as_bytes(), true).count, 0);
        assert_eq!(read_chat(CODEX, claude_chat().as_bytes(), true).count, 0);
    }

    #[test]
    fn a_chat_becomes_a_log_in_its_own_order_and_time() {
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        let fallback = at("2026-01-01T00:00:00Z");
        let said = vec![
            Said { user: true, text: "no time on this one".into(), ts: None },
            Said { user: false, text: "first answer".into(), ts: Some(at("2026-03-01T10:00:05Z")) },
            Said { user: true, text: "nor on this".into(), ts: None },
        ];
        let log = import_log(source_name(CODEX), said, fallback);
        assert_eq!(log.iter().map(|event| event.seq.unwrap()).collect::<Vec<_>>(), [1, 2, 3, 4]);
        assert_eq!(
            log[0].kind,
            EventKind::UserMessage {
                text: "no time on this one".into(),
                steer: false,
                attachments: Vec::new(),
                by_octet: false,
            }
        );
        assert_eq!(log[1].kind, EventKind::AssistantMessage { text: "first answer".into() });
        assert_eq!(
            [log[0].ts, log[1].ts, log[2].ts],
            [fallback, at("2026-03-01T10:00:05Z"), at("2026-03-01T10:00:05Z")],
            "a message without a time takes the one before it"
        );
        let told = "Brought in from Codex (3 messages). The next message continues it here.";
        assert_eq!(log[3].kind, EventKind::Info { text: told.into() });
        let one =
            import_log(source_name(CLAUDE), vec![Said { user: true, text: "hi".into(), ts: None }], fallback);
        let told = "Brought in from Claude Code (1 message). The next message continues it here.";
        assert_eq!(one[1].kind, EventKind::Info { text: told.into() });
    }

    #[test]
    fn a_conversation_from_elsewhere_is_checked_and_written_down() {
        let root = std::env::temp_dir().join(format!("octet-adopt-{}", octet_core::new_id()));
        std::fs::create_dir_all(&root).unwrap();
        let message =
            |role: &str, text: &str| AdoptedMessage { role: role.into(), text: text.into(), ts: None };
        let talk = || vec![message("user", "\n  Fix the login page\nplease"), message("assistant", "Fixed.")];
        let staged = |messages: Vec<AdoptedMessage>, title: Option<&str>, folder: &Path| {
            stage_adopted(
                folder.to_path_buf(),
                title.map(str::to_string),
                "PC\nsecond line",
                messages,
                root.join("s"),
            )
        };

        let made = staged(talk(), None, &root).unwrap();
        assert_eq!((made.title.as_str(), made.project_dir.as_path()), ("Fix the login page", root.as_path()));
        let log = eventlog::read(&made.dir.join("events.jsonl"), 0).unwrap();
        assert_eq!(log.len(), 3);
        let told = "Brought in from PC (2 messages). The next message continues it here.";
        assert_eq!(log[2].kind, EventKind::Info { text: told.into() });
        std::fs::remove_dir_all(&made.dir).unwrap();
        let named = staged(talk(), Some("  The login page "), &root).unwrap();
        assert_eq!(named.title, "The login page");
        std::fs::remove_dir_all(&named.dir).unwrap();

        let refused = |messages: Vec<AdoptedMessage>, folder: &Path| {
            let err = staged(messages, None, folder).err().expect("taken").to_string();
            assert!(!root.join("s").exists(), "something was left behind for: {err}");
            err
        };
        assert_eq!(refused(Vec::new(), &root), "There are no messages to continue here.");
        assert!(refused(vec![message("user", " \n")], &root).starts_with("Message 1 has no text"));
        assert!(refused(vec![message("user", "a"), message("system", "b")], &root)
            .starts_with("Message 2 is neither"));
        let many = vec![message("user", "a"); ADOPT_MESSAGES + 1];
        assert!(refused(many, &root).contains("at most 5000"));
        let long = vec![
            message("user", &"x".repeat(ADOPT_TEXT / 2)),
            message("assistant", &"y".repeat(ADOPT_TEXT / 2 + 1)),
        ];
        assert!(refused(long, &root).contains("longer than 8 MB"));
        let gone = root.join("gone");
        let err = refused(talk(), &gone);
        assert!(err.contains("is not on this computer") && err.contains("gone"), "{err}");

        assert_eq!(one_line("  Server \n PC"), "Server");
        assert_eq!(one_line("\u{7}"), "another machine");
        assert_eq!(one_line(&"é".repeat(100)).chars().count(), FROM_CHARS);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn finds_the_chats_in_both_programs_folders() {
        let root = std::env::temp_dir().join(format!("octet-import-{}", octet_core::new_id()));
        let claude = root.join("claude");
        let codex = root.join("codex");
        let project = claude.join("projects").join("-work-app");
        let day = codex.join("sessions").join("2026").join("03").join("02");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(project.join("s-1.jsonl"), claude_chat()).unwrap();
        // Neither of these is a chat anyone had.
        std::fs::write(project.join("empty.jsonl"), "{\"type\":\"summary\",\"summary\":\"Nothing\"}\n")
            .unwrap();
        std::fs::write(project.join("notes.txt"), "not a chat").unwrap();
        std::fs::write(day.join("rollout-2026-03-02T08-00-00-0199-abc.jsonl"), codex_chat()).unwrap();
        std::fs::write(day.join("other.jsonl"), codex_chat()).unwrap();

        let roots = Roots { claude: Some(claude), codex: Some(codex) };
        let all = roots.chats(None);
        let brief: Vec<(&str, &str, &str, u32)> = all
            .iter()
            .map(|(chat, _)| (chat.source.as_str(), chat.id.as_str(), chat.title.as_str(), chat.messages))
            .collect();
        assert_eq!(
            brief,
            [("codex", "0199-abc", "Add a health check", 2), ("claude", "s-1", "Fixing the login page", 5)],
            "newest first"
        );
        assert_eq!(all[0].0.project_dir.as_deref(), Some(Path::new("/work/api")));
        assert_eq!(all[0].0.updated_at, "2026-03-02T08:00:11Z".parse::<DateTime<Utc>>().unwrap());
        assert_eq!(roots.chats(Some(CLAUDE)).len(), 1);
        assert_eq!(roots.chats(Some(CODEX))[0].0.id, "0199-abc");
        // Folders that are not there hold no chats.
        let nowhere = Roots { claude: Some(root.join("gone")), codex: None };
        assert!(nowhere.chats(None).is_empty());

        // Staging: the folder a chat was in must still be there.
        let err = stage(&roots, CLAUDE, "s-1", root.join("staged")).err().unwrap().to_string();
        assert!(err.contains("no longer exists") && err.contains("app"), "{err}");
        assert!(!root.join("staged").exists());
        let err = stage(&roots, CLAUDE, "nope", root.join("staged")).err().unwrap().to_string();
        assert_eq!(err, "There is no such Claude Code chat on this computer any more.");
        assert!(known("cursor").is_err() && known(CODEX).is_ok());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_chat_too_old_for_the_list_is_found_by_its_id() {
        let root = std::env::temp_dir().join(format!("octet-import-{}", octet_core::new_id()));
        let claude = root.join("claude");
        let codex = root.join("codex");
        let project = claude.join("projects").join("-work-app");
        let day = codex.join("sessions").join("2025").join("01").join("01");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        // The chats were all had in this folder, which is still there.
        let chat = |id: &str, text: &str| {
            jsonl(&[json!({ "type": "user", "cwd": root, "sessionId": id, "message": { "content": text } })])
        };
        let long_ago = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_500_000_000);
        let age = |file: &Path| {
            std::fs::File::options().write(true).open(file).unwrap().set_modified(long_ago).unwrap()
        };
        for number in 0..LISTED + 5 {
            let id = format!("chat-{number:03}");
            std::fs::write(project.join(format!("{id}.jsonl")), chat(&id, "hello")).unwrap();
        }
        let oldest = project.join("the-oldest-one.jsonl");
        std::fs::write(&oldest, chat("the-oldest-one", "From long ago")).unwrap();
        age(&oldest);
        let rollout = day.join("rollout-2025-01-01T00-00-00-0199-old.jsonl");
        let codex_lines = [
            json!({ "type": "session_meta", "payload": { "id": "0199-old", "cwd": root } }),
            json!({ "type": "response_item", "payload": { "type": "message", "role": "user",
                    "content": [{ "type": "input_text", "text": "An old Codex chat" }] } }),
        ];
        std::fs::write(&rollout, jsonl(&codex_lines)).unwrap();
        age(&rollout);

        let roots = Roots { claude: Some(claude), codex: Some(codex) };
        let listed = roots.chats(None);
        assert_eq!(listed.len(), LISTED, "the list stops at the newest ones");
        assert!(listed.iter().all(|(chat, _)| chat.id != "the-oldest-one" && chat.id != "0199-old"));

        // By its whole id it is found all the same; by a part of it, not.
        assert_eq!(roots.file_of(CLAUDE, "the-oldest-one"), Some(oldest));
        assert_eq!(roots.file_of(CLAUDE, "the-oldest"), None);
        assert_eq!(roots.file_of(CLAUDE, "chat-"), None);
        assert_eq!(roots.file_of(CLAUDE, ""), None);
        assert_eq!(roots.file_of(CODEX, "the-oldest-one"), None, "each program's chats are its own");
        assert_eq!(roots.file_of(CODEX, "0199-old"), Some(rollout));
        let staged = stage(&roots, CLAUDE, "the-oldest-one", root.join("staged")).expect("not brought in");
        assert_eq!((staged.title.as_str(), staged.project_dir.as_path()), ("From long ago", root.as_path()));
        let log = std::fs::read_to_string(staged.dir.join("events.jsonl")).unwrap();
        assert!(log.contains("From long ago") && log.contains("Claude Code (1 message)"), "{log}");
        let staged = stage(&roots, CODEX, "0199-old", root.join("staged-codex")).expect("not brought in");
        assert_eq!(staged.title, "An old Codex chat");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
