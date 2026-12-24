//! Automations (messages Octet sends by itself on a schedule), the mark on
//! threads that have not been looked at, and starting with the computer.
//! The fake agent plays the providers. A "minute" of a schedule lasts one
//! second here, so a run that is due can be watched happening; and the
//! start-up entry is written into the scratch home, never registered.

mod common;

use std::path::Path;
use std::time::Duration;

use chrono::Utc;
use common::*;
use octet_core::event::{Event, EventKind};
use octet_core::model::{Isolation, PermissionMode, Target, ThreadStatus};
use octet_core::proto::{Automation, Schedule, ThreadSnapshot};

/// The same for every test in this file: they share one environment.
const SETTINGS: [(&str, &str); 2] = [("OCTET_AUTOMATION_UNIT_SECS", "1"), ("OCTET_ENGINE_IDLE_SECS", "3")];

async fn start(name: &str) -> Harness {
    Harness::start_with(name, &SETTINGS).await
}

/// An engine with an automation switched on never leaves by itself, so a
/// test that fails half-way would leave one behind for good. This stops it
/// however the test ends.
struct StopAtEnd(std::path::PathBuf);

impl StopAtEnd {
    fn of(h: &Harness) -> Self {
        Self(h.paths.root().to_path_buf())
    }
}

impl Drop for StopAtEnd {
    fn drop(&mut self) {
        let _ = std::process::Command::new(octet_binary())
            .args(["engine", "stop"])
            .env("OCTET_HOME", &self.0)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// Run `octet` in the test project: whether it worked, and what it printed
/// (or said went wrong).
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

fn short(id: &str) -> &str {
    &id[id.len() - 8..]
}

/// An automation as a window sends a new one: no id, nothing about runs.
fn automation(project: &Path, name: &str, prompt: &str, schedule: Schedule) -> Automation {
    Automation {
        id: String::new(),
        name: name.into(),
        prompt: prompt.into(),
        project_dir: project.into(),
        target: None,
        profile: None,
        permission: None,
        isolation: Isolation::Folder,
        schedule,
        enabled: true,
        last_run: None,
        last_thread: None,
        next_run: None,
        reuse_thread: false,
        thread_id: None,
        effort: None,
        last_error: None,
        gate_command: None,
        quiet_if_unchanged: false,
        single_pin: false,
        follow_model: false,
        last_gate_skipped_at: None,
    }
}

/// So far away that it never runs by itself during a test.
fn far() -> Schedule {
    Schedule::Every { minutes: 500_000 }
}

/// Create (or replace) an automation and give back what the engine keeps.
async fn put(h: &Harness, wanted: Automation) -> Automation {
    let (id, name) = (wanted.id.clone(), wanted.name.clone());
    let all = h.client.put_automation(wanted).await.expect("the automation was refused");
    all.into_iter()
        .find(|kept| if id.is_empty() { kept.name == name } else { kept.id == id })
        .expect("the automation is not in the list")
}

async fn kept(h: &Harness, id: &str) -> Automation {
    let all = h.client.automations().await.unwrap();
    all.into_iter().find(|kept| kept.id == id).expect("the automation is gone")
}

/// The threads an automation started, oldest first.
async fn runs(h: &Harness, automation: &str) -> Vec<ThreadSnapshot> {
    let mut runs: Vec<ThreadSnapshot> = h
        .client
        .threads(true)
        .await
        .unwrap()
        .into_iter()
        .filter(|thread| thread.meta.automation.as_deref() == Some(automation))
        .collect();
    runs.sort_by_key(|thread| thread.meta.created_at);
    runs
}

/// Wait until the automation has started `count` threads.
async fn wait_for_runs(h: &Harness, automation: &str, count: usize) -> Vec<ThreadSnapshot> {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let runs = runs(h, automation).await;
        if runs.len() >= count {
            return runs;
        }
        assert!(tokio::time::Instant::now() < deadline, "the automation never ran {count} time(s)");
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

/// Wait until a thread nobody follows has finished: idle, and marked as not
/// looked at yet.
async fn finished_unseen(h: &Harness, thread: &str) -> ThreadSnapshot {
    h.wait_for(thread, |snapshot| snapshot.meta.status == ThreadStatus::Idle && snapshot.meta.unread).await
}

/// What was said in a thread: (the user said it, the text).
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

/// The alerts every test of this file raised so far, as (title, text).
fn alerts_shown() -> Vec<(String, String)> {
    // (The file `common::setup` told every Octet process to write them to.)
    let file = std::env::var_os("OCTET_NOTIFY_FILE").expect("the tests' alerts file is not set");
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .map(|alert| {
            (
                alert["title"].as_str().unwrap_or_default().to_string(),
                alert["text"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn automations_are_checked_listed_changed_and_removed() {
    let h = start("auto-list").await;
    let _stop = StopAtEnd::of(&h);
    let good =
        || automation(&h.project, "Morning summary", "Summarise yesterday", Schedule::Every { minutes: 30 });
    let refused = |wanted: Automation| {
        let client = h.client.clone();
        async move { client.put_automation(wanted).await.unwrap_err().to_string() }
    };

    // Each thing that makes no sense is refused in a sentence.
    let err = refused(Automation { name: "  ".into(), ..good() }).await;
    assert!(err.contains("needs a name"), "{err}");
    let err = refused(Automation { prompt: " \n".into(), ..good() }).await;
    assert!(err.contains("needs a message"), "{err}");
    let err = refused(Automation { project_dir: h.project.join("not-there"), ..good() }).await;
    assert!(err.contains("does not exist"), "{err}");
    let err = refused(Automation { schedule: Schedule::Every { minutes: 4 }, ..good() }).await;
    assert!(err.contains("every 5 minutes"), "{err}");
    let daily = |hour, minute, days: &[u8]| Schedule::Daily { hour, minute, days: days.to_vec() };
    let err = refused(Automation { schedule: daily(24, 0, &[]), ..good() }).await;
    assert!(err.contains("hour must be between 0 and 23"), "{err}");
    let err = refused(Automation { schedule: daily(9, 60, &[]), ..good() }).await;
    assert!(err.contains("minute must be between 0 and 59"), "{err}");
    for days in [[0u8], [8]] {
        let err = refused(Automation { schedule: daily(9, 0, &days), ..good() }).await;
        assert!(err.contains("1 (Monday) to 7 (Sunday)"), "{err}");
    }
    let err = refused(Automation { target: Some(Target::new("nonsense", "x")), ..good() }).await;
    assert!(err.contains("does not know a provider called `nonsense`"), "{err}");
    let err = refused(Automation { profile: Some("nobody".into()), ..good() }).await;
    assert!(err.contains("no Model Profile called `nobody`"), "{err}");
    assert!(h.client.automations().await.unwrap().is_empty(), "nothing that was refused is kept");

    // A good one gets an id and a next run. What a window says about its
    // runs is not believed.
    let before = Utc::now();
    let mut wanted = good();
    wanted.last_thread = Some("made-up".into());
    wanted.last_run = Some(before);
    let made = put(&h, wanted).await;
    assert!(!made.id.is_empty(), "the engine makes the id");
    assert!(made.enabled && made.last_run.is_none() && made.last_thread.is_none(), "{made:?}");
    // Thirty "minutes" from now (a minute lasts a second in these tests).
    let next = made.next_run.expect("no next run");
    assert!(
        next > before + chrono::Duration::seconds(25) && next < Utc::now() + chrono::Duration::seconds(35)
    );

    // A time of day: the next one is within a week, on the minute.
    let mut timed = good();
    timed.name = "Weekly look".into();
    timed.schedule = daily(9, 30, &[3, 1, 3]);
    let timed = put(&h, timed).await;
    assert_eq!(timed.schedule, daily(9, 30, &[1, 3]), "the days are kept in order, each once");
    let next = timed.next_run.expect("no next run").with_timezone(&chrono::Local);
    assert!(next > Utc::now() && next < Utc::now() + chrono::Duration::days(8));
    assert_eq!(next.format("%H:%M:%S").to_string(), "09:30:00");
    assert!(matches!(chrono::Datelike::weekday(&next).number_from_monday(), 1 | 3), "{next}");
    assert_ne!(timed.id, made.id);

    // The same id again replaces it; switched off, nothing is scheduled.
    let mut changed = made.clone();
    changed.name = "Evening summary".into();
    changed.enabled = false;
    let changed = put(&h, changed).await;
    assert_eq!((changed.id.as_str(), changed.name.as_str()), (made.id.as_str(), "Evening summary"));
    assert_eq!(changed.next_run, None);
    let all = h.client.automations().await.unwrap();
    assert_eq!(all.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Evening summary", "Weekly look"]);

    // The same from a terminal.
    let listed = octet(&h, &["automation", "list"]);
    let lines: Vec<&str> = listed.lines().collect();
    assert!(
        lines[0].starts_with(&format!(
            "{}  off  Evening summary · every 30 minutes · switched off",
            short(&made.id)
        )),
        "{listed}"
    );
    assert!(lines[1].contains("on   Weekly look · at 09:30 on Mon, Wed · "), "{listed}");
    let told = octet(&h, &["automation", "enable", "evening summary"]);
    assert!(told.contains("“Evening summary” is switched on: "), "{told}");
    assert!(kept(&h, &made.id).await.next_run.is_some());
    let told = octet(&h, &["automation", "disable", short(&made.id)]);
    assert!(told.contains("“Evening summary” is switched off."), "{told}");
    assert!(!kept(&h, &made.id).await.enabled);

    let project = h.project.to_string_lossy().into_owned();
    let told = octet(
        &h,
        &[
            "automation",
            "add",
            "--name",
            "Tidy",
            "--at",
            "7:05",
            "--days",
            "weekdays",
            "--project",
            &project,
            "--permission",
            "accept_edits",
            "--isolation",
            "copy",
            "--",
            "/tidy",
            "the",
            "folder",
        ],
    );
    assert!(told.contains("on   Tidy · at 07:05 on weekdays · "), "{told}");
    let all = h.client.automations().await.unwrap();
    let tidy = all.iter().find(|a| a.name == "Tidy").expect("not added");
    assert_eq!(tidy.prompt, "/tidy the folder");
    assert_eq!((tidy.permission, tidy.isolation), (Some(PermissionMode::AcceptEdits), Isolation::Copy));
    assert_eq!(tidy.schedule, daily(7, 5, &[1, 2, 3, 4, 5]));
    assert_eq!(std::fs::canonicalize(&tidy.project_dir).unwrap(), std::fs::canonicalize(&h.project).unwrap());
    // One that asks before it acts says so when it is made.
    let told = octet(&h, &["automation", "add", "--name", "Hourly", "--every", "1h", "--", "look", "around"]);
    assert!(told.contains("on   Hourly · every hour · "), "{told}");
    assert!(told.contains("waits for your answer"), "{told}");
    let (worked, told) = octet_says(&h, &["automation", "add", "--name", "Fast", "--every", "1m", "--", "x"]);
    assert!(!worked && told.contains("every 5 minutes"), "{told}");
    let (worked, told) = octet_says(&h, &["automation", "add", "--name", "When", "--at", "25:00", "--", "x"]);
    assert!(!worked && told.contains("not a time of day"), "{told}");

    // Removing, by name or by id.
    let told = octet(&h, &["automation", "remove", "tidy"]);
    assert!(told.contains("Removed the automation “Tidy”"), "{told}");
    let left = h.client.remove_automation(&made.id).await.unwrap();
    assert_eq!(left.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Weekly look", "Hourly"]);
    let err = h.client.remove_automation(&made.id).await.unwrap_err().to_string();
    assert!(err.contains("no such automation"), "{err}");
    let (worked, told) = octet_says(&h, &["automation", "run", "evening summary"]);
    assert!(!worked && told.contains("No automation matches"), "{told}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn running_one_now_starts_a_thread_with_its_settings() {
    let h = start("auto-run").await;
    let _stop = StopAtEnd::of(&h);
    h.account("claude", "main").await;
    h.account("codex", "other").await;
    let codex = h.client.catalog(false).await.unwrap().into_iter().find(|c| c.provider == "codex").unwrap();
    let target = codex.default_target().unwrap();

    // Switched off: it never runs by itself, and can still be run by hand.
    let mut wanted = automation(&h.project, "Night watch", "hello from the automation", far());
    wanted.enabled = false;
    wanted.target = Some(target.clone());
    wanted.permission = Some(PermissionMode::FullAuto);
    wanted.isolation = Isolation::Auto;
    let made = put(&h, wanted).await;
    assert_eq!(made.next_run, None);

    let before = Utc::now();
    let thread = h.client.run_automation(&made.id).await.unwrap();
    let meta = &thread.meta;
    assert_eq!(meta.automation.as_deref(), Some(made.id.as_str()));
    assert_eq!((meta.target.clone(), meta.permission), (target, PermissionMode::FullAuto));
    assert_eq!(meta.account.as_deref(), Some("acct-other"));
    assert!(!meta.unread && meta.parent.is_none());
    // `<name> · 16 Nov 09:00`, by this computer's clock.
    let stamp = meta.created_at.with_timezone(&chrono::Local).format("%-d %b %H:%M").to_string();
    assert_eq!(meta.title, format!("Night watch · {stamp}"));

    // Nobody is watching: when it is done it is marked, and an alert says
    // so however quick it was.
    let done = finished_unseen(&h, &meta.id).await;
    // The project is not a git repository, so `auto` means the folder itself.
    assert_eq!((done.meta.isolation, done.meta.workspace.is_none()), (Isolation::Folder, true));
    let finished = format!("Finished: {}", meta.title);
    assert!(alerts_shown().iter().any(|(title, _)| *title == finished), "{:?}", alerts_shown());
    let events = h.history(&meta.id).await;
    assert_eq!(
        said(&events),
        [
            (true, "hello from the automation".to_string()),
            (false, "You said: hello from the automation".to_string()),
        ]
    );

    // The automation remembers the run; its schedule is as it was.
    let after = kept(&h, &made.id).await;
    assert_eq!(after.last_thread.as_deref(), Some(meta.id.as_str()));
    assert!(after.last_run.is_some_and(|at| at >= before && at <= Utc::now()), "{after:?}");
    assert_eq!((after.next_run, after.enabled), (None, false));

    // In a git project, `auto` gives each run its own copy.
    make_repo(&h.project);
    let again = h.client.run_automation(&made.id).await.unwrap();
    assert_ne!(again.meta.id, meta.id, "every run is a thread of its own");
    let done = finished_unseen(&h, &again.meta.id).await;
    let copy = done.meta.workspace.clone().expect("the run did not get its own copy");
    assert_eq!(done.meta.isolation, Isolation::Copy);
    assert!(copy.root.starts_with(h.paths.worktrees_dir()) && copy.root.is_dir(), "{copy:?}");
    assert!(copy.branch.starts_with("octet/night-watch"), "{}", copy.branch);
    assert_eq!(kept(&h, &made.id).await.last_thread.as_deref(), Some(again.meta.id.as_str()));

    // From a terminal, by name.
    let told = octet(&h, &["automation", "run", "night watch"]);
    assert!(told.contains("Night watch · ") && told.contains("octet inbox"), "{told}");
    let all = wait_for_runs(&h, &made.id, 3).await;
    finished_unseen(&h, &all[2].meta.id).await;

    // One whose copy cannot be made is refused, and leaves no thread behind.
    let plain = h.project.parent().unwrap().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let mut strict = automation(&plain, "Strict", "hello", far());
    strict.isolation = Isolation::Copy;
    let strict = put(&h, strict).await;
    let err = h.client.run_automation(&strict.id).await.unwrap_err().to_string();
    assert!(err.contains("not a git repository"), "{err}");
    assert!(runs(&h, &strict.id).await.is_empty());
    assert!(h.client.run_automation("no-such-automation").await.is_err());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_due_run_happens_by_itself_and_waits_for_the_one_before() {
    let h = start("auto-due").await;
    let _stop = StopAtEnd::of(&h);
    h.account("claude", "main").await;
    // The first run stops half-way and stays there.
    h.hold(true);
    let made = put(&h, automation(&h.project, "Ticker", "[slow] tick", Schedule::Every { minutes: 5 })).await;
    let first_due = made.next_run.expect("no next run");

    // Nobody asks for it: five "minutes" later it runs.
    let first = wait_for_runs(&h, &made.id, 1).await[0].meta.id.clone();
    assert!(Utc::now() >= first_due, "it ran before it was due");
    h.wait_for(&first, |thread| thread.meta.status == ThreadStatus::Running).await;
    let after = kept(&h, &made.id).await;
    assert_eq!(after.last_thread.as_deref(), Some(first.as_str()));
    let second_due = after.next_run.expect("no next run");
    assert!(second_due > first_due);

    // The next time comes while the first run is still working: that run
    // is skipped, and the time after it is scheduled.
    let deadline = tokio::time::Instant::now() + PATIENCE;
    let third_due = loop {
        let next = kept(&h, &made.id).await.next_run.expect("no next run");
        if next > second_due {
            break next;
        }
        assert!(tokio::time::Instant::now() < deadline, "the next time never came");
        tokio::time::sleep(Duration::from_millis(40)).await;
    };
    assert!(Utc::now() >= second_due);
    let so_far = runs(&h, &made.id).await;
    assert_eq!(so_far.len(), 1, "a run was started on top of the one still working");
    assert_eq!(so_far[0].meta.status, ThreadStatus::Running);
    assert_eq!(kept(&h, &made.id).await.last_thread.as_deref(), Some(first.as_str()));

    // Once the first is done, the next due run happens.
    h.hold(false);
    finished_unseen(&h, &first).await;
    let all = wait_for_runs(&h, &made.id, 2).await;
    assert!(Utc::now() >= third_due, "it ran before it was due");
    let second = all[1].meta.id.clone();
    assert_ne!(second, first);

    // Switched off, nothing more comes.
    let mut off = kept(&h, &made.id).await;
    off.enabled = false;
    put(&h, off).await;
    finished_unseen(&h, &second).await;
    let count = runs(&h, &made.id).await.len();
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert_eq!(runs(&h, &made.id).await.len(), count, "a switched-off automation ran");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_missed_while_octet_was_not_running_are_made_up_for_once() {
    let mut h = start("auto-missed").await;
    let _stop = StopAtEnd::of(&h);
    h.account("claude", "main").await;
    let made = put(&h, automation(&h.project, "Catch up", "hello", Schedule::Every { minutes: 6 })).await;
    let due = made.next_run.expect("no next run");

    // The engine is not running for more than two of its times.
    assert!(octet_engine::stop_engine(&h.paths, false).await.unwrap());
    tokio::time::sleep(Duration::from_secs(14)).await;
    assert!(Utc::now() > due + chrono::Duration::seconds(6), "two times were to be missed");
    let stored = runs_after_restart(&mut h, &made.id).await;
    assert_eq!(stored.len(), 1, "one run makes up for all the missed ones");

    // The next one is counted from now, not from the times that were missed.
    let after = kept(&h, &made.id).await;
    assert_eq!(after.last_thread.as_deref(), Some(stored[0].meta.id.as_str()));
    assert!(after.next_run.is_some_and(|next| next > Utc::now()), "{after:?}");
    let mut off = after;
    off.enabled = false;
    put(&h, off).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(runs(&h, &made.id).await.len(), 1);
    finished_unseen(&h, &stored[0].meta.id).await;
    h.finish().await;
}

/// Start the engine again and wait for the automation's first run.
async fn runs_after_restart(h: &mut Harness, automation: &str) -> Vec<ThreadSnapshot> {
    h.reconnect().await;
    assert!(runs(h, automation).await.is_empty(), "it ran before the engine was back");
    wait_for_runs(h, automation, 1).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_that_finishes_unseen_waits_in_the_inbox() {
    let mut h = start("auto-unread").await;
    let _stop = StopAtEnd::of(&h);
    h.account("claude", "main").await;
    assert!(octet(&h, &["inbox"]).contains("Nothing to look at"));

    // A thread no window has open finishes: it is marked.
    let thread = h.client.create_thread(&h.project, None, None, None).await.unwrap().meta.id;
    assert!(!h.snapshot(&thread).await.meta.unread);
    h.client.send(&thread, "the heron report").await.unwrap();
    finished_unseen(&h, &thread).await;
    let newer = h.client.create_thread(&h.project, None, None, None).await.unwrap().meta.id;
    h.client.send(&newer, "the otter report").await.unwrap();
    finished_unseen(&h, &newer).await;

    // `octet inbox` lists what waits, the newest first; `octet threads` marks it.
    let inbox = octet(&h, &["inbox"]);
    let lines: Vec<&str> = inbox.lines().collect();
    assert_eq!(lines.len(), 2, "{inbox}");
    assert!(lines[0].starts_with(short(&newer)) && lines[0].contains("the otter report"), "{inbox}");
    assert!(
        lines[1].starts_with(short(&thread))
            && lines[1].contains("idle")
            && lines[1].contains("the heron report"),
        "{inbox}"
    );
    let listed = octet(&h, &["threads"]);
    assert!(listed.contains("• the heron report") && listed.contains("• the otter report"), "{listed}");

    // Opening a thread is looking at it.
    let (opened, _) = h.subscribe(&thread, u64::MAX).await;
    assert!(!opened.meta.unread);
    assert!(!h.snapshot(&thread).await.meta.unread);
    let inbox = octet(&h, &["inbox"]);
    assert!(!inbox.contains("heron") && inbox.contains("the otter report"), "{inbox}");
    assert!(!octet(&h, &["threads"]).contains("• the heron report"));

    // A thread a window has open never becomes unread by itself.
    h.ask(&thread, "and again").await;
    assert!(!h.wait_idle(&thread).await.meta.unread);

    // By hand, both ways, also for a thread that is open.
    h.client.mark_read(&thread, true).await.unwrap();
    assert!(h.snapshot(&thread).await.meta.unread);
    assert!(octet(&h, &["inbox"]).contains("the heron report"));
    h.client.mark_read(&thread, false).await.unwrap();
    h.client.mark_read(&newer, false).await.unwrap();
    assert!(!h.snapshot(&thread).await.meta.unread && !h.snapshot(&newer).await.meta.unread);
    assert!(octet(&h, &["inbox"]).contains("Nothing to look at"));
    assert!(h.client.mark_read("no-such-thread", false).await.is_err());

    // A thread whose window went away again is like any other.
    h.client.unsubscribe(&thread).await.unwrap();
    h.client.send(&thread, "once more").await.unwrap();
    finished_unseen(&h, &thread).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slash_name_in_an_automation_is_written_out_for_the_ai() {
    let h = start("auto-slash").await;
    let _stop = StopAtEnd::of(&h);
    h.account("claude", "main").await;
    let command = h.project.join(".octet/commands/shout.md");
    std::fs::create_dir_all(command.parent().unwrap()).unwrap();
    std::fs::write(command, "Say this loudly: $ARGUMENTS!").unwrap();

    let made = put(&h, automation(&h.project, "Crier", "/shout the news", far())).await;
    let thread = h.client.run_automation(&made.id).await.unwrap().meta.id;
    let done = finished_unseen(&h, &thread).await;
    assert!(done.meta.title.starts_with("Crier · "), "{}", done.meta.title);
    // The conversation keeps what the automation says; the AI got the command written out.
    assert_eq!(
        said(&h.history(&thread).await),
        [(true, "/shout the news".to_string()), (false, "You said: Say this loudly: the news!".to_string()),]
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn starting_with_the_computer_writes_and_removes_the_start_up_entry() {
    let h = start("auto-start").await;
    let _stop = StopAtEnd::of(&h);
    // Where the tests have the entry written instead of registering it.
    let folder = h.paths.root().join("autostart");
    let entries = || -> Vec<std::path::PathBuf> {
        std::fs::read_dir(&folder)
            .map(|dir| dir.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default()
    };
    assert!(!h.client.settings().await.unwrap().start_with_computer, "off unless asked for");
    assert!(entries().is_empty());

    let mut settings = h.client.settings().await.unwrap();
    settings.start_with_computer = true;
    assert!(h.client.set_settings(settings.clone()).await.unwrap().start_with_computer);
    let written = entries();
    assert_eq!(written.len(), 1, "{written:?}");
    let entry = std::fs::read_to_string(&written[0]).unwrap();
    // It starts the engine of this home, with nothing on screen.
    let home = h.paths.root().to_string_lossy().into_owned();
    assert!(entry.contains(&home), "{entry}");
    if cfg!(target_os = "macos") {
        // A LaunchAgent: its name, then one word of the command on each line.
        let words: Vec<&str> = entry
            .lines()
            .filter_map(|line| line.trim().strip_prefix("<string>")?.strip_suffix("</string>"))
            .collect();
        assert_eq!(words[2..], ["engine", "start", "--home", home.as_str()], "{entry}");
        assert!(entry.contains("<key>RunAtLoad</key>"), "{entry}");
    } else if cfg!(windows) {
        assert!(entry.contains(" engine start --home "), "{entry}");
        assert!(entry.contains(r"\System32\conhost.exe --headless "), "{entry}");
        assert!(!entry.contains('\n'), "one command line: {entry}");
    } else {
        assert!(entry.contains(" engine start --home "), "{entry}");
        assert!(entry.starts_with("[Desktop Entry]") && entry.contains("\nTerminal=false\n"), "{entry}");
    }
    // Other settings leave it alone; switching it off removes it.
    settings.failover = true;
    h.client.set_settings(settings.clone()).await.unwrap();
    assert_eq!(entries().len(), 1);
    let told = octet(&h, &["settings", "start-with-computer", "off"]);
    assert!(told.contains("start-with-computer is now off."), "{told}");
    assert!(entries().is_empty(), "the entry is still there");
    let now = h.client.settings().await.unwrap();
    assert!(!now.start_with_computer && now.failover);
    let told = octet(&h, &["settings", "start-with-computer", "on"]);
    assert!(told.contains("start-with-computer is now on."), "{told}");
    assert_eq!(entries().len(), 1);
    assert!(octet(&h, &["settings"]).contains("start-with-computer  on "));

    // What the entry runs: it leaves the engine running and goes away.
    assert!(octet(&h, &["engine", "start"]).contains("The engine is running."));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_waits_for_an_answer_is_something_to_look_at() {
    let mut h = start("auto-asks").await;
    let _stop = StopAtEnd::of(&h);
    h.account("claude", "main").await;
    // Nothing is said about permission: it asks before it runs a command.
    let mut wanted = automation(&h.project, "Asker", "[tool] run it", far());
    wanted.enabled = false;
    let made = put(&h, wanted).await;
    let thread = h.client.run_automation(&made.id).await.unwrap().meta;
    assert_eq!(thread.permission, PermissionMode::Ask);

    // Nobody is there to answer: the waiting thread is marked, listed and told about.
    let waiting =
        h.wait_for(&thread.id, |t| t.meta.status == ThreadStatus::WaitingApproval && t.meta.unread).await;
    assert_eq!(waiting.meta.status, ThreadStatus::WaitingApproval);
    let inbox = octet(&h, &["inbox"]);
    let line = inbox.lines().next().unwrap_or_default();
    assert!(
        line.starts_with(short(&thread.id)) && line.contains("needs you") && line.contains("Asker · "),
        "{inbox}"
    );
    let asks = format!("Needs your answer: {}", thread.title);
    assert!(alerts_shown().iter().any(|(title, _)| *title == asks), "{:?}", alerts_shown());

    // Opening it is looking at it; it goes on waiting.
    let (opened, events) = h.subscribe(&thread.id, 0).await;
    assert!(!opened.meta.unread);
    assert_eq!(h.snapshot(&thread.id).await.meta.status, ThreadStatus::WaitingApproval);
    assert!(octet(&h, &["inbox"]).contains("Nothing to look at"));

    // Answered by a window that has it open, it finishes without a mark.
    let id = events
        .iter()
        .find_map(|event| match &event.kind {
            EventKind::ApprovalRequest { id, .. } => Some(id.clone()),
            _ => None,
        })
        .expect("the question is not in the thread");
    h.client.approve(&thread.id, &id, octet_core::event::ApprovalDecision::Allow).await.unwrap();
    h.turn(&thread.id).await;
    assert!(!h.wait_idle(&thread.id).await.meta.unread);

    // A thread a window has open is not marked when it starts to wait either.
    h.client.send(&thread.id, "[tool] again").await.unwrap();
    let asked = h.wait_for(&thread.id, |t| t.meta.status == ThreadStatus::WaitingApproval).await;
    assert!(!asked.meta.unread);
    h.client.interrupt(&thread.id).await.unwrap();
    h.finish().await;
}

/// The errors a thread's log holds.
fn problems(events: &[Event]) -> Vec<String> {
    errors(events).into_iter().map(|(_, message)| message).collect()
}

fn could_not_start(name: &str) -> Vec<String> {
    let title = format!("Could not start: {name}");
    alerts_shown().into_iter().filter(|(shown, _)| *shown == title).map(|(_, text)| text).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_cannot_start_says_why_in_its_thread() {
    let h = start("auto-fails").await;
    let _stop = StopAtEnd::of(&h);
    h.account("claude", "main").await;

    // A profile whose only model belongs to a provider with no account.
    let lonely = octet_core::model::Profile {
        alias: "lonely".into(),
        rows: vec![Target::new("codex", "gpt-6.1-sol")],
        accounts: None,
    };
    h.client.put_profile(lonely).await.unwrap();
    let mut wanted = automation(&h.project, "Nobody home", "hello", far());
    wanted.enabled = false;
    wanted.profile = Some("lonely".into());
    let made = put(&h, wanted).await;
    let err = h.client.run_automation(&made.id).await.unwrap_err().to_string();
    assert!(err.contains("has no account it can use"), "{err}");

    // The run has a thread, which says why it did not start.
    let all = runs(&h, &made.id).await;
    assert_eq!(all.len(), 1);
    let failed = &all[0].meta;
    assert_eq!((failed.status, failed.unread), (ThreadStatus::Error, true));
    assert_eq!(failed.profile.as_deref(), Some("lonely"));
    assert_eq!(kept(&h, &made.id).await.last_thread.as_deref(), Some(failed.id.as_str()));
    let told = could_not_start("Nobody home");
    assert_eq!(told.len(), 1, "one alert: {told:?}");
    assert!(told[0].contains("has no account it can use"), "{told:?}");
    assert!(octet(&h, &["inbox"]).contains("Nobody home · "));
    let written = problems(&h.history(&failed.id).await);
    assert_eq!(written.len(), 1, "{written:?}");
    assert!(written[0].contains("The profile “lonely” has no account it can use"), "{written:?}");

    // The same when there is no account at all for the model asked for.
    let mut wanted = automation(&h.project, "No account", "hello", far());
    wanted.enabled = false;
    wanted.target = Some(Target::new("codex", "gpt-6.1-sol"));
    let made = put(&h, wanted).await;
    assert!(h.client.run_automation(&made.id).await.is_err());
    let failed = runs(&h, &made.id).await.remove(0).meta;
    assert_eq!((failed.status, failed.unread), (ThreadStatus::Error, true));
    let written = problems(&h.history(&failed.id).await);
    assert!(written.len() == 1 && written[0].contains("No codex account is connected"), "{written:?}");
    assert_eq!(could_not_start("No account").len(), 1);

    // The project can be copied, but making the copy fails: where Octet
    // keeps the copies there is a file in the way.
    make_repo(&h.project);
    std::fs::write(h.paths.worktrees_dir(), "in the way").unwrap();
    let mut wanted = automation(&h.project, "No room", "hello", far());
    wanted.enabled = false;
    wanted.isolation = Isolation::Copy;
    let made = put(&h, wanted).await;
    // The message was accepted; the copy is made after that.
    let thread = h.client.run_automation(&made.id).await.unwrap().meta.id;
    let failed = h.wait_for(&thread, |t| t.meta.status == ThreadStatus::Error).await.meta;
    assert!(failed.unread && failed.workspace.is_none(), "{failed:?}");
    let told = could_not_start("No room");
    assert_eq!(told.len(), 1, "one alert: {told:?}");
    let written = problems(&h.history(&thread).await);
    assert_eq!(written, told, "the thread says what the alert said");
    assert!(!written[0].trim().is_empty());
    assert_eq!(said(&h.history(&thread).await), [], "nothing was sent");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn changing_when_it_runs_does_not_start_a_run() {
    let h = start("auto-change").await;
    let _stop = StopAtEnd::of(&h);
    h.account("claude", "main").await;
    let made = put(&h, automation(&h.project, "Steady", "hello", far())).await;
    let first = h.client.run_automation(&made.id).await.unwrap().meta.id;
    finished_unseen(&h, &first).await;
    // It last ran a good while ago (a minute lasts a second here).
    tokio::time::sleep(Duration::from_secs(7)).await;

    // Now every 5 "minutes": counted from its last run that would be due
    // already. It counts from now.
    let mut sooner = kept(&h, &made.id).await;
    sooner.schedule = Schedule::Every { minutes: 5 };
    let asked = Utc::now();
    let saved = put(&h, sooner).await;
    let next = saved.next_run.expect("no next run");
    assert!(next >= asked + chrono::Duration::seconds(5), "{next} is not 5 from {asked}");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(runs(&h, &made.id).await.len(), 1, "saving the change started a run");

    // Saved again as it is, its time stays; and then it does run.
    let again = put(&h, saved.clone()).await;
    assert_eq!(again.next_run, saved.next_run);
    let all = wait_for_runs(&h, &made.id, 2).await;
    assert!(Utc::now() >= next, "it ran before it was due");
    let mut off = kept(&h, &made.id).await;
    off.enabled = false;
    put(&h, off).await;
    finished_unseen(&h, &all[1].meta.id).await;
    h.finish().await;
}

/// The engine is watched from outside here: by whether its process lives.
/// (Asking it would be a visit, and a visit is a reason for it to stay.)
#[test]
fn the_engine_stays_for_an_automation_and_leaves_without_one() {
    let wait = |alive: bool, pid: process::Seen, limit: Duration| {
        let deadline = std::time::Instant::now() + limit;
        while pid.runs() != alive {
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        true
    };
    // A window that sets an automation up and closes again.
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (paths, id, pid) = runtime.block_on(async {
        let h = start("auto-idle").await;
        let made = put(&h, automation(&h.project, "Far off", "hello", far())).await;
        // Seen as it answers.
        let pid = process::Seen::now(h.client.status().await.unwrap().pid);
        (h.paths.clone(), made.id, pid)
    });
    runtime.shutdown_timeout(Duration::from_secs(5));
    let _stop = StopAtEnd(paths.root().to_path_buf());

    // Nobody is there and nothing works, for three times as long as the
    // engine waits (3 s here) before it leaves. It stays: it has a job.
    std::thread::sleep(Duration::from_secs(10));
    assert!(pid.runs(), "the engine left although an automation is switched on");

    // Switched off, there is no reason to stay.
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let (client, _notifications) =
            octet_engine::connect_existing(&paths).await.unwrap().expect("the engine is gone");
        assert_eq!(client.status().await.unwrap().pid, pid.pid);
        let mut all = client.automations().await.unwrap();
        let mut off = all.remove(all.iter().position(|kept| kept.id == id).unwrap());
        off.enabled = false;
        client.put_automation(off).await.unwrap();
    });
    runtime.shutdown_timeout(Duration::from_secs(5));
    assert!(wait(false, pid, Duration::from_secs(40)), "the engine stayed although nothing is left to do");
}

#[tokio::test(flavor = "multi_thread")]
async fn once_automation_fires_once_disables_itself_and_rejects_past() {
    let h = start("auto-once").await;
    let _stop = StopAtEnd::of(&h);
    h.account("claude", "main").await;

    // A past timestamp on a new enabled Once automation is refused.
    let past = Utc::now() - chrono::Duration::seconds(60);
    let err = h
        .client
        .put_automation(automation(&h.project, "Too late", "hello", Schedule::Once { at: past }))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("Choose a date and time in the future."), "{err}");

    // A future timestamp runs once and disables itself.
    let future = Utc::now() + chrono::Duration::seconds(2);
    let made =
        put(&h, automation(&h.project, "One shot", "run once please", Schedule::Once { at: future })).await;
    assert!(made.enabled);
    assert_eq!(made.next_run, Some(future));

    let started = wait_for_runs(&h, &made.id, 1).await;
    assert_eq!(started.len(), 1);
    finished_unseen(&h, &started[0].meta.id).await;

    let after = kept(&h, &made.id).await;
    assert!(!after.enabled, "Once automation should disable itself after firing: {after:?}");
    assert_eq!(after.next_run, None);
    assert!(after.last_run.is_some());

    // Wait a moment and confirm no second run starts.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(runs(&h, &made.id).await.len(), 1);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn reuse_thread_clears_and_reuses_same_thread_without_creating_a_second() {
    let h = start("auto-reuse").await;
    let _stop = StopAtEnd::of(&h);
    h.account("claude", "main").await;

    let mut wanted = automation(&h.project, "Daily brief", "first run prompt", far());
    wanted.enabled = false;
    wanted.reuse_thread = true;
    let made = put(&h, wanted).await;
    assert!(made.reuse_thread);
    assert_eq!(made.thread_id, None);

    // First run creates a single thread titled after the automation name.
    let first = h.client.run_automation(&made.id).await.unwrap();
    assert_eq!(first.meta.title, "Daily brief");
    finished_unseen(&h, &first.meta.id).await;

    let after_first = kept(&h, &made.id).await;
    assert_eq!(after_first.thread_id.as_deref(), Some(first.meta.id.as_str()));
    assert_eq!(runs(&h, &made.id).await.len(), 1);

    // Second run reuses the exact same thread and clears the conversation first.
    let second = h.client.run_automation(&made.id).await.unwrap();
    assert_eq!(second.meta.id, first.meta.id, "must reuse the exact same thread_id");
    finished_unseen(&h, &second.meta.id).await;

    assert_eq!(runs(&h, &made.id).await.len(), 1, "must not create a second thread");
    let events = h.history(&first.meta.id).await;
    assert!(
        events.iter().any(|event| matches!(event.kind, EventKind::Cleared)),
        "expected EventKind::Cleared before the second run: {events:?}"
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn automation_effort_applies_to_created_and_reused_threads() {
    let h = start("auto-effort").await;
    let _stop = StopAtEnd::of(&h);
    h.account("claude", "main").await;

    let mut wanted = automation(&h.project, "Deep check", "check thoroughly", far());
    wanted.enabled = false;
    wanted.effort = Some("high".into());
    let made = put(&h, wanted).await;
    assert_eq!(made.effort.as_deref(), Some("high"));

    let thread = h.client.run_automation(&made.id).await.unwrap();
    assert_eq!(thread.meta.target.effort.as_deref(), Some("high"), "{:?}", thread.meta.target);
    finished_unseen(&h, &thread.meta.id).await;
    h.finish().await;
}
