//! The shared set in the engine: what the person's machines have in common
//! (Model Profiles, the shared switches, the working rules, their own
//! skills, agents and commands) is listed, handed out and taken in. Two
//! engines in scratch homes stand for two machines; the test plays the
//! link between them. No hub, no network.

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use base64::Engine as _;
use common::*;
use octet_core::model::{Profile, Target};
use octet_core::proto::{
    ConnectAccess, Notification, Request, Response, Settings, SharedEntry, SharedFailure, SharedItem,
    SharedKey,
};
use serde_json::{json, Value};

const NOT_NOW: &str = "This computer does not take shared settings from Connect right now.";

async fn list(h: &Harness) -> Vec<SharedEntry> {
    match h.client.request(Request::SharedList {}).await.unwrap() {
        Response::SharedList { items } => items,
        other => panic!("not a list: {other:?}"),
    }
}

/// What is listed, without the files' times of change (which are each
/// machine's own): what two machines that hold the same list alike.
fn untimed(listed: Vec<SharedEntry>) -> Vec<SharedEntry> {
    listed.into_iter().map(|entry| SharedEntry { changed: None, ..entry }).collect()
}

/// What is listed, as `kind/name`.
async fn names(h: &Harness) -> Vec<String> {
    list(h).await.into_iter().map(|entry| format!("{}/{}", entry.kind, entry.name)).collect()
}

async fn get(h: &Harness, keys: &[(&str, &str)]) -> Vec<SharedItem> {
    let keys = keys.iter().map(|(kind, name)| SharedKey { kind: kind.to_string(), name: name.to_string() });
    match h.client.request(Request::SharedGet { keys: keys.collect() }).await.unwrap() {
        Response::Shared { items } => items,
        other => panic!("not items: {other:?}"),
    }
}

async fn apply(h: &Harness, items: Vec<SharedItem>) -> Vec<SharedFailure> {
    match h.client.request(Request::SharedApply { items }).await.unwrap() {
        Response::SharedApplied { failed } => failed,
        other => panic!("not applied: {other:?}"),
    }
}

fn item(kind: &str, name: &str, content: Value) -> SharedItem {
    SharedItem { kind: kind.into(), name: name.into(), content: Some(content), ..SharedItem::default() }
}

fn gone(kind: &str, name: &str) -> SharedItem {
    SharedItem { kind: kind.into(), name: name.into(), ..SharedItem::default() }
}

/// Carry everything `from` lists over to `to`, the way the link will.
async fn carry(from: &Harness, to: &Harness) -> Vec<SharedFailure> {
    let listed = list(from).await;
    let keys: Vec<(&str, &str)> =
        listed.iter().map(|entry| (entry.kind.as_str(), entry.name.as_str())).collect();
    let items = get(from, &keys).await;
    assert!(items.iter().all(|item| item.content.is_some()), "everything listed has content");
    apply(to, items).await
}

/// Everything the engine told this window since the last time, in order.
async fn told(h: &mut Harness) -> Vec<Notification> {
    // A thread made now: its notice comes after everything asked before.
    let mark = h.client.create_thread(&h.project, None, None, None).await.unwrap().meta.id;
    h.notices_until(|notice| matches!(notice, Notification::Thread(thread) if thread.meta.id == mark)).await
}

fn count(notices: &[Notification], wanted: impl Fn(&Notification) -> bool) -> usize {
    notices.iter().filter(|notice| wanted(notice)).count()
}

fn carried(notice: &Notification) -> bool {
    matches!(notice, Notification::SharedChanged {})
}

fn write(path: std::path::PathBuf, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// Every file under a folder, by its path inside it, with its bytes.
fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn visit(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.map(|entry| entry.unwrap().path()) {
            if entry.is_dir() {
                visit(root, &entry, out);
            } else {
                let inside = entry.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                out.insert(inside, std::fs::read(&entry).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(root, root, &mut out);
    out
}

/// The files of the shared set in a home, with their bytes.
fn shared_files(h: &Harness) -> BTreeMap<String, Vec<u8>> {
    let home = h.paths.root();
    let mut all = BTreeMap::new();
    for folder in ["skills", "agents", "commands"] {
        for (inside, bytes) in tree(&home.join(folder)) {
            all.insert(format!("{folder}/{inside}"), bytes);
        }
    }
    if let Ok(rules) = std::fs::read(h.paths.house_rules_file()) {
        all.insert("house-rules.md".into(), rules);
    }
    all
}

fn changed_at(h: &Harness) -> BTreeMap<String, std::time::SystemTime> {
    let home = h.paths.root();
    shared_files(h)
        .into_keys()
        .map(|inside| {
            let changed = std::fs::metadata(home.join(&inside)).unwrap().modified().unwrap();
            (inside, changed)
        })
        .collect()
}

fn data(bytes: &[u8]) -> Value {
    Value::String(base64::engine::general_purpose::STANDARD.encode(bytes))
}

fn skill_text(name: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: A skill called {name}\n---\n{body}\n")
}

fn package(name: &str, body: &str) -> Value {
    json!({ "files": { "SKILL.md": data(skill_text(name, body).as_bytes()) } })
}

fn profile(alias: &str, model: &str) -> Profile {
    Profile { alias: alias.into(), rows: vec![Target::new("claude", model)], accounts: None }
}

/// A machine with something of every kind.
async fn furnished(name: &str) -> Harness {
    let h = Harness::start(name).await;
    h.client.put_profile(profile("coder", "opus")).await.unwrap();
    let mut second = profile("cheap", "haiku");
    second.rows.push(Target::new("codex", "gpt-5"));
    h.client.put_profile(second).await.unwrap();
    let mut settings = h.client.settings().await.unwrap();
    settings.failover = true;
    settings.notifications = false;
    settings.disabled_skills.insert("tdd".into());
    settings.agent_models.insert("helper".into(), "profile/coder".into());
    settings.voice.words = vec!["Octet".into(), "Codex".into()];
    // Not shared: this stays with the machine.
    settings.stay_on = true;
    h.client.set_settings(settings).await.unwrap();
    h.client.set_house_rules(Some("# My rules\r\n\r\nAlways measure twice.")).await.unwrap();

    let home = h.paths.root();
    write(home.join("skills/review/SKILL.md"), skill_text("review", "Read it all first.").as_bytes());
    write(home.join("skills/review/checklist.md"), b"- names\r\n- tests\r\n");
    write(home.join("skills/packed/SKILL.md"), skill_text("packed", "Use the tool beside this.").as_bytes());
    write(home.join("skills/packed/tools/deep/run.sh"), b"#!/bin/sh\necho hi\n");
    let every_byte: Vec<u8> = (0..=255u8).chain([13, 10, 13, 10, 0]).collect();
    write(home.join("skills/packed/tools/blob.bin"), &every_byte);
    // An empty folder is not kept.
    std::fs::create_dir_all(home.join("skills/packed/empty")).unwrap();
    write(home.join("agents/helper.md"), b"---\nname: helper\ndescription: Helps\n---\nHelp with care.\n");
    write(home.join("commands/shipit.md"), b"Ship what is ready: $ARGUMENTS\n");
    h
}

#[tokio::test(flavor = "multi_thread")]
async fn what_one_machine_has_arrives_whole_on_the_other() {
    let a = furnished("shared-a").await;
    let b = Harness::start("shared-b").await;
    assert_eq!(names(&b).await, Vec::<String>::new(), "a machine that was just set up has nothing to bring");

    let listed = list(&a).await;
    assert_eq!(
        listed.iter().map(|entry| format!("{}/{}", entry.kind, entry.name)).collect::<Vec<_>>(),
        [
            "agent/helper",
            "command/shipit",
            "profile/cheap",
            "profile/coder",
            "rules/rules",
            "setting/agent_models",
            "setting/disabled_skills",
            "setting/failover",
            "setting/notifications",
            "setting/voice_words",
            "skill/packed",
            "skill/review",
        ]
    );
    // The hash is the one function everybody uses, over what `SharedGet` hands out.
    let rules = &get(&a, &[("rules", "rules")]).await[0];
    assert_eq!(rules.content, Some(json!("# My rules\r\n\r\nAlways measure twice.\n")), "as it is on disk");
    let listed_rules = listed.iter().find(|entry| entry.kind == "rules").unwrap();
    assert_eq!(listed_rules.hash, octet_core::shared::hash(rules.content.as_ref().unwrap()));
    let packed = get(&a, &[("skill", "packed")]).await.remove(0).content.unwrap();
    let paths: Vec<&String> = packed["files"].as_object().unwrap().keys().collect();
    assert_eq!(paths, ["SKILL.md", "tools/blob.bin", "tools/deep/run.sh"], "paths inside the folder, with /");

    assert_eq!(carry(&a, &b).await, []);

    assert_eq!(untimed(list(&b).await), untimed(listed.clone()), "hash for hash");
    // The kinds that are files say when they were changed (the newest of a
    // skill's files); those in the engine's state do not.
    for entry in &listed {
        let file = matches!(entry.kind.as_str(), "rules" | "skill" | "agent" | "command");
        assert_eq!(entry.changed.is_some(), file, "{entry:?}");
    }
    let packed_changed = std::fs::metadata(b.paths.root().join("skills/packed/tools/deep/run.sh"))
        .and_then(|meta| meta.modified())
        .map(chrono::DateTime::<chrono::Utc>::from)
        .unwrap();
    let listed_on_b = list(&b).await;
    let packed_on_b = listed_on_b.iter().find(|entry| entry.name == "packed").unwrap();
    assert!(packed_on_b.changed.is_some_and(|changed| changed >= packed_changed), "{packed_on_b:?}");
    assert_eq!(shared_files(&b), shared_files(&a), "byte for byte");
    assert!(!b.paths.root().join("skills/packed/empty").exists());
    // (The order of the profiles is each machine's own; it is no item.)
    let by_name = |mut profiles: Vec<Profile>| {
        profiles.sort_by(|a, b| a.alias.cmp(&b.alias));
        profiles
    };
    assert_eq!(by_name(b.client.profiles().await.unwrap()), by_name(a.client.profiles().await.unwrap()));
    let there = b.client.settings().await.unwrap();
    let here = a.client.settings().await.unwrap();
    assert!(there.failover && !there.notifications);
    assert_eq!(there.disabled_skills, here.disabled_skills);
    assert_eq!(there.agent_models, here.agent_models);
    assert_eq!(there.voice.words, ["Octet", "Codex"]);
    assert!(!there.stay_on, "what is not shared stayed as it was");
    assert_eq!(b.client.house_rules().await.unwrap(), a.client.house_rules().await.unwrap());

    // A thread there can use them.
    let skills = b.client.skills(None).await.unwrap();
    for name in ["review", "packed"] {
        let skill = skills.iter().find(|skill| skill.name == name).unwrap_or_else(|| panic!("no {name}"));
        assert_eq!((skill.source.as_str(), skill.too_big_to_share), ("user", false));
    }
    assert!(b.client.agents(None).await.unwrap().iter().any(|agent| agent.name == "helper"));
    assert!(b.client.commands(None).await.unwrap().iter().any(|command| command.name == "shipit"));
    b.account("claude", "main").await;
    let thread = b.client.create_profile_thread(&b.project, "coder", None).await.unwrap();
    assert_eq!(thread.meta.profile.as_deref(), Some("coder"));
    assert_eq!(thread.meta.target, Target::new("claude", "opus"));

    // A change on one side is one changed hash, and arrives as that.
    write(a.paths.root().join("skills/review/checklist.md"), b"- names\n- tests\n- edge cases\n");
    let after = list(&a).await;
    let differing: Vec<&SharedEntry> = after.iter().filter(|entry| !listed.contains(entry)).collect();
    assert_eq!(differing.len(), 1, "{differing:?}");
    assert_eq!((differing[0].kind.as_str(), differing[0].name.as_str()), ("skill", "review"));
    assert_eq!(apply(&b, get(&a, &[("skill", "review")]).await).await, []);
    assert_eq!(untimed(list(&b).await), untimed(after));
    assert_eq!(shared_files(&b), shared_files(&a));

    a.finish().await;
    b.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_removed_is_removed_there_too() {
    let a = furnished("shared-remove-a").await;
    let b = Harness::start("shared-remove-b").await;
    assert_eq!(carry(&a, &b).await, []);

    let removing = vec![
        gone("profile", "coder"),
        gone("skill", "review"),
        gone("agent", "helper"),
        gone("command", "shipit"),
        gone("rules", "rules"),
        gone("setting", "failover"),
        // Removing what is not there is no failure.
        gone("profile", "never-was"),
        gone("skill", "never-was"),
        gone("agent", "never-was"),
        gone("command", "never-was"),
        gone("setting", "sub_agents"),
    ];
    assert_eq!(apply(&b, removing.clone()).await, []);
    assert_eq!(
        names(&b).await,
        [
            "profile/cheap",
            "setting/agent_models",
            "setting/disabled_skills",
            "setting/notifications",
            "setting/voice_words",
            "skill/packed"
        ]
    );
    let files = shared_files(&b);
    assert!(files.keys().all(|inside| inside.starts_with("skills/packed/")), "{:?}", files.keys());
    assert!(!b.paths.root().join("skills/review").exists());
    let profiles = b.client.profiles().await.unwrap();
    assert_eq!(profiles.iter().map(|profile| profile.alias.as_str()).collect::<Vec<_>>(), ["cheap"]);
    assert!(
        !b.client.settings().await.unwrap().failover,
        "without content a switch is the built-in one again"
    );
    assert!(b.client.house_rules().await.unwrap().starts_with("# House rules"), "the built-in rules again");
    for missing in get(&b, &[("profile", "coder"), ("skill", "review"), ("rules", "rules")]).await {
        assert_eq!(missing.content, None, "{}/{}", missing.kind, missing.name);
    }
    // And once more: nothing is left to remove, and that is fine.
    assert_eq!(apply(&b, removing).await, []);

    a.finish().await;
    b.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_there_already_is_not_written_or_announced_again() {
    let a = furnished("shared-same-a").await;
    let mut b = Harness::start("shared-same-b").await;
    assert_eq!(carry(&a, &b).await, []);
    let first = told(&mut b).await;
    assert!(count(&first, |notice| matches!(notice, Notification::Profiles(_))) >= 1);
    assert_eq!(count(&first, |notice| matches!(notice, Notification::Settings(_))), 1, "stored once");
    assert_eq!(count(&first, carried), 0, "what came from Connect is not carried back");

    // The same again: nothing is written, nothing is said.
    let before = changed_at(&b);
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    assert_eq!(carry(&a, &b).await, []);
    assert_eq!(changed_at(&b), before, "no file was touched");
    let again = told(&mut b).await;
    let quiet = |notice: &Notification| {
        !matches!(
            notice,
            Notification::Profiles(_) | Notification::Settings(_) | Notification::SharedChanged {}
        )
    };
    assert!(again.iter().all(quiet), "{again:?}");

    // A real change: the ordinary notices, and still nothing to carry back.
    let changes = vec![
        item("profile", "coder", json!(profile("coder", "sonnet"))),
        gone("setting", "notifications"),
        item("setting", "sub_agents", json!(false)),
    ];
    assert_eq!(apply(&b, changes).await, []);
    let real = told(&mut b).await;
    let profiles = real.iter().find_map(|notice| match notice {
        Notification::Profiles(profiles) => Some(profiles.clone()),
        _ => None,
    });
    assert!(profiles.unwrap().contains(&profile("coder", "sonnet")));
    let settings: Vec<&Settings> = real
        .iter()
        .filter_map(|notice| match notice {
            Notification::Settings(settings) => Some(settings),
            _ => None,
        })
        .collect();
    assert_eq!(settings.len(), 1);
    assert!(settings[0].notifications && !settings[0].sub_agents);
    assert_eq!(count(&real, carried), 0);

    // A changed file has no notice of its own: the windows are sent the
    // settings, and look at their skills and commands again.
    assert_eq!(apply(&b, vec![item("skill", "review", package("review", "Changed."))]).await, []);
    let files = told(&mut b).await;
    assert_eq!(count(&files, |notice| matches!(notice, Notification::Settings(_))), 1);
    assert_eq!(count(&files, carried), 0);
    assert_eq!(
        tree(&b.paths.root().join("skills/review")).into_keys().collect::<Vec<_>>(),
        ["SKILL.md"],
        "a skill is replaced whole: the file it no longer has is gone"
    );

    a.finish().await;
    b.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_made_here_is_announced_for_the_link() {
    let mut h = Harness::start("shared-changed").await;
    let _ = told(&mut h).await;

    h.client.put_profile(profile("coder", "opus")).await.unwrap();
    assert_eq!(count(&told(&mut h).await, carried), 1, "after ProfilePut");
    h.client.remove_profile("coder").await.unwrap();
    assert_eq!(count(&told(&mut h).await, carried), 1, "after ProfileRemove");
    h.client.set_house_rules(Some("Mine.")).await.unwrap();
    assert_eq!(count(&told(&mut h).await, carried), 1, "after SetHouseRules");
    h.client.set_house_rules(None).await.unwrap();
    assert_eq!(count(&told(&mut h).await, carried), 1, "after the rules were given up");

    // A switch that is shared.
    assert_eq!(names(&h).await, Vec::<String>::new(), "built-in values are no items");
    let mut settings = h.client.settings().await.unwrap();
    settings.failover = true;
    h.client.set_settings(settings.clone()).await.unwrap();
    assert_eq!(count(&told(&mut h).await, carried), 1, "after failover was switched on");
    assert_eq!(names(&h).await, ["setting/failover"]);
    assert_eq!(get(&h, &[("setting", "failover")]).await[0].content, Some(json!(true)));

    // One that is not: the settings are told, but there is nothing to carry.
    settings.stay_on = true;
    h.client.set_settings(settings.clone()).await.unwrap();
    let kept = told(&mut h).await;
    assert_eq!(count(&kept, |notice| matches!(notice, Notification::Settings(_))), 1);
    assert_eq!(count(&kept, carried), 0, "stay_on stays with this machine");
    // Nor when the same settings are stored again.
    h.client.set_settings(settings.clone()).await.unwrap();
    assert_eq!(count(&told(&mut h).await, carried), 0);

    // Back to the built-in value: carried (it is a change), and no item any more.
    settings.failover = false;
    h.client.set_settings(settings).await.unwrap();
    assert_eq!(count(&told(&mut h).await, carried), 1);
    assert_eq!(names(&h).await, Vec::<String>::new());
    assert_eq!(get(&h, &[("setting", "failover")]).await[0].content, None, "not here");

    // Taken in from Connect, a switch is set; without content it is reset.
    assert_eq!(apply(&h, vec![item("setting", "failover", json!(true))]).await, []);
    assert!(h.client.settings().await.unwrap().failover);
    assert_eq!(names(&h).await, ["setting/failover"]);
    assert_eq!(apply(&h, vec![gone("setting", "failover")]).await, []);
    assert!(!h.client.settings().await.unwrap().failover);
    assert_eq!(names(&h).await, Vec::<String>::new());
    assert_eq!(count(&told(&mut h).await, carried), 0);

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_stays_with_a_machine_is_never_taken_from_another() {
    let h = Harness::start("shared-never").await;
    let mut settings = h.client.settings().await.unwrap();
    settings.stay_on = true;
    settings.projects_dir = Some(h.paths.root().join("local-projects"));
    let own = h.client.set_settings(settings).await.unwrap();
    assert!(own.stay_on && !own.start_with_computer);
    assert_eq!(own.connect, ConnectAccess::Everything);

    let failed = apply(
        &h,
        vec![
            item("setting", "stay_on", json!(false)),
            item("setting", "connect", json!("look")),
            item("setting", "start_with_computer", json!(true)),
            gone("setting", "stay_on"),
            item("setting", "trusted_mcp_projects", json!(["/somewhere"])),
            item("setting", "local_mcp_servers", json!(["other"])),
            item("setting", "voice", json!({ "model": "tiny", "language": "sv", "words": ["x"] })),
            item("setting", "disabled_skills", json!(["tdd"])),
            item("setting", "finish_sound", json!(false)),
            item("setting", "enter_steers", json!(true)),
            item("setting", "shortcuts", json!({ "new_thread": "Alt+N" })),
            item("setting", "claude_keeps_memory", json!(true)),
        ],
    )
    .await;
    let refused: Vec<&str> = failed.iter().map(|failure| failure.name.as_str()).collect();
    assert_eq!(
        refused,
        [
            "stay_on",
            "connect",
            "start_with_computer",
            "stay_on",
            "trusted_mcp_projects",
            "local_mcp_servers",
            "voice"
        ]
    );
    for failure in &failed {
        assert_eq!(
            failure.why,
            format!("`{}` is not a setting that is shared between your machines.", failure.name)
        );
    }
    let after = h.client.settings().await.unwrap();
    assert!(after.disabled_skills.contains("tdd"), "the shared settings were taken");
    assert!(!after.finish_sound);
    assert!(after.enter_steers);
    assert_eq!(after.shortcuts.get("new_thread"), Some(&Some("Alt+N".to_string())));
    assert!(after.claude_keeps_memory);
    let mut expected = own.clone();
    expected.disabled_skills.insert("tdd".into());
    expected.finish_sound = false;
    expected.enter_steers = true;
    expected.shortcuts.insert("new_thread".into(), Some("Alt+N".into()));
    expected.claude_keeps_memory = true;
    assert_eq!(after, expected, "and nothing else was disturbed");
    assert_eq!(
        names(&h).await,
        [
            "setting/claude_keeps_memory",
            "setting/disabled_skills",
            "setting/enter_steers",
            "setting/finish_sound",
            "setting/shortcuts",
        ],
        "what stays here is not listed either"
    );
    for name in ["stay_on", "connect", "start_with_computer", "local_mcp_servers"] {
        assert_eq!(get(&h, &[("setting", name)]).await[0].content, None, "{name} is not handed out");
    }

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_item_is_refused_with_a_sentence_and_the_good_ones_are_taken() {
    let h = Harness::start("shared-bad").await;
    let home = h.paths.root().to_path_buf();
    let skill = data(skill_text("x", "Do.").as_bytes());
    let outside = |path: &str| json!({ "files": { "SKILL.md": skill, path: data(b"gotcha") } });
    let absolute = if cfg!(windows) { "C:\\octet-shared-test-x" } else { "/tmp/octet-shared-test-x" };
    let many: serde_json::Map<String, Value> = (0..201)
        .map(|n| (if n == 0 { "SKILL.md".to_string() } else { format!("f{n}") }, skill.clone()))
        .collect();
    let heavy = json!({ "files": { "SKILL.md": skill, "big.bin": data(&vec![1u8; 1024 * 1024]) } });

    let failed = apply(
        &h,
        vec![
            item("skill", "up", outside("../x")),
            item("skill", "deeper", outside("a/../../../x")),
            item("skill", "absolute", outside(absolute)),
            item("skill", "rooted", outside("/x")),
            item("skill", "a/b", package("x", "Do.")),
            item("skill", "..", package("x", "Do.")),
            item("agent", "../escaped", json!("text")),
            item("command", "a\\b", json!("text")),
            item("rules", "other", json!("text")),
            item("skill", "many", json!({ "files": many })),
            item("skill", "heavy", heavy),
            item("skill", "headless", json!({ "files": { "notes.md": skill } })),
            item("skill", "garbled", json!({ "files": { "SKILL.md": "*** not base64 ***" } })),
            item("agent", "numbers", json!(42)),
            item("setting", "failover", json!("yes please")),
            item("setting", "disabled_skills", json!({ "tdd": true })),
            item("profile", "nameless", json!({ "alias": "nameless", "rows": [] })),
            item("profile", "wrong", json!(profile("other", "opus"))),
            item("profile", "claude", json!(profile("claude", "opus"))),
            item("profile", "odd", json!("text")),
            item("hologram", "x", json!({ "anything": true })),
            gone("hologram", "y"),
            // The good ones, in between and after.
            item("agent", "fine", json!("---\nname: fine\ndescription: ok\n---\nBe fine.\n")),
            item("skill", "good", package("good", "Do good.")),
            item("setting", "sub_agents", json!(false)),
            item("profile", "coder", json!(profile("coder", "opus"))),
        ],
    )
    .await;

    let said: BTreeMap<String, &str> = failed
        .iter()
        .map(|failure| (format!("{}/{}", failure.kind, failure.name), failure.why.as_str()))
        .collect();
    let order: Vec<String> =
        failed.iter().map(|failure| format!("{}/{}", failure.kind, failure.name)).collect();
    assert_eq!(
        order,
        [
            "skill/up",
            "skill/deeper",
            "skill/absolute",
            "skill/rooted",
            "skill/a/b",
            "skill/..",
            "agent/../escaped",
            "command/a\\b",
            "rules/other",
            "skill/many",
            "skill/heavy",
            "skill/headless",
            "skill/garbled",
            "agent/numbers",
            "setting/failover",
            "setting/disabled_skills",
            "profile/nameless",
            "profile/wrong",
            "profile/claude",
            "profile/odd",
            "hologram/x",
            "hologram/y",
        ],
        "in the order they were sent: {failed:#?}"
    );
    for inside in ["skill/up", "skill/deeper", "skill/absolute", "skill/rooted"] {
        assert!(
            said[inside].contains("is not a place inside a skill's folder"),
            "{inside}: {}",
            said[inside]
        );
    }
    for name in ["skill/a/b", "skill/..", "agent/../escaped", "command/a\\b"] {
        assert!(said[name].contains("is not a name a shared"), "{name}: {}", said[name]);
    }
    assert_eq!(said["rules/other"], "The working rules have one name, `rules`.");
    assert_eq!(
        said["skill/many"],
        "The skill `many` has 201 files; a shared skill holds at most 200 files and 1 MiB."
    );
    assert_eq!(
        said["skill/heavy"],
        "The skill `heavy` is too big; a shared skill holds at most 200 files and 1 MiB."
    );
    assert_eq!(said["skill/headless"], "The skill `headless` has no SKILL.md, and a skill needs one.");
    assert_eq!(said["skill/garbled"], "The skill `garbled` came in a form this Octet does not know.");
    assert_eq!(said["agent/numbers"], "The agent `numbers` came in a form this Octet does not know.");
    assert_eq!(said["setting/failover"], "The setting `failover` came in a form this Octet does not know.");
    assert_eq!(
        said["setting/disabled_skills"],
        "The setting `disabled_skills` came in a form this Octet does not know."
    );
    assert_eq!(said["profile/nameless"], "A profile needs at least one model.", "the rules of ProfilePut");
    assert!(said["profile/wrong"].contains("another name inside"), "{}", said["profile/wrong"]);
    assert!(said["profile/claude"].contains("is the name of a provider"), "{}", said["profile/claude"]);
    assert_eq!(said["profile/odd"], "The Model Profile `odd` came in a form this Octet does not know.");
    for unknown in ["hologram/x", "hologram/y"] {
        assert_eq!(said[unknown], "This Octet does not know what a shared `hologram` is; update Octet here.");
    }

    // The good ones were taken …
    assert_eq!(
        names(&h).await,
        ["agent/fine", "profile/coder", "setting/sub_agents", "skill/good"],
        "and nothing else is there"
    );
    // … and nothing was written anywhere it should not be.
    let skills: Vec<String> = std::fs::read_dir(home.join("skills"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(skills, ["good"], "no other folder, and nothing left over from writing");
    assert_eq!(tree(&home.join("agents")).into_keys().collect::<Vec<_>>(), ["fine.md"]);
    assert!(!home.join("commands").exists() || tree(&home.join("commands")).is_empty());
    assert!(!h.paths.house_rules_file().exists());
    for stray in [home.join("x"), home.join("escaped.md"), home.join("skills").join("x"), absolute.into()] {
        assert!(!stray.exists(), "{} was written", stray.display());
    }
    assert!(!home.parent().unwrap().join("x").exists());
    // A kind nobody knows is simply not here when it is asked for.
    assert_eq!(get(&h, &[("hologram", "x"), ("skill", "../x"), ("agent", "..")]).await.len(), 3);
    assert!(get(&h, &[("hologram", "x"), ("skill", "../x"), ("agent", "..")])
        .await
        .iter()
        .all(|item| item.content.is_none()));

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skill_that_cannot_be_written_whole_leaves_the_old_one_whole() {
    let h = Harness::start("shared-half").await;
    let home = h.paths.root().to_path_buf();
    write(home.join("skills/review/SKILL.md"), skill_text("review", "The old one.").as_bytes());
    write(home.join("skills/review/notes/keep.md"), b"old notes\n");
    let old = tree(&home.join("skills/review"));
    let listed = list(&h).await;

    // `a` is a file and a folder at once: the first files are written,
    // then writing fails.
    let broken = json!({ "files": {
        "SKILL.md": data(skill_text("review", "The new one.").as_bytes()),
        "a": data(b"a file"),
        "a/b": data(b"a file inside that file"),
    } });
    let failed = apply(&h, vec![item("skill", "review", broken)]).await;
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(failed[0].why.starts_with("Octet could not write the skill `review`: "), "{}", failed[0].why);

    assert_eq!(tree(&home.join("skills/review")), old, "the old skill is whole");
    assert_eq!(list(&h).await, listed);
    let folders: Vec<String> = std::fs::read_dir(home.join("skills"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(folders, ["review"], "nothing half-written is left beside it");
    let skills = h.client.skills(None).await.unwrap();
    assert_eq!(skills.iter().filter(|skill| skill.name == "review").count(), 1);

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_does_not_trust_connect_fully_takes_nothing() {
    let a = furnished("shared-switch-a").await;
    let b = Harness::start("shared-switch-b").await;
    let items = {
        let listed = list(&a).await;
        let keys: Vec<(&str, &str)> =
            listed.iter().map(|entry| (entry.kind.as_str(), entry.name.as_str())).collect();
        get(&a, &keys).await
    };
    for switch in [ConnectAccess::Look, ConnectAccess::Copy] {
        let mut settings = b.client.settings().await.unwrap();
        settings.connect = switch;
        b.client.set_settings(settings.clone()).await.unwrap();

        let refused = b.client.request(Request::SharedApply { items: items.clone() }).await.unwrap_err();
        assert_eq!(refused.to_string(), NOT_NOW, "{switch:?}");
        assert_eq!(names(&b).await, Vec::<String>::new(), "{switch:?}: the list still answers, and is empty");
        assert_eq!(shared_files(&b), BTreeMap::new(), "{switch:?}: nothing was written");
        assert_eq!(b.client.profiles().await.unwrap(), []);
        assert_eq!(b.client.settings().await.unwrap(), settings);
        // What it has can still be read (the link decides what to do with it).
        assert_eq!(get(&b, &[("rules", "rules")]).await[0].content, None);
    }
    let mut settings = b.client.settings().await.unwrap();
    settings.connect = ConnectAccess::Everything;
    b.client.set_settings(settings).await.unwrap();
    assert_eq!(apply(&b, items).await, []);
    assert_eq!(untimed(list(&b).await), untimed(list(&a).await));

    a.finish().await;
    b.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_changed_by_hand_shows_at_the_next_ask() {
    let h = furnished("shared-hand").await;
    let home = h.paths.root().to_path_buf();
    let first = list(&h).await;
    assert_eq!(list(&h).await, first, "asked again, nothing was changed");
    let hash_of = |listed: &[SharedEntry], kind: &str, name: &str| {
        listed.iter().find(|entry| entry.kind == kind && entry.name == name).map(|entry| entry.hash.clone())
    };

    // One byte in a file deep inside a skill.
    write(home.join("skills/packed/tools/deep/run.sh"), b"#!/bin/sh\necho ho\n");
    // Line endings are content.
    write(home.join("commands/shipit.md"), b"Ship what is ready: $ARGUMENTS\r\n");
    // A new file, and a new agent.
    write(home.join("skills/review/more.md"), b"more\n");
    write(home.join("agents/second.md"), b"---\nname: second\ndescription: Another\n---\nHelp.\n");
    std::fs::remove_file(h.paths.house_rules_file()).unwrap();

    let second = list(&h).await;
    for (kind, name) in [("skill", "packed"), ("skill", "review"), ("command", "shipit")] {
        assert_ne!(hash_of(&second, kind, name), hash_of(&first, kind, name), "{kind}/{name}");
        assert!(hash_of(&second, kind, name).is_some());
    }
    for (kind, name) in [("agent", "helper"), ("profile", "coder"), ("setting", "failover")] {
        assert_eq!(hash_of(&second, kind, name), hash_of(&first, kind, name), "{kind}/{name}");
    }
    assert!(hash_of(&second, "agent", "second").is_some());
    assert_eq!(
        hash_of(&second, "rules", "rules"),
        None,
        "no rules of one's own: the built-in ones are in use"
    );
    // Every listed hash is the hash of what is handed out.
    let keys: Vec<(&str, &str)> =
        second.iter().map(|entry| (entry.kind.as_str(), entry.name.as_str())).collect();
    for (entry, item) in second.iter().zip(get(&h, &keys).await) {
        assert_eq!((&entry.kind, &entry.name), (&item.kind, &item.name));
        assert_eq!(
            entry.hash,
            octet_core::shared::hash(&item.content.unwrap()),
            "{}/{}",
            entry.kind,
            entry.name
        );
    }
    // Put back as it was, the hash is the first one again.
    write(home.join("skills/packed/tools/deep/run.sh"), b"#!/bin/sh\necho hi\n");
    assert_eq!(hash_of(&list(&h).await, "skill", "packed"), hash_of(&first, "skill", "packed"));

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_here_but_cannot_be_shared_is_listed_as_that_and_left_alone() {
    let h = Harness::start("shared-unfit").await;
    let home = h.paths.root().to_path_buf();
    for name in ["small", "crowded", "heavy", "edge", "odd"] {
        write(home.join("skills").join(name).join("SKILL.md"), skill_text(name, "Do.").as_bytes());
    }
    // 200 files beside SKILL.md: one too many.
    for n in 0..200 {
        write(home.join(format!("skills/crowded/files/{n}.txt")), b"x");
    }
    // A little over 1 MiB in all.
    write(home.join("skills/heavy/big.bin"), &vec![0u8; 1024 * 1024]);
    // Exactly 200 files: still fine.
    for n in 0..199 {
        write(home.join(format!("skills/edge/{n}.txt")), b"x");
    }
    // A file whose name is longer than a shared one may be.
    let long_name = format!("{}.txt", "n".repeat(101));
    write(home.join("skills/odd").join(&long_name), b"x");
    // A folder without a SKILL.md is no skill.
    write(home.join("skills/notes/readme.md"), b"just notes\n");
    write(home.join("agents/helper.md"), b"---\nname: helper\ndescription: Helps\n---\nHelp.\n");
    // A command that is not text.
    write(home.join("commands/binary.md"), &[0xff, 0xfe, 0x00, 0x80]);
    write(home.join("commands/fine.md"), b"Do the fine thing.\n");

    let listed = list(&h).await;
    let all = [
        "agent/helper",
        "command/binary",
        "command/fine",
        "skill/crowded",
        "skill/edge",
        "skill/heavy",
        "skill/odd",
        "skill/small",
    ];
    assert_eq!(names(&h).await, all, "what cannot be shared is still listed: it is here");
    let entry = |listed: &[SharedEntry], kind: &str, name: &str| {
        listed.iter().find(|entry| entry.kind == kind && entry.name == name).cloned().unwrap()
    };
    let too_big = "its folder is too big (a shared skill holds at most 200 files and 1 MiB)";
    let unfit = [
        ("skill", "crowded", too_big.to_string()),
        ("skill", "heavy", too_big.to_string()),
        ("skill", "odd", format!("`{long_name}` in it has a name that cannot be kept on every system")),
        ("command", "binary", "it is not text".to_string()),
    ];
    for (kind, name, why) in &unfit {
        let found = entry(&listed, kind, name);
        assert_eq!(found.hash, "", "{kind}/{name}");
        assert_eq!(
            found.unfit,
            Some(format!("The {kind} `{name}` on this computer cannot be shared: {why}.")),
            "{kind}/{name}"
        );
    }
    for (kind, name) in [("agent", "helper"), ("command", "fine"), ("skill", "edge"), ("skill", "small")] {
        let found = entry(&listed, kind, name);
        assert_eq!((found.hash.len(), found.unfit), (64, None), "{kind}/{name}");
    }
    // Nothing is handed out for them.
    let asked = [
        ("skill", "crowded"),
        ("skill", "heavy"),
        ("skill", "odd"),
        ("command", "binary"),
        ("skill", "notes"),
    ];
    for left_out in get(&h, &asked).await {
        assert_eq!(left_out.content, None, "{}", left_out.name);
    }
    // The person finds out: `Skills` says so, and the engine's log has a line.
    let skills = h.client.skills(None).await.unwrap();
    let flagged: Vec<&str> =
        skills.iter().filter(|skill| skill.too_big_to_share).map(|skill| skill.name.as_str()).collect();
    assert_eq!(flagged, ["crowded", "heavy"]);
    // Asked again, nothing changes (and the big folders are not read again).
    assert_eq!(list(&h).await, listed);
    assert_eq!(h.client.skills(None).await.unwrap(), skills);
    let log = std::fs::read_to_string(h.paths.logs_dir().join("engine.log")).unwrap();
    for name in ["crowded", "heavy"] {
        let line =
            format!("the skill `{name}` is not shared with your other machines: its folder is too big");
        assert_eq!(log.matches(&line).count(), 1, "said once, not at every ask: {log}");
    }

    // A version from another machine does not take its place, and it is
    // not removed here either: nothing on disk is touched.
    let before = shared_files(&h);
    let mut sent = Vec::new();
    for (kind, name, _) in &unfit {
        let content =
            if *kind == "skill" { package(name, "From elsewhere.") } else { json!("From elsewhere.\n") };
        sent.push(item(kind, name, content));
        sent.push(gone(kind, name));
    }
    sent.push(item("command", "fine", json!("Changed elsewhere.\n")));
    let failed = apply(&h, sent).await;
    assert_eq!(failed.len(), 8, "{failed:#?}");
    for (at, (kind, name, why)) in unfit.iter().enumerate() {
        let (replace, remove) = (&failed[at * 2], &failed[at * 2 + 1]);
        assert_eq!((replace.kind.as_str(), replace.name.as_str()), (*kind, *name));
        assert_eq!(
            replace.why,
            format!(
                "The {kind} `{name}` on this computer cannot be shared ({why}), so the version from your other \
                 machines was not put in its place."
            )
        );
        assert_eq!((remove.kind.as_str(), remove.name.as_str()), (*kind, *name));
        assert_eq!(
            remove.why,
            format!(
                "The {kind} `{name}` on this computer cannot be shared ({why}), so it was not removed here."
            )
        );
    }
    let mut after = shared_files(&h);
    assert_eq!(
        after.insert("commands/fine.md".into(), b"Do the fine thing.\n".to_vec()).unwrap(),
        b"Changed elsewhere.\n"
    );
    assert_eq!(after, before, "byte for byte, but for the one that could be taken");
    assert_eq!(names(&h).await, all);

    // Back within the limits, each is shared again.
    std::fs::remove_file(home.join("skills/heavy/big.bin")).unwrap();
    std::fs::remove_file(home.join("skills/odd").join(&long_name)).unwrap();
    std::fs::write(home.join("commands/binary.md"), b"Text after all.\n").unwrap();
    let listed = list(&h).await;
    for (kind, name) in [("skill", "heavy"), ("skill", "odd"), ("command", "binary")] {
        let found = entry(&listed, kind, name);
        assert_eq!((found.hash.len(), found.unfit.clone()), (64, None), "{kind}/{name}");
        let content = get(&h, &[(kind, name)]).await.remove(0).content.unwrap();
        assert_eq!(found.hash, octet_core::shared::hash(&content));
    }
    assert!(entry(&listed, "skill", "crowded").unfit.is_some(), "this one is still too big");
    let skills = h.client.skills(None).await.unwrap();
    let flagged: Vec<&str> =
        skills.iter().filter(|skill| skill.too_big_to_share).map(|skill| skill.name.as_str()).collect();
    assert_eq!(flagged, ["crowded"]);
    // And now a version from elsewhere is taken.
    assert_eq!(apply(&h, vec![item("skill", "heavy", package("heavy", "From elsewhere."))]).await, []);
    assert_eq!(tree(&home.join("skills/heavy")).into_keys().collect::<Vec<_>>(), ["SKILL.md"]);

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_that_arrives_in_other_capitals_takes_the_spelling_that_arrived() {
    let mut h = Harness::start("shared-capitals").await;
    h.account("claude", "main").await;
    h.client.put_profile(profile("coder", "opus")).await.unwrap();
    h.client.put_profile(profile("other", "haiku")).await.unwrap();
    let thread = h.client.create_profile_thread(&h.project, "coder", None).await.unwrap().meta.id;
    assert_eq!(names(&h).await, ["profile/coder", "profile/other"]);
    let _ = told(&mut h).await;

    let arriving = json!(profile("Coder", "sonnet"));
    assert_eq!(apply(&h, vec![item("profile", "Coder", arriving.clone())]).await, []);

    let listed = list(&h).await;
    assert_eq!(
        listed.iter().map(|entry| format!("{}/{}", entry.kind, entry.name)).collect::<Vec<_>>(),
        ["profile/Coder", "profile/other"],
        "one name on every machine"
    );
    assert_eq!(listed[0].hash, octet_core::shared::hash(&arriving));
    assert_eq!(get(&h, &[("profile", "Coder")]).await[0].content, Some(arriving.clone()));
    assert_eq!(get(&h, &[("profile", "coder")]).await[0].content, None);
    let profiles = h.client.profiles().await.unwrap();
    assert_eq!(profiles.len(), 2);
    assert!(profiles.contains(&profile("Coder", "sonnet")) && profiles.contains(&profile("other", "haiku")));

    // The thread that was on the profile still is, under the new spelling,
    // and its windows were told; nothing is carried back.
    assert_eq!(h.snapshot(&thread).await.meta.profile.as_deref(), Some("Coder"));
    let notices = told(&mut h).await;
    assert!(notices.iter().any(
        |notice| matches!(notice, Notification::Thread(t) if t.meta.id == thread && t.meta.profile.as_deref() == Some("Coder"))
    ));
    assert_eq!(count(&notices, |notice| matches!(notice, Notification::Profiles(_))), 1);
    assert_eq!(count(&notices, carried), 0);
    // It still follows it: a new message goes where the profile says now.
    h.subscribe(&thread, 0).await;
    h.ask(&thread, "hello").await;
    let after = h.wait_idle(&thread).await;
    assert_eq!(after.meta.profile.as_deref(), Some("Coder"));
    // The same again changes nothing.
    assert_eq!(apply(&h, vec![item("profile", "Coder", arriving)]).await, []);
    assert_eq!(count(&told(&mut h).await, |notice| matches!(notice, Notification::Profiles(_))), 0);

    // One that is not taken leaves the name as it was.
    let bad = json!({ "alias": "OTHER", "rows": [] });
    let failed = apply(&h, vec![item("profile", "OTHER", bad)]).await;
    assert_eq!(failed.len(), 1);
    assert_eq!(names(&h).await, ["profile/Coder", "profile/other"]);

    // From a window, `ProfilePut` keeps the spelling threads know, as before.
    h.client.put_profile(profile("CODER", "opus")).await.unwrap();
    assert_eq!(names(&h).await, ["profile/Coder", "profile/other"]);

    h.finish().await;
}

// ───────────────────────── what it replaces ─────────────────────────

fn replacing(mut item: SharedItem, was: &str) -> SharedItem {
    item.was = Some(was.to_string());
    item
}

fn hash_in(listed: &[SharedEntry], kind: &str, name: &str) -> String {
    listed
        .iter()
        .find(|entry| entry.kind == kind && entry.name == name)
        .map(|entry| entry.hash.clone())
        .unwrap_or_else(|| panic!("{kind}/{name} is not listed"))
}

/// The items that failed because they were changed here, as `kind/name`.
fn changed_here(failed: &[SharedFailure]) -> Vec<String> {
    let mut names: Vec<String> = failed
        .iter()
        .filter(|failure| failure.changed_here)
        .map(|failure| format!("{}/{}", failure.kind, failure.name))
        .collect();
    names.sort();
    names
}

#[tokio::test(flavor = "multi_thread")]
async fn an_item_that_is_no_longer_what_the_link_saw_is_left_alone_and_said_so() {
    let h = Harness::start("shared-was").await;
    h.client.put_profile(profile("coder", "opus")).await.unwrap();
    let home = h.paths.root().to_path_buf();
    write(home.join("skills/review/SKILL.md"), skill_text("review", "Read it all first.").as_bytes());
    write(home.join("agents/helper.md"), b"---\nname: helper\ndescription: Helps\n---\nHelp.\n");
    let listed = list(&h).await;
    let files = shared_files(&h);
    let stale = octet_core::shared::hash(&json!("what the link saw a moment ago"));

    // The link saw something else here than what is here now: a change,
    // a removal, and an item that it thought was there or was not, are
    // refused and say why; nothing of them is written.
    let failed = apply(
        &h,
        vec![
            replacing(item("profile", "coder", json!(profile("coder", "haiku"))), &stale),
            replacing(item("skill", "review", package("review", "Changed elsewhere.")), &stale),
            replacing(gone("agent", "helper"), &stale),
            // Not here, but the link thought it was.
            replacing(item("setting", "failover", json!(true)), &stale),
            // Not here, and the link knew: taken.
            replacing(item("skill", "packed", package("packed", "New.")), ""),
        ],
    )
    .await;
    assert_eq!(
        changed_here(&failed),
        ["agent/helper", "profile/coder", "setting/failover", "skill/review"],
        "{failed:?}"
    );
    assert_eq!(failed.len(), 4, "{failed:?}");
    for failure in &failed {
        assert!(failure.why.contains("was changed on this computer in the same moment"), "{failure:?}");
    }
    let mut now = files.clone();
    now.insert("skills/packed/SKILL.md".into(), skill_text("packed", "New.").into_bytes());
    assert_eq!(shared_files(&h), now, "only the new skill was written");
    assert_eq!(h.client.profiles().await.unwrap(), [profile("coder", "opus")]);
    assert!(!h.client.settings().await.unwrap().failover);
    // Here, but the link thought it was not.
    let failed =
        apply(&h, vec![replacing(item("profile", "coder", json!(profile("coder", "sonnet"))), "")]).await;
    assert_eq!(changed_here(&failed), ["profile/coder"]);

    // With what is here now, the same are taken.
    let was = |kind: &str, name: &str| hash_in(&listed, kind, name);
    let failed = apply(
        &h,
        vec![
            replacing(item("profile", "coder", json!(profile("coder", "haiku"))), &was("profile", "coder")),
            replacing(
                item("skill", "review", package("review", "Changed elsewhere.")),
                &was("skill", "review"),
            ),
            replacing(gone("agent", "helper"), &was("agent", "helper")),
            replacing(item("setting", "failover", json!(true)), ""),
        ],
    )
    .await;
    assert_eq!(failed, []);
    assert_eq!(h.client.profiles().await.unwrap(), [profile("coder", "haiku")]);
    assert!(h.client.settings().await.unwrap().failover);
    assert!(!home.join("agents/helper.md").exists());
    let review = std::fs::read_to_string(home.join("skills/review/SKILL.md")).unwrap();
    assert!(review.contains("Changed elsewhere."), "{review}");

    h.finish().await;
}

// ───────────────────────── secrets ─────────────────────────

const STORED_KEY: &str = "sk-stored-in-the-key-store-5c1d";
const NO_BASE: &str = "http://127.0.0.1:9/v1";

fn api_key_account(id: &str, label: &str) -> octet_engine::NewAccount {
    octet_engine::NewAccount {
        provider: "openai-api".into(),
        kind: octet_core::model::AccountKind::ApiKey,
        label: label.into(),
        id: Some(id.into()),
        profile_dir: None,
        identity: None,
        base_url: Some(NO_BASE.into()),
    }
}

fn network_key(id: &str) -> octet_core::shared::NetworkKey {
    octet_core::shared::NetworkKey { id: id.into(), bytes: [7; 32] }
}

#[tokio::test(flavor = "multi_thread")]
async fn secrets_without_the_key_are_unfit_and_nothing_of_them_is_changed_or_removed() {
    use octet_accounts::{sealed, secrets};
    use octet_routing::mcp;

    let h = Harness::start("shared-secrets").await;
    // An account whose key Octet keeps.
    secrets::set_api_key(&h.paths, "acct-kept", STORED_KEY).unwrap();
    h.client.add_account(api_key_account("acct-kept", "kept")).await.unwrap();
    // One whose key comes from the surroundings (`OCTET_API_KEY_ACCT_API_B`).
    h.client.add_account(api_key_account("acct-api-b", "outside")).await.unwrap();
    // A subscription: never listed, never handed out.
    h.account("claude", "main").await;
    let github =
        json!({ "command": "npx", "args": ["-y", "server-github"], "env": { "TOKEN": "tok-kept-9a7b" } });
    mcp::put_user_entry(&h.paths, "github", &github).unwrap();

    let secret_names = |listed: &[SharedEntry]| -> Vec<String> {
        listed
            .iter()
            .filter(|entry| octet_core::shared::is_secret(&entry.kind))
            .map(|entry| format!("{}/{}", entry.kind, entry.name))
            .collect()
    };
    let unfit = |listed: &[SharedEntry], kind: &str, name: &str| {
        let entry = listed.iter().find(|entry| entry.kind == kind && entry.name == name).unwrap();
        assert_eq!(entry.hash, "", "{kind}/{name}");
        entry.unfit.clone().unwrap_or_else(|| panic!("{kind}/{name} is listed fit"))
    };
    let listed = list(&h).await;
    assert_eq!(secret_names(&listed), ["account/acct-api-b", "account/acct-kept", "tool_server/github"]);
    assert!(unfit(&listed, "account", "acct-kept").contains("no key for sharing secrets yet"));
    assert!(unfit(&listed, "tool_server", "github").contains("no key for sharing secrets yet"));
    let outside = unfit(&listed, "account", "acct-api-b");
    assert!(outside.contains("OCTET_API_KEY_ACCT_API_B"), "{outside}");
    // Nothing of them is handed out.
    for got in get(&h, &[("account", "acct-kept"), ("tool_server", "github"), ("account", "acct-main")]).await
    {
        assert_eq!(got.content, None, "{got:?}");
    }

    // Removals, asked for with and without what they replace: refused.
    let failed = apply(
        &h,
        vec![
            gone("account", "acct-kept"),
            gone("tool_server", "github"),
            replacing(gone("tool_server", "github"), ""),
            replacing(gone("account", "acct-api-b"), ""),
        ],
    )
    .await;
    assert_eq!(failed.len(), 4, "{failed:?}");
    let still_there = || async {
        let accounts = h.client.accounts().await.unwrap();
        accounts.iter().any(|account| account.id == "acct-kept")
            && accounts.iter().any(|account| account.id == "acct-api-b")
            && secrets::api_key(&h.paths, "acct-kept").as_deref() == Some(STORED_KEY)
            && mcp::user_entries(&h.paths).unwrap().get("github") == Some(&github)
    };
    assert!(still_there().await, "nothing was removed");

    // The key store cannot be read for a moment: the same.
    let key = network_key("first");
    secrets::set_connect_key(&h.paths, sealed::NETWORK, &key.to_text()).unwrap();
    let kept_at = h.paths.root().join("keys").join(".connect-network");
    let aside = h.paths.root().join("keys").join("network-aside");
    std::fs::rename(&kept_at, &aside).unwrap();
    std::fs::create_dir_all(&kept_at).unwrap();
    let listed = list(&h).await;
    assert!(unfit(&listed, "account", "acct-kept").contains("no key for sharing secrets yet"));
    let failed = apply(&h, vec![gone("account", "acct-kept"), gone("tool_server", "github")]).await;
    assert_eq!(failed.len(), 2, "{failed:?}");
    assert!(still_there().await, "nothing was removed while the key could not be read");
    std::fs::remove_dir(&kept_at).unwrap();
    std::fs::rename(&aside, &kept_at).unwrap();

    // With the key: listed with a hash made with it, handed out sealed.
    let listed = list(&h).await;
    let account =
        json!({ "provider": "openai-api", "label": "kept", "base_url": NO_BASE, "key": STORED_KEY });
    assert_eq!(hash_in(&listed, "account", "acct-kept"), sealed::hash(&key, &account));
    assert_eq!(hash_in(&listed, "tool_server", "github"), sealed::hash(&key, &github));
    assert!(unfit(&listed, "account", "acct-api-b").contains("OCTET_API_KEY_ACCT_API_B"), "still unfit");
    assert!(!secret_names(&listed).contains(&"account/acct-main".to_string()));
    let sealed_account = get(&h, &[("account", "acct-kept")]).await.remove(0).content.unwrap();
    assert!(!sealed_account.to_string().contains(STORED_KEY), "{sealed_account}");
    assert_eq!(sealed::open(&key, "account", "acct-kept", &sealed_account).unwrap(), account);

    // What it replaces is checked for secrets too.
    let failed = apply(&h, vec![replacing(gone("account", "acct-kept"), &"0".repeat(64))]).await;
    assert_eq!(changed_here(&failed), ["account/acct-kept"]);
    assert!(still_there().await);
    // A subscription of that id is never replaced.
    let arrived = sealed::seal(&key, "account", "acct-main", &account).unwrap();
    let failed = apply(&h, vec![replacing(item("account", "acct-main", arrived), "")]).await;
    assert!(failed.len() == 1 && failed[0].why.contains("signed in with a subscription"), "{failed:?}");
    let accounts = h.client.accounts().await.unwrap();
    let main = accounts.iter().find(|account| account.id == "acct-main").unwrap();
    assert_eq!(main.kind, octet_core::model::AccountKind::Subscription);
    // With what is here, the removals are taken: record and key go.
    let failed = apply(
        &h,
        vec![
            replacing(gone("account", "acct-kept"), &hash_in(&listed, "account", "acct-kept")),
            replacing(gone("tool_server", "github"), &hash_in(&listed, "tool_server", "github")),
        ],
    )
    .await;
    assert_eq!(failed, []);
    assert!(!h.client.accounts().await.unwrap().iter().any(|account| account.id == "acct-kept"));
    // (The key is taken out of the key store just after, off the engine's loop.)
    let deadline = std::time::Instant::now() + PATIENCE;
    while secrets::api_key(&h.paths, "acct-kept").is_some() {
        assert!(std::time::Instant::now() < deadline, "the key stayed in the key store");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(!mcp::user_entries(&h.paths).unwrap().contains_key("github"));

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_removed_and_added_again_at_once_always_keeps_its_key() {
    use octet_accounts::{sealed, secrets};

    let h = Harness::start("shared-again").await;
    let key = network_key("first");
    secrets::set_connect_key(&h.paths, sealed::NETWORK, &key.to_text()).unwrap();
    let id = "acct-again";
    let sealed_with = |n: usize| {
        let plain = json!({ "provider": "openai-api", "label": "again", "base_url": NO_BASE, "key": format!("sk-again-{n}") });
        sealed::seal(&key, "account", id, &plain).unwrap()
    };
    let kept = || secrets::api_key(&h.paths, id);
    for n in 0..20 {
        // Arrives from Connect; removed by a window; arrives again at once.
        assert_eq!(apply(&h, vec![item("account", id, sealed_with(n))]).await, []);
        assert_eq!(kept(), Some(format!("sk-again-{n}")));
        h.client.remove_account(id).await.unwrap();
        assert_eq!(kept(), None, "the key is gone once the removal is answered");
        assert_eq!(apply(&h, vec![item("account", id, sealed_with(n + 100))]).await, []);
        assert_eq!(kept(), Some(format!("sk-again-{}", n + 100)), "round {n}");
        // Removed through Connect; added again by a window, key first.
        assert_eq!(apply(&h, vec![gone("account", id)]).await, []);
        assert_eq!(kept(), None);
        secrets::set_api_key(&h.paths, id, &format!("sk-window-{n}")).unwrap();
        h.client.add_account(api_key_account(id, "again")).await.unwrap();
        // Removed by a window; added again by a window.
        h.client.remove_account(id).await.unwrap();
        secrets::set_api_key(&h.paths, id, &format!("sk-window-again-{n}")).unwrap();
        h.client.add_account(api_key_account(id, "again")).await.unwrap();
        assert_eq!(kept(), Some(format!("sk-window-again-{n}")), "round {n}");
    }
    // Nothing that was still under way clears it afterwards.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(kept(), Some("sk-window-again-19".to_string()));
    assert!(h.client.accounts().await.unwrap().iter().any(|account| account.id == id));

    h.finish().await;
}
