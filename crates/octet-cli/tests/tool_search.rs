//! End-to-end coverage for on-demand tool loading:
//! - Computer Use tools omitted while Computer Use is off and added when toggled on;
//! - Anthropic native Tool Search (`defer_loading`), server-block round-tripping, and 400 fallback;
//! - OpenAI client-side tool search (`octet_find_tools` / `octet_call_tool`), warm-cache lazy stdio
//!   MCP launching, and preserved per-tool approval cards;
//! - Claude Code `ENABLE_TOOL_SEARCH=true` without ever using the CLI gateway;
//! - Codex and ACP (`cursor`) deferred `octet` + `octet-mcp` gateway, eager bypass, direct JSON-RPC
//!   gateway execution, secret hygiene, and `octet-mcp` reserved name enforcement.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::*;
use octet_core::event::{ApprovalDecision, Event, EventKind, StopReason};
use octet_core::model::{PermissionMode, Target};
use serde_json::{json, Value};

const SECRET: &str = "s3cret-narwhal-9191";

fn agent() -> String {
    fake_agent().to_string_lossy().into_owned()
}

fn add_fake_mcp(h: &Harness, name: &str, seen: &Path) {
    let (ok, said) = h.octet(&[
        "mcp",
        "add",
        name,
        "--env",
        &format!("SECRET={SECRET}"),
        "--",
        &agent(),
        "mcp-server",
        &seen.to_string_lossy(),
    ]);
    assert!(ok, "{said}");
    assert!(!said.contains(SECRET), "{said}");
}

fn last_start(h: &Harness, who: &str) -> Value {
    h.fake_record()
        .into_iter()
        .rfind(|entry| entry["who"] == who && entry["args"].is_array())
        .unwrap_or_else(|| panic!("{who} was never started"))
}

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

fn launcher(h: &Harness, name: &str) -> Value {
    json!({
        "command": octet_binary(),
        "args": ["__mcp-run", "--home", h.paths.root(), "--source", "user", name],
    })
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

fn assert_no_secret_in_dir(dir: &Path, what: &str) {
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

fn parse_tool_list(reply: &str) -> Vec<&str> {
    reply
        .strip_prefix("tools=")
        .unwrap_or_else(|| panic!("expected `tools=…`, got: {reply}"))
        .split(',')
        .filter(|name| !name.is_empty())
        .collect()
}

fn codex_setting(start: &Value, key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    start["args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|arg| arg.as_str())
        .find_map(|arg| arg.strip_prefix(&prefix).map(str::to_string))
}

fn rpc(stdin: &mut impl Write, stdout: &mut impl BufRead, msg: Value) -> Value {
    writeln!(stdin, "{msg}").unwrap();
    stdin.flush().unwrap();
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap_or_else(|e| panic!("bad json-rpc line `{line}`: {e}"))
}

/// Run `octet __mcp-run` through `initialize` + `tools/list` so the disk cache
/// under `mcp-cache/` is populated for `name`, then close it cleanly.
fn warm_mcp_cache(h: &Harness, name: &str) {
    let mut child = Command::new(octet_binary())
        .args(["__mcp-run", "--home"])
        .arg(h.paths.root())
        .args(["--source", "user", name])
        .env("OCTET_HOME", h.paths.root())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn octet __mcp-run to warm cache");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let _ = rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "1" }
            }
        }),
    );
    writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).unwrap();
    stdin.flush().unwrap();
    let listed = rpc(
        &mut stdin,
        &mut stdout,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
    );
    assert!(listed["result"]["tools"].is_array(), "expected tools list while warming cache: {listed}");
    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success(), "__mcp-run cache warmup failed: {status}");
}

#[tokio::test(flavor = "multi_thread")]
async fn computer_tools_are_omitted_when_computer_use_is_off_and_added_when_enabled() {
    let mut h = Harness::start("ts-computer").await;
    h.account("claude", "main").await;
    let thread = h.thread().await;

    // Default: computer_use is false.
    let tools = answer(&h.ask(&thread, "[tools]").await);
    let list = parse_tool_list(&tools);
    assert!(list.contains(&"skill") && list.contains(&"ask"), "{tools}");
    for computer in octet_backend::COMPUTER_TOOLS {
        assert!(!list.contains(&computer), "computer tool `{computer}` should be omitted when off: {tools}");
    }

    // Enable computer_use and ask on the same thread; BackendKey restarts
    // the idle backend so `octet __mcp` refreshes `tools/list`.
    h.wait_idle(&thread).await;
    let mut settings = h.client.settings().await.unwrap();
    settings.computer_use = true;
    h.client.set_settings(settings).await.unwrap();

    let tools = answer(&h.ask(&thread, "[tools]").await);
    let list = parse_tool_list(&tools);
    for computer in octet_backend::COMPUTER_TOOLS {
        assert!(list.contains(&computer), "computer tool `{computer}` should be present when on: {tools}");
    }

    // Toggle computer_use back off; tools disappear again.
    h.wait_idle(&thread).await;
    let mut settings = h.client.settings().await.unwrap();
    settings.computer_use = false;
    h.client.set_settings(settings).await.unwrap();

    let tools = answer(&h.ask(&thread, "[tools]").await);
    let list = parse_tool_list(&tools);
    for computer in octet_backend::COMPUTER_TOOLS {
        assert!(
            !list.contains(&computer),
            "computer tool `{computer}` should be omitted again when turned off: {tools}"
        );
    }

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn anthropic_api_tool_search_defers_tools_round_trips_server_blocks_and_falls_back() {
    let mut h = Harness::start("ts-anthropic").await;
    let seen = h.scratch().join("anthropic-notes-seen.txt");
    add_fake_mcp(&h, "notes", &seen);

    let api = h.fake_api();
    h.api_account(&api, "anthropic-api", "api-a").await;

    let mut settings = h.client.settings().await.unwrap();
    settings.tool_search_api = true;
    h.client.set_settings(settings).await.unwrap();

    let catalog = h.client.catalog(false).await.unwrap();
    let target =
        catalog.iter().find(|entry| entry.provider == "anthropic-api").unwrap().default_target().unwrap();
    let thread = h
        .client
        .create_thread(&h.project, Some(target), None, Some(PermissionMode::FullAuto))
        .await
        .unwrap()
        .meta
        .id;
    h.subscribe(&thread, 0).await;

    let message_requests = |api: &FakeApi| -> Vec<Value> {
        api.requests()
            .into_iter()
            .filter(|req| req["path"] == "/v1/messages" && req["one_shot"] != true)
            .collect()
    };

    // Turn 1: native Anthropic BM25 tool search + server block round-trip.
    let events = h.ask(&thread, "[tool-search-anthropic:notes__echo:hello]").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert_eq!(answer(&events), "Tool said: echo: hello");
    assert_eq!(std::fs::read_to_string(&seen).unwrap(), SECRET);

    let reqs = message_requests(&api);
    assert!(reqs.len() >= 2, "expected at least 2 message requests, got {}", reqs.len());

    let first_tools = reqs[0]["body"]["tools"].as_array().expect("tools array");
    assert!(
        first_tools.iter().any(|t| {
            t["type"] == "tool_search_tool_bm25_20251119" && t["name"] == "tool_search_tool_bm25"
        }),
        "missing bm25 tool search entry: {first_tools:?}"
    );
    for core in ["read_file", "edit_file", "write_file", "run_command"] {
        let tool = first_tools
            .iter()
            .find(|t| t["name"] == core)
            .unwrap_or_else(|| panic!("missing core tool {core}"));
        assert!(tool["defer_loading"] != true, "core tool {core} must not be deferred: {tool}");
    }
    for deferred in ["notes__echo", "browser_open"] {
        let tool = first_tools
            .iter()
            .find(|t| t["name"] == deferred)
            .unwrap_or_else(|| panic!("missing deferred tool {deferred}"));
        assert_eq!(tool["defer_loading"], json!(true), "tool {deferred} should be deferred: {tool}");
    }

    // Second request must round-trip server_tool_use, tool_search_tool_result, and tool_use.
    let second_messages = reqs[1]["body"]["messages"].as_array().expect("messages array");
    let assistant_content = second_messages
        .iter()
        .find(|m| m["role"] == "assistant")
        .and_then(|m| m["content"].as_array())
        .expect("assistant content blocks");
    assert!(
        assistant_content.iter().any(|b| {
            b["type"] == "server_tool_use"
                && b["name"] == "tool_search_tool_bm25"
                && b["input"]["query"] == "notes__echo"
        }),
        "missing round-tripped server_tool_use: {assistant_content:?}"
    );
    assert!(
        assistant_content.iter().any(|b| {
            b["type"] == "tool_search_tool_result"
                && b["content"]["tool_references"]
                    .as_array()
                    .is_some_and(|refs| refs.iter().any(|r| r["tool_name"] == "notes__echo"))
        }),
        "missing round-tripped tool_search_tool_result: {assistant_content:?}"
    );
    assert!(
        assistant_content.iter().any(|b| b["type"] == "tool_use" && b["name"] == "notes__echo"),
        "missing round-tripped tool_use: {assistant_content:?}"
    );

    // Turn 2: 400 defer_loading rejection falls back automatically and retries once without defer_loading.
    h.wait_idle(&thread).await;
    let before_reject = message_requests(&api).len();
    let events = h.ask(&thread, "[tool-search-reject] [tools]").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);

    let info_lines = infos(&events);
    assert!(
        info_lines.iter().any(|line| {
            line.contains("on-demand tool search") && line.contains("loading all tools upfront")
        }),
        "expected fallback info notice, got: {info_lines:?}"
    );

    let after_reqs = message_requests(&api);
    assert!(
        after_reqs.len() >= before_reject + 2,
        "expected rejected request + retry, got {} new requests",
        after_reqs.len() - before_reject
    );
    let retry_tools = after_reqs.last().unwrap()["body"]["tools"].as_array().expect("retry tools");
    assert!(
        retry_tools.iter().all(|t| t["type"] != "tool_search_tool_bm25_20251119"),
        "retry should not include bm25 tool: {retry_tools:?}"
    );
    assert!(
        retry_tools.iter().all(|t| t["defer_loading"] != true),
        "retry should not defer any tool: {retry_tools:?}"
    );

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn openai_api_tool_search_and_lazy_stdio_mcp_preserve_approvals_and_cache() {
    let mut h = Harness::start("ts-openai").await;
    let seen = h.scratch().join("openai-notes-seen.txt");
    add_fake_mcp(&h, "notes", &seen);

    // Warm the disk cache via `octet __mcp-run`, verify `notes` ran and wrote
    // `SECRET`, then delete `seen` so we can prove whether the child process is
    // spawned again on the warm cache.
    warm_mcp_cache(&h, "notes");
    assert_eq!(std::fs::read_to_string(&seen).unwrap(), SECRET);
    std::fs::remove_file(&seen).unwrap();

    let mut settings = h.client.settings().await.unwrap();
    settings.tool_search_api = true;
    h.client.set_settings(settings).await.unwrap();

    let api = h.fake_api();
    h.api_account(&api, "openai-api", "api-a").await;

    let catalog = h.client.catalog(false).await.unwrap();
    let target =
        catalog.iter().find(|entry| entry.provider == "openai-api").unwrap().default_target().unwrap();
    // Default Ask permission mode (NOT FullAuto).
    let thread = h.client.create_thread(&h.project, Some(target), None, None).await.unwrap().meta.id;
    h.subscribe(&thread, 0).await;

    // Turn 1: search for deferred tools.
    let events = h.ask(&thread, "[find-tools:echo]").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);

    let chat_reqs: Vec<Value> = api
        .requests()
        .into_iter()
        .filter(|req| req["path"] == "/v1/chat/completions" && req["one_shot"] != true)
        .collect();
    assert!(!chat_reqs.is_empty(), "expected OpenAI chat completion requests");

    let offered: Vec<&str> = chat_reqs[0]["body"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    assert!(offered.contains(&"octet_find_tools"), "{offered:?}");
    assert!(offered.contains(&"octet_call_tool"), "{offered:?}");
    assert!(offered.contains(&"read_file") && offered.contains(&"run_command"), "{offered:?}");
    assert!(!offered.contains(&"notes__echo"), "notes__echo should be deferred: {offered:?}");

    let system_prompt = chat_reqs[0]["body"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "system")
        .filter_map(|m| m["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        system_prompt.contains("octet_find_tools") && system_prompt.contains("octet_call_tool"),
        "system prompt should describe tool search: {system_prompt}"
    );

    let reply = answer(&events);
    assert!(
        reply.starts_with("Tool said:") && reply.contains("notes__echo") && reply.contains("text"),
        "search output should list notes__echo and its `text` parameter: {reply}"
    );

    // Warm-cache lazy launch check: `notes` must NOT have been spawned just to list/search tools!
    assert!(!seen.exists(), "warm-cached stdio MCP server should not spawn during tool listing/search");

    // Turn 2: call deferred tool via `octet_call_tool`; approval card must show real tool name.
    h.wait_idle(&thread).await;
    h.client.send(&thread, "[call-deferred:notes__echo:hi-deferred]").await.unwrap();
    let mut events = h.until(&thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
    let Some(EventKind::ApprovalRequest { id, tool, .. }) = events.last().map(|event| &event.kind) else {
        unreachable!()
    };
    assert_eq!(tool, "notes__echo", "approval must name the real target tool, not octet_call_tool");
    h.client.approve(&thread, id, ApprovalDecision::Allow).await.unwrap();
    events.extend(h.turn(&thread).await);

    assert_eq!(stop_reason(&events), StopReason::Completed);
    assert_eq!(tool_results(&events), [("echo: hi-deferred".to_string(), false)]);
    assert_eq!(answer(&events), "Tool said: echo: hi-deferred");
    assert_eq!(std::fs::read_to_string(&seen).unwrap(), SECRET);

    // Secret hygiene: never in API requests or disk cache.
    assert!(!serde_json::to_string(&api.requests()).unwrap().contains(SECRET));
    assert_no_secret_in_dir(&h.paths.mcp_cache_dir(), "openai tool search cache");

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_code_enables_tool_search_env_and_never_uses_cli_gateway() {
    let mut h = Harness::start("ts-claude").await;
    let seen = h.scratch().join("claude-notes-seen.txt");
    add_fake_mcp(&h, "notes", &seen);
    h.account("claude", "work").await;

    let thread = h.thread().await;

    // Turn 1: defaults (claude_tool_search == false, mcp_tool_gateway == false).
    h.ask(&thread, "hello").await;
    let start = last_start(&h, "claude");
    assert!(
        start["settings"]["env"]["ENABLE_TOOL_SEARCH"].is_null(),
        "ENABLE_TOOL_SEARCH should be absent by default: {start}"
    );
    let servers = &start["mcp_config"]["mcpServers"];
    assert_eq!(servers["notes"], launcher(&h, "notes"));
    assert!(servers["octet-mcp"].is_null(), "octet-mcp must not be present: {servers}");

    // Turn 2: enable BOTH claude_tool_search and mcp_tool_gateway.
    h.wait_idle(&thread).await;
    let mut settings = h.client.settings().await.unwrap();
    settings.claude_tool_search = true;
    settings.mcp_tool_gateway = true;
    h.client.set_settings(settings).await.unwrap();

    h.ask(&thread, "hello again").await;
    let start = last_start(&h, "claude");
    assert_eq!(
        start["settings"]["env"]["ENABLE_TOOL_SEARCH"],
        json!("true"),
        "ENABLE_TOOL_SEARCH should be set to \"true\": {start}"
    );
    let servers = &start["mcp_config"]["mcpServers"];
    assert_eq!(servers["notes"], launcher(&h, "notes"), "Claude Code keeps user MCPs direct");
    assert!(servers["octet-mcp"].is_null(), "Claude Code must never receive octet-mcp: {servers}");
    let octet_args = servers["octet"]["args"].as_array().expect("octet args");
    assert!(
        !octet_args.iter().any(|arg| arg == "--deferred"),
        "Claude Code must never receive --deferred: {octet_args:?}"
    );

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_and_acp_use_deferred_octet_and_mcp_gateway_without_leaking_secrets() {
    let mut h = Harness::start("ts-gateway").await;
    let seen_notes = h.scratch().join("gw-notes-seen.txt");
    let seen_pinned = h.scratch().join("gw-pinned-seen.txt");
    add_fake_mcp(&h, "notes", &seen_notes);
    add_fake_mcp(&h, "pinned", &seen_pinned);

    // Mark `pinned` as eager in mcp.json.
    let mut mcp_file: Value = serde_json::from_slice(&std::fs::read(h.paths.mcp_file()).unwrap()).unwrap();
    mcp_file["mcpServers"]["pinned"]["eager"] = json!(true);
    std::fs::write(h.paths.mcp_file(), serde_json::to_vec_pretty(&mcp_file).unwrap()).unwrap();

    h.account("codex", "work-codex").await;
    h.account("cursor", "main").await;
    h.account("antigravity", "google").await;

    let mut settings = h.client.settings().await.unwrap();
    settings.mcp_tool_gateway = true;
    h.client.set_settings(settings).await.unwrap();

    // --- Codex thread ---
    let catalog = h.client.catalog(false).await.unwrap();
    let codex_target =
        catalog.iter().find(|entry| entry.provider == "codex").unwrap().default_target().unwrap();
    let codex = h.client.create_thread(&h.project, Some(codex_target), None, None).await.unwrap().meta.id;
    h.subscribe(&codex, 0).await;

    let events = h.ask(&codex, "[tools]").await;
    assert_eq!(stop_reason(&events), StopReason::Completed);

    let start = last_start(&h, "codex");
    let octet_args: Vec<String> = serde_json::from_str(
        &codex_setting(&start, "mcp_servers.octet.args").expect("mcp_servers.octet.args"),
    )
    .unwrap();
    assert!(octet_args.iter().any(|a| a == "--deferred"), "expected --deferred in {octet_args:?}");

    let gw_cmd: String = serde_json::from_str(
        &codex_setting(&start, "mcp_servers.octet-mcp.command").expect("mcp_servers.octet-mcp.command"),
    )
    .unwrap();
    assert_eq!(PathBuf::from(gw_cmd), octet_binary());

    let gw_args: Vec<String> = serde_json::from_str(
        &codex_setting(&start, "mcp_servers.octet-mcp.args").expect("mcp_servers.octet-mcp.args"),
    )
    .unwrap();
    assert_eq!(gw_args.first().map(String::as_str), Some("__mcp-gateway"), "{gw_args:?}");
    assert!(gw_args.iter().any(|a| a == "user:notes"), "{gw_args:?}");
    assert!(!gw_args.iter().any(|a| a == "user:pinned"), "{gw_args:?}");
    assert!(!gw_args.iter().any(|a| a.contains(SECRET)), "{gw_args:?}");

    assert!(codex_setting(&start, "mcp_servers.notes.command").is_none(), "notes should be folded");
    assert!(codex_setting(&start, "mcp_servers.pinned.command").is_some(), "pinned should stay direct");

    let tools_reply = answer(&events);
    let tool_list = parse_tool_list(&tools_reply);
    assert_eq!(
        tool_list,
        ["skill", "ask", "notify_user", "tool_search", "tool_call"],
        "deferred octet MCP should expose only core + search/call tools: {tools_reply}"
    );

    assert_eq!(
        started(&h, "codex", "octet-mcp"),
        (vec!["mcp_search".to_string(), "mcp_call".to_string()], Some(0), String::new())
    );
    assert_eq!(started(&h, "codex", "pinned"), (vec!["echo".to_string()], Some(0), String::new()));

    // --- Direct JSON-RPC end-to-end check on the exact `octet __mcp-gateway` args Codex received ---
    // Warm `notes`'s cache first, then remove `seen_notes` so we verify warm `mcp_search` doesn't spawn
    // `notes` while `mcp_call` lazily spawns it and delivers `SECRET`.
    warm_mcp_cache(&h, "notes");
    assert_eq!(std::fs::read_to_string(&seen_notes).unwrap(), SECRET);
    std::fs::remove_file(&seen_notes).unwrap();

    let mut child = Command::new(octet_binary())
        .args(&gw_args)
        .env("OCTET_HOME", h.paths.root())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn octet __mcp-gateway");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let init = rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "1" }
            }
        }),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "octet-mcp", "{init}");
    writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).unwrap();
    stdin.flush().unwrap();

    let listed = rpc(
        &mut stdin,
        &mut stdout,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
    );
    let names: Vec<&str> =
        listed["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names, ["mcp_search", "mcp_call"], "{listed}");

    let searched = rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "mcp_search", "arguments": { "query": "echo" } }
        }),
    );
    let search_text = searched["result"]["content"][0]["text"].as_str().unwrap_or_default();
    let search_json: Value = serde_json::from_str(search_text)
        .unwrap_or_else(|e| panic!("mcp_search text should be JSON `{search_text}`: {e}"));
    let found_notes_echo = search_json["tools"]
        .as_array()
        .is_some_and(|tools| tools.iter().any(|t| t["server"] == "notes" && t["tool"] == "echo"));
    assert!(found_notes_echo, "mcp_search should find notes/echo: {searched}");
    assert!(!seen_notes.exists(), "warm mcp_search must not spawn `notes`");

    let called = rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "mcp_call",
                "arguments": { "server": "notes", "tool": "echo", "arguments": { "text": "via-gateway" } }
            }
        }),
    );
    let call_text = called["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert!(call_text.contains("echo: via-gateway"), "mcp_call should return tool output: {called}");
    assert_eq!(std::fs::read_to_string(&seen_notes).unwrap(), SECRET);

    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success(), "gateway should exit cleanly with code 0, got: {status}");

    // --- ACP (`cursor`) thread ---
    let catalog = h.client.catalog(false).await.unwrap();
    let cursor_target =
        catalog.iter().find(|entry| entry.provider == "cursor").unwrap().default_target().unwrap();
    let cursor = h.client.create_thread(&h.project, Some(cursor_target), None, None).await.unwrap().meta.id;
    h.subscribe(&cursor, 0).await;
    h.ask(&cursor, "hello").await;

    let opened =
        h.acp_record().into_iter().rfind(|entry| entry["method"] == "session/new").expect("a session");
    let handed = opened["params"]["mcpServers"].as_array().unwrap();

    let acp_octet = handed.iter().find(|s| s["name"] == "octet").expect("octet in ACP mcpServers");
    assert!(
        acp_octet["args"].as_array().unwrap().iter().any(|a| a == "--deferred"),
        "ACP octet should have --deferred: {acp_octet}"
    );

    let acp_gw = handed.iter().find(|s| s["name"] == "octet-mcp").expect("octet-mcp in ACP mcpServers");
    let acp_gw_args = acp_gw["args"].as_array().unwrap();
    assert_eq!(acp_gw_args.first().and_then(Value::as_str), Some("__mcp-gateway"), "{acp_gw}");
    assert!(acp_gw_args.iter().any(|a| a == "user:notes"), "{acp_gw}");
    assert!(!acp_gw_args.iter().any(|a| a == "user:pinned"), "{acp_gw}");
    assert_eq!(acp_gw["env"], json!([]), "{acp_gw}");

    assert!(handed.iter().any(|s| s["name"] == "pinned"), "eager pinned should stay direct in ACP");
    assert!(handed.iter().all(|s| s["name"] != "notes"), "notes should be folded into octet-mcp in ACP");
    assert_eq!(
        started(&h, "acp", "octet-mcp"),
        (vec!["mcp_search".to_string(), "mcp_call".to_string()], Some(0), String::new())
    );

    // --- Antigravity thread: stays direct even with mcp_tool_gateway on ---
    // Antigravity natively lazy-loads MCP schemas from disk, so wrapping it
    // behind the CLI gateway only adds double indirection and extra tokens.
    std::fs::write(h.paths.root().join("fake-agy-no-settings"), "").unwrap();
    let agy_target = Target::new("antigravity", "default");
    let agy = h.client.create_thread(&h.project, Some(agy_target), None, None).await.unwrap().meta.id;
    h.subscribe(&agy, 0).await;
    h.ask(&agy, "hello").await;

    let agy_record: Vec<Value> = std::fs::read_to_string(h.agy_home().join("acp-record.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let agy_opened = agy_record.iter().rfind(|entry| entry["method"] == "session/new").expect("agy session");
    let agy_handed = agy_opened["params"]["mcpServers"].as_array().unwrap();
    let agy_octet = agy_handed.iter().find(|s| s["name"] == "octet").expect("octet in agy mcpServers");
    assert!(
        !agy_octet["args"].as_array().unwrap().iter().any(|a| a == "--deferred"),
        "Antigravity must keep octet direct (no --deferred): {agy_octet}"
    );
    assert!(
        agy_handed.iter().all(|s| s["name"] != "octet-mcp"),
        "Antigravity must not receive octet-mcp gateway: {agy_handed:?}"
    );
    assert!(
        agy_handed.iter().any(|s| s["name"] == "notes"),
        "Antigravity should receive non-eager user MCP servers directly: {agy_handed:?}"
    );
    assert!(
        agy_handed.iter().any(|s| s["name"] == "pinned"),
        "Antigravity should receive eager user MCP servers directly: {agy_handed:?}"
    );
    assert!(
        !serde_json::to_string(&agy_record).unwrap().contains(SECRET),
        "secret leaked into agy acp-record"
    );

    // --- Secret hygiene check ---
    let fake_record = std::fs::read_to_string(h.scratch().join("fake-record.jsonl")).unwrap();
    assert!(!fake_record.contains(SECRET), "secret leaked into fake-record.jsonl");
    assert!(
        !serde_json::to_string(&h.acp_record()).unwrap().contains(SECRET),
        "secret leaked into acp-record"
    );
    assert_no_secret_in_dir(&h.paths.mcp_cache_dir(), "gateway mcp-cache");

    // --- Reserved name check ---
    let (ok, said) = h.octet(&["mcp", "add", "octet-mcp", "--", "anything"]);
    assert!(!ok && said.contains("octet-mcp") && said.contains("reserved"), "{said}");

    h.finish().await;
}
