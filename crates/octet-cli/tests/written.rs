//! Thread names and suggested commit messages written by the smallest model
//! of the thread's own account (the switch `written-names`), with the
//! stand-ins answering Octet's one-off questions (see the fake agent's
//! `one_shot`): a name only when the first message says `[name:<text>]`.

mod common;

use std::time::Duration;

use common::*;
use octet_core::model::Target;
use octet_core::proto::Proposal;
use serde_json::Value;

/// How long a one-off run may take in these tests.
const WAIT_MS: &str = "3000";

async fn start(name: &str) -> Harness {
    Harness::start_with(name, &[("OCTET_WRITTEN_WAIT_MS", WAIT_MS)]).await
}

/// The one-off runs of `who` (`claude-one-shot`, `codex-one-shot`) so far.
fn one_shots(h: &Harness, who: &str) -> Vec<Value> {
    h.fake_record().into_iter().filter(|entry| entry["who"] == who).collect()
}

fn args_of(entry: &Value) -> Vec<String> {
    serde_json::from_value(entry["args"].clone()).expect("the start has its arguments")
}

/// The question a one-off run got on its standard input; it must have
/// come there only, never among the arguments.
fn question_of(entry: &Value) -> String {
    assert_eq!(entry["in_args"], false, "an argument held the question: {entry}");
    entry["stdin"].as_str().expect("the question came on standard input").to_string()
}

/// Bits of a question that no argument may hold.
fn none_of_it_in(args: &[String], bits: &[&str]) {
    for bit in bits {
        assert!(!args.iter().any(|arg| arg.contains(bit)), "`{bit}` among the arguments: {args:?}");
    }
}

fn value_after(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|arg| arg == flag).and_then(|at| args.get(at + 1)).cloned()
}

async fn thread_on(h: &Harness, target: Target, account: Option<&str>) -> String {
    let thread = h
        .client
        .create_thread(&h.project, Some(target), account.map(str::to_string), None)
        .await
        .unwrap()
        .meta
        .id;
    h.client.subscribe(&thread, 0).await.unwrap();
    thread
}

/// Give a thread time to be named, should anything name it.
async fn a_while() {
    tokio::time::sleep(Duration::from_millis(2500)).await;
}

/// The folders the one-off runs worked in: none once they are done.
fn left_over(h: &Harness) -> Vec<String> {
    std::fs::read_dir(h.paths.one_answer_dir())
        .map(|dir| dir.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default()
}

/// Wait until the stand-in `who` was started for a one-off question.
async fn until_asked(h: &Harness, who: &str) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while one_shots(h, who).is_empty() {
        assert!(tokio::time::Instant::now() < deadline, "{who} was never asked");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn until_cleared(h: &Harness) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while !left_over(h).is_empty() {
        assert!(tokio::time::Instant::now() < deadline, "left behind: {:?}", left_over(h));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_code_thread_is_named_by_its_small_model() {
    let mut h = start("written-claude").await;
    let account = h.account("claude", "main").await;
    let thread = h.thread().await;
    // A message with what a command line would mangle: a line break, a
    // variable of cmd.exe's, quotes and an ampersand.
    let message = "[name:Fix the login page] the login page is broken\nsee %PATH% and a \"quote\" & more";
    let events = h.ask(&thread, message).await;
    assert_eq!(answer(&events), format!("You said: {message}"));
    // At once the first line, as always ...
    let first = h.snapshot(&thread).await;
    assert!(first.meta.title_auto, "the name is Octet's");

    // ... and then the small model's, cleaned of its label, quotes and full stop.
    let named = h.wait_for(&thread, |snapshot| snapshot.meta.title == "Fix the login page").await;
    assert!(named.meta.title_auto, "a written name is still Octet's, not the person's");

    let runs = one_shots(&h, "claude-one-shot");
    assert_eq!(runs.len(), 1, "{runs:?}");
    let args = args_of(&runs[0]);
    assert_eq!(&args[..3], ["-p", "--input-format", "text"], "{args:?}");
    // The question came on standard input, whole: never among the arguments.
    let question = question_of(&runs[0]);
    assert!(question.contains(&format!("<<<\n{message}\n>>>")), "the message, whole: {question}");
    assert!(question.contains(&format!("You said: {message}")), "the answer is in the question: {question}");
    none_of_it_in(&args, &["[name:", "%PATH%", "\"quote\"", "& more", "You said", "Write a short name"]);
    assert_eq!(value_after(&args, "--model").as_deref(), Some("haiku"), "the smallest model: {args:?}");
    assert_eq!(value_after(&args, "--output-format").as_deref(), Some("json"));
    assert_eq!(value_after(&args, "--tools").as_deref(), Some(""), "no tools: {args:?}");
    assert_eq!(args.last().map(String::as_str), Some(""), "`--tools \"\"` comes last: {args:?}");
    assert!(args.contains(&"--no-session-persistence".to_string()), "nothing kept: {args:?}");
    assert!(args.contains(&"--strict-mcp-config".to_string()), "no tool servers: {args:?}");
    assert_eq!(runs[0]["settings"], serde_json::json!({ "disableAllHooks": true }), "hooks off");
    let profile = runs[0]["profile"].as_str().expect("started with the account's folder");
    assert_eq!(std::path::Path::new(profile), h.login_folder(&account), "the thread's own account");
    let cwd = runs[0]["cwd"].as_str().unwrap();
    assert!(std::path::Path::new(cwd).starts_with(h.paths.one_answer_dir()), "not in the project: {cwd}");
    until_cleared(&h).await;

    // Never again: the next turns leave the name be.
    h.ask(&thread, "[name:Something else] more").await;
    a_while().await;
    assert_eq!(h.snapshot(&thread).await.meta.title, "Fix the login page");
    assert_eq!(one_shots(&h, "claude-one-shot").len(), 1);
    // The conversation itself never saw any of it.
    let history = h.history(&thread).await;
    assert!(!format!("{history:?}").contains("Write a short name"), "{history:?}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_the_person_renamed_keeps_its_name() {
    let mut h = start("written-renamed").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.hold(true);
    h.client.send(&thread, "[slow] [name:Not this one] a long job").await.unwrap();
    h.until(&thread, |kind| matches!(kind, octet_core::event::EventKind::AssistantDelta { .. })).await;
    // Renamed while the first answer is on its way.
    let renamed = h.client.rename(&thread, "My own name").await.unwrap();
    assert!(!renamed.meta.title_auto, "the person's name is theirs");
    h.hold(false);
    h.turn(&thread).await;
    a_while().await;
    let snapshot = h.snapshot(&thread).await;
    assert_eq!(snapshot.meta.title, "My own name");
    assert!(!snapshot.meta.title_auto);
    assert!(one_shots(&h, "claude-one-shot").is_empty(), "nobody was asked to name it");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_small_model_leaves_the_first_line_and_holds_nothing_up() {
    let mut h = start("written-slow").await;
    h.account("claude", "main").await;
    std::fs::write(h.paths.root().join("fake-one-answer-slow"), "").unwrap();
    let thread = h.thread().await;
    h.ask(&thread, "[name:Too late] first question").await;
    // While it is being asked, the thread goes on as ever.
    let started = tokio::time::Instant::now();
    let events = h.ask(&thread, "second question").await;
    assert_eq!(answer(&events), "You said: second question");
    assert!(started.elapsed() < Duration::from_secs(3), "the turn was held up: {:?}", started.elapsed());
    until_asked(&h, "claude-one-shot").await;

    // Given up on (and ended: its folder can go) after the time it has.
    until_cleared(&h).await;
    let snapshot = h.snapshot(&thread).await;
    assert_eq!(snapshot.meta.title, "[name:Too late] first question");
    assert!(snapshot.meta.title_auto);
    a_while().await;
    assert_eq!(one_shots(&h, "claude-one-shot").len(), 1, "tried once only");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_small_model_changes_nothing() {
    let mut h = start("written-fail").await;
    h.account("claude", "main").await;
    std::fs::write(h.paths.root().join("fake-one-answer-fail"), "").unwrap();
    let thread = h.thread().await;
    h.ask(&thread, "[name:Never] a question").await;
    until_asked(&h, "claude-one-shot").await;
    until_cleared(&h).await;
    a_while().await;
    assert_eq!(h.snapshot(&thread).await.meta.title, "[name:Never] a question");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn with_the_switch_off_nobody_is_asked() {
    let mut h = start("written-off").await;
    h.account("claude", "main").await;
    make_repo(&h.project);
    let (ok, said) = h.octet(&["settings", "written-names", "off"]);
    assert!(ok, "{said}");
    assert!(!h.client.settings().await.unwrap().written_names);
    let (_, listed) = h.octet(&["settings"]);
    assert!(listed.contains("written-names"), "{listed}");

    let thread = h.thread().await;
    h.ask(&thread, "[name:Not written] [write:made.txt=by the thread]").await;
    a_while().await;
    assert_eq!(h.snapshot(&thread).await.meta.title, "[name:Not written] [write:made.txt=by the thread]");
    assert_eq!(h.client.propose(&thread, Proposal::Commit).await.unwrap(), None, "no suggestion either");
    assert!(one_shots(&h, "claude-one-shot").is_empty(), "nobody was asked");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_with_no_small_model_is_not_asked() {
    let mut h = start("written-no-small").await;
    let account = h.account("codex", "main").await;
    let thread = thread_on(&h, Target::new("codex", "gpt-fake-sol"), Some(&account.id)).await;
    h.ask(&thread, "[name:Not written] hello").await;
    a_while().await;
    assert_eq!(h.snapshot(&thread).await.meta.title, "[name:Not written] hello");
    assert!(one_shots(&h, "codex-one-shot").is_empty(), "no small model, no run");
    assert!(one_shots(&h, "claude-one-shot").is_empty(), "never another account");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_thread_is_named_by_its_small_model() {
    let mut h = start("written-codex").await;
    std::fs::write(h.paths.root().join("fake-codex-mini"), "").unwrap();
    let account = h.account("codex", "main").await;
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let catalog = h.client.catalog(false).await.unwrap();
        if catalog.iter().any(|entry| entry.models.iter().any(|model| model.id == "gpt-fake-mini")) {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "the small model was never listed");
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    let thread = thread_on(&h, Target::new("codex", "gpt-fake-sol"), Some(&account.id)).await;
    let message = "[name:Tidy the tests] please\n%PATH% \"quoted\" & more";
    h.ask(&thread, message).await;
    h.wait_for(&thread, |snapshot| snapshot.meta.title == "Tidy the tests").await;
    let runs = one_shots(&h, "codex-one-shot");
    assert_eq!(runs.len(), 1, "{runs:?}");
    let args = args_of(&runs[0]);
    assert_eq!(args[0], "exec");
    assert!(args.contains(&"--ephemeral".to_string()), "nothing kept: {args:?}");
    assert_eq!(value_after(&args, "--sandbox").as_deref(), Some("read-only"));
    assert!(args.contains(&"--ignore-user-config".to_string()), "{args:?}");
    assert_eq!(value_after(&args, "--model").as_deref(), Some("gpt-fake-mini"));
    assert_eq!(args.last().map(String::as_str), Some("-"), "the prompt from standard input: {args:?}");
    let question = question_of(&runs[0]);
    assert!(question.contains(&format!("<<<\n{message}\n>>>")), "the message, whole: {question}");
    none_of_it_in(&args, &["[name:", "%PATH%", "\"quoted\"", "& more", "Write a short name"]);
    let profile = runs[0]["profile"].as_str().expect("started with the account's folder");
    assert_eq!(std::path::Path::new(profile), h.login_folder(&account));
    until_cleared(&h).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_api_key_account_is_asked_once_without_tools() {
    let mut h = start("written-api").await;
    let api = h.fake_api();
    let account = h.api_account(&api, "anthropic-api", "api-a").await;
    let thread = thread_on(&h, Target::new("anthropic-api", "claude-opus-5-5"), Some(&account.id)).await;
    let events = h.ask(&thread, "[name:Keyed name] hello").await;
    assert_eq!(answer(&events), "You said: [name:Keyed name] hello");
    h.wait_for(&thread, |snapshot| snapshot.meta.title == "Keyed name").await;

    let asked = api.one_shots();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0]["body"]["model"], "claude-haiku-4-5", "the smallest model");
    assert!(asked[0]["body"]["tools"].as_array().is_none_or(Vec::is_empty), "no tools");
    assert_eq!(asked[0]["key"], API_KEY, "the account's own key");
    assert_eq!(api.chats().len(), 1, "the conversation had its one request");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_acp_account_is_not_asked() {
    let mut h = start("written-acp").await;
    h.account("cursor", "main").await;
    let thread = thread_on(&h, Target::new("cursor", "default"), None).await;
    h.ask(&thread, "[name:Not written] hello").await;
    a_while().await;
    assert_eq!(h.snapshot(&thread).await.meta.title, "[name:Not written] hello");
    assert!(left_over(&h).is_empty() && !h.paths.one_answer_dir().exists(), "nothing was started");
    let record = h.fake_record();
    assert!(record.iter().all(|entry| !entry["who"].as_str().unwrap_or_default().ends_with("one-shot")));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_message_is_suggested_from_the_changes_and_nothing_is_committed() {
    let mut h = start("written-commit").await;
    h.account("claude", "main").await;
    make_repo(&h.project);
    let commits_before = git(&h.project, &["rev-list", "--count", "HEAD"]);
    let thread = h.thread().await;
    h.ask(&thread, "[write:feature.txt=new work]").await;
    h.wait_idle(&thread).await;

    let suggested = h.client.propose(&thread, Proposal::Commit).await.unwrap();
    let (title, body) = suggested.expect("a suggestion");
    assert_eq!(title, "Change feature.txt", "the first line, without its full stop");
    assert_eq!(body, "Written from the changes of 1 file(s).");
    let asked = one_shots(&h, "claude-one-shot");
    let entry = asked
        .iter()
        .find(|entry| question_of(entry).contains("Write a git commit message"))
        .expect("asked for a commit message");
    let question = question_of(entry);
    assert!(question.contains("feature.txt (added)"), "{question}");
    assert!(question.contains("+new work"), "the diff: {question}");
    none_of_it_in(&args_of(entry), &["feature.txt", "new work", "Write a git commit message"]);

    // Only suggested: nothing was committed.
    assert_eq!(git(&h.project, &["rev-list", "--count", "HEAD"]), commits_before);
    assert!(git(&h.project, &["status", "--porcelain"]).contains("feature.txt"), "still to commit");

    // A pull request's title and text, likewise.
    let (pr_title, pr_body) =
        h.client.propose(&thread, Proposal::PullRequest).await.unwrap().expect("a suggestion");
    assert_eq!(pr_title, "Change feature.txt");
    assert!(pr_body.starts_with("This changes 1 file(s)"), "{pr_body}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_diff_goes_on_standard_input_cut_to_what_is_sent() {
    let mut h = start("written-big-diff").await;
    h.account("claude", "main").await;
    make_repo(&h.project);
    // 20,000 characters of changes, with what a command line would mangle
    // on every line.
    let text: String = (0..400)
        .map(|n| format!("line {n:03}: %PATH% a \"quote\" & more, padded{}\n", "x".repeat(8)))
        .collect();
    assert_eq!(text.len(), 20_000);
    let thread = h.thread().await;
    h.ask(&thread, &format!("[write:big.txt={text}]")).await;
    h.wait_idle(&thread).await;

    let (title, _) = h.client.propose(&thread, Proposal::Commit).await.unwrap().expect("a suggestion");
    assert_eq!(title, "Change big.txt");
    let entry = one_shots(&h, "claude-one-shot")
        .into_iter()
        .find(|entry| question_of(entry).contains("Write a git commit message"))
        .expect("asked for a commit message");
    let question = question_of(&entry);
    // Whole: every part of the question, up to its end.
    assert!(question.contains("The changed files:\n<<<\nbig.txt (added)\n>>>"), "{question}");
    assert!(question.ends_with(">>>"), "cut short on the way: {}", &question[question.len() - 200..]);
    let changes = question.split("The changes:\n<<<\n").nth(1).and_then(|rest| rest.strip_suffix("\n>>>"));
    let changes = changes.expect("the changes are in the question");
    // The first lines as they are, line breaks and all ...
    assert!(
        changes.contains("+line 000: %PATH% a \"quote\" & more, paddedxxxxxxxx\n+line 001: "),
        "{changes}"
    );
    // ... and no more than the engine sends: 6,000 characters, cut at a line.
    assert!(changes.ends_with("[the rest of the changes is left out]"), "{changes}");
    assert!(
        changes.chars().count() <= 6_000 + "[the rest of the changes is left out]".len(),
        "{}",
        changes.len()
    );
    assert!(!changes.contains("+line 399"), "the end of the diff was sent");
    none_of_it_in(&args_of(&entry), &["%PATH%", "big.txt", "line 000", "& more"]);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_usage_totals_do_not_count_these_runs() {
    let mut h = start("written-usage").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;
    h.ask(&thread, "[name:Counted once] a question").await;
    h.wait_for(&thread, |snapshot| snapshot.meta.title == "Counted once").await;
    until_cleared(&h).await;
    let history = h.client.usage_history(30).await.unwrap();
    let turns: u64 = history.totals.iter().map(|total| total.turns).sum();
    assert_eq!(turns, 1, "the thread's one turn only: {:?}", history.totals);
    assert!(history.totals.iter().all(|total| total.model != "haiku"), "{:?}", history.totals);
    h.finish().await;
}
