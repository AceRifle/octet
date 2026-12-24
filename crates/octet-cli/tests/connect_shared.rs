//! What the person's computers have in common, the whole way from real
//! engines: two scratch Octets on this computer (see `common::connect`), S
//! playing the server (Connect and a machine) and P the PC. Each machine's
//! link asks its own engine what it has and carries changes to and from
//! Connect, which holds the one shared set under `connect/shared/`.
//!
//! (Every order of changes on three machines, machines that were off, a
//! line that is cut, engines that refuse: those are tried against the same
//! hub and the same carrying in `octet-connect/src/tests/shared.rs`, with
//! stand-in engines.) No internet, no Tailscale, no real key store.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use common::connect::*;
use common::*;
use octet_connect::link;
use octet_core::model::{Profile, Target};
use octet_core::proto::ConnectAccess;

/// Written into skills. It must turn up in no log, and in nothing the
/// link keeps.
const MARK: &str = "heron-at-dusk-shared-marker-2b7e";

fn skill_text(name: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: A skill called {name}\n---\n{body} ({MARK})\n")
}

fn skill_file(h: &Harness, name: &str) -> PathBuf {
    h.paths.root().join("skills").join(name).join("SKILL.md")
}

fn write_skill(h: &Harness, name: &str, body: &str) {
    let file = skill_file(h, name);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, skill_text(name, body)).unwrap();
}

fn skill_on(h: &Harness, name: &str) -> Option<String> {
    std::fs::read_to_string(skill_file(h, name)).ok()
}

fn profile(alias: &str, model: &str) -> Profile {
    Profile { alias: alias.into(), rows: vec![Target::new("claude", model)], accounts: None }
}

async fn has_profile(h: &Harness, alias: &str) -> bool {
    h.client.profiles().await.unwrap().iter().any(|profile| profile.alias == alias)
}

async fn has_skill(h: &Harness, name: &str) -> bool {
    h.client.skills(None).await.unwrap().iter().any(|skill| skill.name == name && skill.source == "user")
}

/// What the link of this home says about the shared settings.
fn sharing(h: &Harness) -> String {
    link::read_status(&h.paths)
        .and_then(|status| status.shared)
        .map(|shared| shared.state)
        .unwrap_or_default()
}

fn every_file(dir: &Path, into: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            every_file(&path, into);
        } else if path.is_file() {
            into.push(path);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_one_computer_has_is_on_the_others_within_seconds() {
    let mut two = Two::start("shared").await;
    let (s, p) = (&mut two.s, &mut two.p);
    s.account("claude", "main").await;
    soon("both links look at the shared settings", || async {
        sharing(s) == "in_step" && sharing(p) == "in_step"
    })
    .await;
    // (What the server is signed in to is told to the others, and nothing
    // else of the subscription. It is not one of the things in common, and
    // never shown by its name, which is made of ids.) Both links can be in
    // step before the server's link has told Connect what it is signed in
    // to, so that is waited for, not taken to be there at once.
    const SIGNED_IN_TOLD: &str =
        "Each computer also says which subscriptions it is signed in to (never the sign-in itself).";
    soon("Connect knows what the server is signed in to", || async {
        ok(s, &["connect", "shared"]).await.contains(SIGNED_IN_TOLD)
    })
    .await;
    let nothing = ok(s, &["connect", "shared"]).await;
    assert!(nothing.contains("Your computers have nothing in common yet."), "{nothing}");
    assert!(nothing.contains(SIGNED_IN_TOLD), "{nothing}");
    assert!(!nothing.contains("Changed last") && !nothing.contains("d_"), "{nothing}");
    let status = ok(s, &["connect", "status"]).await;
    assert!(status.contains("Shared settings: none yet."), "{status}");

    // A Model Profile and a skill made on the PC are on the server within
    // seconds (a profile at once; a skill is a file the link looks for
    // every five seconds).
    let began = std::time::Instant::now();
    p.client.put_profile(profile("coder", "opus")).await.unwrap();
    write_skill(p, "review", "Read it all first.");
    soon("the server has both", || async { has_profile(s, "coder").await && has_skill(s, "review").await })
        .await;
    assert!(began.elapsed() < Duration::from_secs(15), "it took {:?}", began.elapsed());
    assert_eq!(skill_on(s, "review"), skill_on(p, "review"), "byte for byte");
    // A thread on the server uses them.
    let thread = s.client.create_profile_thread(&s.project, "coder", None).await.unwrap();
    assert_eq!(thread.meta.profile.as_deref(), Some("coder"));
    let id = thread.meta.id.clone();
    s.subscribe(&id, 0).await;
    assert!(!answer(&s.ask(&id, "hello from the server").await).is_empty());
    s.wait_idle(&id).await;

    // And the other way round.
    s.client.put_profile(profile("cheap", "haiku")).await.unwrap();
    write_skill(s, "plan", "Think before you type.");
    soon("the PC has both", || async { has_profile(p, "cheap").await && has_skill(p, "plan").await }).await;
    soon("everyone is in step", || async { sharing(s) == "in_step" && sharing(p) == "in_step" }).await;

    // What the commands say, on the computer Connect runs on and on one
    // that joined it.
    for h in [&*s, &*p] {
        let said = ok(h, &["connect", "shared"]).await;
        assert!(
            said.contains("Your computers have 4 things in common: 2 Model Profiles, 2 skills."),
            "{said}"
        );
        assert!(said.contains("Changed last: "), "{said}");
        assert!(!said.contains("Kept versions"), "{said}");
        assert!(!said.contains("d_") && !said.contains("signed in\""), "{said}");
        let status = ok(h, &["connect", "status"]).await;
        assert!(status.contains("Shared settings: in step with your other computers."), "{status}");
    }
    let status = ok(s, &["connect", "status"]).await;
    assert!(status.contains("Shared settings: 4 items."), "{status}");

    // The PC is off (its engine and with it its link); the same skill is
    // changed on both, by hand: first on the PC, a moment later on the
    // server. Afterwards both versions still exist.
    let pc_link = link_now(&p.paths);
    octet_engine::stop_engine(&p.paths, false).await.unwrap();
    soon("the PC's link ended", || async { !pc_link.runs() }).await;
    write_skill(p, "review", "Changed on the PC while it was off.");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    write_skill(s, "review", "Changed on the server meanwhile.");
    soon("Connect has the server's change", || async {
        ok(s, &["connect", "shared"]).await.contains("Changed last: the skill \"review\", on Server")
    })
    .await;
    p.reconnect().await;
    soon("the PC's link is back", || async { link_up(&p.paths) }).await;
    soon("the pair is listed", || async { ok(s, &["connect", "shared"]).await.contains("Kept versions") })
        .await;
    soon("both hold the same again", || async {
        skill_on(s, "review") == skill_on(p, "review") && sharing(s) == "in_step" && sharing(p) == "in_step"
    })
    .await;
    // The PC's change was noticed later, but its file says when it was
    // made: the server's is the later change and is in use; the PC's is
    // kept beside it.
    assert!(skill_on(s, "review").unwrap().contains("Changed on the server meanwhile."));
    for h in [&*s, &*p] {
        let said = ok(h, &["connect", "shared"]).await;
        assert!(said.contains("  1. the skill \"review\" as it was on PC, "), "{said}");
        assert!(said.contains("In use instead: the version from Server."), "{said}");
        assert!(!said.contains("for the first time"), "{said}");
        assert!(said.contains("octet connect shared --use <number>"), "{said}");
    }
    let status = ok(s, &["connect", "status"]).await;
    assert!(status.contains("Shared settings: 4 items, 1 pair to pick (octet connect shared)."), "{status}");
    let (worked, said) = octet(p, &["connect", "shared", "--use", "7"]).await;
    assert!(!worked && said.contains("There is no kept version number 7."), "{said}");

    // Picked from the PC: the PC's version is on both, and nothing is
    // kept any more.
    let used = ok(p, &["connect", "shared", "--use", "1"]).await;
    assert!(used.contains("The skill \"review\" as it was on PC is in use now"), "{used}");
    soon("the PC's version is on both", || async {
        [&*s, &*p].iter().all(|h| {
            skill_on(h, "review").is_some_and(|text| text.contains("Changed on the PC while it was off."))
        })
    })
    .await;
    let said = ok(s, &["connect", "shared"]).await;
    assert!(!said.contains("Kept versions"), "{said}");

    // A computer that lets other devices only look does not take part,
    // and says so; set back, it catches up.
    let mut settings = p.client.settings().await.unwrap();
    settings.connect = ConnectAccess::Look;
    p.client.set_settings(settings.clone()).await.unwrap();
    soon("the PC says it does not take part", || async { sharing(p) == "off" }).await;
    let status = ok(p, &["connect", "status"]).await;
    assert!(
        status.contains(
            "Shared settings: this computer does not take part. This computer lets other devices only look."
        ),
        "{status}"
    );
    s.client.put_profile(profile("later", "sonnet")).await.unwrap();
    soon("Connect has it", || async { ok(s, &["connect", "shared"]).await.contains("3 Model Profiles") })
        .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!has_profile(p, "later").await, "nothing is taken in meanwhile");
    settings.connect = ConnectAccess::Everything;
    p.client.set_settings(settings).await.unwrap();
    soon("the PC caught up", || async { has_profile(p, "later").await && sharing(p) == "in_step" }).await;

    // Nothing that was shared is in a log, or in what a link wrote down;
    // Connect's own copy is in its folder for the shared set and nowhere
    // else under `connect/`.
    let (server, pc) = (s.paths.clone(), p.paths.clone());
    two.finish().await;
    // (A skill travels as its files' bytes in base64; a profile as it is.)
    let plan = base64::engine::general_purpose::STANDARD.encode(skill_text("plan", "Think before you type."));
    let needles = [MARK, plan.as_str(), "haiku"];
    let mut holding = Vec::new();
    for home in [&server, &pc] {
        let mut files = vec![home.logs_dir().join("hub.log"), home.logs_dir().join("link.log")];
        every_file(&home.connect_dir(), &mut files);
        for file in files {
            let text = String::from_utf8_lossy(&std::fs::read(&file).unwrap_or_default()).into_owned();
            if needles.iter().any(|needle| text.contains(needle)) {
                holding.push(file);
            }
        }
    }
    assert!(!holding.is_empty(), "Connect's own copy holds the skills and the profiles");
    let shared_dir = server.connect_shared_dir();
    for file in &holding {
        assert!(file.starts_with(&shared_dir), "a shared content is in {}", file.display());
    }
    assert!(std::fs::metadata(pc.logs_dir().join("link.log")).is_ok_and(|log| log.len() > 0));
    let log = std::fs::read_to_string(server.logs_dir().join("hub.log")).unwrap_or_default();
    assert!(log.contains("shared: skill/review was changed by PC"), "the log names items: {log}");
    let agreed = std::fs::read_to_string(pc.connect_shared_file()).unwrap();
    assert!(agreed.contains("\"review\"") && agreed.contains("\"counter\""), "{agreed}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_synced_user_and_app_settings_follow_between_computers() {
    use octet_core::model::LibraryKind;
    use octet_core::proto::{DiffLayout, ListArrange};

    let mut two = Two::start("shared-settings").await;
    let (s, p) = (&mut two.s, &mut two.p);
    soon("both links look at the shared settings", || async {
        sharing(s) == "in_step" && sharing(p) == "in_step"
    })
    .await;

    let srv_stay_before = s.client.settings().await.unwrap().stay_on;

    // Change user & app settings on PC; they must sync to Server over Connect.
    let mut pc_settings = p.client.settings().await.unwrap();
    pc_settings.keep_awake = false;
    pc_settings.claude_keeps_memory = true;
    pc_settings.codex_shared = false;
    pc_settings.provider_updates = false;
    pc_settings.auto_update = false;
    pc_settings.voice.language = Some("sv".into());
    pc_settings.voice_languages = vec!["en".into(), "sv".into()];
    pc_settings.finish_sound = false;
    pc_settings.enter_steers = true;
    pc_settings.shortcuts.insert("new_thread".into(), Some("Alt+N".into()));
    pc_settings.shortcuts.insert("dictation".into(), None);
    pc_settings.diff_layout = DiffLayout::Split;
    pc_settings.list_arrange = ListArrange::Project;
    pc_settings.show_archived = true;
    pc_settings.search_archived = true;
    // Machine-specific settings must NOT sync.
    pc_settings.stay_on = !srv_stay_before;
    pc_settings.start_with_computer = true;
    pc_settings.local_mcp_servers.insert("pc-only".into());
    p.client.set_settings(pc_settings).await.unwrap();

    // Removing a built-in skill also syncs.
    p.client.library_delete(LibraryKind::Skill, "tdd", None).await.unwrap();

    soon("Server receives all synced settings from PC", || async {
        let srv = s.client.settings().await.unwrap();
        !srv.keep_awake
            && srv.claude_keeps_memory
            && !srv.codex_shared
            && !srv.provider_updates
            && !srv.auto_update
            && srv.voice.language.as_deref() == Some("sv")
            && srv.voice_languages == vec!["en", "sv"]
            && !srv.finish_sound
            && srv.enter_steers
            && srv.shortcuts.get("new_thread") == Some(&Some("Alt+N".to_string()))
            && srv.shortcuts.get("dictation") == Some(&None)
            && srv.diff_layout == DiffLayout::Split
            && srv.list_arrange == ListArrange::Project
            && srv.show_archived
            && srv.search_archived
            && srv.removed_builtins.skills.contains("tdd")
    })
    .await;

    let srv = s.client.settings().await.unwrap();
    assert_eq!(srv.stay_on, srv_stay_before, "stay_on stays per-machine");
    assert!(!srv.start_with_computer, "start_with_computer stays per-machine");
    assert!(!srv.local_mcp_servers.contains("pc-only"), "local_mcp_servers stays per-machine");
    assert!(s.client.skills(None).await.unwrap().iter().all(|skill| skill.name != "tdd"));

    two.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn local_setting_override_on_one_computer_does_not_reset_other_computers() {
    let two = Two::start("shared-overrides").await;
    let (s, p) = (&two.s, &two.p);
    soon("both links are in step", || async { sharing(s) == "in_step" && sharing(p) == "in_step" }).await;

    // Computer A (Server) changes finish_sound to false; Computer B (PC) receives it.
    let mut srv_settings = s.client.settings().await.unwrap();
    srv_settings.finish_sound = false;
    s.client.set_settings(srv_settings).await.unwrap();
    soon("PC receives finish_sound = false from Server", || async {
        !p.client.settings().await.unwrap().finish_sound
    })
    .await;

    // Computer B marks finish_sound as a local override, flips finish_sound back to true
    // locally, and also changes an un-overridden setting (enter_steers = true) so we can
    // observe a full sync round-trip to Computer A.
    let mut pc_settings = p.client.settings().await.unwrap();
    pc_settings.local_setting_overrides.insert("finish_sound".into());
    pc_settings.finish_sound = true;
    pc_settings.enter_steers = true;
    p.client.set_settings(pc_settings).await.unwrap();

    soon("Server receives non-overridden enter_steers = true from PC", || async {
        s.client.settings().await.unwrap().enter_steers
    })
    .await;
    soon("both links are in step after override", || async {
        sharing(s) == "in_step" && sharing(p) == "in_step"
    })
    .await;

    // Computer A's finish_sound must remain false (NOT reset/deleted by PC's local override),
    // and Computer B keeps its own local finish_sound = true.
    let srv_after = s.client.settings().await.unwrap();
    let pc_after = p.client.settings().await.unwrap();
    assert!(!srv_after.finish_sound, "PC local override must not reset finish_sound on Server");
    assert!(
        !srv_after.local_setting_overrides.contains("finish_sound"),
        "local_setting_overrides itself must never sync"
    );
    assert!(pc_after.finish_sound, "PC keeps its local finish_sound value");

    two.finish().await;
}
