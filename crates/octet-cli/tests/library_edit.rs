//! Agents, skills and commands changed, removed and added through the
//! engine (capability `library_edit`), as Settings in the app does it. The
//! fake agent plays the providers; every home is a scratch one.

mod common;

use std::path::Path;

use common::*;
use octet_core::model::{LibraryAgent, LibraryItem, LibraryKind};
use octet_core::proto::Request;

fn write(path: std::path::PathBuf, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// What `library_save` sends for an item the person edits or makes.
fn save(kind: LibraryKind, name: &str, description: &str, body: &str) -> Request {
    Request::LibrarySave {
        kind,
        name: name.into(),
        was: None,
        new: false,
        description: description.into(),
        body: body.into(),
        agent: None,
    }
}

fn made(kind: LibraryKind, name: &str, description: &str, body: &str) -> Request {
    match save(kind, name, description, body) {
        Request::LibrarySave { kind, name, description, body, .. } => {
            Request::LibrarySave { kind, name, was: None, new: true, description, body, agent: None }
        }
        _ => unreachable!(),
    }
}

fn renamed(kind: LibraryKind, was: &str, name: &str, body: &str) -> Request {
    Request::LibrarySave {
        kind,
        name: name.into(),
        was: Some(was.into()),
        new: false,
        description: String::new(),
        body: body.into(),
        agent: None,
    }
}

async fn refused(h: &Harness, request: Request) -> String {
    match h.client.library_save(request).await {
        Ok(item) => panic!("saved: {item:?}"),
        Err(err) => format!("{err:#}"),
    }
}

async fn names_of_skills(h: &Harness, project: Option<&Path>) -> Vec<String> {
    h.client.skills(project).await.unwrap().into_iter().map(|skill| skill.name).collect()
}

async fn names_of_commands(h: &Harness) -> Vec<String> {
    h.client.commands(None).await.unwrap().into_iter().map(|command| command.name).collect()
}

async fn names_of_agents(h: &Harness) -> Vec<String> {
    h.client.agents(None).await.unwrap().into_iter().map(|agent| agent.name).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn octets_own_are_changed_brought_back_removed_and_brought_back_again() {
    let mut h = Harness::start("library-own").await;
    h.account("claude", "main").await;

    // Reading one of Octet's own: its instructions without the header.
    let debug = h.client.library_read(LibraryKind::Skill, "debug", None).await.unwrap();
    assert_eq!((debug.source.as_str(), debug.builtin, debug.changed), ("built-in", true, false));
    assert!(debug.body.starts_with("# Debug") && debug.agent.is_none(), "{}", debug.body);
    assert!(debug.description.starts_with("Find and fix the real cause"));
    let explorer = h.client.library_read(LibraryKind::Agent, "explorer", None).await.unwrap();
    assert_eq!(explorer.agent, Some(LibraryAgent { model: None, effort: None, read_only: true }));
    let init = h.client.library_read(LibraryKind::Command, "init", None).await.unwrap();
    assert_eq!(init.description, "Study this project and write its AGENTS.md");

    // Changed: the person's own file, which every list and thread uses.
    let changed = h
        .client
        .library_save(save(LibraryKind::Skill, "debug", "My own way of debugging.", "Ask Ada first."))
        .await
        .unwrap();
    assert_eq!((changed.source.as_str(), changed.builtin, changed.changed), ("user", true, true));
    let file = h.paths.skills_dir().join("debug").join("SKILL.md");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "---\nname: debug\ndescription: My own way of debugging.\n---\nAsk Ada first.\n"
    );
    let listed =
        h.client.skills(None).await.unwrap().into_iter().find(|skill| skill.name == "debug").unwrap();
    assert_eq!((listed.source.as_str(), listed.builtin, listed.changed), ("user", true, true));
    let thread = h.thread().await;
    let given = answer(&h.ask(&thread, "[instructions]").await);
    assert!(given.contains("\n- debug: My own way of debugging."), "{given}");
    assert_eq!(answer(&h.ask(&thread, "[skill:debug]").await), "Skill said: Ask Ada first.");

    // Back to Octet's own: the file goes, the shipped one is there again.
    h.client.library_restore(LibraryKind::Skill, Some("debug")).await.unwrap();
    assert!(!h.paths.skills_dir().join("debug").exists());
    assert_eq!(h.client.library_read(LibraryKind::Skill, "debug", None).await.unwrap(), debug);

    // Removed: gone from every list, from what a thread is offered, and
    // from `/name`.
    h.client.library_delete(LibraryKind::Skill, "tdd", None).await.unwrap();
    h.client.library_delete(LibraryKind::Agent, "planner", None).await.unwrap();
    h.client.library_delete(LibraryKind::Command, "init", None).await.unwrap();
    let removed = h.client.settings().await.unwrap().removed_builtins;
    assert_eq!(
        (removed.skills.len(), removed.agents.len(), removed.commands.len()),
        (1, 1, 1),
        "{removed:?}"
    );
    assert!(!names_of_skills(&h, None).await.contains(&"tdd".to_string()));
    assert!(!names_of_agents(&h).await.contains(&"planner".to_string()));
    let commands = names_of_commands(&h).await;
    assert!(
        !commands.contains(&"init".to_string()) && !commands.contains(&"tdd".to_string()),
        "{commands:?}"
    );
    assert!(h.client.library_read(LibraryKind::Skill, "tdd", None).await.is_err());
    let (ok, said) = h.octet(&["skills"]);
    assert!(ok && said.contains("debug") && !said.contains("tdd"), "{said}");
    let (ok, said) = h.octet(&["agents"]);
    assert!(ok && said.contains("explorer") && !said.contains("planner"), "{said}");

    let fresh = h.thread().await;
    let given = answer(&h.ask(&fresh, "[instructions]").await);
    assert!(given.contains("\n- debug: ") && !given.contains("\n- tdd: "), "{given}");
    assert_eq!(answer(&h.ask(&fresh, "/init").await), "You said: /init");
    assert!(answer(&h.ask(&fresh, "[skill:tdd]").await).starts_with("Skill failed:"));
    let delegated = answer(&h.ask(&fresh, "[delegate:planner:] plan it").await);
    assert!(delegated.contains("There is no agent called `planner`"), "{delegated}");

    // A window that sends back an older copy of the settings changes
    // nothing of that.
    let mut old = h.client.settings().await.unwrap();
    old.removed_builtins = Default::default();
    old.failover = true;
    let answered = h.client.set_settings(old).await.unwrap();
    assert!(answered.failover);
    assert_eq!(answered.removed_builtins, removed);

    // It survives the engine starting again.
    assert!(octet_engine::stop_engine(&h.paths, false).await.unwrap());
    h.reconnect().await;
    assert_eq!(h.client.settings().await.unwrap().removed_builtins, removed);
    assert!(!names_of_skills(&h, None).await.contains(&"tdd".to_string()));

    // Bringing back all of a kind: the others stay removed.
    h.client.library_restore(LibraryKind::Skill, None).await.unwrap();
    assert!(names_of_skills(&h, None).await.contains(&"tdd".to_string()));
    let now = h.client.settings().await.unwrap().removed_builtins;
    assert!(now.skills.is_empty() && now.agents.len() == 1 && now.commands.len() == 1, "{now:?}");
    h.client.library_restore(LibraryKind::Agent, None).await.unwrap();
    h.client.library_restore(LibraryKind::Command, None).await.unwrap();
    assert!(h.client.settings().await.unwrap().removed_builtins.is_empty());
    assert!(names_of_agents(&h).await.contains(&"planner".to_string()));
    assert!(names_of_commands(&h).await.contains(&"init".to_string()));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn new_ones_are_made_and_renamed_and_the_settings_follow() {
    let mut h = Harness::start("library-new").await;
    h.account("claude", "main").await;

    // A new agent with its model, effort and read-only.
    let request = Request::LibrarySave {
        kind: LibraryKind::Agent,
        name: "checker".into(),
        was: None,
        new: true,
        description: "Checks the work.".into(),
        body: "Check everything twice.".into(),
        agent: Some(LibraryAgent {
            model: Some("sonnet".into()),
            effort: Some("High".into()),
            read_only: true,
        }),
    };
    let checker = h.client.library_save(request).await.unwrap();
    assert_eq!(
        checker,
        LibraryItem {
            kind: LibraryKind::Agent,
            name: "checker".into(),
            description: "Checks the work.".into(),
            body: "Check everything twice.".into(),
            source: "user".into(),
            builtin: false,
            changed: false,
            agent: Some(LibraryAgent {
                model: Some("sonnet".into()),
                effort: Some("high".into()),
                read_only: true
            }),
        }
    );
    assert_eq!(
        std::fs::read_to_string(h.paths.agents_dir().join("checker.md")).unwrap(),
        "---\nname: checker\ndescription: Checks the work.\nmodel: sonnet\neffort: high\nsandbox: read-only\n---\n\
         Check everything twice.\n"
    );
    let listed =
        h.client.agents(None).await.unwrap().into_iter().find(|agent| agent.name == "checker").unwrap();
    assert_eq!((listed.model.as_deref(), listed.effort.as_deref()), (Some("sonnet"), Some("high")));
    assert!(listed.read_only && !listed.builtin && listed.source == "user");
    let thread = h.thread().await;
    let delegated = answer(&h.ask(&thread, "[delegate:checker:] [access] look at this").await);
    assert!(delegated.starts_with("Delegate said:") && delegated.contains("access=read-only"), "{delegated}");

    // A new skill and a new command, usable as `/name`.
    h.client
        .library_save(made(
            LibraryKind::Skill,
            "standup",
            "Write the daily standup.",
            "List yesterday, today, blockers.",
        ))
        .await
        .unwrap();
    h.client.library_save(made(LibraryKind::Command, "shout", "", "Say $ARGUMENTS loudly.")).await.unwrap();
    let commands = h.client.commands(None).await.unwrap();
    let shout = commands.iter().find(|command| command.name == "shout").unwrap();
    assert_eq!((shout.kind.as_str(), shout.source.as_str(), shout.builtin), ("command", "user", false));
    assert_eq!(shout.description, "Say $ARGUMENTS loudly.", "the first line stands in");
    assert!(commands.iter().any(|command| command.name == "standup" && command.kind == "skill"));
    assert_eq!(answer(&h.ask(&thread, "/shout hello").await), "You said: Say hello loudly.");
    let given = answer(&h.ask(&thread, "/standup now").await);
    assert!(given.starts_with("You said: Use the \"standup\" skill"), "{given}");
    assert!(given.contains("List yesterday, today, blockers."), "{given}");

    // Renamed: the files move and the settings that name them follow.
    let mut settings = h.client.settings().await.unwrap();
    settings.agent_models.insert("checker".into(), "codex".into());
    settings.disabled_skills.insert("standup".into());
    h.client.set_settings(settings).await.unwrap();
    let inspector = h
        .client
        .library_save(Request::LibrarySave {
            kind: LibraryKind::Agent,
            name: "inspector".into(),
            was: Some("checker".into()),
            new: false,
            description: "Checks the work.".into(),
            body: "Check everything twice.".into(),
            agent: checker.agent.clone(),
        })
        .await
        .unwrap();
    assert_eq!(inspector.name, "inspector");
    assert!(!h.paths.agents_dir().join("checker.md").exists());
    assert!(h.paths.agents_dir().join("inspector.md").is_file());
    h.client.library_save(renamed(LibraryKind::Skill, "standup", "daily-notes", "Notes.")).await.unwrap();
    assert!(!h.paths.skills_dir().join("standup").exists());
    let settings = h.client.settings().await.unwrap();
    assert_eq!(settings.agent_models.get("inspector").map(String::as_str), Some("codex"));
    assert!(!settings.agent_models.contains_key("checker"));
    assert!(
        settings.disabled_skills.contains("daily-notes") && !settings.disabled_skills.contains("standup")
    );
    let agents = h.client.agents(None).await.unwrap();
    let inspector = agents.iter().find(|agent| agent.name == "inspector").unwrap();
    assert_eq!(inspector.model_setting.as_deref(), Some("codex"));

    // Renaming one of Octet's own: the person's own under the new name, and
    // Octet's own of the old name is removed (it can be brought back).
    let planning =
        h.client.library_save(renamed(LibraryKind::Skill, "plan", "planning", "Plan it.")).await.unwrap();
    assert_eq!((planning.source.as_str(), planning.builtin, planning.changed), ("user", false, false));
    let names = names_of_skills(&h, None).await;
    assert!(names.contains(&"planning".to_string()) && !names.contains(&"plan".to_string()), "{names:?}");
    assert!(h.client.settings().await.unwrap().removed_builtins.skills.contains("plan"));

    // A new one may take a removed one's name: the removal is forgotten,
    // and it counts as Octet's own, changed.
    let plan = h.client.library_save(made(LibraryKind::Skill, "plan", "", "My plan.")).await.unwrap();
    assert_eq!((plan.builtin, plan.changed), (true, true));
    assert!(h.client.settings().await.unwrap().removed_builtins.is_empty());

    // Deleted, the choices made for them go too, and a new one of the same
    // name starts afresh.
    h.client.library_delete(LibraryKind::Agent, "inspector", None).await.unwrap();
    h.client.library_delete(LibraryKind::Skill, "daily-notes", None).await.unwrap();
    let settings = h.client.settings().await.unwrap();
    assert!(!settings.agent_models.contains_key("inspector"), "{:?}", settings.agent_models);
    assert!(!settings.disabled_skills.contains("daily-notes"), "{:?}", settings.disabled_skills);
    h.client.library_save(made(LibraryKind::Skill, "daily-notes", "", "Fresh.")).await.unwrap();
    let fresh = h.client.skills(None).await.unwrap().into_iter().find(|skill| skill.name == "daily-notes");
    assert!(fresh.unwrap().enabled, "switched on, as any new skill");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_octet_does_not_show_is_kept_and_the_refusals_say_why() {
    let h = Harness::start("library-kept").await;

    // Header keys Octet does not show stay where they were.
    write(
        h.paths.agents_dir().join("helper.md"),
        "---\nname: helper\ncolor: blue\ndescription: Helps.\nmetadata:\n  team: web\nmodel: inherit\n---\nHelp.\n",
    );
    let request = Request::LibrarySave {
        kind: LibraryKind::Agent,
        name: "helper".into(),
        was: None,
        new: false,
        description: "Helps out.".into(),
        body: "Help more.".into(),
        agent: Some(LibraryAgent { model: None, effort: Some("low".into()), read_only: false }),
    };
    h.client.library_save(request).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(h.paths.agents_dir().join("helper.md")).unwrap(),
        "---\nname: helper\ncolor: blue\ndescription: Helps out.\nmetadata:\n  team: web\neffort: low\n---\nHelp more.\n"
    );

    // A skill folder's other files stay.
    write(h.paths.skills_dir().join("notes").join("SKILL.md"), "---\nname: notes\nlicense: MIT\n---\nOld.\n");
    write(h.paths.skills_dir().join("notes").join("template.md"), "# Template\n");
    h.client.library_save(save(LibraryKind::Skill, "notes", "Take notes.", "New.")).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(h.paths.skills_dir().join("notes").join("SKILL.md")).unwrap(),
        "---\nname: notes\nlicense: MIT\ndescription: Take notes.\n---\nNew.\n"
    );
    assert_eq!(
        std::fs::read_to_string(h.paths.skills_dir().join("notes").join("template.md")).unwrap(),
        "# Template\n"
    );

    // Refusals, in plain words.
    let bad = refused(&h, made(LibraryKind::Skill, "Bad Name", "", "x")).await;
    assert!(bad.contains("A name has only small letters, digits and dashes."), "{bad}");
    for (kind, name) in
        [(LibraryKind::Agent, "explorer"), (LibraryKind::Skill, "notes"), (LibraryKind::Command, "init")]
    {
        let taken = refused(&h, made(kind, name, "", "x")).await;
        let word = kind.word();
        assert!(taken.contains(&format!("Another {word} already has this name.")), "{taken}");
    }
    let taken = refused(&h, renamed(LibraryKind::Skill, "notes", "debug", "x")).await;
    assert!(taken.contains("Another skill already has this name."), "{taken}");
    let empty = refused(&h, save(LibraryKind::Command, "nothing", "", "  ")).await;
    assert!(empty.contains("Write its instructions."), "{empty}");
    let huge = refused(&h, made(LibraryKind::Skill, "huge", "", &"x".repeat(70 * 1024))).await;
    assert!(huge.contains("too long") && huge.contains("64 KiB"), "{huge}");
    assert!(!h.paths.skills_dir().join("huge").exists());

    // A project's own is the project's.
    write(
        h.project.join(".octet/skills/house-style/SKILL.md"),
        "---\ndescription: Our style\n---\nWrite our way.",
    );
    let item = h.client.library_read(LibraryKind::Skill, "house-style", Some(&h.project)).await.unwrap();
    assert_eq!((item.source.as_str(), item.builtin, item.changed), ("project", false, false));
    let err = h.client.library_delete(LibraryKind::Skill, "house-style", Some(&h.project)).await.unwrap_err();
    assert!(
        format!("{err:#}").contains("This one belongs to the project: remove its file there."),
        "{err:#}"
    );
    assert!(h.project.join(".octet/skills/house-style/SKILL.md").is_file());
    let missing = h.client.library_delete(LibraryKind::Skill, "house-style", None).await.unwrap_err();
    assert!(format!("{missing:#}").contains("There is no skill called"), "{missing:#}");
    h.finish().await;
}
