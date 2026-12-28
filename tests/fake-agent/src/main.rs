//! A stand-in for the vendor CLIs.
//!
//! It speaks the same protocols Octet's adapters use (Claude Code's streaming
//! JSON, Codex's app-server JSON-RPC and Antigravity's headless JSON lines,
//! as `agy`), so the real adapter code is tested
//! without accounts, network or quota. What it does is chosen by markers in
//! the prompt:
//!
//! | Marker      | Behaviour                                                |
//! |-------------|----------------------------------------------------------|
//! | *(none)*    | answers `You said: <prompt>`                             |
//! | `[slow]`    | streams for a few seconds; can be steered or interrupted |
//! |             | (waits half-way while `octet-fake-hold` exists in the    |
//! |             | project folder)                                          |
//! | `[tool]`    | runs a command, asking for permission first              |
//! | `[limit]`   | fails with "usage limit reached"                         |
//! | `[auth]`    | fails as not signed in                                   |
//! | `[crash]`   | dies mid-turn (Claude Code: first waits while            |
//! |             | `octet-fake-hold` exists, as `[slow]` does)              |
//! | `[env]`     | reports its profile folder and any leaked variables      |
//! | `[session]` | reports its session id and whether it was resumed        |
//! | `[model]`   | reports the model and effort it was started with         |
//! | `[access]`  | reports whether it was started read-only                 |
//! | `[delegate:<agent>:<model>] <task>` | calls Octet's `delegate` tool, the way |
//! |             | a real AI would when told to use a sub-agent             |
//! | `[write:<file>=<text>]` | writes `<text>` to `<file>` in the folder it was  |
//! |             | started in (several markers write several files) and     |
//! |             | answers `Wrote <file>.`                                  |
//! | `[instructions]` | answers with the standing instructions Octet put in |
//! |             | front of the message (`No instructions.` when none)      |
//! | `[skill:<name>]` | calls Octet's `skill` tool and answers with what it  |
//! |             | got: `Skill said: …` or `Skill failed: …`                |
//! | `[tools]`   | lists the tools Octet's tool server offers               |
//! | `[browser:<tool> <json>]` | calls Octet's browser tool `browser_<tool>`  |
//! | `[computer:<tool> <json>]` | calls Octet's Computer Use tool `computer_<tool>` (as above) |
//! | `[server:<tool> <json>]`  | calls Octet's server tool `server_<tool>` (as above) |
//! | `[secret:<tool> <json>]`  | calls Octet's secret tool `secret_<tool>` (as above): |
//! |             | `[secret:list]`, `[secret:run {"command": "…"}]`          |
//! |             | with that input (`{}` when left out); several cues are   |
//! |             | several calls, in order, and each answer is written into |
//! |             | the reply as `browser_<tool> said:` (or `failed:`) and   |
//! |             | its text. Each program asks first as it would: Claude    |
//! |             | Code about a tool not in `--allowedTools`, Codex through |
//! |             | `mcpServer/elicitation/request`, an ACP program through  |
//! |             | `session/request_permission`                             |
//! | `[ask <json>]` | calls Octet's own `ask` tool with that input, as the  |
//! |             | cues above do (`ask said:` and the person's answers)     |
//! | `[claude-ask <json>]` | Claude Code: asks its own question with choices |
//! |             | (`AskUserQuestion`, `<json>` its input) through          |
//! |             | `can_use_tool`, in every mode, and answers `Claude Code  |
//! |             | was answered: <json>` with what came back (written to    |
//! |             | the record as `claude-asked`); a stop ends the turn, and |
//! |             | a reply that comes just after it is written down too     |
//! |             | (`claude-asked` with `stopped`)                          |
//! | `[codex-ask <json>]` | Codex: asks its own questions with choices      |
//! |             | (`item/tool/requestUserInput`, `<json>` its `questions`) |
//! |             | and answers `Codex was answered: <json>` with the reply  |
//! |             | (written to the record as `codex-asked`); a stop ends    |
//! |             | the turn as interrupted, and any reply after it is       |
//! |             | written down as `codex-late-reply`                       |
//! | `[run:<command>]` | Claude Code and Codex: runs their `PreToolUse` hooks |
//! |             | for the command as the real ones do (see `hooks`), then  |
//! |             | answers `Ran: <command>` (written to the record as `ran`;|
//! |             | the command itself is never started) or `Not run: <why>`.|
//! |             | No permission is asked (it is for Full auto). An ACP     |
//! |             | program asks for it, then answers as `[tool]` does       |
//! | `[background]` | Claude Code: says it runs a command in the background |
//! |             | (`background_tasks_changed`), answers `Left a command    |
//! |             | running.`, and says the list is empty again once a file  |
//! |             | `fake-background-done` turns up in Octet's home folder   |
//! |             | (it is taken away; written to the record as `background`)|
//! | `[memory]`  | Claude Code: answers `Remembers: <a> \| <b>` with the    |
//! |             | messages its conversation holds before this one (with    |
//! |             | `fake-claude-memory`, see `claude::memory`)              |
//! | `[compact]` | Claude Code: answers, then says it summarised its        |
//! |             | conversation (`compact_boundary`, 12 000 tokens left)    |
//! | `[refusal]` | Claude Code: says the model declined and another one     |
//! |             | answered (`model_refusal_fallback`), then answers        |
//!
//! The fake Claude Code says back every message it is given
//! (`--replay-user-messages`) with the message's id, takes `--fork-session`
//! with `--session-id` (that id becomes its conversation's), and is decided
//! further by files in Octet's home folder: `fake-claude-memory` (it keeps
//! its conversations by message, see `claude::memory`),
//! `fake-claude-no-resume-at` (it stops at once on `--resume-session-at`,
//! an option it does not know), `fake-claude-own-session-id` (a fork picks
//! its own id), `fake-claude-cancel-queued` (it advertises
//! `interrupt_cancel_queued_v1`, and its lines are what a stop leaves
//! queued), `fake-claude-no-flag-settings` (it refuses
//! `apply_flag_settings`) and `fake-claude-usage` (how it answers
//! `initialize` (`account`) and `get_usage`: `good` (with a `model_scoped`
//! Fable), `signed-out`, `expired`, `revoked`, `revoked-erases`,
//! `old-signed-out`, `empty` or `silent`; else an error; a file of that name
//! in the account's profile folder comes first). The control
//! requests it is sent are written to the record as `claude-control`, with
//! the program's process number (`pid`) and when (`at_ms`); its start also
//! carries `disable_autoupdater`. With a `fake-claude-usage` cue, each
//! `initialize` is written down as `claude-initialize` (`pid`, `at_ms`, the
//! cue as `usage`, and whether its sign-in was `erased`).
//!
//! Octet's standing instructions (the block in front of the first message
//! of a fresh session) are otherwise ignored: `You said: …` never has them.
//!
//! Two things are decided by files instead, so a test can change them while a
//! turn is running: an account whose profile folder holds a file called
//! `fake-limited` has "run out of usage", and a `[slow]` answer waits half-way
//! while `octet-fake-hold` exists in the project folder. A prompt that Octet
//! marked as taking over an unfinished request is answered `Took over: …`.
//! A file `fake-fail` in an account's profile folder makes the fake Claude
//! Code and Codex end every turn as a service does when it cannot go on,
//! by what its first line says (see `failing`): `limit <epoch>` a usage
//! limit that resets at that time (in seconds; the turns go through again
//! once it has passed), `quiet <epoch>` (Claude Code only) the same limit
//! arriving only on the turn's own frames, `unknown` a limit with no reset
//! time, `billing` credit that ran out, `blip` a bare 429 "temporary
//! capacity issue", `overloaded` a 529 (Codex: `serverOverloaded`) and
//! `offline` a connection that could not be made (Codex:
//! `httpConnectionFailed`). Each turn so ended is written to the record as
//! `failed`.
//! The fake Codex keeps its conversations as files under its `CODEX_HOME`
//! and reopens one only when it can see its file there, one writer at a
//! time; its "databases" go to `sqlite_home` when it is given one; a file
//! `fake-codex-refuse-other-account` in Octet's home folder makes it refuse
//! to reopen a conversation another account made (see `codex`).
//! A file `fake-codex-no-hooks` in Octet's home folder makes the fake Codex
//! stop at once with a config error when it is given a `hooks` setting, as
//! a Codex that does not take Octet's guard would. A file `fake-codex-mini`
//! there adds a small model, `gpt-fake-mini`, to the fake Codex's list.
//! Asked for its limits with no conversation open (`account/rateLimits/read`,
//! Octet's check without a thread), the fake Codex writes `codex-limits`
//! to the record with its process number (`pid`) and when (`at_ms`), and
//! answers as a file `fake-codex-usage` in the account's folder says:
//! `silent` never, `error` with an error, otherwise as always.
//!
//! Started the way Octet starts a one-off question to a small model
//! (Claude Code's `-p … --no-session-persistence`, Codex's `exec
//! --ephemeral … -`, the question on standard input) it answers once and
//! ends, written to the record as
//! `claude-one-shot` / `codex-one-shot`; files `fake-one-answer-slow` and
//! `fake-one-answer-fail` in Octet's home folder make it slow or fail (see
//! `one_shot`).
//!
//! Signing in (`auth login`, `login`, Antigravity's `acp --login`) goes
//! through at once, unless a file `fake-sign-in` is in Octet's home folder:
//! then the fake Claude Code, Codex and Antigravity behave as the real ones
//! do with nobody at the terminal (Antigravity: see `acp::login`). They
//! print where to go (Claude Code also has `BROWSER` open its other
//! address, and takes a code on its input: `good-code` is accepted, one
//! that starts with `half` is asked for again, any other ends it) and
//! wait until a file `fake-approve` turns up in Octet's home folder, which
//! stands for the person approving in the browser. A sign-in signs in as
//! `fake@example.com`, or as what a file `fake-sign-in-as` in Octet's home
//! folder says; being asked who is signed in answers with that name.
//!
//! What the fake Claude Code and Codex were started with and sent is
//! written, one JSON object per line, to `fake-record.jsonl` beside Octet's
//! home folder (`who`, and `args` with the tool-server file's content as
//! `mcp_config`, or the `message` / `method` and `params` received), for
//! tests to look at. Claude Code's start also carries `started_ms`, the
//! time it was started (milliseconds since 1970).
//!
//! Started as `octet-fake-agent __transcribe [--home <dir>]` it is Octet's
//! speech helper with a pretend engine: it answers `heard <n> samples in
//! <language>` (see `speech`). A file `fake-speech-hang` in Octet's home
//! folder makes it never answer, a file `fake-speech-die` makes it fall
//! over (exit code 3) once it has a request.
//!
//! With `OCTET_FAKE_TAILSCALE` naming a folder, and started with one of
//! Tailscale's words (`status`, `serve`, …), it is the `tailscale` program:
//! it writes down every call and answers as the files in that folder say
//! (see `tailscale`).
//!
//! With `OCTET_FAKE_CLOUDFLARED` naming a folder, and started with
//! `tunnel`, it is Cloudflare's `cloudflared`: it refuses unless started
//! the way Octet must start the real one, writes down every call, signs in,
//! makes tunnels and routes, and plays Cloudflare's edge in front of the
//! hub (see `cloudflared`).
//!
//! Started as `octet-fake-agent mcp-server <file>` it is a tool server of
//! the user's: it offers one tool, `echo`, and writes the value of its
//! environment variable `SECRET` to `<file>`, which shows that a server's
//! own values reach it.
//!
//! Started as `octet-fake-agent api-server …` it plays the services Octet
//! reaches with an API key instead; see `api_server`. Started the way the
//! programs that speak the Agent Client Protocol are (`acp`, `--acp --stdio`,
//! `agent stdio`) it plays Cursor, OpenCode, GitHub Copilot, Kimi Code,
//! Grok and Antigravity's `agy acp` (files `fake-agy-no-acp` and
//! `fake-agy-acp-broken` in Octet's home take that mode away or break it);
//! see `acp`.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use serde_json::{json, Value};

mod acp;
mod api_server;
mod cloudflared;
mod gh;
mod hooks;
mod one_shot;
mod pi;
mod speech;
mod tailscale;
mod upkeep;

/// The file that makes a `[slow]` answer wait half-way.
const HOLD_FILE: &str = "octet-fake-hold";

/// A `[slow]` answer stops half-way for as long as a file called
/// `octet-fake-hold` exists in the project folder. A test uses it to do
/// something "while the AI is working" without racing the clock.
fn hold_half_way(step: u32) {
    while step == 10 && std::path::Path::new(HOLD_FILE).exists() {
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // A copy that prints its version and updates itself (see `upkeep`).
    if let Some(code) = upkeep::run(&args) {
        std::process::exit(code);
    }
    // Antigravity has one sign-in for the whole computer. Each test's Octet
    // home stands in for "the computer".
    if std::env::var_os(agy::HOME).is_none() {
        if let Some(home) = std::env::var_os("OCTET_HOME") {
            std::env::set_var(agy::HOME, std::path::Path::new(&home).join("fake-agy"));
        }
    }
    // Tailscale's own program, for a test that gave it a folder.
    if let Some(folder) = tailscale::folder(&args) {
        std::process::exit(tailscale::run(&folder, &args));
    }
    // Cloudflare's `cloudflared`, for a test that gave it a folder.
    if let Some(folder) = cloudflared::folder(&args) {
        std::process::exit(cloudflared::run(&folder, &args));
    }
    if args.first().map(String::as_str) == Some("tunnel") {
        eprintln!("octet-fake-cloudflared refuses: no OCTET_FAKE_CLOUDFLARED folder was given");
        std::process::exit(97);
    }
    // The GitHub CLI, for a test that gave it a folder.
    if let Some(folder) = gh::folder() {
        std::process::exit(gh::run(&folder, &args));
    }
    let code = match args.first().map(String::as_str) {
        // The programs that speak the Agent Client Protocol, each started
        // its own way: `acp`, `--acp`, `--acp --stdio`, `agent stdio`,
        // `exec --output-format acp`.
        // `agy acp --help`: whether this Antigravity has its ACP mode.
        Some("acp") if args.iter().any(|arg| arg == "--help") => acp::help(),
        // `agy acp --login`: Antigravity's own sign-in (see `acp::login`).
        Some("acp") if args.iter().any(|arg| arg == "--login") => acp::login(&args),
        Some("acp") => acp::serve(&args),
        // The listener Antigravity's sign-in without a code starts (see `acp`).
        Some("__agy-listen") => acp::listen(),
        Some("--acp") if args.len() == 1 || args.get(1).map(String::as_str) == Some("--stdio") => {
            acp::serve(&args)
        }
        Some("--mode") if args.get(1).map(String::as_str) == Some("rpc") => pi::serve(&args),
        Some("agent") if args.get(1).map(String::as_str) == Some("stdio") => acp::serve(&args),
        Some("app-server") => codex::serve(&args),
        // Codex with settings for the whole program before `app-server`.
        Some("-c") if args.iter().any(|arg| arg == "app-server") => codex::serve(&args),
        // A hook of the user's own (see `hooks`).
        Some("hook-note") => hooks::note(&args),
        // The services reached with an API key (see `api_server`).
        Some("api-server") => api_server::serve(&args),
        // A tool server of the user's own.
        Some("mcp-server") => mcp_server(&args),
        // Octet's speech helper, with a pretend engine (see `speech`).
        Some("__transcribe") => speech::serve(&args),
        Some("auth") => claude_auth(&args),
        Some("login") => codex_login(&args),
        Some("setup") => acp::sign_in(),
        Some("--version") => {
            println!("octet-fake-agent 1.0");
            0
        }
        Some("models") => agy::models(),
        Some("usage") if args.iter().any(|arg| arg == "--help") => agy::usage_help(),
        Some("usage") => agy::usage(&args),
        // Interactive Antigravity's general help, and started with a status
        // line for one session (Octet's check of its limits; see `agy`).
        Some("--help") => agy::general_help(),
        Some("--settings") => agy::status_line(&args),
        Some("__agy-helper") => agy::helper(),
        // Zero-arg invocation: either an ACP server with no subcommand args
        // (like `vibe-acp`, which immediately receives JSON-RPC `initialize`
        // on piped stdin) or interactive sign-in (`droid`, `vibe`, `agy`,
        // where stdin is either a terminal or `Stdio::null()` hitting EOF).
        None => {
            if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                let input = stdin_lines();
                if let Ok(first) = input.recv_timeout(Duration::from_secs(2)) {
                    if first["method"].as_str() == Some("initialize") {
                        std::process::exit(acp::serve_with(&args, Some(first), input));
                    }
                }
            }
            if std::env::var_os("OCTET_FAKE_ACP_HOME").is_some() {
                acp::sign_in()
            } else {
                sign_in(agy::HOME)
            }
        }
        // The one-off runs that write a thread's name (see `one_shot`): never
        // with --verbose, always with --no-session-persistence.
        Some("-p")
            if args.iter().any(|a| a == "--no-session-persistence")
                && !args.iter().any(|a| a == "--verbose") =>
        {
            let code = one_shot::claude(&args);
            finish_on_exit("claude", "CLAUDE_CONFIG_DIR");
            code
        }
        Some("exec")
            if args.get(1).map(String::as_str) == Some("--output-format")
                && args.get(2).map(String::as_str) == Some("acp") =>
        {
            if args.iter().any(|arg| arg == "--help") {
                acp::help()
            } else {
                acp::serve(&args)
            }
        }
        Some("exec") => one_shot::codex(&args),
        // Claude Code is always started with --verbose; Antigravity never is.
        _ if args.iter().any(|a| a == "--input-format") && args.iter().any(|a| a == "--verbose") => {
            claude::serve(&args)
        }
        _ if args.iter().any(|a| a == "--input-format") => agy::serve(&args),
        Some("-p") => agy::print(&args),
        _ => {
            eprintln!("octet-fake-agent: unsupported arguments {args:?}");
            2
        }
    };
    std::process::exit(code);
}

/// Write down what a fake vendor program was started with or sent.
fn record(entry: Value) {
    let Some(home) = std::env::var_os("OCTET_HOME") else { return };
    let Some(folder) = std::path::Path::new(&home).parent().map(std::path::Path::to_path_buf) else { return };
    if let Ok(mut file) =
        std::fs::OpenOptions::new().create(true).append(true).open(folder.join("fake-record.jsonl"))
    {
        // In one write: programs started at the same moment (one per
        // thread) must not mix their lines.
        let _ = file.write_all(format!("{entry}\n").as_bytes());
    }
}

/// Do what a vendor's program does with the user's tool servers it was
/// handed (`(name, program, arguments)`): start each, ask which tools it
/// has, and let it go again. What came of it is written to the record, as
/// `{ who, server, tools, exit }`. Nothing but the given command line and
/// this program's own environment goes into starting it.
fn try_servers(who: &str, servers: Vec<(String, String, Vec<String>)>) {
    use std::process::{Command, Stdio};
    for (name, program, args) in servers {
        let started = Command::new(&program)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let Ok(mut child) = started else {
            record(json!({ "who": who, "server": name, "tools": [], "exit": null }));
            continue;
        };
        let mut tools = Vec::new();
        if let (Some(mut input), Some(output)) = (child.stdin.take(), child.stdout.take()) {
            let _ = writeln!(
                input,
                "{}",
                json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                        "params": { "protocolVersion": "2025-06-18", "capabilities": {},
                                    "clientInfo": { "name": "octet-fake-agent", "version": "1.0" } } })
            );
            let _ = writeln!(input, "{}", json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
            let _ = input.flush();
            for line in std::io::BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
                if message["id"] == 2 {
                    let listed = message["result"]["tools"].as_array().cloned().unwrap_or_default();
                    tools =
                        listed.iter().filter_map(|tool| tool["name"].as_str().map(str::to_string)).collect();
                    break;
                }
            }
            // Closing its input is how a tool server is told to stop.
            drop(input);
        }
        let exit = child.wait().ok().and_then(|status| status.code());
        let mut said = String::new();
        if let Some(mut stderr) = child.stderr.take() {
            use std::io::Read;
            let _ = stderr.read_to_string(&mut said);
        }
        record(json!({ "who": who, "server": name, "tools": tools, "exit": exit, "stderr": said.trim() }));
    }
}

/// The text of a message: the message itself, or the first piece of text
/// of one that came as a list (text and pictures).
fn text_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .find(|block| block["type"] == "text")
            .and_then(|block| block["text"].as_str())
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    }
}

/// A tool server of the user's: one tool, `echo`, which answers
/// `echo: <text>`. The value of `SECRET` it was started with goes to the
/// file named after `mcp-server`.
fn mcp_server(args: &[String]) -> i32 {
    if let Some(file) = args.get(1) {
        let _ = std::fs::write(file, std::env::var("SECRET").unwrap_or_default());
        // And which process it is, so that a test can see when it has gone.
        let _ = std::fs::write(format!("{file}.pid"), std::process::id().to_string());
    }
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        let id = message["id"].clone();
        if id.is_null() {
            continue;
        }
        let result = match message["method"].as_str() {
            Some("initialize") => json!({
                "protocolVersion": "2025-06-18", "capabilities": { "tools": {} },
                "serverInfo": { "name": "octet-fake-mcp", "version": "1.0" }
            }),
            Some("tools/list") => json!({ "tools": [{
                "name": "echo", "description": "Says the text back.",
                "inputSchema": { "type": "object", "properties": { "text": { "type": "string" } } }
            }] }),
            Some("tools/call") if message["params"]["name"] == "echo" => {
                let text = message["params"]["arguments"]["text"].as_str().unwrap_or_default();
                json!({ "content": [{ "type": "text", "text": format!("echo: {text}") }], "isError": false })
            }
            _ => {
                emit(&json!({ "jsonrpc": "2.0", "id": id,
                              "error": { "code": -32601, "message": "The fake tool server has nothing by that name." } }));
                continue;
            }
        };
        emit(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }
    0
}

fn emit(value: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}

fn stdin_lines() -> Receiver<Value> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if let Ok(value) = serde_json::from_str::<Value>(&line) {
                if tx.send(value).is_err() {
                    break;
                }
            }
        }
    });
    rx
}

fn arg_value(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn new_session_id() -> String {
    let nanos =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("fake-{}-{nanos}", std::process::id())
}

fn leaked_env(allow_octet_entrypoint: bool) -> Vec<String> {
    let mut names: Vec<String> = std::env::vars()
        .filter(|(name, value)| {
            if allow_octet_entrypoint && name == "CLAUDE_CODE_ENTRYPOINT" && value == "octet" {
                return false;
            }
            name.starts_with("ANTHROPIC_")
                || name.starts_with("CLAUDE_CODE")
                || name == "CLAUDECODE"
                // A secret's value, which only the command it was given to may see.
                || name.starts_with("OCTET_SECRET_VALUE_")
        })
        .map(|(name, _)| name)
        .collect();
    names.sort();
    names
}

fn marker_file(env: &str) -> Option<std::path::PathBuf> {
    std::env::var_os(env).map(|dir| std::path::PathBuf::from(dir).join("fake-login.json"))
}

/// Who a sign-in signs in as: what a file `fake-sign-in-as` in Octet's home
/// says, else `fake@example.com`.
fn sign_in_email() -> String {
    octet_home()
        .and_then(|home| std::fs::read_to_string(home.join("fake-sign-in-as")).ok())
        .map(|email| email.trim().to_string())
        .filter(|email| !email.is_empty())
        .unwrap_or_else(|| "fake@example.com".to_string())
}

/// Who is signed in to a profile folder: the name its login was written
/// with, else `fake@example.com`.
fn login_email(env: &str) -> String {
    marker_file(env)
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|login| login["email"].as_str().map(str::to_string))
        .unwrap_or_else(|| "fake@example.com".to_string())
}

fn signed_in(env: &str) -> bool {
    marker_file(env).map(|file| file.is_file()).unwrap_or(true)
}

/// The sign-in commands of the ACP programs look like Claude Code's
/// (`auth login`) and Codex's (`login`). Octet always gives those two a
/// profile folder to sign in to; without one it is an ACP program.
fn sign_in(env: &str) -> i32 {
    if env != agy::HOME && std::env::var_os(env).is_none() {
        return acp::sign_in();
    }
    match marker_file(env) {
        Some(file) => {
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            println!("Opening your browser to sign in… (fake)");
            match std::fs::write(&file, json!({ "email": sign_in_email() }).to_string()) {
                Ok(()) => {
                    println!("Signed in as {}", sign_in_email());
                    0
                }
                Err(_) => 1,
            }
        }
        None => 0,
    }
}

/// Whether the sign-in commands behave like the real programs do when
/// nobody sits in front of them: they say where to go and wait. A test
/// asks for it by putting a file `fake-sign-in` into its Octet home; without
/// it a sign-in goes through at once, as it always did here.
fn waits_for_a_person() -> bool {
    octet_home().is_some_and(|home| home.join("fake-sign-in").is_file())
}

fn octet_home() -> Option<std::path::PathBuf> {
    std::env::var_os("OCTET_HOME").map(std::path::PathBuf::from)
}

/// Read a cue file from the account's profile folder first, then Octet's home.
fn cue_file(profile_env: &str, name: &str) -> Option<String> {
    let read = |folder: std::path::PathBuf| std::fs::read_to_string(folder.join(name)).ok();
    std::env::var_os(profile_env)
        .and_then(|profile| read(profile.into()))
        .or_else(|| octet_home().and_then(read))
}

/// When a program's input ends: sleep on `fake-never-ends`, or wait the
/// milliseconds in `fake-saves-on-exit` (default 400) and record `saved`.
fn finish_on_exit(who: &str, profile_env: &str) {
    if cue_file(profile_env, "fake-never-ends").is_some() {
        std::thread::sleep(Duration::from_secs(600));
        return;
    }
    if let Some(text) = cue_file(profile_env, "fake-saves-on-exit") {
        let ms = text.trim().parse::<u64>().unwrap_or(400);
        std::thread::sleep(Duration::from_millis(ms));
        record(json!({ "who": who, "saved": true, "pid": std::process::id() }));
    }
}

/// Now, in milliseconds since 1970 (for the record).
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// The person "approves in the browser" when a file `fake-approve` turns
/// up in the Octet home. It is taken away again, so each one counts once.
fn approved() -> bool {
    octet_home().is_some_and(|home| std::fs::remove_file(home.join("fake-approve")).is_ok())
}

fn signed_in_now(env: &str) -> i32 {
    let Some(file) = marker_file(env) else { return 1 };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    match std::fs::write(&file, json!({ "email": sign_in_email() }).to_string()) {
        Ok(()) => {
            println!("Login successful.");
            0
        }
        Err(_) => 1,
    }
}

/// Claude Code's sign-in as version 2.1.326 does it with nobody at the
/// terminal: it has the browser opened at an address that reports back to
/// this machine (through `BROWSER` when that is set), prints another one
/// that ends in a code, and takes the code on its input. `good-code` is
/// the code that is accepted.
fn claude_sign_in_waiting() -> i32 {
    record(json!({
        "who": "claude-sign-in",
        "pid": std::process::id(),
        "entrypoint": std::env::var("CLAUDE_CODE_ENTRYPOINT").ok(),
    }));
    let query = "code=true&client_id=fake&response_type=code&state=fake-state";
    println!("Opening browser to sign in…");
    if let Some(browser) = std::env::var_os("BROWSER").filter(|browser| !browser.is_empty()) {
        let local = format!(
            "https://fake.example/oauth/authorize?{query}&redirect_uri=http%3A%2F%2Flocalhost%3A59308%2Fcallback"
        );
        let _ = Command::new(browser).arg(format!("\"{local}\"")).stdin(Stdio::null()).status();
    }
    print!(
        "If the browser didn't open, visit: https://fake.example/oauth/authorize?{query}&redirect_uri=https%3A%2F%2Ffake.example%2Fcode%2Fcallback\nPaste code here if prompted > "
    );
    let _ = std::io::stdout().flush();
    let (typed, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if typed.send(line).is_err() {
                break;
            }
        }
    });
    loop {
        match lines.recv_timeout(Duration::from_millis(50)) {
            Ok(code) if code.trim() == "good-code" => return signed_in_now("CLAUDE_CONFIG_DIR"),
            // Not a whole code (the real one wants a `#` in it): it asks again.
            Ok(code) if code.trim().starts_with("half") => {
                eprintln!(
                    "That doesn't look like the full code. Copy all of it, including the # in the middle."
                );
                print!("Paste code here if prompted > ");
                let _ = std::io::stdout().flush();
            }
            Ok(_) => {
                eprintln!(
                    "Couldn't log in: That code wasn't accepted. It may be incomplete, expired, already used, or from an earlier sign-in attempt. Sign in again to get a new code."
                );
                return 1;
            }
            // (Nothing typed, or nobody there to type: the browser may still do it.)
            Err(_) => {}
        }
        if approved() {
            return signed_in_now("CLAUDE_CONFIG_DIR");
        }
    }
}

/// Codex's sign-in as version 0.169.0 does it: with `--device-auth` a page
/// and a code to type there (coloured, as the real one); without, an
/// address that reports back to this machine, on the error output.
fn codex_sign_in_waiting(device: bool) -> i32 {
    record(json!({ "who": "codex-sign-in", "pid": std::process::id() }));
    if device {
        println!(
            "\nWelcome to Codex [v\u{1b}[90m0.169.0\u{1b}[0m]\n\u{1b}[90mOpenAI's command-line coding agent\u{1b}[0m\n\n\
             Follow these steps to sign in with ChatGPT using device code authorization:\n\n\
             1. Open this link in your browser and sign in to your account\n   \u{1b}[94mhttps://fake.example/codex/device\u{1b}[0m\n\n\
             2. Enter this one-time code \u{1b}[90m(expires in 15 minutes)\u{1b}[0m\n   \u{1b}[94mFAKE-C0DE9\u{1b}[0m\n\n\
             \u{1b}[90mContinue only if you started this login in Codex.\u{1b}[0m\n"
        );
    } else {
        eprintln!(
            "Starting local login server on http://localhost:1455.\n\
             If your browser did not open, navigate to this URL to authenticate:\n\n\
             https://fake.example/oauth/authorize?response_type=code&client_id=fake&redirect_uri=http%3A%2F%2F127.0.0.1%3A1455%2Fauth%2Fcallback\n\n\
             On a remote or headless machine? Use `codex login --device-auth` instead."
        );
    }
    loop {
        if approved() {
            return signed_in_now("CODEX_HOME");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn claude_auth(args: &[String]) -> i32 {
    match args.get(1).map(String::as_str) {
        None => acp::sign_in(),
        Some("login")
            if std::env::var_os("OCTET_FAKE_ACP_HOME").is_some()
                && std::env::var_os("CLAUDE_CONFIG_DIR").is_none() =>
        {
            acp::sign_in()
        }
        Some("login") if waits_for_a_person() => claude_sign_in_waiting(),
        Some("login") => {
            record(json!({
                "who": "claude-sign-in",
                "pid": std::process::id(),
                "entrypoint": std::env::var("CLAUDE_CODE_ENTRYPOINT").ok(),
            }));
            sign_in("CLAUDE_CONFIG_DIR")
        }
        Some("status") => {
            record(json!({
                "who": "claude-auth-status",
                "pid": std::process::id(),
                "entrypoint": std::env::var("CLAUDE_CODE_ENTRYPOINT").ok(),
            }));
            let ok = signed_in("CLAUDE_CONFIG_DIR");
            let mut status = json!({ "loggedIn": ok });
            if ok {
                status["authMethod"] = json!("claude.ai");
                status["email"] = json!(login_email("CLAUDE_CONFIG_DIR"));
                status["subscriptionType"] = json!("max");
            }
            println!("{status}");
            i32::from(!ok)
        }
        _ => 2,
    }
}

fn codex_login(args: &[String]) -> i32 {
    match args.get(1).map(String::as_str) {
        Some("status") => {
            let ok = signed_in("CODEX_HOME");
            println!("{}", if ok { "Logged in using ChatGPT" } else { "Not logged in" });
            i32::from(!ok)
        }
        _ if waits_for_a_person() => codex_sign_in_waiting(args.iter().any(|arg| arg == "--device-auth")),
        _ => sign_in("CODEX_HOME"),
    }
}

/// Octet may put a briefing about the earlier conversation in front of a
/// message. The markers are looked for in the message itself only, so that an
/// earlier `[slow]` is not acted on again.
fn newest_message(prompt: &str) -> &str {
    let mut rest = prompt;
    for marker in [NEW_MESSAGE, CARRY_ON, TASK] {
        if let Some(at) = rest.rfind(marker) {
            rest = &rest[at + marker.len()..];
        }
    }
    rest
}

/// What Octet puts around its standing instructions, in front of the first
/// message of a fresh session.
const INSTRUCTIONS_START: &str = "[Octet] Standing instructions for this conversation:";
const INSTRUCTIONS_END: &str = "[Octet] End of standing instructions.";

/// Take Octet's standing instructions off the front of a prompt: (the
/// instructions, when there are any; the rest).
fn standing(prompt: &str) -> (Option<&str>, &str) {
    let Some(after_start) = prompt.strip_prefix(INSTRUCTIONS_START) else { return (None, prompt) };
    let Some(end) = after_start.find(INSTRUCTIONS_END) else { return (None, prompt) };
    let rest = &after_start[end + INSTRUCTIONS_END.len()..];
    (Some(after_start[..end].trim()), rest.trim_start_matches('\n'))
}

/// `[instructions]`: say what standing instructions came with the prompt.
fn instructions_reply(prompt: &str, instructions: Option<&str>) -> Option<String> {
    // A job for a sub-agent comes first: the markers after it are the sub-agent's.
    if prompt.contains("[delegate") || !prompt.contains("[instructions]") {
        return None;
    }
    Some(match instructions {
        Some(text) => format!("Instructions: {text}"),
        None => "No instructions.".to_string(),
    })
}

/// What Octet writes in front of a new message after a briefing.
const NEW_MESSAGE: &str = "The user's new message:\n\n";
/// What Octet writes in front of a request another model had already begun.
const CARRY_ON: &str = "The request to carry on with:\n\n";
/// What Octet writes in front of a sub-agent's task.
const TASK: &str = "Your task:\n\n";

/// An account "has run out of usage" while its profile folder holds a file
/// called `fake-limited`.
fn limited(profile_env: &str) -> bool {
    std::env::var_os(profile_env).is_some_and(|dir| std::path::Path::new(&dir).join("fake-limited").is_file())
}

/// How the account's turns end while its profile folder holds `fake-fail`:
/// its first line, split into the cue and the epoch it names (if any).
/// A `limit` or `quiet` whose time has passed no longer counts.
fn failing(profile_env: &str) -> Option<(String, i64)> {
    let (cue, at) = fail_cue(profile_env)?;
    record(json!({ "who": profile_env, "failed": cue }));
    Some((cue, at))
}

/// The `fake-fail` cue as it stands now, without counting it as used.
fn fail_cue(profile_env: &str) -> Option<(String, i64)> {
    let dir = std::env::var_os(profile_env)?;
    let text = std::fs::read_to_string(std::path::Path::new(&dir).join("fake-fail")).ok()?;
    let mut words = text.split_whitespace();
    let cue = words.next()?.to_string();
    let at = words.next().and_then(|at| at.parse::<i64>().ok()).unwrap_or(0);
    let now =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    if matches!(cue.as_str(), "limit" | "quiet") && at <= now {
        return None;
    }
    Some((cue, at))
}

/// How to start Octet's tool server, as the vendor CLI was told.
type ToolServer = (String, Vec<String>);

/// `[delegate:<agent>:<model>] <task>` → (agent, model, task).
fn delegate_request(prompt: &str) -> Option<(String, String, String)> {
    let start = prompt.find("[delegate")?;
    let end = start + prompt[start..].find(']')?;
    let mut parts = prompt[start + 1..end].splitn(3, ':').skip(1);
    let agent = parts.next().unwrap_or_default().trim().to_string();
    let model = parts.next().unwrap_or_default().trim().to_string();
    Some((agent, model, prompt[end + 1..].trim().to_string()))
}

/// What came of using Octet's tool server.
enum ToolOutcome {
    /// The tool's answer, and whether it was a failure.
    Answered(String, bool),
    /// The server does not offer that tool.
    NotOffered,
    /// The names of the tools the server offers.
    Offered(Vec<String>),
    Problem(String),
}

/// Use Octet's tool server the way a vendor CLI does: start it, shake
/// hands, ask which tools there are, then call `tool` and wait for its
/// answer (or, without a `tool`, just say which tools there are).
fn use_tool_server((command, args): &ToolServer, tool: Option<(&str, Value)>) -> ToolOutcome {
    let mut child = match Command::new(command)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
    {
        Ok(child) => child,
        Err(err) => return ToolOutcome::Problem(format!("Could not start the tool server: {err}")),
    };
    let mut to_server = child.stdin.take().expect("piped");
    let mut from_server = BufReader::new(child.stdout.take().expect("piped")).lines();
    let mut ask = |message: Value| -> Option<Value> {
        writeln!(to_server, "{message}").ok()?;
        to_server.flush().ok()?;
        let id = message.get("id")?.clone();
        loop {
            let reply: Value = serde_json::from_str(&from_server.next()?.ok()?).ok()?;
            if reply["id"] == id {
                return Some(reply);
            }
        }
    };
    let answer = (|| {
        ask(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                    "params": { "protocolVersion": "2025-06-18", "capabilities": {},
                                "clientInfo": { "name": "octet-fake-agent", "version": "1.0" } } }))?;
        ask(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        let tools = ask(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))?;
        let offered: Vec<String> = tools["result"]["tools"]
            .as_array()?
            .iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_string))
            .collect();
        let Some((name, arguments)) = tool else { return Some(ToolOutcome::Offered(offered)) };
        if !offered.iter().any(|known| known == name) {
            return Some(ToolOutcome::NotOffered);
        }
        let reply = ask(json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call",
                                "params": { "name": name, "arguments": arguments } }))?;
        if let Some(error) = reply["error"]["message"].as_str() {
            return Some(ToolOutcome::Answered(error.to_string(), true));
        }
        let text = reply["result"]["content"][0]["text"].as_str().unwrap_or_default();
        Some(ToolOutcome::Answered(text.to_string(), reply["result"]["isError"] == true))
    })()
    .unwrap_or_else(|| ToolOutcome::Problem("The tool server stopped answering.".into()));
    drop(ask);
    drop(to_server);
    let _ = child.wait();
    answer
}

/// Every `[browser:<tool> <json>]`, `[computer:<tool> <json>]`,
/// `[server:<tool> <json>]`, `[secret:<tool> <json>]` and `[ask <json>]` in
/// the prompt, in order: (`browser_<tool>` / `computer_<tool>` /
/// `server_<tool>` / `secret_<tool>` / `ask` or the name as given, its input).
/// The input may be left out (`{}`); the tool may be named with or without its
/// `browser_` / `computer_` / `server_` / `secret_`. Behind a `[delegate:…]`
/// cue they are the sub-agent's task, not this program's.
pub(crate) fn browser_cues(prompt: &str) -> Vec<(String, Value)> {
    const MARKERS: [(&str, &str); 5] = [
        ("[browser:", "browser_"),
        ("[computer:", "computer_"),
        ("[server:", "server_"),
        ("[secret:", "secret_"),
        ("[ask", "ask"),
    ];
    if delegate_request(prompt).is_some() {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut rest = prompt;
    while let Some((start, marker, prefix)) = MARKERS
        .iter()
        .filter_map(|(marker, prefix)| rest.find(marker).map(|start| (start, *marker, *prefix)))
        .min_by_key(|(start, _, _)| *start)
    {
        rest = &rest[start + marker.len()..];
        let name_end = rest.find([' ', ']']).unwrap_or(rest.len());
        let name = rest[..name_end].trim();
        let name = if name.starts_with(prefix) { name.to_string() } else { format!("{prefix}{name}") };
        rest = &rest[name_end..];
        let mut input = json!({});
        let trimmed = rest.trim_start();
        if trimmed.starts_with('{') {
            let mut values = serde_json::Deserializer::from_str(trimmed).into_iter::<Value>();
            if let Some(Ok(value)) = values.next() {
                input = value;
                rest = &trimmed[values.byte_offset()..];
            }
        }
        match rest.find(']') {
            Some(end) => rest = &rest[end + 1..],
            None => rest = "",
        }
        found.push((name, input));
    }
    found
}

/// Octet's tool server, started once for several calls the way a vendor CLI
/// keeps it.
pub(crate) struct ToolSession {
    child: std::process::Child,
    to_server: std::process::ChildStdin,
    from_server: std::io::Lines<BufReader<std::process::ChildStdout>>,
    next_id: u64,
}

impl ToolSession {
    pub(crate) fn start((command, args): &ToolServer) -> Result<ToolSession, String> {
        let mut child = Command::new(command)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|err| format!("Could not start the tool server: {err}"))?;
        let to_server = child.stdin.take().expect("piped");
        let from_server = BufReader::new(child.stdout.take().expect("piped")).lines();
        let mut session = ToolSession { child, to_server, from_server, next_id: 100 };
        session
            .ask(
                "initialize",
                json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                                        "clientInfo": { "name": "octet-fake-agent", "version": "1.0" } }),
            )
            .ok_or("The tool server stopped answering.")?;
        let _ = writeln!(
            session.to_server,
            "{}",
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
        );
        session.ask("tools/list", json!({})).ok_or("The tool server stopped answering.")?;
        Ok(session)
    }

    fn ask(&mut self, method: &str, params: Value) -> Option<Value> {
        self.next_id += 1;
        let id = self.next_id;
        writeln!(
            self.to_server,
            "{}",
            json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
        )
        .ok()?;
        self.to_server.flush().ok()?;
        loop {
            let reply: Value = serde_json::from_str(&self.from_server.next()?.ok()?).ok()?;
            if reply["id"] == id {
                return Some(reply);
            }
        }
    }

    /// One tool's answer, and whether it was a failure.
    pub(crate) fn call(&mut self, name: &str, arguments: &Value) -> (String, bool) {
        match self.ask("tools/call", json!({ "name": name, "arguments": arguments })) {
            Some(reply) => match reply["error"]["message"].as_str() {
                Some(error) => (format!("(protocol error) {error}"), true),
                None => (
                    reply["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string(),
                    reply["result"]["isError"] == true,
                ),
            },
            None => ("The tool server stopped answering.".into(), true),
        }
    }
}

impl Drop for ToolSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// How one browser tool's answer is written into the fake's answer.
pub(crate) fn browser_said(tool: &str, text: &str, failed: bool) -> String {
    format!("{tool} {}:\n{text}", if failed { "failed" } else { "said" })
}

/// Call Octet's `delegate` tool, the way a real AI would when told to use a
/// sub-agent.
fn call_delegate(server: Option<&ToolServer>, agent: &str, model: &str, task: &str) -> String {
    let Some(server) = server else { return "No delegate tool here.".into() };
    let mut arguments = json!({ "prompt": task });
    if !agent.is_empty() {
        arguments["agent"] = json!(agent);
    }
    if !model.is_empty() {
        arguments["model"] = json!(model);
    }
    match use_tool_server(server, Some(("delegate", arguments))) {
        ToolOutcome::Answered(text, false) => format!("Delegate said: {text}"),
        ToolOutcome::Answered(text, true) => format!("Delegate failed: {text}"),
        ToolOutcome::NotOffered => "The tool server offers no delegate tool.".into(),
        ToolOutcome::Offered(_) => unreachable!("a tool was named"),
        ToolOutcome::Problem(problem) => problem,
    }
}

/// `[skill:<name>]` → the name.
fn skill_request(prompt: &str) -> Option<String> {
    let start = prompt.find("[skill:")? + "[skill:".len();
    let end = start + prompt[start..].find(']')?;
    Some(prompt[start..end].trim().to_string())
}

/// What the prompt asks of Octet's tool server, done: `[delegate:…]`,
/// `[skill:<name>]` or `[tools]`.
fn tool_reply(prompt: &str, server: Option<&ToolServer>) -> Option<String> {
    // A job for a sub-agent comes first: the markers after it are the sub-agent's.
    if let Some((agent, model, task)) = delegate_request(prompt) {
        return Some(call_delegate(server, &agent, &model, &task));
    }
    if let Some(name) = skill_request(prompt) {
        let Some(server) = server else { return Some("No skill tool here.".into()) };
        return Some(match use_tool_server(server, Some(("skill", json!({ "name": name })))) {
            ToolOutcome::Answered(text, false) => format!("Skill said: {text}"),
            ToolOutcome::Answered(text, true) => format!("Skill failed: {text}"),
            ToolOutcome::NotOffered => "The tool server offers no skill tool.".into(),
            ToolOutcome::Offered(_) => unreachable!("a tool was named"),
            ToolOutcome::Problem(problem) => problem,
        });
    }
    if prompt.contains("[tools]") {
        let Some(server) = server else { return Some("No tool server here.".into()) };
        return Some(match use_tool_server(server, None) {
            ToolOutcome::Offered(names) => format!("tools={}", names.join(",")),
            ToolOutcome::Problem(problem) => problem,
            ToolOutcome::Answered(..) | ToolOutcome::NotOffered => unreachable!("no tool was named"),
        });
    }
    None
}

/// `[write:<file>=<text>]`: change files in the folder the fake was started
/// in, the way a real AI edits a project. Says what it wrote.
fn write_files(prompt: &str) -> Option<String> {
    let mut told = Vec::new();
    for (file, text) in write_requests(prompt) {
        let file = std::path::Path::new(&file);
        if let Some(folder) = file.parent().filter(|folder| !folder.as_os_str().is_empty()) {
            let _ = std::fs::create_dir_all(folder);
        }
        told.push(match std::fs::write(file, text) {
            Ok(()) => format!("Wrote {}.", file.display()),
            Err(err) => format!("Could not write {}: {err}", file.display()),
        });
    }
    (!told.is_empty()).then(|| told.join(" "))
}

/// Every `[write:<file>=<text>]` in the prompt: (file, text).
fn write_requests(prompt: &str) -> Vec<(String, String)> {
    const MARKER: &str = "[write:";
    let mut found = Vec::new();
    let mut rest = prompt;
    while let Some(start) = rest.find(MARKER) {
        rest = &rest[start + MARKER.len()..];
        let Some(end) = rest.find(']') else { break };
        let (file, text) = rest[..end].split_once('=').unwrap_or((&rest[..end], ""));
        found.push((file.trim().to_string(), text.to_string()));
        rest = &rest[end + 1..];
    }
    found
}

/// What the prompt asks the fake to do.
fn special_reply(
    prompt: &str,
    session: &str,
    resumed: bool,
    model: &str,
    effort: &str,
    profile_env: &str,
    read_only: bool,
) -> Option<String> {
    // A job for a sub-agent comes first: the markers after it are the sub-agent's.
    if prompt.contains("[delegate") {
        return None;
    }
    if let Some(wrote) = write_files(prompt) {
        return Some(wrote);
    }
    if prompt.contains("[access]") {
        return Some(format!("access={}", if read_only { "read-only" } else { "normal" }));
    }
    if prompt.contains("[env]") {
        let profile = std::env::var(profile_env).unwrap_or_else(|_| "(default)".into());
        let allow_octet_entrypoint = profile_env == "CLAUDE_CONFIG_DIR";
        return Some(format!("profile={profile} leaked={:?}", leaked_env(allow_octet_entrypoint)));
    }
    if prompt.contains("[session]") {
        return Some(format!("session={session} resumed={resumed}"));
    }
    if prompt.contains("[model]") {
        return Some(format!("model={model} effort={effort}"));
    }
    None
}

mod claude {
    use super::*;

    pub fn serve(args: &[String]) -> i32 {
        let resume_at = arg_value(args, "--resume-session-at");
        if resume_at.is_some() && cue("fake-claude-no-resume-at") {
            // A Claude Code that does not know the option.
            eprintln!("error: unknown option '--resume-session-at'");
            return 1;
        }
        let input = stdin_lines();
        let resume = arg_value(args, "--resume");
        let forked = resume.is_some() && args.iter().any(|arg| arg == "--fork-session");
        let session = match (forked, arg_value(args, "--session-id")) {
            // The id it was given, unless the cue makes it pick its own.
            (true, Some(id)) if !cue("fake-claude-own-session-id") => id,
            (true, _) => new_session_id(),
            (false, _) => resume.clone().unwrap_or_else(new_session_id),
        };
        if memory::on() {
            let mut kept = resume.as_deref().map(memory::load).unwrap_or_default();
            if let Some(at) = resume_at.as_deref().filter(|_| forked) {
                let Some(found) = kept.iter().position(|entry| entry["uuid"] == at) else {
                    eprintln!("No message found with message.uuid of: {at}");
                    return 1;
                };
                kept.truncate(found + 1);
            }
            memory::start(&session, kept);
        }
        let replay = args.iter().any(|arg| arg == "--replay-user-messages");
        let _ = SAID_BACK.set((session.clone(), replay));
        let model = arg_value(args, "--model").unwrap_or_else(|| "default".into());
        let mut effort = arg_value(args, "--effort").unwrap_or_else(|| "none".into());
        let mode = arg_value(args, "--permission-mode").unwrap_or_else(|| "manual".into());
        let mut pending_instructions = arg_value(args, "--append-system-prompt")
            .filter(|text| !text.trim().is_empty())
            .filter(|_| resume.is_none());
        let setup = Setup {
            read_only: arg_value(args, "--disallowedTools").is_some_and(|tools| tools.contains("Edit")),
            tools: arg_value(args, "--mcp-config").and_then(|file| tool_server(&file)),
            allowed: arg_value(args, "--allowedTools")
                .map(|tools| tools.split(',').map(|tool| tool.trim().to_string()).collect())
                .unwrap_or_default(),
            hooks: hooks::claude_handlers(args),
        };
        let mcp_config = arg_value(args, "--mcp-config")
            .and_then(|file| std::fs::read_to_string(file).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let settings = arg_value(args, "--settings")
            .and_then(|file| std::fs::read_to_string(file).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        // Octet also starts this program just to ask which models there
        // are (without a permission mode, which every session has). Such a
        // start is not part of any conversation and is not written down:
        // when it happens is not for a test to depend on.
        let for_a_conversation = args.iter().any(|arg| arg == "--permission-mode");
        if for_a_conversation {
            let started_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_millis() as u64);
            record(json!({
                "who": "claude",
                "args": args,
                "mcp_config": mcp_config,
                "settings": settings,
                "started_ms": started_ms,
                "disable_autoupdater": std::env::var("DISABLE_AUTOUPDATER").ok(),
                "entrypoint": std::env::var("CLAUDE_CODE_ENTRYPOINT").ok(),
            }));
        }
        let handed = mcp_config.as_ref().and_then(|config| config["mcpServers"].as_object());
        let own: Vec<(String, String, Vec<String>)> = handed
            .into_iter()
            .flatten()
            .filter(|(name, _)| name.as_str() != "octet")
            .filter_map(|(name, server)| {
                let args = server["args"].as_array().into_iter().flatten();
                let args = args.filter_map(|arg| arg.as_str().map(str::to_string)).collect();
                Some((name.clone(), server["command"].as_str()?.to_string(), args))
            })
            .collect();
        try_servers("claude", own);
        let mut announced = false;

        while let Ok(message) = input.recv() {
            match message["type"].as_str() {
                Some("control_request") => {
                    if let Some(changed) = control(&message) {
                        effort = changed;
                    }
                }
                Some("user") => {
                    if !announced {
                        announced = true;
                        let mut init = json!({ "type": "system", "subtype": "init", "session_id": session,
                                               "model": model, "permissionMode": mode });
                        if cue("fake-claude-cancel-queued") {
                            init["capabilities"] =
                                json!(["interrupt_receipt_v1", "interrupt_cancel_queued_v1"]);
                        }
                        emit(&init);
                    }
                    record(json!({ "who": "claude", "message": message["message"] }));
                    taken(&message);
                    let prompt = text_of(&message["message"]["content"]);
                    if let Some(code) = turn(
                        &prompt,
                        &input,
                        &session,
                        resume.is_some(),
                        &model,
                        &effort,
                        &mode,
                        &setup,
                        pending_instructions.take().as_deref(),
                    ) {
                        return code;
                    }
                }
                _ => {}
            }
        }
        erase_on_end();
        finish_on_exit("claude", "CLAUDE_CONFIG_DIR");
        0
    }

    /// A file of that name in Octet's home folder (the program's own
    /// environment is scrubbed, so cues are files).
    fn cue(name: &str) -> bool {
        octet_home().is_some_and(|home| home.join(name).is_file())
    }

    /// The conversation this run is, and whether it says each message back
    /// (`--replay-user-messages`).
    static SAID_BACK: std::sync::OnceLock<(String, bool)> = std::sync::OnceLock::new();

    /// A message of the user's taken in: said back with its id when asked
    /// to, and kept in the conversation's memory (see `memory`).
    fn taken(message: &Value) {
        let Some((session, replay)) = SAID_BACK.get() else { return };
        if *replay {
            emit(&json!({ "type": "user", "isReplay": true, "uuid": message["uuid"], "session_id": session,
                          "parent_tool_use_id": null, "message": message["message"] }));
        }
        let text = text_of(&message["message"]["content"]);
        memory::note("user", message["uuid"].as_str().unwrap_or_default(), newest_message(standing(&text).1));
    }

    /// With a file `fake-claude-memory` in Octet's home folder, this Claude
    /// Code keeps each conversation by its messages' ids, as the real one
    /// does: its answers carry ids, each conversation is a file in
    /// `fake-claude-sessions/` there, `--resume … --fork-session
    /// --session-id <id> [--resume-session-at <answer>]` copies a
    /// conversation (cut after that answer) to a new one, and `[memory]`
    /// answers with the messages it remembers. Without it, its answers
    /// carry no ids (a Claude Code whose conversation Octet cannot cut).
    pub(crate) mod memory {
        use super::*;
        use std::sync::Mutex;

        static NOW: Mutex<Option<(String, Vec<Value>)>> = Mutex::new(None);

        pub fn on() -> bool {
            cue("fake-claude-memory")
        }

        fn file(session: &str) -> Option<std::path::PathBuf> {
            Some(octet_home()?.join("fake-claude-sessions").join(format!("{session}.json")))
        }

        pub fn load(session: &str) -> Vec<Value> {
            file(session)
                .and_then(|file| std::fs::read_to_string(file).ok())
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default()
        }

        fn save(session: &str, entries: &[Value]) {
            let Some(file) = file(session) else { return };
            if let Some(folder) = file.parent() {
                let _ = std::fs::create_dir_all(folder);
            }
            let _ = std::fs::write(file, Value::Array(entries.to_vec()).to_string());
        }

        pub fn start(session: &str, entries: Vec<Value>) {
            save(session, &entries);
            *NOW.lock().unwrap() = Some((session.to_string(), entries));
        }

        /// Keep one message; `None` when nothing is kept.
        pub fn note(role: &str, uuid: &str, text: &str) {
            let mut now = NOW.lock().unwrap();
            let Some((session, entries)) = now.as_mut() else { return };
            entries.push(json!({ "role": role, "uuid": uuid, "text": text }));
            save(session, entries);
        }

        /// An id for an answer, kept with it.
        pub fn answer(text: &str) -> Option<String> {
            static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            NOW.lock().unwrap().as_ref()?;
            let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let uuid = format!("{}-a{n}", new_session_id());
            note("assistant", &uuid, text);
            Some(uuid)
        }

        /// `[memory]`: the user's messages this conversation holds, before
        /// the one being answered.
        pub fn told() -> String {
            let now = NOW.lock().unwrap();
            let Some((_, entries)) = now.as_ref() else { return "No memory here.".into() };
            let mut said: Vec<&str> = entries
                .iter()
                .filter(|entry| entry["role"] == "user")
                .filter_map(|e| e["text"].as_str())
                .collect();
            said.pop();
            match said.is_empty() {
                true => "Remembers nothing.".into(),
                false => format!("Remembers: {}", said.join(" | ")),
            }
        }
    }

    struct Setup {
        read_only: bool,
        tools: Option<ToolServer>,
        /// The tools Claude Code was told need no question (`--allowedTools`).
        allowed: Vec<String>,
        /// Its `PreToolUse` hooks for a command.
        hooks: Vec<hooks::Handler>,
    }

    /// `[browser:…]` cues: call each of Octet's browser tools in turn, the
    /// way Claude Code does, asking first (as Claude Code would) about one
    /// it was not told it may use. `None` without cues.
    fn browse(
        prompt: &str,
        input: &Receiver<Value>,
        mode: &str,
        setup: &Setup,
    ) -> Option<Result<String, i32>> {
        let cues = browser_cues(prompt);
        if cues.is_empty() {
            return None;
        }
        let Some(server) = &setup.tools else { return Some(Ok("No tool server here.".into())) };
        let mut session = match ToolSession::start(server) {
            Ok(session) => session,
            Err(problem) => return Some(Ok(problem)),
        };
        let mut told = Vec::new();
        for (n, (tool, arguments)) in cues.iter().enumerate() {
            let name = format!("mcp__octet__{tool}");
            let id = format!("browser-{n}");
            assistant(json!([{ "type": "tool_use", "id": id, "name": name, "input": arguments }]));
            let mut allowed = true;
            if !setup.allowed.contains(&name) && (mode == "manual" || mode == "plan") {
                let request = format!("perm-{id}");
                emit(&json!({ "type": "control_request", "request_id": request,
                              "request": { "subtype": "can_use_tool", "tool_name": name,
                                           "input": arguments, "tool_use_id": id } }));
                loop {
                    let Ok(message) = input.recv() else { return Some(Err(0)) };
                    if message["type"] == "control_response" && message["response"]["request_id"] == request {
                        allowed = message["response"]["response"]["behavior"] == "allow";
                        break;
                    }
                }
            }
            let (text, failed) = match allowed {
                true => session.call(tool, arguments),
                false => ("Claude Code asked, and was refused.".to_string(), true),
            };
            emit(&json!({ "type": "user", "parent_tool_use_id": null,
                          "message": { "role": "user", "content": [
                              { "type": "tool_result", "tool_use_id": id, "content": text, "is_error": failed }] } }));
            told.push(browser_said(tool, &text, failed));
        }
        Some(Ok(told.join("\n\n")))
    }

    /// The input of a `[claude-ask <json>]` cue.
    fn claude_ask_cue(prompt: &str) -> Option<Value> {
        let start = prompt.find("[claude-ask ")? + "[claude-ask ".len();
        serde_json::Deserializer::from_str(prompt[start..].trim_start()).into_iter::<Value>().next()?.ok()
    }

    /// Claude Code's own question with choices: its tool call, the
    /// `can_use_tool` request (in every mode, as the real one asks it),
    /// then what it was answered, said back. A stop while it waits ends the
    /// turn as `[slow]`'s does; `Err` is how the program ends.
    fn ask_own_question(asked: &Value, input: &Receiver<Value>) -> Result<(), Option<i32>> {
        let id = "toolu-ask-1";
        assistant(json!([{ "type": "tool_use", "id": id, "name": "AskUserQuestion", "input": asked }]));
        emit(&json!({ "type": "control_request", "request_id": "ask-1",
                      "request": { "subtype": "can_use_tool", "tool_name": "AskUserQuestion",
                                   "input": asked, "tool_use_id": id } }));
        let answered = loop {
            let Ok(message) = input.recv() else { return Err(Some(0)) };
            if message["type"] == "control_response" && message["response"]["request_id"] == "ask-1" {
                break message["response"]["response"].clone();
            }
            if message["type"] == "control_request" {
                control(&message);
                if message["request"]["subtype"] == "interrupt" {
                    result(true, "interrupted");
                    // The reply to the cancelled question may come just
                    // after the stop: written down as well.
                    let deadline = std::time::Instant::now() + Duration::from_secs(3);
                    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
                        match input.recv_timeout(left) {
                            Ok(message)
                                if message["type"] == "control_response"
                                    && message["response"]["request_id"] == "ask-1" =>
                            {
                                record(json!({ "who": "claude-asked", "stopped": true,
                                               "response": message["response"]["response"] }));
                                break;
                            }
                            Ok(message) if message["type"] == "control_request" => {
                                control(&message);
                            }
                            Ok(_) => {}
                            Err(RecvTimeoutError::Timeout) => break,
                            Err(RecvTimeoutError::Disconnected) => return Err(Some(0)),
                        }
                    }
                    return Err(None);
                }
            }
        };
        record(json!({ "who": "claude-asked", "response": answered }));
        let allowed = answered["behavior"] == "allow";
        let said = if allowed {
            format!("User has answered your questions: {}", answered["updatedInput"]["answers"])
        } else {
            answered["message"].as_str().unwrap_or_default().to_string()
        };
        emit(&json!({ "type": "user", "parent_tool_use_id": null,
                      "message": { "role": "user", "content": [
                          { "type": "tool_result", "tool_use_id": id, "content": said, "is_error": !allowed }] } }));
        say(&format!("Claude Code was answered: {answered}"));
        Ok(())
    }

    /// Read the file Octet's adapter wrote for `--mcp-config`.
    fn tool_server(file: &str) -> Option<ToolServer> {
        let config: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
        let server = &config["mcpServers"]["octet"];
        let args = server["args"].as_array()?.iter().filter_map(|arg| arg.as_str().map(str::to_string));
        Some((server["command"].as_str()?.to_string(), args.collect()))
    }

    fn limit() {
        emit(&json!({ "type": "rate_limit_event",
                      "rate_limit_info": { "status": "rejected", "rateLimitType": "five_hour",
                                           "resetsAt": 1900000000, "utilization": 1.0 } }));
        result(true, "Claude usage limit reached. Your limit will reset at 5pm.");
    }

    /// An assistant frame that says what went wrong, then the failed result.
    fn failed(error: &str, text: &str, extra: Value) {
        let mut frame = json!({ "type": "assistant", "error": error, "parent_tool_use_id": null,
                                "message": { "content": [{ "type": "text", "text": text }] } });
        if let (Some(frame), Some(extra)) = (frame.as_object_mut(), extra.as_object()) {
            frame.extend(extra.clone());
        }
        emit(&frame);
        result(true, text);
    }

    /// End the turn as the `fake-fail` cue says (see `failing`).
    fn fail(cue: &str, at: i64) {
        let info =
            json!({ "status": "rejected", "rateLimitType": "five_hour", "resetsAt": at, "utilization": 1.0 });
        match cue {
            "limit" => {
                emit(&json!({ "type": "rate_limit_event", "rate_limit_info": info }));
                failed("rate_limit", "You've hit your limit · resets soon", Value::Null);
            }
            "quiet" => failed(
                "rate_limit",
                "You've hit your limit · resets soon",
                json!({ "api_error": "usage_limit_reached", "api_error_params": { "rate_limit_info": info } }),
            ),
            "unknown" => failed("rate_limit", "You've hit your usage limit.", Value::Null),
            "billing" => failed("billing_error", "Your credit balance is too low.", Value::Null),
            "blip" => failed(
                "rate_limit",
                "API Error: Request rejected (429) · this may be a temporary capacity issue",
                Value::Null,
            ),
            "overloaded" => {
                emit(&json!({ "type": "assistant", "error": "server_error", "parent_tool_use_id": null,
                              "message": { "content": [{ "type": "text",
                                  "text": "API Error: Repeated 529 Overloaded errors" }] } }));
                emit(
                    &json!({ "type": "result", "subtype": "success", "is_error": true, "api_error_status": 529,
                              "result": "API Error: Repeated 529 Overloaded errors", "queued_turn_count": 0,
                              "usage": { "input_tokens": 0, "output_tokens": 0 } }),
                );
            }
            _ => failed("server_error", "API Error: Unable to connect to API (ECONNREFUSED)", Value::Null),
        }
    }

    /// Answer a control request. `Some(effort)`: the effort it is to work
    /// with from now on (`apply_flag_settings`).
    ///
    /// Asked to stop with `cancel_queued` (advertised in `init` only with a
    /// file `fake-claude-cancel-queued` in Octet's home), it answers that
    /// the file's lines are still queued. `apply_flag_settings` is refused
    /// with a file `fake-claude-no-flag-settings`. `initialize` (`account`)
    /// and `get_usage` are answered as a file `fake-claude-usage` says (the
    /// one in the account's profile folder first, else Octet's home's):
    /// `good` (two windows and one for a model), `signed-out` (`tokenSource:
    /// "none"`, `rate_limits_available: false`), `expired` (`tokenSource:
    /// "none"`, `rate_limits_available: true`), `refused` (`subscriptionType`
    /// in `initialize`, `subscription_type: null` and
    /// `rate_limits_available: true` in `get_usage`), `revoked`
    /// (`subscriptionType` with `rate_limits: null`), `revoked-erases` (as
    /// `revoked`, but when its input ends it erases its sign-in: from then on
    /// it answers as `signed-out`, see [`erase_on_end`]), `old-signed-out` (no
    /// `account` key, `rate_limits_available: false`), `empty` (nothing
    /// available), `silent` (no answer at all); otherwise, as by a Claude
    /// Code that does not know it, with an error. These are written to the
    /// record as `claude-control`.
    fn control(message: &Value) -> Option<String> {
        let id = message["request_id"].clone();
        let request = &message["request"];
        let subtype = request["subtype"].as_str().unwrap_or_default();
        if subtype != "initialize" {
            record(json!({
                "who": "claude-control",
                "request": request,
                "pid": std::process::id(),
                "at_ms": now_ms(),
                "entrypoint": std::env::var("CLAUDE_CODE_ENTRYPOINT").ok(),
            }));
        } else if let Some((_, raw)) = usage_cue_file() {
            record(json!({
                "who": "claude-initialize",
                "usage": raw,
                "erased": erased(),
                "pid": std::process::id(),
                "at_ms": now_ms(),
                "entrypoint": std::env::var("CLAUDE_CODE_ENTRYPOINT").ok(),
            }));
        }
        let refuse = |error: &str| {
            emit(&json!({ "type": "control_response",
                          "response": { "subtype": "error", "request_id": id, "error": error } }));
        };
        let mut effort = None;
        let response = match subtype {
            "initialize" => models(),
            "apply_flag_settings" if cue("fake-claude-no-flag-settings") => {
                refuse("Unknown control request subtype: apply_flag_settings");
                return None;
            }
            "apply_flag_settings" => {
                let level = &request["settings"]["effortLevel"];
                if request["settings"].get("effortLevel").is_some() {
                    effort = Some(level.as_str().unwrap_or("none").to_string());
                }
                json!({})
            }
            "get_usage" => match usage_cue().as_str() {
                "good" => json!({ "subscription_type": "max", "rate_limits_available": true, "rate_limits": {
                    "five_hour": { "utilization": 42.0, "resets_at": "2030-01-01T05:00:00Z" },
                    "seven_day": { "utilization": 7.5, "resets_at": "2030-01-07T00:00:00Z" },
                    "seven_day_opus": { "utilization": 90.0, "resets_at": "2030-01-07T00:00:00Z",
                                        "display_name": "Fake Opus" },
                    "extra_usage": { "spent": 3 },
                    "seven_day_sonnet": null,
                    // One model's own weekly allowance, and one that
                    // says nothing (left out).
                    "model_scoped": [
                        { "display_name": "Fable", "utilization": 55.0, "resets_at": "2030-01-08T00:00:00Z" },
                        { "display_name": "Quiet", "utilization": null, "resets_at": null },
                    ],
                } }),
                "signed-out" | "old-signed-out" => json!({
                    "subscription_type": null,
                    "rate_limits_available": false,
                    "rate_limits": null,
                }),
                "expired" | "refused" => json!({
                    "subscription_type": null,
                    "rate_limits_available": true,
                    "rate_limits": null,
                }),
                "revoked" => json!({
                    "subscription_type": "max",
                    "rate_limits_available": true,
                    "rate_limits": null,
                }),
                "empty" => json!({ "rate_limits_available": false }),
                "silent" => return None,
                _ => {
                    refuse("Unknown control request subtype: get_usage");
                    return None;
                }
            },
            "interrupt" if request["cancel_queued"] == true && cue("fake-claude-cancel-queued") => {
                let queued = octet_home()
                    .and_then(|home| std::fs::read_to_string(home.join("fake-claude-cancel-queued")).ok())
                    .unwrap_or_default();
                let still: Vec<&str> =
                    queued.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
                json!({ "still_queued": still, "cancelled": [] })
            }
            _ => json!({}),
        };
        emit(&json!({ "type": "control_response",
                      "response": { "subtype": "success", "request_id": id, "response": response } }));
        effort
    }

    /// The cue in `fake-claude-usage` (the account's `CLAUDE_CONFIG_DIR`
    /// first, then Octet's home), trimmed, as it is answered: a
    /// `revoked-erases` whose sign-in was erased answers as `signed-out`,
    /// one not yet erased as `revoked`.
    fn usage_cue() -> String {
        match usage_cue_file() {
            Some((_, raw)) if raw == "revoked-erases" => {
                if erased() { "signed-out" } else { "revoked" }.to_string()
            }
            Some((_, raw)) => raw,
            None => String::new(),
        }
    }

    /// The `fake-claude-usage` file that counts (the account's
    /// `CLAUDE_CONFIG_DIR` first, then Octet's home) and its cue, trimmed.
    fn usage_cue_file() -> Option<(std::path::PathBuf, String)> {
        let read = |folder: std::path::PathBuf| {
            let file = folder.join("fake-claude-usage");
            std::fs::read_to_string(&file).ok().map(|text| (file, text.trim().to_string()))
        };
        std::env::var_os("CLAUDE_CONFIG_DIR")
            .and_then(|profile| read(profile.into()))
            .or_else(|| octet_home().and_then(read))
    }

    /// When the cue file was last written, as a number (to tell a newly
    /// written cue from the one an erase was made under).
    fn written(file: &std::path::Path) -> Option<String> {
        let modified = std::fs::metadata(file).ok()?.modified().ok()?;
        Some(modified.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos().to_string())
    }

    /// Whether a `revoked-erases` start has erased the sign-in since the
    /// cue file was last written: `fake-claude-erased`, beside the cue file,
    /// holds when the cue file had been written at the erase.
    fn erased() -> bool {
        let Some((file, raw)) = usage_cue_file() else { return false };
        let marker = file.with_file_name("fake-claude-erased");
        raw == "revoked-erases"
            && std::fs::read_to_string(marker)
                .ok()
                .is_some_and(|at| Some(at.trim().to_string()) == written(&file))
    }

    /// A `revoked-erases` start whose input ended erases its sign-in (as
    /// Claude Code does after a refused renewal): `fake-claude-erased` is
    /// written beside the cue file, until a test writes the cue again.
    fn erase_on_end() {
        let Some((file, raw)) = usage_cue_file() else { return };
        if raw != "revoked-erases" {
            return;
        }
        if let Some(at) = written(&file) {
            let _ = std::fs::write(file.with_file_name("fake-claude-erased"), at);
        }
    }

    /// The models (and `account`), as `initialize` lists them.
    fn models() -> Value {
        let mut response = if octet_home().is_some_and(|home| home.join("fake-claude-5-6").is_file()) {
            json!({ "models": [
                { "value": "default", "resolvedModel": "claude-opus-5-6", "displayName": "Default (recommended)",
                  "description": "Use the default model (currently Opus 5.6)",
                  "supportsEffort": true, "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"] },
                { "value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus",
                  "description": "Opus 5.6",
                  "supportsEffort": true, "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"] },
                { "value": "sonnet", "resolvedModel": "claude-sonnet-5-6", "displayName": "Sonnet",
                  "description": "Sonnet 5.6",
                  "supportsEffort": true, "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"] },
                { "value": "haiku", "resolvedModel": "claude-haiku-5-5", "displayName": "Haiku",
                  "description": "Haiku 5.5",
                  "supportsEffort": true, "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"] }
            ]})
        } else {
            json!({ "models": [
                { "value": "default", "displayName": "Default (recommended)", "description": "Fake Opus",
                  "supportsEffort": true, "supportedEffortLevels": ["low", "medium", "high"] },
                { "value": "sonnet", "displayName": "Sonnet", "description": "Fake Sonnet",
                  "supportsEffort": true, "supportedEffortLevels": ["low", "medium", "high"] },
                { "value": "haiku", "displayName": "Haiku", "description": "Fake Haiku", "supportsEffort": false }
            ]})
        };
        let account = match usage_cue().as_str() {
            "signed-out" | "expired" => Some(json!({ "tokenSource": "none", "apiProvider": "firstParty" })),
            "old-signed-out" => None,
            _ => Some(json!({ "subscriptionType": "Claude Max", "apiProvider": "firstParty" })),
        };
        if let Some(account) = account {
            response["account"] = account;
        }
        response
    }

    fn delta(text: &str) {
        emit(&json!({ "type": "stream_event", "parent_tool_use_id": null,
                      "event": { "type": "content_block_delta", "delta": { "type": "text_delta", "text": text } } }));
    }

    fn assistant(content: Value) {
        let mut line = json!({ "type": "assistant", "parent_tool_use_id": null,
                      "message": { "role": "assistant", "content": content,
                                   "usage": { "input_tokens": 1200, "output_tokens": 40,
                                              "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0 } } });
        // Ids only from a Claude Code that keeps its conversation by them.
        if let Some(uuid) = memory::answer(&text_of(&line["message"]["content"])) {
            line["uuid"] = json!(uuid);
        }
        emit(&line);
    }

    fn result(is_error: bool, text: &str) {
        emit(
            &json!({ "type": "result", "subtype": if is_error { "error_during_execution" } else { "success" },
                      "is_error": is_error, "result": text, "queued_turn_count": 0, "total_cost_usd": 0.001,
                      "usage": { "input_tokens": 1200, "output_tokens": 40 },
                      "modelUsage": { "fake": { "contextWindow": 200000 } } }),
        );
    }

    /// `[background]`: say a command is left running in the background,
    /// and that the list is empty again once `fake-background-done` turns
    /// up in Octet's home folder (taken away, so each one counts once).
    fn background() {
        let tasks = json!([{ "task_id": "bg-1", "task_type": "local_bash", "status": "running",
                             "description": "a command left running" }]);
        emit(&json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": tasks }));
        record(json!({ "who": "claude", "background": "running" }));
        std::thread::spawn(|| {
            let Some(done) = octet_home().map(|home| home.join("fake-background-done")) else { return };
            while std::fs::remove_file(&done).is_err() {
                std::thread::sleep(Duration::from_millis(50));
            }
            emit(&json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [] }));
            record(json!({ "who": "claude", "background": "ended" }));
        });
    }

    fn say(text: &str) {
        say_with_usage(text, 1200, 40, 200000);
    }

    fn say_with_usage(text: &str, input_tokens: u64, output_tokens: u64, context_window: u64) {
        let middle = text.len() / 2;
        let split = (0..=middle).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
        delta(&text[..split]);
        delta(&text[split..]);
        let mut line = json!({ "type": "assistant", "parent_tool_use_id": null,
                      "message": { "role": "assistant", "content": [{ "type": "text", "text": text }],
                                   "usage": { "input_tokens": input_tokens, "output_tokens": output_tokens,
                                              "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0 } } });
        if let Some(uuid) = memory::answer(&text_of(&line["message"]["content"])) {
            line["uuid"] = json!(uuid);
        }
        emit(&line);
        emit(&json!({ "type": "result", "subtype": "success",
                      "is_error": false, "result": text, "queued_turn_count": 0, "total_cost_usd": 0.001,
                      "usage": { "input_tokens": input_tokens, "output_tokens": output_tokens },
                      "modelUsage": { "fake": { "contextWindow": context_window } } }));
    }

    /// `[usage:<used>/<window>]`: answer with custom context usage numbers.
    fn usage_directive(prompt: &str) -> Option<(u64, u64)> {
        let rest = prompt.split_once("[usage:")?.1;
        let body = rest.split_once(']')?.0;
        let (used, window) = body.split_once('/')?;
        Some((used.trim().parse().ok()?, window.trim().parse().ok()?))
    }

    /// Runs one turn. Returns an exit code when the process should end.
    #[allow(clippy::too_many_arguments)]
    fn turn(
        prompt: &str,
        input: &Receiver<Value>,
        session: &str,
        resumed: bool,
        model: &str,
        effort: &str,
        mode: &str,
        setup: &Setup,
        system_instructions: Option<&str>,
    ) -> Option<i32> {
        let (instructions, full) = standing(prompt);
        let instructions = instructions.or(system_instructions);
        let prompt = newest_message(full);
        if limited("CLAUDE_CONFIG_DIR") {
            limit();
        } else if let Some((cue, at)) = failing("CLAUDE_CONFIG_DIR") {
            fail(&cue, at);
        } else if full.contains(CARRY_ON) {
            say(&format!("Took over: {full}"));
        } else if let Some(reply) = instructions_reply(prompt, instructions) {
            say(&reply);
        } else if prompt.contains("[memory]") {
            say(&memory::told());
        } else if prompt.trim() == "/compact" {
            // Native manual `/compact` on a live Claude Code session: emits
            // `compact_boundary` with reduced `post_tokens` and completes.
            emit(&json!({ "type": "system", "subtype": "compact_boundary", "session_id": session,
                          "compact_metadata": { "trigger": "manual", "pre_tokens": 150000, "post_tokens": 12000 } }));
            result(false, "");
        } else if prompt.contains("[compact]") {
            // Claude Code summarised its conversation at the end of the
            // turn: what is left is in the memory meter.
            let text = "Made room.";
            delta(text);
            assistant(json!([{ "type": "text", "text": text }]));
            emit(&json!({ "type": "system", "subtype": "compact_boundary", "session_id": session,
                          "compact_metadata": { "trigger": "auto", "pre_tokens": 150000, "post_tokens": 12000 } }));
            result(false, text);
        } else if let Some((used, window)) = usage_directive(prompt) {
            say_with_usage(&format!("You said: {prompt}"), used, 0, window);
        } else if prompt.contains("[refusal]") {
            emit(&json!({ "type": "system", "subtype": "model_refusal_fallback", "scope": "local",
                          "original_model": "claude-fake-opus", "fallback_model": "claude-fake-sonnet" }));
            say("Answered by the other model.");
        } else if let Some(asked) = claude_ask_cue(prompt) {
            if let Err(code) = ask_own_question(&asked, input) {
                return code;
            }
        } else if let Some(reply) =
            special_reply(prompt, session, resumed, model, effort, "CLAUDE_CONFIG_DIR", setup.read_only)
        {
            say(&reply);
        } else if let Some(browsed) = browse(prompt, input, mode, setup) {
            match browsed {
                Ok(reply) => say(&reply),
                Err(code) => return Some(code),
            }
        } else if let Some(reply) = tool_reply(prompt, setup.tools.as_ref()) {
            say(&reply);
        } else if prompt.contains("[auth]") || !signed_in("CLAUDE_CONFIG_DIR") {
            emit(&json!({ "type": "assistant", "error": "authentication_failed", "parent_tool_use_id": null,
                          "message": { "content": [{ "type": "text", "text": "Not logged in · Please run /login" }] } }));
            result(true, "Not logged in · Please run /login");
        } else if prompt.contains("[limit]") {
            limit();
        } else if prompt.contains("[crash]") {
            delta("about to fail");
            // A test that wants to do something while the turn runs holds it
            // here, as for `[slow]`.
            hold_half_way(10);
            eprintln!("fake agent: simulated crash");
            return Some(3);
        } else if prompt.contains("[background]") {
            background();
            say("Left a command running.");
        } else if let Some(command) = hooks::run_cue(prompt) {
            assistant(
                json!([{ "type": "tool_use", "id": "run-1", "name": "Bash", "input": { "command": command } }]),
            );
            let (output, failed, reply) = match hooks::claude_pre_tool_use(&setup.hooks, &command, mode) {
                Ok(()) => {
                    record(json!({ "who": "claude", "ran": command }));
                    ("done".to_string(), false, format!("Ran: {command}"))
                }
                Err(reason) => (reason.clone(), true, format!("Not run: {reason}")),
            };
            emit(&json!({ "type": "user", "parent_tool_use_id": null,
                          "message": { "role": "user", "content": [
                              { "type": "tool_result", "tool_use_id": "run-1", "content": output, "is_error": failed }] } }));
            say(&reply);
        } else if prompt.contains("[tool]") {
            assistant(
                json!([{ "type": "tool_use", "id": "tool-1", "name": "Bash", "input": { "command": "echo hi" } }]),
            );
            let mut allowed = true;
            if mode == "manual" || mode == "plan" {
                emit(&json!({ "type": "control_request", "request_id": "perm-1",
                              "request": { "subtype": "can_use_tool", "tool_name": "Bash",
                                           "input": { "command": "echo hi" }, "tool_use_id": "tool-1" } }));
                loop {
                    let Ok(message) = input.recv() else { return Some(0) };
                    if message["type"] == "control_response" && message["response"]["request_id"] == "perm-1"
                    {
                        allowed = message["response"]["response"]["behavior"] == "allow";
                        break;
                    }
                }
            }
            let (output, failed) =
                if allowed { ("hi", false) } else { ("The user declined this action.", true) };
            emit(&json!({ "type": "user", "parent_tool_use_id": null,
                          "message": { "role": "user", "content": [
                              { "type": "tool_result", "tool_use_id": "tool-1", "content": output, "is_error": failed }] } }));
            say(if allowed { "The command printed hi." } else { "I did not run the command." });
        } else if prompt.contains("[slow]") {
            let mut text = String::new();
            for step in 1..=20 {
                let piece = format!("step {step} ");
                delta(&piece);
                text.push_str(&piece);
                match input.recv_timeout(Duration::from_millis(150)) {
                    Ok(message) if message["type"] == "control_request" => {
                        control(&message);
                        if message["request"]["subtype"] == "interrupt" {
                            assistant(json!([{ "type": "text", "text": text }]));
                            result(true, "interrupted");
                            return None;
                        }
                    }
                    Ok(message) if message["type"] == "user" => {
                        record(json!({ "who": "claude", "message": message["message"], "steer": true }));
                        taken(&message);
                        let piece = format!("[steered: {}] ", text_of(&message["message"]["content"]));
                        delta(&piece);
                        text.push_str(&piece);
                    }
                    Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return Some(0),
                }
                hold_half_way(step);
                if step == 10 && limited("CLAUDE_CONFIG_DIR") {
                    // The account ran out in the middle of the work.
                    assistant(json!([{ "type": "text", "text": text.trim_end() }]));
                    limit();
                    return None;
                }
            }
            assistant(json!([{ "type": "text", "text": text.trim_end() }]));
            result(false, text.trim_end());
        } else {
            say(&format!("You said: {full}"));
        }
        None
    }
}

mod codex {
    use super::*;

    struct State {
        thread: String,
        resumed: bool,
        /// The conversation's file, when this Codex keeps one (it has a
        /// `CODEX_HOME`), and the lock that makes it the only writer of it.
        rollout: Option<std::path::PathBuf>,
        writer: Option<std::fs::File>,
        approval_policy: String,
        read_only: bool,
        tools: Option<ToolServer>,
        turns: u64,
        requests: u64,
        /// Its trusted `PreToolUse` hooks for a command.
        hooks: Vec<hooks::Handler>,
        pending_instructions: Option<String>,
    }

    /// A file `fake-codex-no-hooks` in Octet's home folder makes this Codex
    /// one that does not take Octet's `hooks` setting.
    fn refuses_hooks() -> bool {
        octet_home().is_some_and(|home| home.join("fake-codex-no-hooks").is_file())
    }

    /// The user's tool servers among the `-c mcp_servers.<name>.…=…`
    /// settings: those with a `command`.
    fn own_servers(args: &[String]) -> Vec<(String, String, Vec<String>)> {
        let mut found = Vec::new();
        for arg in args {
            let Some(rest) = arg.strip_prefix("mcp_servers.") else { continue };
            let Some((name, value)) = rest.split_once(".command=") else { continue };
            if name == "octet" {
                continue;
            }
            let Some(command) = serde_json::from_str::<String>(value).ok() else { continue };
            let prefix = format!("mcp_servers.{name}.args=");
            let list = args.iter().find_map(|arg| arg.strip_prefix(&prefix));
            let list =
                list.and_then(|list| serde_json::from_str::<Vec<String>>(list).ok()).unwrap_or_default();
            found.push((name.to_string(), command, list));
        }
        found
    }

    /// Read the `-c mcp_servers.octet.…=…` settings Octet's adapter passed.
    fn tool_server(args: &[String]) -> Option<ToolServer> {
        let setting = |name: &str| -> Option<Value> {
            let prefix = format!("mcp_servers.octet.{name}=");
            let value = args.iter().find_map(|arg| arg.strip_prefix(&prefix))?;
            serde_json::from_str(value).ok()
        };
        let command = setting("command")?.as_str()?.to_string();
        let args =
            setting("args")?.as_array()?.iter().filter_map(|arg| arg.as_str().map(str::to_string)).collect();
        Some((command, args))
    }

    fn limit(state: &State, turn: &str) {
        finish(
            state,
            turn,
            "failed",
            json!({ "message": "You've hit your usage limit.", "codexErrorInfo": "usageLimitExceeded" }),
        );
    }

    /// End the turn as the `fake-fail` cue says (see `failing`).
    fn fail(state: &State, turn: &str, cue: &str, at: i64) {
        let error = match cue {
            "limit" | "quiet" => {
                notify(
                    "account/rateLimits/updated",
                    json!({ "rateLimits": { "primary": { "usedPercent": 100.0, "windowDurationMins": 300,
                                                         "resetsAt": at } } }),
                );
                json!({ "message": "You've hit your usage limit.", "codexErrorInfo": "usageLimitExceeded" })
            }
            "unknown" => {
                json!({ "message": "You've hit your usage limit.", "codexErrorInfo": "usageLimitExceeded" })
            }
            "billing" => {
                json!({ "message": "This session's budget is used up.", "codexErrorInfo": "sessionBudgetExceeded" })
            }
            "blip" => {
                json!({ "message": "Rate limit exceeded, try again shortly.", "codexErrorInfo": "rateLimitExceeded" })
            }
            "overloaded" => {
                json!({ "message": "The server is overloaded.", "codexErrorInfo": "serverOverloaded" })
            }
            _ => json!({ "message": "stream error: connection failed",
                         "codexErrorInfo": { "httpConnectionFailed": { "httpStatusCode": null } } }),
        };
        finish(state, turn, "failed", error);
    }

    fn notify(method: &str, params: Value) {
        emit(&json!({ "method": method, "params": params }));
    }

    // ── its conversations, as far as Octet depends on them ──
    //
    // A Codex with a `CODEX_HOME` keeps each conversation as the real one
    // does: a file `sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl` there,
    // whose first line (`session_meta`) says who made it (`creator`: the
    // `CODEX_HOME` it was made in; the real one keeps the account
    // elsewhere). `thread/resume` finds a conversation only when its file
    // can be seen from its own `CODEX_HOME` (through a folder link too),
    // takes the lock `thread-writer-locks/<id>.lock` (a second writer gets
    // Codex's own error), and, with a file `fake-codex-refuse-other-account`
    // in Octet's home, refuses one another account made with Codex's own
    // sentence. Its "databases" are a small file `state_5.sqlite` in
    // `sqlite_home` when it was given one (`-c sqlite_home=...`), else in
    // `CODEX_HOME`; each start adds a line with the `-c` settings it got.
    // Without a `CODEX_HOME` it keeps nothing and reopens any id.

    /// What the real Codex says when another account made the thread.
    const OTHER_ACCOUNT: &str = "This thread was created with a different ChatGPT account or workspace. \
                                 Sign in with the original account to resume it.";

    fn codex_home() -> Option<std::path::PathBuf> {
        std::env::var_os("CODEX_HOME").map(std::path::PathBuf::from)
    }

    /// The `-c` settings it was started with.
    fn settings(args: &[String]) -> Vec<String> {
        args.windows(2).filter(|pair| pair[0] == "-c").map(|pair| pair[1].clone()).collect()
    }

    /// Where its databases are: `sqlite_home` when given.
    fn sqlite_home(args: &[String]) -> Option<std::path::PathBuf> {
        let given = settings(args).into_iter().find_map(|setting| {
            let value = setting.strip_prefix("sqlite_home=")?.to_string();
            Some(serde_json::from_str::<String>(&value).unwrap_or(value))
        });
        given.map(std::path::PathBuf::from).or_else(codex_home)
    }

    /// Open its "databases" as the real one does when it starts.
    fn open_state(args: &[String]) {
        let Some(folder) = sqlite_home(args) else { return };
        let _ = std::fs::create_dir_all(&folder);
        if let Ok(mut file) =
            std::fs::OpenOptions::new().create(true).append(true).open(folder.join("state_5.sqlite"))
        {
            let line = json!({ "pid": std::process::id(), "settings": settings(args) });
            let _ = file.write_all(format!("{line}\n").as_bytes());
        }
    }

    /// The date of today, for the folders of a conversation's file.
    fn today() -> (i64, u32, u32) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        // Days to a civil date (the usual way, from the days since 1970).
        let z = secs.div_euclid(86_400) + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        (yoe + era * 400 + i64::from(month <= 2), month, day)
    }

    /// Make the file of a new conversation.
    fn new_rollout(home: &std::path::Path, thread: &str, cwd: &Value) -> Option<std::path::PathBuf> {
        let (year, month, day) = today();
        let date = format!("{year:04}-{month:02}-{day:02}");
        let folder = home
            .join("sessions")
            .join(format!("{year:04}"))
            .join(format!("{month:02}"))
            .join(format!("{day:02}"));
        std::fs::create_dir_all(&folder).ok()?;
        let file = folder.join(format!("rollout-{date}T12-00-00-{thread}.jsonl"));
        let time = format!("{date}T12:00:00.000Z");
        let meta = json!({ "timestamp": time, "type": "session_meta",
                           "payload": { "id": thread, "timestamp": time, "cwd": cwd,
                                        "originator": "octet-fake-agent", "cli_version": "0.0.0-fake",
                                        "source": "vscode", "model_provider": "openai",
                                        "creator": home.to_string_lossy() } });
        std::fs::write(&file, format!("{meta}\n")).ok()?;
        Some(file)
    }

    /// The file of the conversation `thread`, as seen from `home`.
    fn find_rollout(home: &std::path::Path, thread: &str) -> Option<std::path::PathBuf> {
        let ending = format!("-{thread}.jsonl");
        let mut folders = vec![home.join("sessions"), home.join("archived_sessions")];
        while let Some(folder) = folders.pop() {
            let Ok(entries) = std::fs::read_dir(&folder) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.file_name().is_some_and(|name| {
                    let name = name.to_string_lossy();
                    name.starts_with("rollout-") && name.ends_with(&ending)
                }) {
                    return Some(path);
                }
            }
        }
        None
    }

    /// Who made a conversation (its file's first line says).
    fn creator(file: &std::path::Path) -> Option<String> {
        let text = std::fs::read_to_string(file).ok()?;
        let first: Value = serde_json::from_str(text.lines().next()?).ok()?;
        first["payload"]["creator"].as_str().map(str::to_string)
    }

    /// Become the only writer of the conversation `thread`; `Err`: Codex's
    /// own words for why not.
    fn take_writer(home: &std::path::Path, thread: &str) -> Result<std::fs::File, String> {
        let folder = home.join("thread-writer-locks");
        let _ = std::fs::create_dir_all(&folder);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(folder.join(format!("{thread}.lock")))
            .map_err(|err| format!("could not open the writer lock: {err}"))?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(_) => Err(format!("thread {thread} already has an active writer")),
        }
    }

    /// Add a line to the conversation's file.
    fn write_rollout(state: &State, kind: &str, text: &str) {
        let Some(file) = &state.rollout else { return };
        if let Ok(mut out) = std::fs::OpenOptions::new().append(true).open(file) {
            let home = codex_home().map(|home| home.to_string_lossy().into_owned()).unwrap_or_default();
            let line = json!({ "type": "event_msg", "payload": { "type": kind, "message": text, "codex_home": home } });
            let _ = out.write_all(format!("{line}\n").as_bytes());
        }
    }

    /// Open the conversation a `thread/start` or `thread/resume` asks for.
    fn open_thread(state: &mut State, resume: Option<&str>, cwd: &Value) -> Result<String, String> {
        let Some(home) = codex_home() else {
            if resume == Some("missing") {
                return Err("thread not found".into());
            }
            return Ok(resume.map(str::to_string).unwrap_or_else(new_session_id));
        };
        let (thread, file) = match resume {
            Some(thread) => {
                let Some(file) = find_rollout(&home, thread) else {
                    return Err(format!("no rollout found for thread id {thread}"));
                };
                let refuses =
                    octet_home().is_some_and(|octet| octet.join("fake-codex-refuse-other-account").is_file());
                if refuses && creator(&file).is_some_and(|made| made != home.to_string_lossy()) {
                    return Err(OTHER_ACCOUNT.into());
                }
                (thread.to_string(), file)
            }
            None => {
                let thread = new_session_id();
                let file =
                    new_rollout(&home, &thread, cwd).ok_or("could not write the conversation's file")?;
                (thread, file)
            }
        };
        state.writer = Some(take_writer(&home, &thread)?);
        state.rollout = Some(file);
        Ok(thread)
    }

    fn respond(id: &Value, result: Value) {
        emit(&json!({ "id": id, "result": result }));
    }

    /// The account's limits, as `account/rateLimits/read` answers them. An
    /// account that is out (the `fake-fail` cue) says so here too, as the
    /// real one would.
    fn limits() -> Value {
        match fail_cue("CODEX_HOME") {
            Some((cue, at)) if cue == "limit" => {
                json!({ "rateLimits": { "primary": { "usedPercent": 100.0, "windowDurationMins": 300,
                                                     "resetsAt": at } } })
            }
            _ => json!({ "rateLimits": { "primary": { "usedPercent": 12.0, "windowDurationMins": 300,
                                                      "resetsAt": 1900000000 },
                                         "secondary": { "usedPercent": 40.0, "windowDurationMins": 10080,
                                                        "resetsAt": 1900500000 } } }),
        }
    }

    /// What a file `fake-codex-usage` in the account's folder says.
    fn usage_cue() -> Option<String> {
        let folder = std::env::var_os("CODEX_HOME")?;
        let text = std::fs::read_to_string(std::path::Path::new(&folder).join("fake-codex-usage")).ok()?;
        Some(text.trim().to_string())
    }

    pub fn serve(args: &[String]) -> i32 {
        // A Codex that does not take a `hooks` setting: it stops with a
        // config error before it reads anything, as on a bad `-c`.
        if refuses_hooks() && args.iter().any(|arg| arg.starts_with("hooks=")) {
            record(json!({ "who": "codex", "refused": "hooks" }));
            eprintln!("Error loading config.toml: invalid type: map, expected a sequence\nin `hooks`");
            return 1;
        }
        let input = stdin_lines();
        // The names of the values the headers of tool servers on the web
        // came in; the first of them is written beside the record, which
        // shows that it arrived.
        let secrets: Vec<String> = std::env::vars()
            .map(|(name, _)| name)
            .filter(|name| name.starts_with("OCTET_MCP_SECRET_"))
            .collect();
        // Written down when a conversation is opened, not when the program
        // starts: Octet also starts it just to ask which models there are,
        // and when that happens is not for a test to depend on.
        // Hooks it is not told to trust are skipped, and said so.
        let (hooks, skipped) = hooks::codex_handlers(args);
        let review = hooks::codex_review(skipped);
        if let Some(review) = &review {
            eprintln!("{review}");
        }
        let start = json!({ "who": "codex", "args": args, "secret_names": secrets, "hooks_review": review });
        let mut recorded = false;
        if let (Ok(value), Some(home)) =
            (std::env::var("OCTET_MCP_SECRET_TOKEN_0"), std::env::var_os("OCTET_HOME"))
        {
            if let Some(folder) = std::path::Path::new(&home).parent() {
                let _ = std::fs::write(folder.join("codex-header-seen.txt"), value);
            }
        }
        try_servers("codex", own_servers(args));
        open_state(args);
        let mut state = State {
            thread: String::new(),
            resumed: false,
            rollout: None,
            writer: None,
            approval_policy: "untrusted".into(),
            read_only: false,
            tools: tool_server(args),
            turns: 0,
            requests: 9000,
            hooks,
            pending_instructions: None,
        };
        while let Ok(message) = input.recv() {
            let Some(method) = message["method"].as_str() else {
                // A reply to a question of its own that it no longer waits for.
                if message.get("result").is_some() || message.get("error").is_some() {
                    record(json!({ "who": "codex-late-reply", "message": message }));
                }
                continue;
            };
            let id = message["id"].clone();
            let params = &message["params"];
            match method {
                "initialize" => respond(&id, json!({ "userAgent": "octet-fake-agent" })),
                "initialized" => {}
                "model/list" => {
                    let mut models = vec![
                        json!({ "id": "gpt-fake-sol", "displayName": "GPT Fake Sol", "description": "Fake flagship",
                          "isDefault": true, "hidden": false, "defaultReasoningEffort": "medium",
                          "supportedReasoningEfforts": [{ "reasoningEffort": "low" }, { "reasoningEffort": "medium" },
                                                        { "reasoningEffort": "high" }],
                          "additionalSpeedTiers": ["fast"] }),
                        json!({ "id": "gpt-fake-luna", "displayName": "GPT Fake Luna", "description": "Fake small",
                          "isDefault": false, "hidden": false, "defaultReasoningEffort": "low",
                          "supportedReasoningEfforts": [{ "reasoningEffort": "low" }] }),
                    ];
                    // A model whose name says it is a small one (see `one_shot`).
                    if octet_home().is_some_and(|home| home.join("fake-codex-mini").is_file()) {
                        models.push(json!({ "id": "gpt-fake-mini", "displayName": "GPT Fake Mini",
                          "description": "Fake smallest", "isDefault": false, "hidden": false,
                          "defaultReasoningEffort": "low", "supportedReasoningEfforts": [{ "reasoningEffort": "low" }] }));
                    }
                    respond(&id, json!({ "data": models, "nextCursor": null }));
                }
                "account/read" => {
                    let account = if signed_in("CODEX_HOME") {
                        json!({ "type": "chatgpt", "email": login_email("CODEX_HOME"), "planType": "plus" })
                    } else {
                        Value::Null
                    };
                    respond(&id, json!({ "account": account, "requiresOpenaiAuth": true }));
                }
                // Asked with no conversation open (Octet's check of an
                // account's limits): written down with the process number
                // and when, and answered as a file `fake-codex-usage` in
                // the account's folder says (`silent`: never; `error`:
                // refused; anything else, or none: as below).
                "account/rateLimits/read" if state.thread.is_empty() => {
                    record(json!({ "who": "codex-limits", "pid": std::process::id(), "at_ms": now_ms() }));
                    match usage_cue().as_deref() {
                        Some("silent") => {}
                        Some("error") => emit(&json!({ "id": id, "error": { "code": -32600,
                            "message": "rate limits are not available for this account" } })),
                        _ => respond(&id, limits()),
                    }
                }
                "account/rateLimits/read" => respond(&id, limits()),
                "thread/start" | "thread/resume" => {
                    if !std::mem::replace(&mut recorded, true) {
                        record(start.clone());
                    }
                    state.resumed = method == "thread/resume";
                    state.pending_instructions = if state.resumed {
                        None
                    } else {
                        params["developerInstructions"]
                            .as_str()
                            .map(str::trim)
                            .filter(|text| !text.is_empty())
                            .map(str::to_string)
                    };
                    let resume = params["threadId"].as_str().filter(|_| state.resumed);
                    match open_thread(&mut state, resume, &params["cwd"]) {
                        Ok(thread) => {
                            record(json!({ "who": "codex", "opened": method, "thread": thread,
                                           "codex_home": codex_home() }));
                            state.thread = thread;
                        }
                        Err(message) => {
                            record(json!({ "who": "codex", "refused": method, "threadId": resume,
                                           "message": message }));
                            emit(&json!({ "id": id, "error": { "code": -32600, "message": message } }));
                            continue;
                        }
                    }
                    if let Some(policy) = params["approvalPolicy"].as_str() {
                        state.approval_policy = policy.to_string();
                    }
                    state.read_only = params["sandbox"] == "read-only";
                    respond(&id, json!({ "thread": { "id": state.thread } }));
                }
                "turn/start" => {
                    record(json!({ "who": "codex", "method": method, "params": params,
                                   "codex_home": codex_home(), "thread": state.thread }));
                    let text = params["input"][0]["text"].as_str().unwrap_or_default();
                    write_rollout(&state, "user_message", text);
                    state.turns += 1;
                    let turn = format!("turn-{}", state.turns);
                    respond(&id, json!({ "turn": { "id": turn, "status": "inProgress" } }));
                    notify("turn/started", json!({ "threadId": state.thread, "turn": { "id": turn } }));
                    let prompt = params["input"][0]["text"].as_str().unwrap_or_default().to_string();
                    let model = params["model"].as_str().unwrap_or("default").to_string();
                    let effort = params["effort"].as_str().unwrap_or("none").to_string();
                    let fast = params["serviceTier"] == "priority";
                    if let Some(code) = run_turn(&mut state, &input, &turn, &prompt, &model, &effort, fast) {
                        return code;
                    }
                }
                "thread/compact/start" => {
                    record(json!({ "who": "codex", "method": method, "params": params,
                                   "codex_home": codex_home(), "thread": state.thread }));
                    state.turns += 1;
                    let turn = format!("turn-{}", state.turns);
                    let item_id = format!("compact-{}", state.turns);
                    respond(&id, json!({}));
                    notify("turn/started", json!({ "threadId": state.thread, "turn": { "id": turn } }));
                    notify("item/started", json!({ "item": { "id": item_id, "type": "contextCompaction" } }));
                    notify(
                        "item/completed",
                        json!({ "item": { "id": item_id, "type": "contextCompaction" } }),
                    );
                    notify(
                        "thread/tokenUsage/updated",
                        json!({
                            "tokenUsage": {
                                "total": { "inputTokens": 12000, "outputTokens": 400 },
                                "last": { "totalTokens": 8000 },
                                "modelContextWindow": 200000
                            }
                        }),
                    );
                    notify(
                        "turn/completed",
                        json!({ "threadId": state.thread, "turn": { "id": turn, "status": "completed" } }),
                    );
                }
                _ if !id.is_null() => {
                    emit(
                        &json!({ "id": id, "error": { "code": -32601, "message": format!("unknown method {method}") } }),
                    );
                }
                _ => {}
            }
        }
        finish_on_exit("codex", "CODEX_HOME");
        0
    }

    /// `[browser:…]` cues: call each of Octet's browser tools in turn, the
    /// way Codex does: it asks first whether a tool of a tool server may be
    /// used (`mcpServer/elicitation/request`), and goes on only on "accept".
    /// `None`: Octet went away.
    fn browse(state: &mut State, input: &Receiver<Value>, turn: &str, prompt: &str) -> Option<String> {
        let Some(server) = state.tools.clone() else { return Some("No tool server here.".into()) };
        let mut session = match ToolSession::start(&server) {
            Ok(session) => session,
            Err(problem) => return Some(problem),
        };
        let mut told = Vec::new();
        for (n, (tool, arguments)) in browser_cues(prompt).iter().enumerate() {
            state.requests += 1;
            let request = state.requests;
            emit(&json!({ "id": request, "method": "mcpServer/elicitation/request",
                          "params": { "serverName": "octet", "threadId": state.thread, "turnId": turn,
                                      "message": format!("Allow octet to run {tool}?") } }));
            let accepted = loop {
                let message = input.recv().ok()?;
                if message["id"] == request && message.get("method").is_none() {
                    break message["result"]["action"] == "accept";
                }
            };
            let id = format!("mcp-{n}");
            notify(
                "item/started",
                json!({ "item": { "type": "mcpToolCall", "id": id, "server": "octet",
                                                     "tool": tool, "arguments": arguments, "status": "inProgress" } }),
            );
            let (text, failed) = match accepted {
                true => session.call(tool, arguments),
                false => ("Codex asked, and was refused.".to_string(), true),
            };
            let status = if failed { "failed" } else { "completed" };
            let mut item = json!({ "type": "mcpToolCall", "id": id, "server": "octet", "tool": tool,
                                   "arguments": arguments, "status": status });
            match failed {
                true => item["error"] = json!({ "message": text }),
                false => item["result"] = json!({ "content": [{ "type": "text", "text": text }] }),
            }
            notify("item/completed", json!({ "item": item }));
            told.push(browser_said(tool, &text, failed));
        }
        Some(told.join("\n\n"))
    }

    /// The questions of a `[codex-ask <json>]` cue.
    fn codex_ask_cue(prompt: &str) -> Option<Value> {
        let start = prompt.find("[codex-ask ")? + "[codex-ask ".len();
        serde_json::Deserializer::from_str(prompt[start..].trim_start()).into_iter::<Value>().next()?.ok()
    }

    /// Codex's own questions with choices, as the real one asks them in
    /// its plan mode (`item/tool/requestUserInput`; no item is announced
    /// for the call), then what it was answered, said back. A stop while it
    /// waits ends the turn as interrupted, as `[slow]`'s does; the request
    /// is then resolved by Codex itself (`serverRequest/resolved`).
    fn ask_own_questions(
        state: &mut State,
        input: &Receiver<Value>,
        turn: &str,
        questions: Value,
    ) -> Option<i32> {
        state.requests += 1;
        let request = state.requests;
        emit(&json!({ "id": request, "method": "item/tool/requestUserInput",
                      "params": { "threadId": state.thread, "turnId": turn, "itemId": "call_ask_1",
                                  "questions": questions, "isBlocking": true, "autoResolutionMs": null } }));
        loop {
            let Ok(message) = input.recv() else { return Some(0) };
            if message["id"] == request && message.get("method").is_none() {
                record(
                    json!({ "who": "codex-asked", "result": message["result"], "error": message["error"] }),
                );
                let said = match message["error"].is_null() {
                    true => message["result"].to_string(),
                    false => format!("an error: {}", message["error"]),
                };
                notify("serverRequest/resolved", json!({ "threadId": state.thread, "requestId": request }));
                say(state, turn, &format!("Codex was answered: {said}"));
                return None;
            }
            if message["method"] == "turn/interrupt" {
                respond(&message["id"], json!({}));
                record(json!({ "who": "codex-asked", "stopped": true }));
                notify("serverRequest/resolved", json!({ "threadId": state.thread, "requestId": request }));
                finish(state, turn, "interrupted", Value::Null);
                return None;
            }
        }
    }

    fn finish(state: &State, turn: &str, status: &str, error: Value) {
        notify(
            "thread/tokenUsage/updated",
            json!({ "threadId": state.thread, "turnId": turn,
                    "tokenUsage": { "total": { "inputTokens": 900, "outputTokens": 30, "totalTokens": 930 },
                                    "last": { "totalTokens": 930 }, "modelContextWindow": 100000 } }),
        );
        let mut body = json!({ "id": turn, "status": status });
        if !error.is_null() {
            body["error"] = error;
        }
        notify("turn/completed", json!({ "threadId": state.thread, "turn": body }));
    }

    fn say(state: &State, turn: &str, text: &str) {
        notify(
            "item/agentMessage/delta",
            json!({ "delta": text, "itemId": "m", "threadId": state.thread, "turnId": turn }),
        );
        notify(
            "item/completed",
            json!({ "item": { "type": "agentMessage", "id": "m", "text": text },
                                         "threadId": state.thread, "turnId": turn }),
        );
        finish(state, turn, "completed", Value::Null);
    }

    fn run_turn(
        state: &mut State,
        input: &Receiver<Value>,
        turn: &str,
        prompt: &str,
        model: &str,
        effort: &str,
        fast: bool,
    ) -> Option<i32> {
        let dev_instructions = state.pending_instructions.take();
        let (instructions, full) = standing(prompt);
        let instructions = instructions.or(dev_instructions.as_deref());
        let prompt = newest_message(full);
        let effort_text = if fast { format!("{effort}+fast") } else { effort.to_string() };
        if limited("CODEX_HOME") {
            limit(state, turn);
        } else if let Some((cue, at)) = failing("CODEX_HOME") {
            fail(state, turn, &cue, at);
        } else if full.contains(CARRY_ON) {
            say(state, turn, &format!("Took over: {full}"));
        } else if let Some(questions) = codex_ask_cue(prompt) {
            return ask_own_questions(state, input, turn, questions);
        } else if let Some(reply) = instructions_reply(prompt, instructions) {
            say(state, turn, &reply);
        } else if let Some(reply) = special_reply(
            prompt,
            &state.thread,
            state.resumed,
            model,
            &effort_text,
            "CODEX_HOME",
            state.read_only,
        ) {
            say(state, turn, &reply);
        } else if !browser_cues(prompt).is_empty() {
            match browse(state, input, turn, prompt) {
                Some(answer) => say(state, turn, &answer),
                None => return Some(0),
            }
        } else if let Some(answer) = tool_reply(prompt, state.tools.as_ref()) {
            say(state, turn, &answer);
        } else if prompt.contains("[auth]") || !signed_in("CODEX_HOME") {
            finish(
                state,
                turn,
                "failed",
                json!({ "message": "401 Unauthorized", "codexErrorInfo": "unauthorized" }),
            );
        } else if prompt.contains("[limit]") {
            limit(state, turn);
        } else if prompt.contains("[crash]") {
            eprintln!("fake agent: simulated crash");
            return Some(3);
        } else if let Some(command) = hooks::run_cue(prompt) {
            // The hooks come before the command is started (or asked about).
            match hooks::codex_pre_tool_use(&state.hooks, &command, &state.approval_policy) {
                Ok(()) => {
                    record(json!({ "who": "codex", "ran": command }));
                    notify(
                        "item/started",
                        json!({ "item": { "type": "commandExecution", "id": "cmd-run", "command": command,
                                          "cwd": ".", "status": "inProgress" } }),
                    );
                    notify(
                        "item/completed",
                        json!({ "item": { "type": "commandExecution", "id": "cmd-run", "command": command,
                                          "aggregatedOutput": "done\n", "exitCode": 0, "status": "completed" } }),
                    );
                    say(state, turn, &format!("Ran: {command}"));
                }
                Err(reason) => say(state, turn, &format!("Not run: {reason}")),
            }
        } else if prompt.contains("[tool]") {
            notify(
                "item/started",
                json!({ "item": { "type": "commandExecution", "id": "cmd-1", "command": "echo hi",
                                                    "cwd": ".", "status": "inProgress" } }),
            );
            let mut allowed = true;
            if state.approval_policy != "never" {
                state.requests += 1;
                let request = state.requests;
                emit(&json!({ "id": request, "method": "item/commandExecution/requestApproval",
                              "params": { "itemId": "cmd-1", "command": "echo hi", "cwd": ".",
                                          "threadId": state.thread, "turnId": turn } }));
                loop {
                    let Ok(message) = input.recv() else { return Some(0) };
                    if message["id"] == request && message.get("method").is_none() {
                        allowed = matches!(
                            message["result"]["decision"].as_str(),
                            Some("accept" | "acceptForSession")
                        );
                        break;
                    }
                }
            }
            let item = if allowed {
                json!({ "type": "commandExecution", "id": "cmd-1", "command": "echo hi", "aggregatedOutput": "hi\n",
                        "exitCode": 0, "status": "completed" })
            } else {
                json!({ "type": "commandExecution", "id": "cmd-1", "command": "echo hi", "aggregatedOutput": "",
                        "exitCode": null, "status": "declined" })
            };
            notify("item/completed", json!({ "item": item }));
            say(state, turn, if allowed { "The command printed hi." } else { "I did not run the command." });
        } else if prompt.contains("[slow]") {
            let mut text = String::new();
            for step in 1..=20 {
                let piece = format!("step {step} ");
                notify("item/agentMessage/delta", json!({ "delta": piece }));
                text.push_str(&piece);
                match input.recv_timeout(Duration::from_millis(150)) {
                    Ok(message) => match message["method"].as_str() {
                        Some("turn/interrupt") => {
                            respond(&message["id"], json!({}));
                            notify(
                                "item/completed",
                                json!({ "item": { "type": "agentMessage", "id": "m", "text": text } }),
                            );
                            finish(state, turn, "interrupted", Value::Null);
                            return None;
                        }
                        Some("turn/steer") => {
                            record(
                                json!({ "who": "codex", "method": "turn/steer", "params": message["params"] }),
                            );
                            respond(&message["id"], json!({ "turnId": turn }));
                            let piece = format!(
                                "[steered: {}] ",
                                message["params"]["input"][0]["text"].as_str().unwrap_or_default()
                            );
                            notify("item/agentMessage/delta", json!({ "delta": piece }));
                            text.push_str(&piece);
                        }
                        _ => {}
                    },
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return Some(0),
                }
                hold_half_way(step);
                if step == 10 && limited("CODEX_HOME") {
                    // The account ran out in the middle of the work.
                    notify(
                        "item/completed",
                        json!({ "item": { "type": "agentMessage", "id": "m", "text": text.trim_end() } }),
                    );
                    limit(state, turn);
                    return None;
                }
            }
            notify(
                "item/completed",
                json!({ "item": { "type": "agentMessage", "id": "m", "text": text.trim_end() } }),
            );
            finish(state, turn, "completed", Value::Null);
        } else {
            say(state, turn, &format!("You said: {full}"));
        }
        None
    }
}

mod agy {
    use super::*;

    /// Stands in for the folder Antigravity keeps its sign-in in, so tests
    /// can sign it in and out and run it out of usage.
    pub const HOME: &str = "OCTET_FAKE_AGY_HOME";

    const QUOTA: &str = "Quota exceeded for this model. Your quota resets in 3h.";

    /// `agy models`, as 1.5.17 prints it: one variant per line, its id and
    /// name with a tab between (`gemini-fake-pro-high\tGemini Fake Pro
    /// (High)`), and "Fetching available models..." on its error output.
    /// Not signed in, it says so (in words Cloudroom reads) and fails.
    /// Written down (`models` in `agy-record.jsonl`), for it is how Octet
    /// asks whether someone is signed in.
    ///
    /// Cue files in Octet's home play a signed-in `agy` whose list does not
    /// tell, as on a cold start: `fake-agy-models-slow` (how many seconds it
    /// waits first), `fake-agy-models-fail` (it fails with words that are
    /// not about signing in), `fake-agy-models-empty` (it succeeds and lists
    /// nothing) and `fake-agy-models-noisy` (it lists them, and says on its
    /// error output that it renewed a sign-in that had run out).
    pub fn models() -> i32 {
        note(json!({ "models": signed_in(HOME) }));
        let slow = octet_home()
            .and_then(|home| std::fs::read_to_string(home.join("fake-agy-models-slow")).ok())
            .and_then(|text| text.trim().parse::<u64>().ok());
        if let Some(secs) = slow {
            std::thread::sleep(Duration::from_secs(secs));
        }
        eprintln!("Fetching available models...");
        if signed_in(HOME) && status_cue("fake-agy-models-fail") {
            eprintln!("Error: could not fetch the models: context deadline exceeded (fake)");
            return 1;
        }
        if signed_in(HOME) && status_cue("fake-agy-models-empty") {
            return 0;
        }
        if signed_in(HOME) && status_cue("fake-agy-models-noisy") {
            eprintln!("Unauthenticated: the stored access token had run out, so it was renewed (fake).");
        }
        if !signed_in(HOME) {
            eprintln!("Error: not logged in. Please sign in by running agy (fake).");
            return 1;
        }
        for (id, name) in crate::acp::agy_variants() {
            println!("{id}\t{name}");
        }
        0
    }

    /// `agy -p <prompt>` sends the prompt to a model as a real turn (even
    /// `/usage`, which 1.5.17 does not run as a command). Octet never does
    /// it: written down (`print` in `agy-record.jsonl`) for the tests to see
    /// that, and refused.
    pub fn print(args: &[String]) -> i32 {
        note(json!({ "print": args }));
        eprintln!("octet-fake-agent: agy -p {:?} is a turn, which Octet must not start", args.get(1));
        2
    }

    /// `agy usage --help`: prints `--json` unless `fake-agy-no-usage-cmd` or
    /// `fake-agy-no-settings` is present in Octet's home.
    pub fn usage_help() -> i32 {
        if status_cue("fake-agy-no-usage-cmd") || status_cue("fake-agy-no-settings") {
            eprintln!("Error: unexpected argument \"usage\".");
            return 2;
        }
        record(json!({ "who": "agy-usage-help", "pid": std::process::id(), "at_ms": now_ms() }));
        println!("Usage: agy usage [OPTIONS]");
        println!("  --json  Output usage as JSON");
        0
    }

    /// `agy usage --json` (agy 1.5.22+): records `{"agy_usage": true}` and
    /// responds according to cue file `fake-agy-usage` in Octet's home:
    /// missing / `good`, `signed-out`, `old`, or `fail`.
    pub fn usage(args: &[String]) -> i32 {
        record(json!({
            "who": "agy-usage",
            "agy_usage": true,
            "pid": std::process::id(),
            "at_ms": now_ms(),
            "args": args,
        }));
        let how = octet_home()
            .and_then(|home| std::fs::read_to_string(home.join("fake-agy-usage")).ok())
            .map(|text| text.trim().to_string())
            .unwrap_or_default();
        match how.as_str() {
            "signed-out" => {
                eprintln!("Error: Please sign in to view account usage.");
                1
            }
            "old" => {
                eprintln!("Error: unexpected argument \"usage\".");
                1
            }
            "fail" => {
                eprintln!("Error: network error");
                1
            }
            _ => {
                let now = now_ms() / 1000;
                let bucket = |id: &str, name: &str, window: &str, left: f64, after: u64| {
                    json!({
                        "id": id,
                        "name": name,
                        "window": window,
                        "remaining_fraction": left,
                        "reset_time": if after == 0 { rfc3339(0) } else { rfc3339(now + after) },
                    })
                };
                let payload = json!({
                    "status": "SUCCESS",
                    "command": {
                        "name": "usage",
                        "data": {
                            "groups": [
                                {
                                    "name": "Gemini Models",
                                    "buckets": [
                                        bucket("gemini-5h", "Five Hour Limit Remaining", "5h", 0.75, 3 * 3600),
                                        bucket("gemini-weekly", "Weekly Limit Remaining", "weekly", 0.9, 5 * 86_400),
                                    ]
                                },
                                {
                                    "name": "Claude and GPT models",
                                    "buckets": [
                                        bucket("3p-5h", "Five Hour Limit Remaining", "5h", 1.0, 0),
                                        bucket("3p-weekly", "Weekly Limit Remaining", "weekly", 0.5, 3 * 86_400),
                                    ]
                                }
                            ]
                        }
                    }
                });
                println!("{payload}");
                0
            }
        }
    }

    /// `agy --help`: its general help, as 1.5.17 prints it (shortened), with
    /// `--settings` ("for this session only, never saved") among its flags;
    /// under the cue `fake-agy-no-settings`, as an older `agy` without it.
    /// Written to the record as `agy-help`.
    pub fn general_help() -> i32 {
        record(json!({ "who": "agy-help", "pid": std::process::id(), "at_ms": now_ms() }));
        println!("Usage of agy:");
        println!("  --add-dir      Add a directory to the workspace (repeatable) (default [])");
        println!("  --model        Model for the current CLI session");
        if !status_cue("fake-agy-no-settings") {
            println!(
                "  --settings     Settings for this session only, never saved: a JSON object of settings.json \
                 keys, inline or as a file path"
            );
        }
        0
    }

    /// A cue file in Octet's home, and what it says.
    fn status_cue(name: &str) -> bool {
        octet_home().is_some_and(|home| home.join(name).is_file())
    }

    /// Interactive Antigravity started with `--settings` naming a status
    /// line, as Octet's check of its limits starts it (behind a
    /// pseudo-terminal). Like 1.5.17 it shows its question whether to trust
    /// the folder, answers nothing typed, and runs the status line's command
    /// (with `cmd /c` on Windows, `sh -c` elsewhere) every 300 ms, handing it
    /// a JSON text: first without `quota` (while it starts), then with the
    /// four buckets, `3p-5h` not started (`1970-01-01T00:00:00Z`). It runs
    /// until it is ended, with a helper of its own (`__agy-helper`) that
    /// lives as long, and writes its start to the record as `agy-status`
    /// (with `pid`, `at_ms` and `args`). A file `fake-agy-status` in Octet's
    /// home changes it: `none` runs no status line, `asks` waits for an
    /// answer to its question first (none ever comes), `hangs` shows nothing
    /// and does nothing.
    pub fn status_line(args: &[String]) -> i32 {
        record(json!({ "who": "agy-status", "pid": std::process::id(), "at_ms": now_ms(), "args": args }));
        if let Ok(me) = std::env::current_exe() {
            let mut helper = Command::new(me);
            helper.arg("__agy-helper").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            // With a console of its own: closing the pseudo-terminal does not
            // end it, only ending the whole tree does.
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                helper.creation_flags(0x0800_0000);
            }
            let _ = helper.spawn();
        }
        let how = octet_home()
            .and_then(|home| std::fs::read_to_string(home.join("fake-agy-status")).ok())
            .map(|text| text.trim().to_string())
            .unwrap_or_default();
        fn forever() -> ! {
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        }
        if how == "hangs" {
            forever();
        }
        let cwd = std::env::current_dir().map(|dir| dir.display().to_string()).unwrap_or_default();
        println!("Accessing workspace:\n\n{cwd}\n\nDo you trust the contents of this project?\n");
        println!("> Yes, I trust this folder\n  No, exit");
        let _ = std::io::stdout().flush();
        match how.as_str() {
            "none" => forever(),
            "asks" => {
                // Nothing else happens until a person answers.
                let mut answer = String::new();
                let _ = std::io::stdin().read_line(&mut answer);
                forever();
            }
            _ => {}
        }
        let settings = arg_value(args, "--settings").unwrap_or_default();
        let settings: Value = if settings.trim_start().starts_with('{') {
            serde_json::from_str(&settings).unwrap_or(Value::Null)
        } else {
            std::fs::read_to_string(&settings)
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or(Value::Null)
        };
        let Some(command) = settings["statusLine"]["command"].as_str().map(str::to_string) else {
            forever();
        };
        let mut runs = 0u32;
        loop {
            let status = if how == "empty-first" && runs == 0 {
                json!({
                    "agent_state": "initializing",
                    "email": sign_in_email(),
                    "quota": {}
                })
            } else {
                status_text(&cwd, runs > 0)
            };
            let mut shell = if cfg!(windows) {
                let mut shell = Command::new("cmd");
                shell.arg("/c").arg(&command);
                shell
            } else {
                let mut shell = Command::new("sh");
                shell.arg("-c").arg(&command);
                shell
            };
            shell.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
            if let Ok(mut child) = shell.spawn() {
                if let Some(mut input) = child.stdin.take() {
                    let _ = input.write_all(status.to_string().as_bytes());
                }
                let _ = child.wait();
            }
            runs += 1;
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    /// The JSON text a status line is handed, as 1.5.17 hands it.
    fn status_text(cwd: &str, ready: bool) -> Value {
        let now = now_ms() / 1000;
        let mut status = json!({
            "agent_state": "initializing",
            "conversation_id": new_session_id(),
            "session_id": new_session_id(),
            "cwd": cwd,
            "email": sign_in_email(),
            "plan_tier": "Google AI Fake Pro",
            "product": "antigravity",
            "transcript_path": format!("{cwd}/fake-transcript.jsonl"),
            "version": "1.5.17",
        });
        if ready {
            let bucket = |left: f64, after: u64| {
                json!({ "remaining_fraction": left, "reset_in_seconds": after,
                        "reset_time": if after == 0 { rfc3339(0) } else { rfc3339(now + after) } })
            };
            status["quota"] = json!({
                "gemini-5h": bucket(0.75, 3 * 3600),
                "gemini-weekly": bucket(0.9, 5 * 86_400),
                "3p-5h": bucket(1.0, 0),
                "3p-weekly": bucket(0.5, 3 * 86_400),
            });
        }
        status
    }

    /// A time in seconds since 1970 as `2026-12-02T20:21:56Z`.
    fn rfc3339(secs: u64) -> String {
        let days = (secs / 86_400) as i64;
        let rest = secs % 86_400;
        // Howard Hinnant's days-to-civil.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
    }

    /// The helper an interactive Antigravity keeps beside it: written to
    /// the record (`agy-helper`, with `pid`) and asleep for a minute.
    pub fn helper() -> i32 {
        record(json!({ "who": "agy-helper", "pid": std::process::id(), "at_ms": now_ms() }));
        std::thread::sleep(Duration::from_secs(60));
        0
    }

    struct Run {
        conversation: String,
        resumed: bool,
        model: String,
        effort: String,
        /// Whether it may run commands without asking (it cannot ask).
        may_run: bool,
        read_only: bool,
        step: u64,
        turns: u64,
    }

    impl Run {
        fn step(&mut self, kind: &str, state: &str, extra: Value) {
            let mut body = json!({ "conversation_id": self.conversation, "step_index": self.step,
                                   "state": state, "step_type": kind });
            if let (Some(body), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
                body.extend(extra.clone());
            }
            emit(&json!({ "event": "step_update", "step_update": body }));
            if state == "DONE" {
                self.step += 1;
            }
        }

        fn result(&mut self, status: &str, response: &str, error: Option<&str>) {
            self.turns += 1;
            let mut body = json!({ "conversation_id": self.conversation, "status": status, "response": response,
                                   "duration_seconds": 0.2, "num_turns": self.turns,
                                   "usage": { "input_tokens": 800 * self.turns, "output_tokens": 25 * self.turns,
                                              "thinking_tokens": 0, "cache_read_tokens": 0,
                                              "total_tokens": 825 * self.turns } });
            if let Some(error) = error {
                body["error"] = json!(error);
            }
            emit(&json!({ "event": "result", "result": body }));
        }

        fn say(&mut self, text: &str) {
            let middle = text.len() / 2;
            let split = (0..=middle).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
            self.step("agent_response", "ACTIVE", json!({ "text_delta": &text[..split] }));
            self.step("agent_response", "DONE", json!({ "text_delta": &text[split..] }));
            self.result("SUCCESS", text, None);
        }
    }

    /// Write down what the old way was started with and sent, one JSON
    /// object per line, in `agy-record.jsonl` in its home (`args`, then each
    /// `message`), for tests to look at.
    fn note(entry: Value) {
        let Some(home) = std::env::var_os(HOME) else { return };
        let home = std::path::PathBuf::from(home);
        let _ = std::fs::create_dir_all(&home);
        if let Ok(mut file) =
            std::fs::OpenOptions::new().create(true).append(true).open(home.join("agy-record.jsonl"))
        {
            // One write for the whole line so concurrent runs do not mix lines.
            let _ = file.write_all(format!("{entry}\n").as_bytes());
        }
    }

    pub fn serve(args: &[String]) -> i32 {
        note(json!({ "args": args }));
        let input = stdin_lines();
        let resume = arg_value(args, "--conversation");
        let mode = arg_value(args, "--mode");
        let skip = args.iter().any(|a| a == "--dangerously-skip-permissions");
        let mut run = Run {
            conversation: resume.clone().unwrap_or_else(new_session_id),
            resumed: resume.is_some(),
            model: arg_value(args, "--model").unwrap_or_else(|| "default".into()),
            effort: arg_value(args, "--effort").unwrap_or_else(|| "none".into()),
            may_run: skip || mode.as_deref() == Some("auto"),
            read_only: !skip && mode.is_none(),
            step: 0,
            turns: 0,
        };
        let mut announced = false;
        while let Ok(message) = input.recv() {
            if message["event"] != "user" {
                // What the real CLI does with anything else: it ends.
                eprintln!("octet-fake-agent: unexpected input {message}");
                return 2;
            }
            if !announced {
                announced = true;
                emit(&json!({ "event": "init", "conversation_id": run.conversation,
                              "init": { "cwd": std::env::current_dir().unwrap_or_default(), "tools": ["run_command"],
                                        "permission_mode": mode.clone().unwrap_or_else(|| "request-review".into()),
                                        "model": run.model } }));
            }
            let prompt = message["message"]["content"].as_str().unwrap_or_default().to_string();
            note(json!({ "message": prompt }));
            run.step("user_input", "DONE", json!({}));
            if let Some(code) = turn(&mut run, &prompt) {
                return code;
            }
        }
        0
    }

    /// Runs one turn. Returns an exit code when the process should end.
    fn turn(run: &mut Run, prompt: &str) -> Option<i32> {
        let (instructions, full) = standing(prompt);
        let prompt = newest_message(full);
        if limited(HOME) {
            run.result("ERROR", "", Some(QUOTA));
        } else if full.contains(CARRY_ON) {
            run.say(&format!("Took over: {full}"));
        } else if let Some(reply) = instructions_reply(prompt, instructions) {
            run.say(&reply);
        } else if let Some(reply) = special_reply(
            prompt,
            &run.conversation,
            run.resumed,
            &run.model,
            &run.effort,
            HOME,
            run.read_only,
        ) {
            run.say(&reply);
        } else if let Some(reply) = tool_reply(prompt, None) {
            // The Antigravity CLI cannot be told about Octet's tool server.
            run.say(&reply);
        } else if prompt.contains("[auth]") || !signed_in(HOME) {
            eprintln!("Error: authentication required. Run agy to sign in.");
            return Some(1);
        } else if prompt.contains("[limit]") {
            run.result("ERROR", "", Some(QUOTA));
        } else if prompt.contains("[crash]") {
            run.step("agent_response", "ACTIVE", json!({ "text_delta": "about to fail" }));
            eprintln!("fake agent: simulated crash");
            return Some(3);
        } else if prompt.contains("[tool]") {
            let call = json!({ "tool_name": "run_command",
                               "tool_info": { "name": "run_command", "parameters": { "CommandLine": "echo hi" } } });
            run.step("tool", "ACTIVE", call.clone());
            let mut done = call;
            if run.may_run {
                done["tool_info"]["output"] = json!("hi\n");
                run.step("tool", "DONE", done);
                run.say("The command printed hi.");
            } else {
                // Headless mode has nobody to ask: the CLI skips it.
                eprintln!("run_command needs approval, which headless mode cannot ask for; skipped.");
                done["tool_info"]["error"] =
                    json!({ "type": "PERMISSION_DENIED", "message": "This action needs approval." });
                run.step("tool", "DONE", done);
                run.say("I did not run the command.");
            }
        } else if prompt.contains("[slow]") {
            let mut text = String::new();
            for step in 1..=20 {
                // The CLI's pieces join into the answer as they are.
                let piece = if step == 1 { "step 1".to_string() } else { format!(" step {step}") };
                run.step("agent_response", "ACTIVE", json!({ "text_delta": piece }));
                text.push_str(&piece);
                std::thread::sleep(Duration::from_millis(150));
                hold_half_way(step);
                if step == 10 && limited(HOME) {
                    // The account ran out in the middle of the work.
                    run.step("agent_response", "DONE", json!({}));
                    run.result("ERROR", text.trim_end(), Some(QUOTA));
                    return None;
                }
            }
            run.step("agent_response", "DONE", json!({}));
            run.result("SUCCESS", text.trim_end(), None);
        } else {
            run.say(&format!("You said: {full}"));
        }
        None
    }
}
