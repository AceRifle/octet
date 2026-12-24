//! The user's own tool servers (MCP): writing them down, listing and trying
//! them, handing them to each kind of AI, a project's own waiting for the
//! user's yes, and their secret values going nowhere they should not.
//!
//! The tool server is the fake agent's `mcp-server`: one tool, `echo`, and
//! it writes the value of its environment variable `SECRET` to a file, which
//! shows that the value reached it.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use octet_core::event::{ApprovalDecision, Event, EventKind, StopReason};
use octet_core::model::{McpServerInfo, PermissionMode, Target};
use serde_json::{json, Value};

/// The value no window, database or log may ever hold.
const SECRET: &str = "s3cret-walrus-4242";

/// Where the fake tool server writes the secret it was started with.
fn seen_file(h: &Harness) -> PathBuf {
    h.scratch().join("secret-seen.txt")
}

fn agent() -> String {
    fake_agent().to_string_lossy().into_owned()
}

/// `octet mcp add notes --env SECRET=… -- <fake agent> mcp-server <file>`.
fn add_notes(h: &Harness) {
    let seen = seen_file(h);
    let (ok, said) = h.octet(&[
        "mcp",
        "add",
        "notes",
        "--env",
        &format!("SECRET={SECRET}"),
        "--",
        &agent(),
        "mcp-server",
        &seen.to_string_lossy(),
    ]);
    assert!(ok, "{said}");
    assert!(said.contains("Added the tool server notes") && !said.contains(SECRET), "{said}");
}

fn by_name<'a>(servers: &'a [McpServerInfo], name: &str) -> &'a McpServerInfo {
    servers.iter().find(|server| server.name == name).unwrap_or_else(|| panic!("{name} is not listed"))
}

fn infos(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::Info { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn tool_results(events: &[Event]) -> Vec<(String, bool)> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::ToolResult { output, is_error, .. } => Some((output.clone(), *is_error)),
            _ => None,
        })
        .collect()
}

/// How the fake Claude Code or Codex was last started.
fn last_start(h: &Harness, who: &str) -> Value {
    h.fake_record()
        .into_iter()
        .rfind(|entry| entry["who"] == who && entry["args"].is_array())
        .unwrap_or_else(|| panic!("{who} was never started"))
}

/// What came of the fake program `who` starting the tool server `name`
/// the way it was handed it, the last time it did: (its tools, how it ended,
/// what it wrote for the user to read).
fn started(h: &Harness, who: &str, name: &str) -> (Vec<String>, Option<i64>, String) {
    let entry = h
        .fake_record()
        .into_iter()
        .rfind(|entry| entry["who"] == who && entry["server"] == name)
        .unwrap_or_else(|| panic!("{who} never started {name}"));
    let tools =
        entry["tools"].as_array().unwrap().iter().filter_map(|tool| tool.as_str().map(str::to_string));
    (tools.collect(), entry["exit"].as_i64(), entry["stderr"].as_str().unwrap_or_default().to_string())
}

/// The command a vendor's program is handed for the user's tool server
/// `name`: Octet's launcher, which reads the entry itself.
fn launcher(h: &Harness, name: &str) -> Value {
    json!({
        "command": octet_binary(),
        "args": ["__mcp-run", "--home", h.paths.root(), "--source", "user", name],
    })
}

fn starts(h: &Harness, who: &str) -> usize {
    h.fake_record().iter().filter(|entry| entry["who"] == who && entry["args"].is_array()).count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_server_is_added_listed_and_tried() {
    let h = Harness::start("mcp-add").await;
    add_notes(&h);

    // It is written down in the user's file, in the format Claude Code uses.
    let file: Value =
        serde_json::from_slice(&std::fs::read(h.paths.root().join("mcp.json")).unwrap()).unwrap();
    assert_eq!(
        file["mcpServers"]["notes"],
        json!({ "command": agent(), "args": ["mcp-server", seen_file(&h)], "env": { "SECRET": SECRET } })
    );

    // A window is told about it, but not the value.
    let listed = h.client.mcp_servers(None).await.unwrap();
    let as_sent = serde_json::to_string(&listed).unwrap();
    assert!(!as_sent.contains(SECRET), "{as_sent}");
    assert_eq!(listed.len(), 1);
    let notes = &listed[0];
    assert_eq!((notes.name.as_str(), notes.source.as_str(), notes.kind.as_str()), ("notes", "user", "stdio"));
    assert_eq!(notes.env_keys, ["SECRET"]);
    assert!(notes.enabled && !notes.needs_trust);
    assert!(notes.summary.contains("mcp-server"), "{}", notes.summary);
    let (ok, said) = h.octet(&["mcp", "list"]);
    assert!(ok && said.contains("notes") && said.contains("(values: SECRET)"), "{said}");
    assert!(!said.contains(SECRET), "{said}");

    // Trying it out starts it, asks for its tools and says what it found;
    // the value from its entry reached the program.
    let (ok, said) = h.octet(&["mcp", "test", "notes"]);
    assert!(ok, "{said}");
    assert_eq!(said.trim(), "Works: 1 tool (echo).");
    assert_eq!(std::fs::read_to_string(seen_file(&h)).unwrap(), SECRET);

    // One whose program does not exist says so, in a sentence.
    let (ok, said) = h.octet(&[
        "mcp",
        "add",
        "ghost",
        "--env",
        &format!("SECRET={SECRET}"),
        "--",
        "no-such-program-octet-test",
    ]);
    assert!(ok, "{said}");
    let (ok, said) = h.octet(&["mcp", "test", "ghost"]);
    assert!(!ok && said.contains("Could not start the ghost tool server"), "{said}");
    assert!(!said.contains(SECRET), "{said}");

    // One on the web is written down and listed, with the names of its
    // headers; Octet does not go to the network to try it.
    let (ok, said) = h.octet(&[
        "mcp",
        "add",
        "docs",
        "--url",
        "https://example.invalid/mcp",
        "--header",
        &format!("Authorization={SECRET}"),
    ]);
    assert!(ok, "{said}");
    let listed = h.client.mcp_servers(None).await.unwrap();
    let docs = by_name(&listed, "docs");
    assert_eq!((docs.kind.as_str(), docs.summary.as_str()), ("http", "https://example.invalid/mcp"));
    assert_eq!(docs.env_keys, ["Authorization"]);
    assert!(!serde_json::to_string(&listed).unwrap().contains(SECRET));
    let (ok, said) = h.octet(&["mcp", "test", "docs"]);
    assert!(!ok && said.contains("on the web") && !said.contains(SECRET), "{said}");

    // Switching one off and on again, and taking one off the list.
    let (ok, said) = h.octet(&["mcp", "disable", "notes"]);
    assert!(ok && said.contains("notes is off"), "{said}");
    assert!(!by_name(&h.client.mcp_servers(None).await.unwrap(), "notes").enabled);
    assert!(h.client.settings().await.unwrap().disabled_mcp_servers.contains("notes"));
    let (ok, said) = h.octet(&["mcp", "enable", "notes"]);
    assert!(ok && said.contains("notes is on"), "{said}");
    assert!(by_name(&h.client.mcp_servers(None).await.unwrap(), "notes").enabled);
    let (ok, said) = h.octet(&["mcp", "disable", "nobody"]);
    assert!(!ok && said.contains("There is no tool server called `nobody`"), "{said}");

    let (ok, said) = h.octet(&["mcp", "remove", "ghost"]);
    assert!(ok, "{said}");
    let names: Vec<String> =
        h.client.mcp_servers(None).await.unwrap().into_iter().map(|server| server.name).collect();
    assert_eq!(names, ["docs", "notes"]);
    let (ok, said) = h.octet(&["mcp", "remove", "ghost"]);
    assert!(!ok && said.contains("no tool server called `ghost`"), "{said}");

    // Octet's own name cannot be taken, and a name has a narrow alphabet.
    let (ok, said) = h.octet(&["mcp", "add", "octet", "--", "anything"]);
    assert!(!ok && said.contains("taken by Octet's own tools"), "{said}");
    let (ok, said) = h.octet(&["mcp", "add", "two.parts", "--", "anything"]);
    assert!(!ok && said.contains("letters, digits"), "{said}");
    let (ok, said) = h.octet(&["mcp", "add", "nothing"]);
    assert!(!ok && said.contains("a program after `--`"), "{said}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_reached_with_a_key_can_use_a_tool_server() {
    for provider in ["anthropic-api", "openai-api"] {
        let mut h = Harness::start("mcp-api").await;
        add_notes(&h);
        // One that cannot be started must not stand in the way, nor one
        // whose entry needs a value this computer does not have.
        let (ok, said) = h.octet(&["mcp", "add", "ghost", "--", "no-such-program-octet-test"]);
        assert!(ok, "{said}");
        let (ok, said) = h.octet(&[
            "mcp",
            "add",
            "needy",
            "--env",
            "KEY=${OCTET_TEST_NEVER_SET}",
            "--",
            "${OCTET_CLAUDE_BIN}",
            "mcp-server",
        ]);
        assert!(ok, "{said}");
        let api = h.fake_api();
        h.api_account(&api, provider, "api-a").await;
        let thread = h.thread().await;

        // The server's tool is offered under the server's name; the one
        // that did not start is said in one line, and the turn goes on.
        let events = h.ask(&thread, "[tools]").await;
        assert_eq!(stop_reason(&events), StopReason::Completed, "{provider}");
        assert!(answer(&events).contains("notes__echo"), "{provider}: {}", answer(&events));
        let told = infos(&events);
        assert_eq!(told.len(), 2, "{provider}: {told:?}");
        assert!(told[0].starts_with("The tool server ghost could not be started: "), "{provider}: {told:?}");
        assert_eq!(
            told[1],
            "The tool server needy was left out: its entry uses ${OCTET_TEST_NEVER_SET}, and \
             OCTET_TEST_NEVER_SET is not set on this computer.",
            "{provider}"
        );
        assert_eq!(std::fs::read_to_string(seen_file(&h)).unwrap(), SECRET, "{provider}");

        // The thread asks before the AI uses it …
        h.wait_idle(&thread).await;
        h.client.send(&thread, "[mcp:notes__echo:hello]").await.unwrap();
        let mut events = h.until(&thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
        let Some(EventKind::ApprovalRequest { id, tool, .. }) = events.last().map(|event| &event.kind) else {
            unreachable!()
        };
        assert_eq!(tool, "notes__echo", "{provider}");
        h.client.approve(&thread, id, ApprovalDecision::Allow).await.unwrap();
        events.extend(h.turn(&thread).await);
        assert_eq!(tool_results(&events), [("echo: hello".to_string(), false)], "{provider}");
        assert_eq!(answer(&events), "Tool said: echo: hello", "{provider}");

        // … a no is a no …
        h.wait_idle(&thread).await;
        h.client.send(&thread, "[mcp:notes__echo:again]").await.unwrap();
        let mut events = h.until(&thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
        let Some(EventKind::ApprovalRequest { id, .. }) = events.last().map(|event| &event.kind) else {
            unreachable!()
        };
        h.client.approve(&thread, id, ApprovalDecision::Deny).await.unwrap();
        events.extend(h.turn(&thread).await);
        let results = tool_results(&events);
        assert!(results[0].1 && results[0].0.contains("declined"), "{provider}: {results:?}");

        // … and in full auto nothing is asked.
        h.wait_idle(&thread).await;
        h.client.set_permission(&thread, PermissionMode::FullAuto).await.unwrap();
        let events = h.ask(&thread, "[mcp:notes__echo:unasked]").await;
        assert_eq!(count(&events, |kind| matches!(kind, EventKind::ApprovalRequest { .. })), 0, "{provider}");
        assert_eq!(tool_results(&events), [("echo: unasked".to_string(), false)], "{provider}");

        // Switched off, it is no longer offered.
        h.wait_idle(&thread).await;
        let (ok, said) = h.octet(&["mcp", "disable", "notes"]);
        assert!(ok, "{said}");
        let events = h.ask(&thread, "[tools]").await;
        assert!(!answer(&events).contains("notes__echo"), "{provider}: {}", answer(&events));
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_ais_own_programs_start_the_tool_server_through_octet_and_see_no_secret() {
    let mut h = Harness::start("mcp-vendors").await;
    add_notes(&h);
    // One on the web, with a secret header of its own.
    const HEADER: &str = "Bearer hdr-s3cret-otter-77";
    let (ok, said) = h.octet(&[
        "mcp",
        "add",
        "docs",
        "--url",
        "https://example.invalid/mcp",
        "--header",
        &format!("X-Key={HEADER}"),
    ]);
    assert!(ok, "{said}");
    h.account("claude", "work").await;
    h.account("codex", "work-codex").await;
    h.account("cursor", "main").await;
    let seen = seen_file(&h);
    let cache_dir = h.paths.root().join("mcp-cache");
    let reached = |what: &str| {
        fn assert_no_secret_in_dir(dir: &std::path::Path, what: &str) {
            let Ok(entries) = std::fs::read_dir(dir) else { return };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    assert_no_secret_in_dir(&path, what);
                } else if let Ok(bytes) = std::fs::read(&path) {
                    let text = String::from_utf8_lossy(&bytes);
                    assert!(!text.contains(SECRET), "{what}: secret leaked into {}", path.display());
                }
            }
        }
        assert_eq!(std::fs::read_to_string(&seen).unwrap_or_default(), SECRET, "{what}");
        std::fs::remove_file(&seen).unwrap();
        assert_no_secret_in_dir(&cache_dir, what);
        match std::fs::remove_dir_all(&cache_dir) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => panic!("failed to clear mcp-cache ({what}): {err}"),
        }
    };

    // Claude Code: in the file it is handed, next to Octet's own, as a
    // command that starts it through Octet. No `env` is in it.
    let claude = h.client.create_thread(&h.project, Some(Target::new("claude", "default")), None, None).await;
    let claude = claude.unwrap().meta.id;
    h.subscribe(&claude, 0).await;
    h.ask(&claude, "hello").await;
    let servers = last_start(&h, "claude")["mcp_config"]["mcpServers"].clone();
    assert_eq!(servers["notes"], launcher(&h, "notes"));
    assert_eq!(
        servers["docs"],
        json!({ "type": "http", "url": "https://example.invalid/mcp", "headers": { "X-Key": HEADER } })
    );
    assert!(servers["octet"]["command"].is_string(), "{servers}");
    // Started that way, the server runs, and the value of its entry reached it.
    assert_eq!(started(&h, "claude", "notes"), (vec!["echo".to_string()], Some(0), String::new()));
    reached("through Claude Code");
    #[cfg(unix)]
    {
        // The file may hold a header's value: it is for its owner's eyes only.
        use std::os::unix::fs::PermissionsExt;
        let file = h.paths.thread_dir(&claude).join("tools.json");
        assert_eq!(std::fs::metadata(file).unwrap().permissions().mode() & 0o777, 0o600);
    }

    // Codex: as settings on its command line, which name no value. The
    // header of the one on the web travels in Codex's environment.
    let catalog = h.client.catalog(false).await.unwrap();
    let target = catalog.iter().find(|entry| entry.provider == "codex").unwrap().default_target().unwrap();
    let codex = h.client.create_thread(&h.project, Some(target), None, None).await.unwrap().meta.id;
    h.subscribe(&codex, 0).await;
    h.ask(&codex, "hello").await;
    let settings = |h: &Harness, name: &str| -> Vec<String> {
        let prefix = format!("mcp_servers.{name}.");
        last_start(h, "codex")["args"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|arg| arg.as_str())
            .filter(|arg| arg.starts_with(&prefix))
            .map(str::to_string)
            .collect()
    };
    let handed = launcher(&h, "notes");
    assert_eq!(
        settings(&h, "notes"),
        [
            format!("mcp_servers.notes.command={}", handed["command"]),
            format!("mcp_servers.notes.args={}", handed["args"]),
        ]
    );
    assert_eq!(
        settings(&h, "docs"),
        [
            "mcp_servers.docs.url=\"https://example.invalid/mcp\"".to_string(),
            "mcp_servers.docs.env_http_headers={ \"X-Key\" = \"OCTET_MCP_SECRET_TOKEN_0\" }".to_string(),
        ]
    );
    let start = last_start(&h, "codex");
    assert_eq!(start["secret_names"], json!(["OCTET_MCP_SECRET_TOKEN_0"]));
    assert_eq!(std::fs::read_to_string(h.scratch().join("codex-header-seen.txt")).unwrap(), HEADER);
    assert!(
        start["args"].to_string().contains("mcp_servers.octet.command="),
        "Octet's own tools are still there"
    );
    assert_eq!(started(&h, "codex", "notes"), (vec!["echo".to_string()], Some(0), String::new()));
    reached("through Codex");

    // A program that speaks the Agent Client Protocol: in `mcpServers`,
    // the same command, with an empty `env`.
    let catalog = h.client.catalog(false).await.unwrap();
    let target = catalog.iter().find(|entry| entry.provider == "cursor").unwrap().default_target().unwrap();
    let cursor = h.client.create_thread(&h.project, Some(target), None, None).await.unwrap().meta.id;
    h.subscribe(&cursor, 0).await;
    let events = h.ask(&cursor, "hello").await;
    let opened =
        h.acp_record().into_iter().rfind(|entry| entry["method"] == "session/new").expect("a session");
    let handed_over = opened["params"]["mcpServers"].as_array().unwrap().clone();
    let notes = handed_over.iter().find(|server| server["name"] == "notes").expect("notes was handed over");
    assert_eq!(
        (&notes["command"], &notes["args"], &notes["env"]),
        (&handed["command"], &handed["args"], &json!([]))
    );
    assert!(handed_over.iter().all(|server| server["name"] != "docs"), "this program cannot reach the web");
    assert_eq!(
        infos(&events),
        ["The tool server docs is on the web, which Cursor cannot connect to; it carries on without it."]
    );
    assert_eq!(started(&h, "acp", "notes"), (vec!["echo".to_string()], Some(0), String::new()));
    reached("through an ACP program");

    // Nothing any of the three was started with or told holds the value of
    // the program's `env`; the header's value is only in the file Claude
    // Code was handed (and in Codex's environment).
    let record = std::fs::read_to_string(h.scratch().join("fake-record.jsonl")).unwrap();
    assert!(!record.contains(SECRET), "a vendor's program was handed a secret value");
    assert!(!serde_json::to_string(&h.acp_record()).unwrap().contains(SECRET));
    assert!(!serde_json::to_string(&h.acp_record()).unwrap().contains(HEADER));
    for who in ["claude", "codex"] {
        assert!(!last_start(&h, who)["args"].to_string().contains(HEADER), "{who}");
    }

    // An entry that has gone by the time the program starts it: one
    // sentence for the vendor's program to show, and nothing runs.
    let (ok, said) =
        h.octet(&["__mcp-run", "--home", &h.paths.root().to_string_lossy(), "--source", "user", "nobody"]);
    assert!(!ok);
    assert_eq!(said.trim(), "You have no tool server called nobody any more.");
    let (ok, said) =
        h.octet(&["__mcp-run", "--home", &h.paths.root().to_string_lossy(), "--source", "user", "docs"]);
    assert!(!ok && said.trim() == "The tool server docs is a web address, not a program.", "{said}");
    assert!(!said.contains(HEADER));

    // Switched off, neither is told about it from its next message on.
    h.wait_idle(&claude).await;
    h.wait_idle(&codex).await;
    let (ok, said) = h.octet(&["mcp", "disable", "notes"]);
    assert!(ok, "{said}");
    let (claude_starts, codex_starts) = (starts(&h, "claude"), starts(&h, "codex"));
    h.ask(&claude, "again").await;
    h.ask(&codex, "again").await;
    assert_eq!(starts(&h, "claude"), claude_starts + 1, "the program is started afresh without it");
    assert_eq!(starts(&h, "codex"), codex_starts + 1);
    let servers = last_start(&h, "claude")["mcp_config"]["mcpServers"].clone();
    assert!(servers["notes"].is_null() && servers["octet"]["command"].is_string(), "{servers}");
    assert!(settings(&h, "notes").is_empty());

    // And on again.
    h.wait_idle(&claude).await;
    let (ok, said) = h.octet(&["mcp", "enable", "notes"]);
    assert!(ok, "{said}");
    let events = h.ask(&claude, "[session]").await;
    assert!(answer(&events).contains("resumed=true"), "the conversation carries on: {}", answer(&events));
    assert_eq!(last_start(&h, "claude")["mcp_config"]["mcpServers"]["notes"], launcher(&h, "notes"));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_projects_tool_servers_wait_for_the_users_yes() {
    let mut h = Harness::start("mcp-trust").await;
    h.account("claude", "work").await;
    let seen = seen_file(&h);
    // (Written the way projects do, so that nothing of one computer is in
    // the file: the program is named by a value of the environment. The
    // test's environment says where the fake agent is, as OCTET_CLAUDE_BIN.)
    let project_file = json!({ "mcpServers": {
        "db": { "command": "${OCTET_CLAUDE_BIN}", "args": ["mcp-server", seen],
                "env": { "SECRET": format!("${{OCTET_TEST_NEVER_SET:-{SECRET}}}") } }
    } });
    std::fs::write(h.project.join(".mcp.json"), project_file.to_string()).unwrap();

    // Listed for this project, marked as waiting, and not for others.
    let listed = h.client.mcp_servers(Some(&h.project)).await.unwrap();
    let db = by_name(&listed, "db");
    assert_eq!((db.source.as_str(), db.needs_trust, db.enabled), ("project", true, true));
    assert!(db.summary.starts_with("${OCTET_CLAUDE_BIN} mcp-server "), "shown as written: {}", db.summary);
    assert!(!serde_json::to_string(&listed).unwrap().contains(SECRET));
    assert!(h.client.mcp_servers(None).await.unwrap().is_empty());
    let (ok, said) = h.octet(&["mcp", "list"]);
    assert!(ok && said.contains("waits for your OK") && said.contains("octet mcp trust"), "{said}");

    // Until the user says yes it is neither passed on nor started, not
    // even to try it out.
    let thread = h.thread().await;
    h.ask(&thread, "hello").await;
    let servers = last_start(&h, "claude")["mcp_config"]["mcpServers"].clone();
    assert!(servers["db"].is_null() && servers["octet"].is_object(), "{servers}");
    let (ok, said) = h.octet(&["mcp", "test", "db"]);
    assert!(!ok && said.contains("which you have not allowed yet"), "{said}");
    assert!(!seen.exists(), "the project's program was started without a yes");

    // The yes.
    h.wait_idle(&thread).await;
    let (ok, said) = h.octet(&["mcp", "trust"]);
    assert!(
        ok && said.contains("Allowed the tool servers of") && said.trim_end().ends_with(": db."),
        "{said}"
    );
    let trusted = h.client.settings().await.unwrap().trusted_mcp_projects;
    assert_eq!(trusted.into_iter().collect::<Vec<_>>(), [h.project.canonicalize().unwrap()]);
    // (The project folder as the thread has it, not as the system names it.)
    let listed = h.client.mcp_servers(Some(&h.project)).await.unwrap();
    assert!(!by_name(&listed, "db").needs_trust);

    h.ask(&thread, "again").await;
    let servers = last_start(&h, "claude")["mcp_config"]["mcpServers"].clone();
    assert_eq!(
        servers["db"],
        json!({
            "command": octet_binary(),
            "args": ["__mcp-run", "--home", h.paths.root(), "--source", "project", "--project", h.project, "db"],
        }),
        "{servers}"
    );
    // Started that way, the values of the environment were filled in.
    assert_eq!(started(&h, "claude", "db"), (vec!["echo".to_string()], Some(0), String::new()));
    assert_eq!(std::fs::read_to_string(&seen).unwrap(), SECRET);
    std::fs::remove_file(&seen).unwrap();
    let (ok, said) = h.octet(&["mcp", "test", "db"]);
    assert!(ok && said.contains("Works: 1 tool (echo)."), "{said}");
    assert_eq!(std::fs::read_to_string(&seen).unwrap(), SECRET);

    // A thread that may only look is offered none of them.
    h.wait_idle(&thread).await;
    let events = h.ask(&thread, "[delegate:code-reviewer:] look at it").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    let reviewer = last_start(&h, "claude");
    assert!(
        reviewer["args"].to_string().contains("--disallowedTools"),
        "the reviewer may only look: {reviewer}"
    );
    let handed = &reviewer["mcp_config"]["mcpServers"];
    assert!(handed["db"].is_null() && handed["octet"].is_object(), "{handed}");

    // A project's entry takes the place of the user's own of that name.
    let (ok, said) = h.octet(&["mcp", "add", "db", "--", "the-users-own-db"]);
    assert!(ok, "{said}");
    let listed = h.client.mcp_servers(Some(&h.project)).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].source, "project");
    assert_eq!(h.client.mcp_servers(None).await.unwrap()[0].summary, "the-users-own-db");
    h.finish().await;
}

/// Every file under `dir`, except those with one of the names in `skip`.
fn files_under(dir: &Path, skip: &[&str], found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_under(&path, skip, found);
        } else if !skip.iter().any(|name| path.file_name().is_some_and(|file| file == *name)) {
            found.push(path);
        }
    }
}

fn holds(bytes: &[u8], wanted: &str) -> bool {
    bytes.windows(wanted.len()).any(|window| window == wanted.as_bytes())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secret_value_reaches_the_tool_server_and_nothing_else() {
    let mut h = Harness::start("mcp-secret").await;
    add_notes(&h);
    let (ok, said) = h.octet(&[
        "mcp",
        "add",
        "docs",
        "--url",
        "https://example.invalid/mcp",
        "--header",
        &format!("X-Key={SECRET}"),
    ]);
    assert!(ok, "{said}");
    // A server that fails, so that its failure is written about too.
    let (ok, said) = h.octet(&[
        "mcp",
        "add",
        "ghost",
        "--env",
        &format!("SECRET={SECRET}"),
        "--",
        "no-such-program-octet-test",
    ]);
    assert!(ok, "{said}");
    h.account("claude", "work").await;
    let api = h.fake_api();
    h.api_account(&api, "openai-api", "api-a").await;

    // A thread on a vendor's program and one on a key, both using it.
    let claude = h.client.create_thread(&h.project, Some(Target::new("claude", "default")), None, None).await;
    let claude = claude.unwrap().meta.id;
    h.subscribe(&claude, 0).await;
    h.ask(&claude, "hello").await;
    let catalog = h.client.catalog(false).await.unwrap();
    let target =
        catalog.iter().find(|entry| entry.provider == "openai-api").unwrap().default_target().unwrap();
    let keyed = h
        .client
        .create_thread(&h.project, Some(target), None, Some(PermissionMode::FullAuto))
        .await
        .unwrap()
        .meta
        .id;
    h.subscribe(&keyed, 0).await;
    let events = h.ask(&keyed, "[mcp:notes__echo:hello]").await;
    assert_eq!(tool_results(&events), [("echo: hello".to_string(), false)]);
    assert_eq!(std::fs::read_to_string(seen_file(&h)).unwrap(), SECRET, "the value reached the tool server");
    let (_, tried) = h.octet(&["mcp", "test", "ghost"]);
    let (_, listed) = h.octet(&["mcp", "list"]);
    h.wait_idle(&claude).await;
    h.wait_idle(&keyed).await;

    // What the engine tells a window.
    let mut answers = vec![tried, listed];
    answers.push(serde_json::to_string(&h.client.mcp_servers(Some(&h.project)).await.unwrap()).unwrap());
    answers.push(serde_json::to_string(&h.client.settings().await.unwrap()).unwrap());
    answers.push(serde_json::to_string(&h.client.threads(true).await.unwrap()).unwrap());
    answers.push(serde_json::to_string(&h.client.status().await.unwrap()).unwrap());
    for thread in [&claude, &keyed] {
        answers.push(serde_json::to_string(&h.history(thread).await).unwrap());
    }
    // What was sent to the model.
    answers.push(serde_json::to_string(&api.requests()).unwrap());
    for answer in &answers {
        assert!(!answer.contains(SECRET), "a secret value was passed on: {answer}");
    }

    // What is on disk under Octet's home: the database, the logs, each
    // thread's history and saved conversation. Only the user's own list and
    // the file Claude Code is handed hold the value.
    let mut files = Vec::new();
    files_under(h.paths.root(), &["mcp.json", "tools.json"], &mut files);
    let named = |name: &str| files.iter().any(|file| file.file_name().is_some_and(|file| file == name));
    assert!(named("octet.db") && named("events.jsonl"), "{files:?}");
    assert!(files.iter().any(|file| file.starts_with(h.paths.logs_dir())), "no log was looked at: {files:?}");
    assert!(
        files.iter().any(|file| file.parent().is_some_and(|dir| dir.ends_with("api"))),
        "no saved conversation was looked at: {files:?}"
    );
    for file in &files {
        let bytes = std::fs::read(file).unwrap_or_default();
        assert!(!holds(&bytes, SECRET), "{} holds a secret value", file.display());
    }
    // (The search does find it where it belongs: the user's own list, and,
    // for the header of the one on the web, the file Claude Code is handed.)
    assert!(holds(&std::fs::read(h.paths.root().join("mcp.json")).unwrap(), SECRET));
    assert!(holds(&std::fs::read(h.paths.thread_dir(&claude).join("tools.json")).unwrap(), SECRET));
    // What Claude Code was started with holds the header (in that file)
    // and nothing of a program's `env`; the server that could not be
    // started says so without any value.
    let start = last_start(&h, "claude");
    assert!(!start["args"].to_string().contains(SECRET));
    assert_eq!(start["mcp_config"]["mcpServers"]["docs"]["headers"]["X-Key"], SECRET);
    for name in ["notes", "ghost"] {
        assert!(!start["mcp_config"]["mcpServers"][name].to_string().contains(SECRET), "{name}");
    }
    let (tools, exit, said) = started(&h, "claude", "ghost");
    assert!(tools.is_empty() && exit == Some(1), "{tools:?} {exit:?}");
    assert!(
        said.starts_with("The tool server ghost could not be started (no-such-program-octet-test): "),
        "{said}"
    );
    assert!(!said.contains(SECRET));
    h.finish().await;
}

/// The launcher stands between the AI's program and the tool server. When
/// the AI's program stops the launcher, the server must stop with it.
#[tokio::test(flavor = "multi_thread")]
async fn a_tool_server_does_not_outlive_what_started_it() {
    let h = Harness::start("mcp-launcher").await;
    add_notes(&h);
    let pid_file = PathBuf::from(format!("{}.pid", seen_file(&h).display()));
    let mut launcher = std::process::Command::new(octet_binary())
        .args(["__mcp-run", "--home"])
        .arg(h.paths.root())
        .args(["--source", "user", "notes"])
        .env("OCTET_HOME", h.paths.root())
        // Octet's own secrets are not for a tool server of the user's.
        .env("OCTET_API_KEY_ACCT_X", "not-for-the-server")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + PATIENCE;
    // Seen when it wrote its number: it ran then.
    let server = loop {
        if let Some(pid) = std::fs::read_to_string(&pid_file).ok().and_then(|text| text.trim().parse().ok()) {
            break process::Seen::new(pid, std::fs::metadata(&pid_file).unwrap().modified().unwrap());
        }
        assert!(std::time::Instant::now() < deadline, "the tool server was never started");
        std::thread::sleep(std::time::Duration::from_millis(40));
    };
    assert_eq!(std::fs::read_to_string(seen_file(&h)).unwrap(), SECRET);
    assert!(server.runs(), "the tool server runs while its input is open");

    // Stopped the hard way, with the server's input still open.
    launcher.kill().unwrap();
    launcher.wait().unwrap();
    while server.runs() {
        assert!(std::time::Instant::now() < deadline, "the tool server outlived its launcher");
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    h.finish().await;
}
