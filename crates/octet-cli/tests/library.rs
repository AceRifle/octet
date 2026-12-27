//! Finding and keeping threads (search, pin, export), what was used, and
//! bringing in chats from Claude Code and Codex. The fake agent plays the
//! providers; its plain answer (`You said: …`) shows exactly what it was
//! handed. The chats that are brought in are files these tests write
//! themselves, in folders of their own.

mod common;

use std::path::Path;

use common::*;
use octet_core::event::{Event, EventKind};
use octet_core::model::{Isolation, PermissionMode, Target};
use octet_core::proto::{SearchHit, UsageHistory, UsageTotal};
use serde_json::{json, Value};

/// Run `octet` in the test project, the way a person does: whether it
/// worked, and what it printed (or said went wrong).
fn octet_says(h: &Harness, args: &[&str]) -> (bool, String) {
    let output = std::process::Command::new(octet_binary())
        .args(args)
        .current_dir(&h.project)
        .env("OCTET_HOME", h.paths.root())
        .stdin(std::process::Stdio::null())
        .output()
        .expect("could not run octet");
    let text = if output.status.success() { &output.stdout } else { &output.stderr };
    (output.status.success(), String::from_utf8_lossy(text).into_owned())
}

fn octet(h: &Harness, args: &[&str]) -> String {
    let (worked, printed) = octet_says(h, args);
    assert!(worked, "octet {args:?} failed:\n{printed}");
    printed
}

/// What was said, in order: (the user said it, the text).
fn said(events: &[Event]) -> Vec<(bool, String)> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::UserMessage { text, .. } => Some((true, text.clone())),
            EventKind::AssistantMessage { text } => Some((false, text.clone())),
            _ => None,
        })
        .collect()
}

/// Where a kind of event is stored in a thread's log.
fn seq_of(events: &[Event], wanted: impl Fn(&EventKind) -> bool) -> u64 {
    events.iter().find(|event| wanted(&event.kind)).and_then(|event| event.seq).expect("no such event")
}

/// Undo the thread's last message and wait until that is done.
async fn undo_last(h: &mut Harness, thread: &str) {
    h.wait_idle(thread).await;
    let point = h.client.rewind_points(thread).await.unwrap()[0].seq;
    h.client.rewind(thread, point, false).await.unwrap();
    h.until(thread, |kind| matches!(kind, EventKind::Rewound { .. })).await;
    h.wait_idle(thread).await;
}

fn short(id: &str) -> &str {
    &id[id.len() - 8..]
}

#[tokio::test(flavor = "multi_thread")]
async fn words_are_found_in_titles_and_in_what_was_said() {
    let mut h = Harness::start("lib-search").await;
    h.account("claude", "main").await;
    let first = h.thread().await;
    h.ask(&first, "the zebra crossing is broken").await;
    h.ask(&first, "and a giraffe stands on it").await;
    h.client.rename(&first, "Road works").await.unwrap();
    h.wait_idle(&first).await;
    let log = h.history(&first).await;
    let asked =
        seq_of(&log, |kind| matches!(kind, EventKind::UserMessage { text, .. } if text.contains("zebra")));
    let answered =
        seq_of(&log, |kind| matches!(kind, EventKind::AssistantMessage { text } if text.contains("zebra")));
    let places =
        |hits: &[SearchHit]| hits.iter().map(|hit| (hit.thread.clone(), hit.seq)).collect::<Vec<_>>();

    // In a message of the user's, and in the answer to it.
    let hits = h.client.search("ZEBRA", false).await.unwrap();
    assert_eq!(places(&hits), [(first.clone(), Some(asked)), (first.clone(), Some(answered))]);
    assert_eq!(hits[0].snippet, "the zebra crossing is broken");
    assert_eq!(hits[1].snippet, "You said: the zebra crossing is broken");
    assert_eq!(hits[0].title, "Road works");
    assert_eq!(hits[0].project_dir, h.snapshot(&first).await.meta.project_dir);
    assert_eq!(hits[0].ts, log.iter().find(|event| event.seq == Some(asked)).unwrap().ts);
    // Only the answer has both of these words.
    assert_eq!(
        places(&h.client.search("said  zebra", false).await.unwrap()),
        [(first.clone(), Some(answered))]
    );
    // Every word must be there, and in the same message.
    assert!(h.client.search("zebra walrus", false).await.unwrap().is_empty());
    assert!(h.client.search("zebra giraffe", false).await.unwrap().is_empty());
    assert!(h.client.search("   ", false).await.unwrap().is_empty(), "nothing asked, nothing found");
    // In a title: one hit, which is of no message.
    let hits = h.client.search("road", false).await.unwrap();
    assert_eq!(places(&hits), [(first.clone(), None)]);
    assert_eq!(hits[0].snippet, "Road works");

    // What was undone is not found any more.
    h.ask(&first, "a walrus appears").await;
    assert_eq!(h.client.search("walrus", false).await.unwrap().len(), 2);
    undo_last(&mut h, &first).await;
    assert!(h.client.search("walrus", false).await.unwrap().is_empty(), "an undone message was found");
    assert_eq!(h.client.search("zebra", false).await.unwrap().len(), 2);

    // The newest thread comes first; a sub-agent's thread is not looked through.
    let second = h.thread().await;
    h.ask(&second, "the pelican flies over the zebra [delegate::] say pelican").await;
    h.wait_idle(&second).await;
    let hits = h.client.search("zebra", false).await.unwrap();
    assert_eq!(hits[0].thread, second);
    assert!(hits.iter().any(|hit| hit.thread == first));
    let all = h.client.threads(true).await.unwrap();
    let child = all.iter().find(|thread| thread.meta.parent.as_deref() == Some(second.as_str())).unwrap();
    let found = h.client.search("pelican", false).await.unwrap();
    assert!(!found.is_empty() && found.iter().all(|hit| hit.thread == second), "{found:?}");
    assert!(found.iter().all(|hit| hit.thread != child.meta.id));

    // From the command line: the thread's id first, then title · project · text.
    let printed = octet(&h, &["search", "zebra", "crossing"]);
    let line = printed.lines().next().unwrap();
    assert_eq!(line, format!("{}  Road works · project · the zebra crossing is broken", short(&first)));

    // An archived thread is left out unless asked for, and can still be
    // opened from a search result.
    h.client.archive(&second, true).await.unwrap();
    assert!(h.client.search("pelican", false).await.unwrap().is_empty());
    let hits = h.client.search("pelican", true).await.unwrap();
    assert!(!hits.is_empty() && hits.iter().all(|hit| hit.thread == second));
    assert!(octet(&h, &["search", "pelican"]).contains("Nothing found"));
    assert!(octet(&h, &["search", "pelican", "--all"]).contains(short(&second)));
    let (snapshot, events) = h.client.subscribe(&second, 0).await.unwrap();
    assert!(snapshot.meta.archived, "the thread is still archived");
    assert!(said(&events).iter().any(|(user, text)| *user && text.contains("pelican")));
    h.client.unsubscribe(&second).await.unwrap();
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_thread_comes_first() {
    let mut h = Harness::start("lib-pin").await;
    h.account("claude", "main").await;
    let older = h.thread().await;
    h.ask(&older, "the older one").await;
    h.wait_idle(&older).await;
    let newer = h.thread().await;
    h.ask(&newer, "the newer one [delegate::] say hello").await;
    h.wait_idle(&newer).await;
    let child = h
        .client
        .threads(true)
        .await
        .unwrap()
        .into_iter()
        .find(|thread| thread.meta.parent.as_deref() == Some(newer.as_str()))
        .expect("no sub-agent thread")
        .meta
        .id;
    h.wait_idle(&child).await;

    // The ids, top to bottom, as `octet threads` lists them.
    let listed = |h: &Harness| -> Vec<String> {
        octet(h, &["threads"])
            .lines()
            .filter_map(|line| line.split_whitespace().next().map(str::to_string))
            .collect()
    };
    assert_eq!(listed(&h), [short(&newer), short(&child), short(&older)]);

    let told = octet(&h, &["pin", &older]);
    assert!(told.contains("Pinned “the older one”"), "{told}");
    assert_eq!(listed(&h), [short(&older), short(&newer), short(&child)], "the pinned thread is first");
    let printed = octet(&h, &["threads"]);
    let first = printed.lines().next().unwrap();
    assert!(first.contains("★ the older one"), "a pinned thread is marked: {first}");
    assert_eq!(printed.matches('★').count(), 1);
    assert!(h.snapshot(&older).await.meta.pinned);
    assert_eq!(h.client.threads(false).await.unwrap()[0].meta.id, older, "for every window");

    let told = octet(&h, &["unpin", "the older one"]);
    assert!(told.contains("no longer pinned"), "{told}");
    assert_eq!(listed(&h), [short(&newer), short(&child), short(&older)], "back where it was");
    assert!(!h.snapshot(&older).await.meta.pinned);

    // A sub-agent's thread goes where the thread that started it goes.
    let err = h.client.pin(&child, true).await.unwrap_err().to_string();
    assert!(err.contains("sub-agent"), "{err}");
    assert!(!h.snapshot(&child).await.meta.pinned);
    assert!(h.client.pin("no-such-thread", true).await.is_err());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_is_written_out_as_a_document() {
    let mut h = Harness::start("lib-export").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.client.set_permission(&thread, PermissionMode::FullAuto).await.unwrap();
    h.ask(&thread, "hello there").await;
    h.ask(&thread, "[tool] run it").await;
    h.ask(&thread, "this one gets undone").await;
    undo_last(&mut h, &thread).await;

    let text = h.client.export(&thread).await.unwrap();
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("# hello there"));
    assert_eq!(lines.next(), Some(""));
    let about = lines.next().unwrap();
    assert!(about.starts_with("Project folder: ") && about.contains("project · Model: claude · "), "{about}");
    assert!(about.contains(" · Started 20") && about.contains(" · Last active 20"), "{about}");
    // The sections, in the order things were said.
    let parts = [
        "## You\n\nhello there\n",
        "## AI\n\nYou said: hello there\n",
        "## You\n\n[tool] run it\n",
        "## AI\n",
        "> Tool: echo hi\n",
        "The command printed hi.\n",
        "*Went back to an earlier message here; what came after it was undone.*\n",
    ];
    let mut from = 0;
    for part in parts {
        let at =
            text[from..].find(part).unwrap_or_else(|| panic!("`{part}` is missing or out of order:\n{text}"));
        from += at + part.len();
    }
    assert_eq!(from, text.len(), "nothing comes after the line about going back:\n{text}");
    assert!(!text.contains("gets undone"), "the undone part was written out:\n{text}");
    assert_eq!(text.matches("## You").count(), 2);
    assert_eq!(text.matches("## AI").count(), 2);

    // From the command line: printed, or written to a file.
    assert_eq!(octet(&h, &["export", &thread]), text);
    let file = h.project.join("out.md");
    let told = octet(&h, &["export", "hello there", "-o", "out.md"]);
    assert!(told.starts_with("Wrote out.md"), "{told}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);

    // An archived thread can be written out too, and so can one nothing was said in.
    h.client.archive(&thread, true).await.unwrap();
    assert_eq!(h.client.export(&thread).await.unwrap(), text);
    let empty = h.thread().await;
    let text = h.client.export(&empty).await.unwrap();
    assert!(text.starts_with("# New thread\n\nProject folder: ") && text.lines().count() == 3, "{text}");
    assert!(h.client.export("no-such-thread").await.is_err());
    h.finish().await;
}

/// The groups of a usage answer, in an order that does not depend on size.
fn groups(totals: &[UsageTotal]) -> Vec<UsageTotal> {
    let mut groups = totals.to_vec();
    groups.sort_by(|a, b| a.model.cmp(&b.model));
    groups
}

/// The rows of all days added up per group.
fn summed(history: &UsageHistory) -> Vec<UsageTotal> {
    let mut sums: Vec<UsageTotal> = Vec::new();
    for row in history.days.iter().flat_map(|day| &day.rows) {
        match sums.iter_mut().find(|sum| (&sum.provider, &sum.model) == (&row.provider, &row.model)) {
            Some(sum) => {
                sum.turns += row.turns;
                sum.input_tokens += row.input_tokens;
                sum.output_tokens += row.output_tokens;
            }
            None => sums.push(UsageTotal { cost_usd: None, ..row.clone() }),
        }
    }
    groups(&sums)
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_used_is_kept_per_model_and_account() {
    let mut h = Harness::start("lib-usage").await;
    let account = h.account("claude", "main").await;
    let thread = h.thread().await;
    assert!(h.client.usage_history(30).await.unwrap().totals.is_empty(), "nothing was used yet");

    // One turn on the model the thread starts on, two on another.
    let mut expected: Vec<(String, u64, u64, u64)> = Vec::new();
    let mut note = |model: &str, events: &[Event]| {
        let usage = events
            .iter()
            .find_map(|event| match &event.kind {
                EventKind::TurnCompleted { usage, .. } => usage.clone(),
                _ => None,
            })
            .expect("the turn reported no usage");
        assert!(usage.input_tokens > 0 && usage.output_tokens > 0);
        match expected.iter_mut().find(|known| known.0 == model) {
            Some(known) => {
                known.1 += 1;
                known.2 += usage.input_tokens;
                known.3 += usage.output_tokens;
            }
            None => expected.push((model.to_string(), 1, usage.input_tokens, usage.output_tokens)),
        }
    };
    let started_on = h.snapshot(&thread).await.meta.target.model;
    assert_ne!(started_on, "sonnet");
    note(&started_on, &h.ask(&thread, "one").await);
    h.wait_idle(&thread).await;
    h.client.set_target(&thread, Target::new("claude", "sonnet")).await.unwrap();
    note("sonnet", &h.ask(&thread, "two").await);
    note("sonnet", &h.ask(&thread, "three").await);
    h.wait_idle(&thread).await;
    expected.sort();

    let brief = |totals: &[UsageTotal]| -> Vec<(String, u64, u64, u64)> {
        groups(totals)
            .iter()
            .map(|total| {
                assert_eq!(total.provider, "claude");
                assert_eq!(total.account.as_deref(), Some(account.id.as_str()));
                (total.model.clone(), total.turns, total.input_tokens, total.output_tokens)
            })
            .collect()
    };
    let history = h.client.usage_history(30).await.unwrap();
    assert_eq!(brief(&history.totals), expected, "two groups with their turns and tokens");
    assert_eq!(history.totals[0].model, "sonnet", "the largest group first");
    // (One day, unless midnight passed while the test ran.)
    assert!((1..=2).contains(&history.days.len()), "{:?}", history.days);
    assert_eq!(brief(&summed(&history)), expected, "the days add up to the totals");
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    assert_eq!(history.days.last().unwrap().date, today);
    assert!(history.totals.iter().all(|total| total.cost_usd.is_none_or(|cost| cost > 0.0)));
    assert_eq!(h.client.usage_history(1).await.unwrap().days.last().unwrap().date, today);

    // `octet usage`: the table, then where the accounts' limits stand.
    let printed = octet(&h, &["usage", "--days", "7"]);
    assert!(printed.starts_with("Used in the last 7 days\nprovider"), "{printed}");
    let row = printed.lines().find(|line| line.contains("sonnet")).unwrap_or_else(|| panic!("{printed}"));
    let words: Vec<&str> = row.split_whitespace().collect();
    assert_eq!(&words[..4], ["claude", "sonnet", "main", "2"], "{row}");
    assert!(printed.contains(&started_on), "{printed}");
    let after = printed.split_once("\nAccounts now\n").expect("the accounts are missing").1;
    assert!(after.starts_with("claude") && after.contains("main"), "{printed}");

    // A database from before usage was kept has no such table. The engine
    // makes it when it starts and fills it from the threads' logs.
    assert!(octet_engine::stop_engine(&h.paths, false).await.unwrap());
    {
        let db = rusqlite::Connection::open(h.paths.db()).unwrap();
        db.execute_batch("DROP TABLE usage").unwrap();
    }
    h.reconnect().await;
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let restored = h.client.usage_history(30).await.unwrap();
        if brief(&restored.totals) == expected {
            assert_eq!(groups(&restored.totals), groups(&history.totals), "costs and all");
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "the usage was not filled in again: {restored:?}");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    // A turn after that is written down as it finishes, once.
    h.subscribe(&thread, u64::MAX).await;
    h.ask(&thread, "four").await;
    h.wait_idle(&thread).await;
    assert_eq!(turns_kept(&h).await, 4);

    // A turn can finish while no engine is running (during an update, say):
    // its row is missing from the table. The next engine reads the logs
    // that changed since the newest row it has, and writes it down.
    let other = h.thread().await;
    h.ask(&other, "five").await;
    h.wait_idle(&other).await;
    assert_eq!(turns_kept(&h).await, 5);
    assert!(octet_engine::stop_engine(&h.paths, false).await.unwrap());
    {
        let db = rusqlite::Connection::open(h.paths.db()).unwrap();
        assert_eq!(db.execute("DELETE FROM usage WHERE thread = ?1", [&other]).unwrap(), 1);
    }
    h.reconnect().await;
    wait_for_turns(&h, 4, 5).await;

    // A fork's log repeats the turns of the thread it came from. Filled in
    // from the logs, each of them still counts once, for the thread that did it.
    h.wait_idle(&thread).await;
    let fork = h.client.fork(&thread, None).await.unwrap().meta.id;
    assert_eq!(
        count(&h.history(&fork).await, |kind| matches!(kind, EventKind::TurnCompleted { .. })),
        4,
        "the fork's log carries the turns"
    );
    assert!(octet_engine::stop_engine(&h.paths, false).await.unwrap());
    {
        let db = rusqlite::Connection::open(h.paths.db()).unwrap();
        db.execute_batch("DROP TABLE usage").unwrap();
    }
    h.reconnect().await;
    wait_for_turns(&h, 0, 5).await;
    {
        let db = rusqlite::Connection::open(h.paths.db()).unwrap();
        let rows = |id: &String| -> i64 {
            db.query_row("SELECT COUNT(*) FROM usage WHERE thread = ?1", [id], |row| row.get(0)).unwrap()
        };
        assert_eq!((rows(&thread), rows(&other), rows(&fork)), (4, 1, 0));
    }
    // What the fork does itself is its own.
    h.subscribe(&fork, u64::MAX).await;
    h.ask(&fork, "six").await;
    h.wait_idle(&fork).await;
    assert_eq!(turns_kept(&h).await, 6);
    h.finish().await;
}

/// How many finished turns the usage of the last days adds up to.
async fn turns_kept(h: &Harness) -> u64 {
    h.client.usage_history(30).await.unwrap().totals.iter().map(|total| total.turns).sum()
}

/// Wait until a newly started engine has filled in what was missing: the
/// count moves from `before` straight to `wanted`.
async fn wait_for_turns(h: &Harness, before: u64, wanted: u64) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let turns = turns_kept(h).await;
        if turns != before {
            assert_eq!(turns, wanted, "turns were missed or counted twice");
            return;
        }
        assert!(tokio::time::Instant::now() < deadline, "the usage was not filled in again");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

fn write_lines(file: &Path, lines: &[Value]) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(file, text).unwrap();
}

const CLAUDE_CHAT: &str = "11111111-aaaa-4bbb-8ccc-000000000001";
const GONE_CHAT: &str = "22222222-aaaa-4bbb-8ccc-000000000002";
const CODEX_CHAT: &str = "0199aaaa-bbbb-7ccc-8ddd-000000000003";

/// A Claude Code conversation in `cwd`, as Claude Code writes it down.
fn claude_chat(id: &str, cwd: &Path, day: &str, summary: &str) -> Vec<Value> {
    let line = |kind: &str, content: Value, time: &str| {
        json!({ "type": kind, "cwd": cwd, "sessionId": id, "timestamp": format!("{day}T{time}Z"),
                "uuid": time, "message": { "role": kind, "content": content } })
    };
    let mut side = line("user", json!("a helper is asked something else"), "10:00:08");
    side["isSidechain"] = json!(true);
    let mut side_answer =
        line("assistant", json!([{ "type": "text", "text": "the helper's answer" }]), "10:00:09");
    side_answer["isSidechain"] = json!(true);
    vec![
        json!({ "type": "summary", "summary": summary, "leafUuid": "x" }),
        line("user", json!("Fix the login page"), "10:00:00"),
        line(
            "assistant",
            json!([{ "type": "thinking", "thinking": "let me look" }, { "type": "text", "text": "Looking at it." }]),
            "10:00:05",
        ),
        line(
            "assistant",
            json!([{ "type": "tool_use", "id": "t1", "name": "Read", "input": {} }]),
            "10:00:06",
        ),
        line(
            "user",
            json!([{ "type": "tool_result", "tool_use_id": "t1", "content": "the file" }]),
            "10:00:07",
        ),
        side,
        side_answer,
        line("assistant", json!([{ "type": "text", "text": "It is fixed." }]), "10:00:20"),
    ]
}

/// A Codex conversation in `cwd`, as Codex writes it down.
fn codex_chat(id: &str, cwd: &Path) -> Vec<Value> {
    let message = |role: &str, kind: &str, text: &str, time: &str| {
        json!({ "timestamp": format!("2026-03-02T{time}Z"), "type": "response_item",
                "payload": { "type": "message", "role": role, "content": [{ "type": kind, "text": text }] } })
    };
    vec![
        json!({ "timestamp": "2026-03-02T08:00:00Z", "type": "session_meta",
                "payload": { "id": id, "cwd": cwd, "originator": "codex_cli_rs" } }),
        message(
            "user",
            "input_text",
            "<environment_context>\n<cwd>somewhere</cwd>\n</environment_context>",
            "08:00:01",
        ),
        message("user", "input_text", "Add a health check", "08:00:02"),
        json!({ "timestamp": "2026-03-02T08:00:03Z", "type": "response_item",
                "payload": { "type": "function_call", "name": "shell", "arguments": "{}" } }),
        message("assistant", "output_text", "Added /health.", "08:00:09"),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_from_claude_code_and_codex_are_brought_in() {
    let mut h = Harness::start("lib-import").await;
    h.account("claude", "main").await;
    let (claude, codex) = import_dirs();
    let gone = h.project.with_file_name("gone");
    let projects = claude.join("projects");
    write_lines(
        &projects.join("-work-project").join(format!("{CLAUDE_CHAT}.jsonl")),
        &claude_chat(CLAUDE_CHAT, &h.project, "2026-03-01", "Fixing the login page"),
    );
    write_lines(
        &projects.join("-work-gone").join(format!("{GONE_CHAT}.jsonl")),
        &claude_chat(GONE_CHAT, &gone, "2026-02-01", "In a folder that is gone"),
    );
    let rollout = format!("rollout-2026-03-02T08-00-00-{CODEX_CHAT}.jsonl");
    write_lines(
        &codex.join("sessions").join("2026").join("03").join("02").join(rollout),
        &codex_chat(CODEX_CHAT, &h.project),
    );

    // The list: both programs' chats, newest first.
    let chats = h.client.importable(None).await.unwrap();
    let brief: Vec<(&str, &str, &str, u32)> = chats
        .iter()
        .map(|chat| (chat.source.as_str(), chat.id.as_str(), chat.title.as_str(), chat.messages))
        .collect();
    assert_eq!(
        brief,
        [
            ("codex", CODEX_CHAT, "Add a health check", 2),
            ("claude", CLAUDE_CHAT, "Fixing the login page", 3),
            ("claude", GONE_CHAT, "In a folder that is gone", 3),
        ]
    );
    assert_eq!(chats[0].project_dir.as_deref(), Some(h.project.as_path()));
    assert_eq!(chats[1].project_dir.as_deref(), Some(h.project.as_path()));
    assert_eq!(chats[2].project_dir.as_deref(), Some(gone.as_path()));
    assert_eq!(chats[0].updated_at.to_rfc3339(), "2026-03-02T08:00:09+00:00");
    assert_eq!(chats[1].updated_at.to_rfc3339(), "2026-03-01T10:00:20+00:00");
    let only = h.client.importable(Some("codex")).await.unwrap();
    assert_eq!(only.iter().map(|chat| chat.id.as_str()).collect::<Vec<_>>(), [CODEX_CHAT]);
    assert_eq!(h.client.importable(Some("claude")).await.unwrap().len(), 2);
    assert!(h.client.importable(Some("unknown-source")).await.is_err());

    // Wait for background catalog discovery from the stand-in so `ordinary`
    // and `import` observe the same default target rather than racing across
    // fallback (`claude-opus-5-6`) vs discovered (`default`).
    let deadline = std::time::Instant::now() + PATIENCE;
    while !h
        .client
        .catalog(false)
        .await
        .unwrap()
        .iter()
        .any(|c| c.provider == "claude" && c.models.iter().any(|m| m.id == "default"))
    {
        assert!(std::time::Instant::now() < deadline, "stand-in claude catalog never arrived");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    // A Claude Code chat becomes a thread with what was typed and answered.
    let ordinary = h.thread().await;
    let defaults = h.snapshot(&ordinary).await.meta;
    let thread = h.client.import("claude", CLAUDE_CHAT).await.unwrap();
    let id = thread.meta.id.clone();
    assert_eq!(thread.meta.title, "Fixing the login page");
    assert_eq!(thread.meta.project_dir, defaults.project_dir, "in the chat's project folder");
    assert_eq!((&thread.meta.target, &thread.meta.account), (&defaults.target, &defaults.account));
    assert_eq!((thread.meta.isolation, thread.meta.parent.as_ref()), (Isolation::Auto, None));
    assert!(thread.meta.backend_sessions.is_empty() && !thread.meta.archived && !thread.meta.pinned);
    let (_, log) = h.subscribe(&id, 0).await;
    assert_eq!(
        said(&log),
        [
            (true, "Fix the login page".to_string()),
            (false, "Looking at it.".to_string()),
            (false, "It is fixed.".to_string()),
        ]
    );
    assert_eq!(log.len(), 4, "the messages and one line: {log:?}");
    assert_eq!(log.iter().map(|event| event.seq.unwrap()).collect::<Vec<_>>(), [1, 2, 3, 4]);
    let told = "Brought in from Claude Code (3 messages). The next message continues it here.";
    assert!(matches!(&log[3].kind, EventKind::Info { text } if text == told), "{:?}", log[3]);
    assert_eq!(log[0].ts.to_rfc3339(), "2026-03-01T10:00:00+00:00", "at the time it was written");
    assert_eq!(log[2].ts.to_rfc3339(), "2026-03-01T10:00:20+00:00");
    assert!(h.client.threads(false).await.unwrap().iter().any(|listed| listed.meta.id == id));

    // Its first message here briefs the model from the chat so far.
    let answer_text = answer(&h.ask(&id, "and the tests?").await);
    assert!(
        answer_text.starts_with("You said: [Octet] This conversation is being continued"),
        "{answer_text}"
    );
    for earlier in ["Fix the login page", "Looking at it.", "It is fixed."] {
        assert!(answer_text.contains(earlier), "`{earlier}` was not handed on: {answer_text}");
    }
    assert!(!answer_text.contains("helper") && !answer_text.contains("the file"), "{answer_text}");
    assert!(answer_text.ends_with("The user's new message:\n\nand the tests?"), "{answer_text}");
    // After that it is a thread like any other.
    assert_eq!(answer(&h.ask(&id, "thanks").await), "You said: thanks");
    h.wait_idle(&id).await;

    // A Codex chat, without what Codex itself put in the user's place.
    let from_codex = h.client.import("codex", CODEX_CHAT).await.unwrap();
    assert_eq!(from_codex.meta.title, "Add a health check");
    let (_, log) = h.subscribe(&from_codex.meta.id, 0).await;
    assert_eq!(said(&log), [(true, "Add a health check".to_string()), (false, "Added /health.".to_string())]);
    let told = "Brought in from Codex (2 messages). The next message continues it here.";
    assert!(matches!(&log.last().unwrap().kind, EventKind::Info { text } if text == told));

    // Bringing the same chat in again makes another thread.
    let again = h.client.import("codex", CODEX_CHAT).await.unwrap();
    assert_ne!(again.meta.id, from_codex.meta.id);
    assert_eq!(said(&h.history(&again.meta.id).await).len(), 2);

    // What cannot be brought in says why, and makes no thread.
    let before = h.client.threads(true).await.unwrap().len();
    let err = h.client.import("claude", GONE_CHAT).await.unwrap_err().to_string();
    assert!(err.contains("no longer exists") && err.contains("gone"), "{err}");
    let err = h.client.import("claude", "no-such-chat").await.unwrap_err().to_string();
    assert_eq!(err, "There is no such Claude Code chat on this computer any more.");
    // (A Claude Code chat is not found among Codex's.)
    assert!(h.client.import("codex", CLAUDE_CHAT).await.is_err());
    assert!(h.client.import("cursor", CLAUDE_CHAT).await.is_err());
    assert_eq!(h.client.threads(true).await.unwrap().len(), before);
    let left: Vec<_> = std::fs::read_dir(h.paths.threads_dir()).unwrap().flatten().collect();
    assert!(
        left.iter().all(|entry| !entry.file_name().to_string_lossy().starts_with("import-")),
        "a half-made thread was left behind"
    );

    // From the command line: the list, and one by the start of its id.
    let printed = octet(&h, &["import"]);
    let lines: Vec<&str> = printed.lines().collect();
    assert!(lines[0].starts_with(&format!("{CODEX_CHAT} · ")), "{printed}");
    assert!(lines[0].ends_with(" · project · Add a health check"), "{printed}");
    assert!(lines[1].starts_with(CLAUDE_CHAT) && lines[2].ends_with(" · gone · In a folder that is gone"));
    let printed = octet(&h, &["import", "--from", "claude"]);
    assert!(!printed.contains(CODEX_CHAT) && printed.contains(CLAUDE_CHAT), "{printed}");
    let printed = octet(&h, &["import", "0199", "--from", "codex"]);
    let made = printed.split_whitespace().next().unwrap().to_string();
    assert!(printed.lines().next().unwrap().ends_with("Add a health check"), "{printed}");
    assert_eq!(said(&h.history(&made).await).len(), 2);
    let (worked, err) = octet_says(&h, &["import", "2222"]);
    assert!(!worked && err.contains("no longer exists"), "{err}");
    let (worked, err) = octet_says(&h, &["import", "zzzz"]);
    assert!(!worked && err.contains("No chat's id starts with `zzzz`"), "{err}");
    h.finish().await;
}
