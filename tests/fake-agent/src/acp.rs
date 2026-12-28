//! A stand-in for the programs that speak the Agent Client Protocol (ACP):
//! Cursor, OpenCode, GitHub Copilot, Kimi Code, Grok and Antigravity
//! (`agy acp`).
//!
//! It is started the way Octet's adapter starts each of them (`acp`,
//! `--acp --stdio`, `agent stdio`) and speaks version 1 of the protocol:
//! JSON-RPC 2.0, one object per line, on its standard input and output.
//! The usual markers in a prompt choose what it does; these mean something
//! of their own here:
//!
//! | Marker        | Behaviour                                              |
//! |---------------|--------------------------------------------------------|
//! | `[write:f=t]` | asks for permission, then writes the file: a tool call |
//! |               | of kind `edit` whose result is a diff                  |
//! | `[tool]`, `[run]` | asks for permission, then "runs" `echo hi`: a tool |
//! |               | call of kind `execute`                                 |
//! | `[run:<c>]`   | the same with the command `<c>`                        |
//! | `[limit]`     | answers the prompt with a JSON-RPC error               |
//! | `[stop:<r>]`  | ends the turn with the stop reason `<r>`               |
//! | `[think]`     | thinks aloud before answering                          |
//! | `[command:<c>]` | Antigravity's `run_command`: the command only in     |
//! |               | `rawInput.CommandLine`, titled with the bare command   |
//! | `[own:<t>]`   | asks about Octet's tool `<t>` as `Run mcp_octet_<t>`   |
//! | `[own-mcp:<t>]` | the same as `MCP Tool <t>` (server and tool in input) |
//! | `[quota]`     | answers with Antigravity's "Individual quota reached"  |
//! | `[slow]`      | streams for a few seconds; Antigravity takes a second  |
//! |               | prompt meanwhile and ends the first at once            |
//! | `[agy-ask]`   | asks its own questions as Antigravity's `ask_question` |
//! |               | does: a form (`elicitation/create`) with a choice `q1`, |
//! |               | several choices `q2`, each with an "Other" `qN_other`; |
//! |               | says what it was answered (`The form was answered: …`) |
//! | `[foreign-form]` | the same with a form of named fields (a token)      |
//! | `[url-form]`  | the same with a page to open (`mode: "url"`)           |
//! | `[agy-choose]` | asks as Antigravity asks some of its own questions: |
//! |               | a permission request (tool call `interaction_…`) whose |
//! |               | options "1" Verified / "2" Needs review are the        |
//! |               | answers; says the outcome it got (`The question was    |
//! |               | answered: …`) and records it as `chosen`               |
//!
//! Its "computer" is a folder: `KIMI_CODE_HOME` when Octet set one (the
//! one variable of these programs that moves a login), else
//! `OCTET_FAKE_ACP_HOME`, else `fake-acp` in Octet's home. In it:
//!
//! - `fake-login.json`: the sign-in. Without it every session is refused
//!   as "authentication required".
//! - `fake-limited`: the account has run out of usage.
//! - `switches`: words that change what the program is like (also read from
//!   the environment variable `OCTET_FAKE_ACP`):
//!   `auth` (never signed in), `load` (offers `session/load`), `replay`
//!   (replays the conversation on `session/load`), `resume` (offers
//!   `session/resume`), `old` (old-style `models`/`modes` instead of
//!   `configOptions`), `newer` (speaks protocol version 2), `handshake`
//!   (a session is refused until `authenticate` was called with the
//!   advertised method, the way a program picks up the login its own
//!   sign-in command stored), `terminalauth` (the only way to sign in it
//!   advertises needs a terminal), `image` (takes pictures in a message),
//!   `mcphttp` (can reach tool servers on the web).
//! - `sessions/`: what each session was told, so a later run can continue it.
//! - `acp-record.jsonl`: every message received, one JSON object per line
//!   (`method` and `params`, or `response` and `result`/`error`, with the
//!   name of the `run` that got it), for tests
//!   to look at.
//!
//! Started as Antigravity (`acp` with `AGY_CLI_DISABLE_AUTO_UPDATE` set,
//! which Octet sets for Antigravity alone) it plays `agy acp` of 1.5.13:
//! its "computer" is the old fake Antigravity's (`OCTET_FAKE_AGY_HOME`,
//! `fake-agy` in Octet's home), it answers `initialize` the way the real
//! one did (sessions it can resume, load and close, pictures, its four
//! ways of signing in, no `mcpCapabilities`), offers its models the way
//! 1.5.17 does (`AGY_FAMILIES`: families `gemini-fake-pro`,
//! `gemini-fake-flash`, `gemini-fake-orchestrator` in the `model` setting,
//! the family's levels in `thought_level`, variants such as
//! `gemini-fake-pro-high` in `availableModels` and in `agy models`), refuses
//! a level or a model it does not have with 1.5.17's words, counts its
//! thoughts inside its output tokens, names a finished edit's file as
//! `/C:/…` (on Windows) with no old text for a new file, and refuses a
//! session when not signed in the real way: code -32603, "No browser is
//! available here…". Its start is written to the record first (`start`: its
//! arguments, the update variable, its temporary folder and which of the
//! variables Octet must take away it still had), and it unpacks a file
//! into its temporary folder, as the real one unpacks itself there.
//! Files in Octet's home change it: `fake-agy-no-acp` makes it an `agy`
//! without the ACP mode (`acp --help` prints the general help), and
//! `fake-agy-acp-broken` makes its ACP mode fail before the handshake, and
//! `fake-agy-session-fails` makes it refuse every session, signed in, with
//! an error that is not about signing in.
//! Started as `agy acp --login` it is Antigravity's own sign-in of 1.5.17
//! (see `login`). Asked to `authenticate` with its Google way it signs in
//! without a code, the browser opened by itself (see `agy_authenticate`
//! for its cues: `fake-agy-auth-page`, `fake-agy-auth-refuse`,
//! `fake-agy-auth-unknown`, `fake-agy-auth-no-browser`); the cue
//! `fake-agy-no-google-method` leaves that way out of its handshake.
//!
//! A file `fake-acp-slow-start` in Octet's home holds how many seconds
//! every one of these programs waits before it answers `initialize`, a file
//! `fake-acp-slow-session` how many before it answers `session/new`,
//! `session/resume` or `session/load`. Its `acp --help` lists
//! `--disable-telemetry` as 1.5.17's does, unless the cue
//! `fake-agy-no-telemetry-flag` is there.
//!
//! As 1.5.17 it offers `_meta.antigravity.systemPrompt.append` and `tier` in
//! its handshake, keeps the text a session was opened with as its system
//! prompt (`[instructions]` says it on the session's first turn) and names
//! the account's plan ("Google AI Fake Pro") in every session's answer; the
//! cue `fake-agy-no-system-prompt` leaves all of that out, and
//! `fake-agy-version-1-4` makes it say it is 1.4.9 (no second prompt while
//! it works).

use super::*;

use std::path::PathBuf;

/// Whether it was started as Antigravity: Octet sets this for it alone.
pub fn antigravity() -> bool {
    std::env::var_os("AGY_CLI_DISABLE_AUTO_UPDATE").is_some()
}

/// The variables Octet takes away from Antigravity (its row's
/// `env_remove`), whatever their letter case.
const AGY_REMOVED: [&str; 13] = [
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GOOGLE_CLOUD_PROJECT",
    "GOOGLE_CLOUD_LOCATION",
    "GOOGLE_CLOUD_QUOTA_PROJECT",
    "GOOGLE_GENAI_USE_VERTEXAI",
    "GCLOUD_PROJECT",
    "CLOUDSDK_CORE_PROJECT",
    "AGY_ACP_CCPA_PROJECT",
    "AGY_ACP_ENABLE_OAUTH",
    "AGY_ACP_FORCE_FILE_STORAGE",
    "ANTIGRAVITY_HARNESS_PATH",
];

/// A cue file in Octet's home.
fn cue(name: &str) -> bool {
    octet_home().is_some_and(|home| home.join(name).is_file())
}

/// `acp --help`. As `agy` of 1.5.17 answers (its flags, `--disable-telemetry`
/// among them), or, under the cue `fake-agy-no-acp`, as an `agy` without
/// that mode does: its general help, and success all the same. The cue
/// `fake-agy-no-telemetry-flag` leaves that flag out, as an older one would.
pub fn help() -> i32 {
    if cue("fake-agy-no-acp") {
        println!("Usage of agy:\n  --add-dir   Add a directory to the workspace (fake)\n  --model     The model to use");
    } else {
        println!(
            "Usage: agy acp [flags]\n\nStart the Agent Client Protocol (ACP) stdio server (fake)\n\nFlags:"
        );
        println!("  --dangerously-skip-permissions    Auto-approve all tool permission requests");
        if !cue("fake-agy-no-telemetry-flag") {
            println!("  --disable-telemetry               If true, disable telemetry");
            println!("  --disable_telemetry               If true, disable telemetry");
        }
        println!("  --login                           Log in with Google interactively, then exit");
    }
    0
}

/// The folder that stands in for the computer the program is signed in on.
pub fn home() -> PathBuf {
    if antigravity() {
        if let Some(dir) = std::env::var_os(crate::agy::HOME).filter(|dir| !dir.is_empty()) {
            return PathBuf::from(dir);
        }
    }
    for name in ["KIMI_CODE_HOME", "OCTET_FAKE_ACP_HOME"] {
        if let Some(dir) = std::env::var_os(name).filter(|dir| !dir.is_empty()) {
            return PathBuf::from(dir);
        }
    }
    let octet = std::env::var_os("OCTET_HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    octet.join("fake-acp")
}

/// The vendor's sign-in command (`agent login`, `opencode auth login`, …).
pub fn sign_in() -> i32 {
    let home = home();
    let _ = std::fs::create_dir_all(&home);
    println!("Opening your browser to sign in… (fake)");
    match std::fs::write(home.join("fake-login.json"), r#"{"email":"fake@example.com"}"#) {
        Ok(()) => {
            println!("Signed in as fake@example.com");
            0
        }
        Err(_) => 1,
    }
}

fn switched(word: &str) -> bool {
    let file = std::fs::read_to_string(home().join("switches")).unwrap_or_default();
    let env = std::env::var("OCTET_FAKE_ACP").unwrap_or_default();
    format!("{file} {env}").split(|c: char| c.is_whitespace() || c == ',').any(|found| found == word)
}

fn signed_in() -> bool {
    !switched("auth") && home().join("fake-login.json").is_file()
}

fn limited() -> bool {
    home().join("fake-limited").is_file()
}

fn record(entry: &Value) {
    // Which run of the program got it: several may write here at once.
    let mut entry = entry.clone();
    static RUN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    entry["run"] = json!(RUN.get_or_init(new_session_id));
    let home = home();
    let _ = std::fs::create_dir_all(&home);
    if let Ok(mut file) =
        std::fs::OpenOptions::new().create(true).append(true).open(home.join("acp-record.jsonl"))
    {
        // One write for the whole line: several runs write here at once
        // (e.g. a catalog probe beside a thread) and must not mix their lines.
        let _ = file.write_all(format!("{entry}\n").as_bytes());
    }
}

fn send(mut message: Value) {
    message["jsonrpc"] = json!("2.0");
    emit(&message);
}

fn respond(id: &Value, result: Value) {
    send(json!({ "id": id, "result": result }));
}

fn fail(id: &Value, code: i64, message: &str) {
    send(json!({ "id": id, "error": { "code": code, "message": message } }));
}

/// The way of signing in the fake advertises.
const AUTH_METHOD: &str = "fake_login";

const MODELS: [(&str, &str, &str); 3] = [
    ("fake-auto", "Fake Auto", "Fake flagship"),
    ("fake-fast", "Fake Fast", "Fake small"),
    ("fake-deep", "Fake Deep", "Fake thinker"),
];
/// Antigravity's models, as 1.5.17 has them: families, each with the
/// thinking levels of its variants in the order `agy models` prints them
/// (none for an orchestrator). Its `model` setting holds the families,
/// `thought_level` the levels of the family chosen, `availableModels`
/// and `agy models` the variants (`gemini-fake-pro-high`).
const AGY_FAMILIES: [(&str, &str, &[&str]); 3] = [
    ("gemini-fake-pro", "Gemini Fake Pro", &["high", "xhigh", "medium", "low"]),
    ("gemini-fake-flash", "Gemini Fake Flash", &["medium", "high", "low"]),
    ("gemini-fake-orchestrator", "Orchestrator (Fake)", &[]),
];

/// The levels a family has, from low to xhigh.
fn agy_levels(family: &str) -> Vec<&'static str> {
    let listed =
        AGY_FAMILIES.iter().find(|(id, ..)| *id == family).map(|(_, _, levels)| *levels).unwrap_or(&[]);
    ["low", "medium", "high", "xhigh"].into_iter().filter(|level| listed.contains(level)).collect()
}

/// Antigravity's variants, `(id, name)`, as `agy models` and
/// `availableModels` list them: `gemini-fake-pro-high` "Gemini Fake Pro (High)".
pub fn agy_variants() -> Vec<(String, String)> {
    let said = |level: &str| match level {
        "xhigh" => "XHigh".to_string(),
        other => format!("{}{}", other[..1].to_uppercase(), &other[1..]),
    };
    AGY_FAMILIES
        .iter()
        .flat_map(|(family, name, levels)| {
            if levels.is_empty() {
                vec![(family.to_string(), name.to_string())]
            } else {
                levels
                    .iter()
                    .map(|level| (format!("{family}-{level}"), format!("{name} ({})", said(level))))
                    .collect()
            }
        })
        .collect()
}

/// A variant id as its family and level, when it is one of Antigravity's.
fn agy_variant(id: &str) -> Option<(&'static str, &'static str)> {
    let (family, level) = id.rsplit_once('-')?;
    let family = AGY_FAMILIES.iter().map(|(id, ..)| *id).find(|known| *known == family)?;
    let level = agy_levels(family).into_iter().find(|known| *known == level)?;
    Some((family, level))
}

type Model = (&'static str, &'static str, &'static str);

fn models() -> &'static [Model] {
    &MODELS
}

const EFFORTS: [&str; 3] = ["low", "medium", "high"];
const MODES: [(&str, &str); 3] = [("agent", "Agent"), ("ask", "Ask"), ("plan", "Plan")];

struct Session {
    id: String,
    resumed: bool,
    cwd: PathBuf,
    tools: Option<ToolServer>,
    model: String,
    effort: String,
    mode: String,
    /// What was said so far: (the user's message, the answer).
    turns: Vec<(String, String)>,
    /// What Antigravity was told to add to its system prompt when the
    /// session was opened (`_meta.antigravity.systemPrompt.append`), until
    /// the first turn has had them (`[instructions]` says them).
    system: Option<String>,
    /// The id of the `session/prompt` the turn answers: a second one sent
    /// while it works takes it over (Antigravity).
    prompt_id: Value,
}

impl Session {
    fn file(id: &str) -> PathBuf {
        home().join("sessions").join(format!("{id}.json"))
    }

    fn save(&self) {
        let file = Self::file(&self.id);
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, json!({ "turns": self.turns }).to_string());
    }

    /// What an earlier run of this session was told, if there was one.
    fn stored(id: &str) -> Option<Vec<(String, String)>> {
        let stored: Value = serde_json::from_str(&std::fs::read_to_string(Self::file(id)).ok()?).ok()?;
        Some(
            stored["turns"]
                .as_array()?
                .iter()
                .map(|turn| {
                    (
                        turn[0].as_str().unwrap_or_default().to_string(),
                        turn[1].as_str().unwrap_or_default().to_string(),
                    )
                })
                .collect(),
        )
    }

    fn open(id: String, resumed: bool, turns: Vec<(String, String)>, params: &Value) -> Self {
        let octet =
            params["mcpServers"].as_array().into_iter().flatten().find(|server| server["name"] == "octet");
        let tools = octet.and_then(|server| {
            let args = server["args"].as_array()?.iter().filter_map(|arg| arg.as_str().map(str::to_string));
            Some((server["command"].as_str()?.to_string(), args.collect()))
        });
        // The user's own tool servers that are programs: started and asked
        // for their tools, as a real program would.
        let own = params["mcpServers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|server| server["name"] != "octet")
            .filter_map(|server| {
                let args = server["args"].as_array().into_iter().flatten();
                let args = args.filter_map(|arg| arg.as_str().map(str::to_string)).collect();
                Some((server["name"].as_str()?.to_string(), server["command"].as_str()?.to_string(), args))
            })
            .collect();
        crate::try_servers("acp", own);
        Self {
            id,
            resumed,
            cwd: PathBuf::from(params["cwd"].as_str().unwrap_or(".")),
            tools,
            // Antigravity starts on its first family at "high", as 1.5.17 does.
            model: if antigravity() { AGY_FAMILIES[0].0.into() } else { models()[0].0.into() },
            effort: if antigravity() { "high".into() } else { "medium".into() },
            mode: MODES[0].0.into(),
            turns,
            system: params["_meta"]["antigravity"]["systemPrompt"]["append"]
                .as_str()
                .filter(|_| antigravity())
                .map(str::to_string),
            prompt_id: Value::Null,
        }
    }

    /// Antigravity's settings, as 1.5.17 answers `session/new` and every
    /// change: families in `model`, the family's levels in `thought_level`
    /// (left out for a family without), the variants in `models`.
    fn agy_settings(&self) -> Value {
        let families: Vec<Value> =
            AGY_FAMILIES.iter().map(|(id, name, _)| json!({ "value": id, "name": name })).collect();
        let level_name = |level: &str| match level {
            "xhigh" => "Extra".to_string(),
            other => format!("{}{}", other[..1].to_uppercase(), &other[1..]),
        };
        let levels = agy_levels(&self.model);
        let modes: Vec<Value> = MODES.iter().map(|(id, name)| json!({ "value": id, "name": name })).collect();
        let mut options =
            vec![json!({ "id": "model", "name": "Model", "category": "model", "type": "select",
                                       "currentValue": self.model, "options": families })];
        if !levels.is_empty() {
            let levels: Vec<Value> =
                levels.iter().map(|level| json!({ "value": level, "name": level_name(level) })).collect();
            options
                .push(json!({ "id": "thought_level", "name": "Thinking Level", "category": "thought_level",
                                 "type": "select", "currentValue": self.effort, "options": levels }));
        }
        options.push(json!({ "id": "mode", "name": "Mode", "category": "mode", "type": "select",
                             "currentValue": self.mode, "options": modes }));
        let variants: Vec<Value> =
            agy_variants().into_iter().map(|(id, name)| json!({ "modelId": id, "name": name })).collect();
        let current = if agy_levels(&self.model).is_empty() {
            self.model.clone()
        } else {
            format!("{}-{}", self.model, self.effort)
        };
        json!({ "configOptions": options, "models": { "currentModelId": current, "availableModels": variants } })
    }

    /// A change of one of Antigravity's settings, refused as 1.5.17 refuses
    /// it. A variant (`gemini-fake-pro-low`) given as the model sets its
    /// family and level, as 1.5.17 took `gemini-4-hydrogen-medium`.
    fn agy_set(&mut self, id: &str, value: &str) -> Result<(), String> {
        match id {
            "model" => {
                let (family, level) = match agy_variant(value) {
                    Some((family, level)) => (family, Some(level)),
                    None => match AGY_FAMILIES.iter().find(|(family, ..)| *family == value) {
                        Some((family, ..)) => (*family, None),
                        None => return Err(format!("Unknown model ID: {value}")),
                    },
                };
                let levels = agy_levels(family);
                self.model = family.to_string();
                self.effort = match level {
                    Some(level) => level.to_string(),
                    // Its level is kept where the family has it.
                    None if levels.contains(&self.effort.as_str()) => self.effort.clone(),
                    None => levels
                        .iter()
                        .rev()
                        .find(|level| **level == "high")
                        .or(levels.last())
                        .unwrap_or(&"none")
                        .to_string(),
                };
                Ok(())
            }
            "thought_level" => {
                if !agy_levels(&self.model).contains(&value) {
                    let name = AGY_FAMILIES
                        .iter()
                        .find(|(id, ..)| *id == self.model)
                        .map_or("", |(_, name, _)| *name);
                    return Err(format!("Thinking level \"{value}\" is not offered for model \"{name}\""));
                }
                self.effort = value.to_string();
                Ok(())
            }
            "mode" if MODES.iter().any(|(mode, _)| *mode == value) => {
                self.mode = value.to_string();
                Ok(())
            }
            _ => Err(format!("Invalid value: {value}")),
        }
    }

    /// The session's settings, in the current or in the older shape.
    fn settings(&self) -> Value {
        if antigravity() {
            return self.agy_settings();
        }
        if switched("old") {
            let models: Vec<Value> = models()
                .iter()
                .map(|(id, name, about)| json!({ "modelId": id, "name": name, "description": about }))
                .collect();
            let modes: Vec<Value> = MODES
                .iter()
                .filter(|(id, _)| *id != "ask")
                .map(|(id, name)| json!({ "id": id, "name": name }))
                .collect();
            return json!({
                "models": { "currentModelId": self.model, "availableModels": models },
                "modes": { "currentModeId": self.mode, "availableModes": modes }
            });
        }
        let model = |index: usize| {
            let (id, name, about) = models()[index];
            json!({ "value": id, "name": name, "description": about })
        };
        // Grouped, the way a program with many models lists them.
        let options = json!([ { "group": "everyday", "name": "Everyday", "options": [model(0), model(1)] },
                              { "group": "hard", "name": "Hard problems", "options": [model(2)] } ]);
        let efforts: Vec<Value> =
            EFFORTS.iter().map(|level| json!({ "value": level, "name": level })).collect();
        let modes: Vec<Value> = MODES.iter().map(|(id, name)| json!({ "value": id, "name": name })).collect();
        json!({ "configOptions": [
            { "id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": self.model,
              "options": options },
            { "id": "thinking", "name": "Thinking", "category": "thought_level", "type": "select",
              "currentValue": self.effort, "options": efforts },
            { "id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": self.mode,
              "options": modes },
            { "id": "sounds", "name": "Sounds", "type": "boolean", "currentValue": false }
        ] })
    }

    fn update(&self, update: Value) {
        send(json!({ "method": "session/update", "params": { "sessionId": self.id, "update": update } }));
    }

    fn chunk(&self, text: &str) {
        self.update(
            json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } }),
        );
    }
}

/// What Antigravity was started with, written down before anything else,
/// and its unpacking into its temporary folder.
fn agy_started(args: &[String]) {
    let temp = std::env::var_os(if cfg!(windows) { "TEMP" } else { "TMPDIR" }).map(PathBuf::from);
    let mut present: Vec<String> = std::env::vars_os()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .filter(|name| AGY_REMOVED.iter().any(|removed| removed.eq_ignore_ascii_case(name)))
        .collect();
    present.sort();
    let unpacked = temp.as_ref().map(|temp| temp.join("fake-agy-unpacked"));
    let wrote = unpacked.as_ref().is_some_and(|folder| {
        std::fs::create_dir_all(folder).is_ok()
            && std::fs::write(folder.join("language_server.bin"), b"x").is_ok()
    });
    record(&json!({ "start": {
        "args": args,
        "update": std::env::var("AGY_CLI_DISABLE_AUTO_UPDATE").ok(),
        "temp": temp,
        "tmp": std::env::var_os("TMP").map(PathBuf::from),
        "unpacked": wrote,
        "present": present,
        "browser": std::env::var_os("BROWSER").is_some(),
        "ssh": std::env::var_os("SSH_CONNECTION").is_some(),
        "pid": std::process::id(),
    } }));
}

/// `agy acp --login`, as 1.5.17 does it: Google's sign-in page on standard
/// output, then the code that page ends with on standard input. Without
/// the cue `fake-sign-in` it signs in at once, as the other fakes do. With
/// it, it waits for one line: `good-code` (or an address that ends on it,
/// `…?code=good-code`) signs in, `refused` ends it as a refused sign-in,
/// anything else as a code it could not use, and closed input as nothing
/// entered (all three with exit code 1). The cue `fake-agy-login-elsewhere`
/// makes it name a page that is not Google's own. Its start is written to
/// the record as `start`, as `agy acp`'s is.
pub fn login(args: &[String]) -> i32 {
    agy_started(args);
    let home = home();
    let signed_in = || {
        let _ = std::fs::create_dir_all(&home);
        let login = json!({ "email": crate::sign_in_email() }).to_string();
        match std::fs::write(home.join("fake-login.json"), login) {
            Ok(()) => {
                println!("Logged in with Google (fake).");
                0
            }
            Err(_) => 1,
        }
    };
    if !crate::waits_for_a_person() {
        return signed_in();
    }
    let address = if cue("fake-agy-login-elsewhere") {
        "https://accounts.google.com.fake.example/o/oauth2/auth?state=fake-state"
    } else {
        "https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=fake\
         &redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&response_type=code&state=fake-state"
    };
    println!("Open this link in a browser to log in with Google:\n\n  {address}\n");
    println!("Then paste the authorization code, or the full URL of the page you land on, and press Enter:");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => {
            println!("\nlogin cancelled: no authorization code was entered");
            1
        }
        Ok(_) => {
            let code = line.trim();
            if code == "good-code" || code.ends_with("?code=good-code") {
                signed_in()
            } else if code == "refused" {
                println!("couldn't log in: oauth2: \"access_denied\" (fake)");
                1
            } else {
                println!("couldn't log in: token exchange failed: oauth2: \"invalid_grant\" \"Malformed auth code.\"");
                1
            }
        }
    }
}

/// What Antigravity says when nobody is signed in and it would have to
/// open a browser to sign in (as T3 Code saw it: code -32603).
const NO_BROWSER: &str = "No browser is available here to sign in with Google (fake).";

/// Its way of signing in with a Google account, which it lists first.
const AGY_GOOGLE: &str = "oauth-personal";

/// A start that takes its time: a file `fake-acp-slow-start` in Octet's
/// home holds how many seconds `initialize` waits before it is answered.
fn slow_start() {
    let secs = octet_home()
        .and_then(|home| std::fs::read_to_string(home.join("fake-acp-slow-start")).ok())
        .and_then(|text| text.trim().parse::<u64>().ok());
    if let Some(secs) = secs {
        std::thread::sleep(Duration::from_secs(secs));
    }
}

/// A session that takes its time: a file `fake-acp-slow-session` in Octet's
/// home holds how many seconds `session/new`, `session/resume` and
/// `session/load` wait before they are answered.
fn slow_session() {
    let secs = octet_home()
        .and_then(|home| std::fs::read_to_string(home.join("fake-acp-slow-session")).ok())
        .and_then(|text| text.trim().parse::<u64>().ok());
    if let Some(secs) = secs {
        std::thread::sleep(Duration::from_secs(secs));
    }
}

/// `authenticate` with Antigravity's Google way, as T3 Code describes agy
/// 1.5: it opens the browser itself and receives Google's answer on the
/// computer, and answers once somebody signed in. Without the cue
/// `fake-sign-in` it signs in at once. With it, it waits like the real one:
/// it starts a helper of its own (written to the record as `helper`, with
/// its `pid`, standing for its listener), and with the cue
/// `fake-agy-auth-page` prints the page it opened (a page that is not
/// Google's on its error output, then Google's on its standard output);
/// `fake-approve` signs in, `fake-agy-auth-refuse` makes it answer that no
/// browser is available here, and otherwise it never answers. The cues
/// `fake-agy-auth-unknown` (an older version: "method not found") and
/// `fake-agy-auth-no-browser` (no browser here) answer at once.
fn agy_authenticate(id: &Value, params: &Value) {
    if cue("fake-agy-auth-unknown") {
        return fail(id, -32601, "Method not found: authenticate");
    }
    if cue("fake-agy-auth-no-browser") {
        return fail(id, -32603, NO_BROWSER);
    }
    if params["methodId"] != AGY_GOOGLE {
        return fail(id, -32602, "This way of signing in is not set up here (fake).");
    }
    let signed_in = || {
        let home = home();
        let _ = std::fs::create_dir_all(&home);
        let login = json!({ "email": crate::sign_in_email() }).to_string();
        std::fs::write(home.join("fake-login.json"), login).is_ok()
    };
    if !crate::waits_for_a_person() {
        return if signed_in() {
            respond(id, json!({}))
        } else {
            fail(id, -32603, "could not sign in (fake)")
        };
    }
    // Its listener, which a sign-in that is given up must not leave behind.
    let helper = std::env::current_exe().ok().and_then(|me| {
        Command::new(me)
            .arg("__agy-listen")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
    });
    if let Some(helper) = &helper {
        record(&json!({ "helper": { "pid": helper.id() } }));
    }
    if cue("fake-agy-auth-page") {
        eprintln!(
            "Open the following link to authenticate the ACP server: \
             https://accounts.google.com.fake.example/o/oauth2/v2/auth?state=fake-elsewhere"
        );
        println!(
            "Open the following link to authenticate the ACP server: \
             https://accounts.google.com/o/oauth2/v2/auth?client_id=fake&redirect_uri=http%3A%2F%2F127.0.0.1%3A50123%2F\
             &response_type=code&state=fake-loopback"
        );
        let _ = std::io::stdout().flush();
    }
    loop {
        if crate::approved() {
            let _ = signed_in();
            return respond(id, json!({}));
        }
        if octet_home().is_some_and(|home| std::fs::remove_file(home.join("fake-agy-auth-refuse")).is_ok()) {
            return fail(id, -32603, NO_BROWSER);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The helper `agy_authenticate` starts: it only waits (ten minutes at most).
pub fn listen() -> i32 {
    std::thread::sleep(Duration::from_secs(600));
    0
}

pub fn serve(args: &[String]) -> i32 {
    serve_with(args, None, stdin_lines())
}

pub fn serve_with(args: &[String], mut first: Option<Value>, input: Receiver<Value>) -> i32 {
    if antigravity() {
        agy_started(args);
        if cue("fake-agy-no-acp") {
            eprintln!("Error: unknown command \"acp\" for \"agy\" (fake)");
            return 2;
        }
        if cue("fake-agy-acp-broken") {
            eprintln!("Error: the ACP server could not start (fake)");
            return 1;
        }
    }
    let mut session: Option<Session> = None;
    let mut requests = 9000u64;
    // Whether `authenticate` was called (only asked for under `handshake`).
    let mut authenticated = false;
    while let Some(message) = first.take().or_else(|| input.recv().ok()) {
        let Some(method) = message["method"].as_str() else { continue };
        let id = message["id"].clone();
        let params = &message["params"];
        record(&json!({ "method": method, "params": params }));
        match method {
            // As `agy acp` of 1.5.13 answered (no `mcpCapabilities`).
            "initialize" if antigravity() => {
                slow_start();
                // An older one without the Google way over ACP.
                let methods = if cue("fake-agy-no-google-method") {
                    json!([{ "id": "gemini-api-key", "name": "Gemini API key" }])
                } else {
                    json!([
                        { "id": AGY_GOOGLE, "name": "Log in with Google" },
                        { "id": "oauth-business", "name": "Log in with Gemini Enterprise" },
                        { "id": "gemini-api-key", "name": "Gemini API key" },
                        { "id": "agent-platform", "name": "Gemini Enterprise Agent Platform" }
                    ])
                };
                let sessions =
                    json!({ "resume": {}, "close": {}, "load": {}, "list": {}, "additionalDirectories": {} });
                let mut capabilities = json!({
                    "loadSession": true,
                    "promptCapabilities": { "image": true, "audio": false, "embeddedContext": true },
                    "sessionCapabilities": sessions,
                    "auth": { "logout": {} }
                });
                // What 1.5.17 adds: its plan in a session's answer, and
                // words of the client's own in its system prompt.
                if !cue("fake-agy-no-system-prompt") {
                    capabilities["_meta"] =
                        json!({ "antigravity": { "tier": true, "systemPrompt": { "append": true } } });
                }
                let version = if cue("fake-agy-version-1-4") { "1.4.9" } else { "1.5.13" };
                respond(
                    &id,
                    json!({
                        "protocolVersion": 1,
                        "agentCapabilities": capabilities,
                        "agentInfo": { "name": "Antigravity ACP Server (fake)", "version": version },
                        "authMethods": methods
                    }),
                );
            }
            // Its Google sign-in opens the browser itself (see `agy_authenticate`).
            "authenticate" if antigravity() => agy_authenticate(&id, params),
            "initialize" => {
                slow_start();
                let mut sessions = json!({ "close": {} });
                if switched("resume") {
                    sessions["resume"] = json!({});
                }
                respond(
                    &id,
                    json!({
                        "protocolVersion": if switched("newer") { 2 } else { 1 },
                        "agentCapabilities": {
                            "loadSession": switched("load"),
                            "promptCapabilities": { "image": switched("image"), "audio": false, "embeddedContext": false },
                            "mcpCapabilities": { "http": switched("mcphttp"), "sse": false },
                            "sessionCapabilities": sessions
                        },
                        "agentInfo": { "name": "octet-fake-agent", "title": "Fake Agent", "version": "1.0" },
                        "authMethods": if switched("terminalauth") {
                            json!([{ "id": "fake_terminal", "name": "Sign in (fake)", "type": "terminal" }])
                        } else {
                            json!([{ "id": "fake_env", "name": "Key (fake)", "type": "env_var" },
                                   { "id": AUTH_METHOD, "name": "Sign in (fake)" }])
                        }
                    }),
                );
            }
            "authenticate" => {
                // It uses the login its own sign-in command stored.
                if params["methodId"] == AUTH_METHOD && signed_in() && !switched("terminalauth") {
                    authenticated = true;
                    respond(&id, json!({}));
                } else {
                    fail(&id, -32000, "Authentication required");
                }
            }
            "session/new" | "session/load" | "session/resume" => {
                slow_session();
                let offered = match method {
                    _ if antigravity() => true,
                    "session/load" => switched("load"),
                    "session/resume" => switched("resume"),
                    _ => true,
                };
                if !offered {
                    fail(&id, -32601, &format!("Method not found: {method}"));
                    continue;
                }
                if antigravity() && !signed_in() {
                    fail(&id, -32603, NO_BROWSER);
                    continue;
                }
                // Signed in, and failing for another reason.
                if antigravity() && cue("fake-agy-session-fails") {
                    fail(&id, -32603, "Internal error: the model service is busy (fake)");
                    continue;
                }
                if !signed_in() || (switched("handshake") && !authenticated) {
                    fail(&id, -32000, "Authentication required");
                    continue;
                }
                let opened = if method == "session/new" {
                    Session::open(new_session_id(), false, Vec::new(), params)
                } else {
                    let wanted = params["sessionId"].as_str().unwrap_or_default();
                    let Some(turns) = Session::stored(wanted) else {
                        fail(&id, -32002, &format!("Session not found: {wanted}"));
                        continue;
                    };
                    Session::open(wanted.to_string(), true, turns, params)
                };
                if method == "session/load" && switched("replay") {
                    // The whole conversation comes back before the answer.
                    for (asked, answered) in &opened.turns {
                        opened.update(json!({ "sessionUpdate": "user_message_chunk",
                                              "content": { "type": "text", "text": asked } }));
                        opened.chunk(answered);
                    }
                }
                opened.save();
                let mut answer = opened.settings();
                if method == "session/new" {
                    answer["sessionId"] = json!(opened.id);
                }
                // The account's plan, as 1.5.17 names it with every session.
                if antigravity() && !cue("fake-agy-no-system-prompt") {
                    answer["_meta"] = json!({ "antigravity": { "tier": { "name": "Google AI Fake Pro",
                        "id": "g1-fake-tier", "upgradeUri": "https://example.invalid/upgrade" } } });
                }
                respond(&id, answer);
                session = Some(opened);
            }
            "session/set_config_option" if antigravity() => {
                let Some(session) = session.as_mut() else {
                    fail(&id, -32602, "no session");
                    continue;
                };
                let value = params["value"].as_str().unwrap_or_default();
                match session.agy_set(params["configId"].as_str().unwrap_or_default(), value) {
                    Ok(()) => {
                        // The whole list, and the same as a notice (as 1.5.17 does).
                        let settings = session.settings();
                        respond(&id, json!({ "configOptions": settings["configOptions"] }));
                        session.update(json!({ "sessionUpdate": "config_option_update",
                                               "configOptions": settings["configOptions"] }));
                    }
                    Err(said) => fail(&id, -32602, &said),
                }
            }
            "session/set_model" if antigravity() => {
                let Some(session) = session.as_mut() else {
                    fail(&id, -32602, "no session");
                    continue;
                };
                // A variant is taken (1.5.17 answered `{}`).
                match session.agy_set("model", params["modelId"].as_str().unwrap_or_default()) {
                    Ok(()) => respond(&id, json!({})),
                    Err(said) => fail(&id, -32602, &said),
                }
            }
            "session/set_config_option" => {
                let Some(session) = session.as_mut() else {
                    fail(&id, -32602, "no session");
                    continue;
                };
                let value = params["value"].as_str().unwrap_or_default().to_string();
                let known = match params["configId"].as_str() {
                    Some("model") => models().iter().any(|(model, ..)| *model == value),
                    Some("thinking") => EFFORTS.contains(&value.as_str()),
                    Some("mode") => MODES.iter().any(|(mode, _)| *mode == value),
                    _ => false,
                };
                if !known {
                    fail(&id, -32602, &format!("Invalid value: {value}"));
                    continue;
                }
                match params["configId"].as_str() {
                    Some("model") => session.model = value,
                    Some("thinking") => session.effort = value,
                    _ => session.mode = value,
                }
                respond(&id, session.settings());
            }
            "session/set_model" | "session/set_mode" => {
                let Some(session) = session.as_mut() else {
                    fail(&id, -32602, "no session");
                    continue;
                };
                if method == "session/set_model" {
                    session.model = params["modelId"].as_str().unwrap_or_default().to_string();
                    // The older way has no effort levels.
                    session.effort = "none".into();
                } else {
                    session.mode = params["modeId"].as_str().unwrap_or_default().to_string();
                }
                respond(&id, json!({}));
            }
            "session/prompt" => {
                let Some(session) = session.as_mut() else {
                    fail(&id, -32602, "no session");
                    continue;
                };
                let prompt = params["prompt"][0]["text"].as_str().unwrap_or_default().to_string();
                session.prompt_id = id.clone();
                let id = &session.prompt_id.clone();
                match turn(session, &input, &mut requests, &prompt) {
                    // A second prompt took the turn over: it answers now.
                    Turn::Said(answer, stop) if session.prompt_id != *id => {
                        session.turns.push((prompt, answer));
                        session.save();
                        let usage = json!({ "inputTokens": 900, "outputTokens": 30, "cachedReadTokens": 0,
                                            "cachedWriteTokens": 0, "thoughtTokens": 12, "totalTokens": 930 });
                        respond(&session.prompt_id, json!({ "stopReason": stop, "usage": usage }));
                    }
                    Turn::Said(answer, stop) => {
                        session.turns.push((prompt, answer));
                        session.save();
                        session.update(json!({ "sessionUpdate": "usage_update", "used": 930, "size": 100000,
                                               "cost": { "amount": 0.002, "currency": "USD" } }));
                        // Antigravity counts its thoughts inside the output.
                        let usage = if antigravity() {
                            json!({ "inputTokens": 900, "outputTokens": 30, "cachedReadTokens": 0,
                                    "cachedWriteTokens": 0, "thoughtTokens": 12, "totalTokens": 930 })
                        } else {
                            json!({ "inputTokens": 900, "outputTokens": 30, "totalTokens": 930 })
                        };
                        respond(id, json!({ "stopReason": stop, "usage": usage }));
                    }
                    Turn::Failed(code, message) => fail(&session.prompt_id, code, &message),
                    Turn::Exit(code) => return code,
                }
            }
            "session/close" => {
                session = None;
                respond(&id, json!({}));
            }
            _ if !id.is_null() => fail(&id, -32601, &format!("Method not found: {method}")),
            // A notification that means nothing outside a turn (`session/cancel`).
            _ => {}
        }
    }
    0
}

enum Turn {
    /// The answer, and the reason the turn ended.
    Said(String, &'static str),
    /// The prompt is answered with an error.
    Failed(i64, String),
    Exit(i32),
}

const USAGE_LIMIT: &str = "You've hit your usage limit. It resets at 5pm.";
/// How Antigravity answers once the account's quota is used up.
const AGY_QUOTA: &str =
    "\u{26a0} Individual quota reached. Please upgrade your plan or wait. Resets in 24m24s.";

/// What the user said about a permission request.
enum Answer {
    Allowed,
    Refused,
    /// The turn was stopped while the question was open.
    Stopped,
    Gone,
}

/// Ask whether a tool may be used and wait for the answer.
fn ask_permission(session: &Session, input: &Receiver<Value>, requests: &mut u64, call: Value) -> Answer {
    *requests += 1;
    let request = *requests;
    send(json!({ "id": request, "method": "session/request_permission",
                 "params": { "sessionId": session.id, "toolCall": call, "options": [
                     { "optionId": "allow", "name": "Allow", "kind": "allow_once" },
                     { "optionId": "allow-always", "name": "Always allow", "kind": "allow_always" },
                     { "optionId": "reject", "name": "Reject", "kind": "reject_once" } ] } }));
    let mut stopped = false;
    loop {
        let Ok(message) = input.recv() else { return Answer::Gone };
        if message["method"] == "session/cancel" {
            record(&json!({ "method": "session/cancel", "params": message["params"] }));
            stopped = true;
            continue;
        }
        if message["id"] == request && message.get("method").is_none() {
            record(&json!({ "response": request, "result": message["result"], "error": message["error"] }));
            let outcome = &message["result"]["outcome"];
            let allowed = outcome["outcome"] == "selected"
                && outcome["optionId"].as_str().is_some_and(|option| option.starts_with("allow"));
            return match (stopped || outcome["outcome"] == "cancelled", allowed) {
                (true, _) => Answer::Stopped,
                (false, true) => Answer::Allowed,
                (false, false) => Answer::Refused,
            };
        }
    }
}

fn say(session: &Session, text: &str) -> Turn {
    let middle = text.len() / 2;
    let split = (0..=middle).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
    session.chunk(&text[..split]);
    session.chunk(&text[split..]);
    Turn::Said(text.to_string(), "end_turn")
}

fn turn(session: &mut Session, input: &Receiver<Value>, requests: &mut u64, prompt: &str) -> Turn {
    let (instructions, full) = standing(prompt);
    let prompt = newest_message(full);
    if limited() {
        return Turn::Failed(-32603, USAGE_LIMIT.into());
    }
    // Antigravity signed out while its session was open.
    if antigravity() && (!signed_in() || prompt.contains("[auth]")) {
        return Turn::Failed(-32603, NO_BROWSER.into());
    }
    if full.contains(CARRY_ON) {
        return say(session, &format!("Took over: {full}"));
    }
    // Antigravity's own: what it was told when the session was opened.
    let system = session.system.take();
    if let Some(reply) = instructions_reply(prompt, instructions.or(system.as_deref())) {
        return say(session, &reply);
    }
    // A job for a sub-agent comes first: the markers after it are the sub-agent's.
    if !prompt.contains("[delegate") {
        let writes = write_requests(prompt);
        if !writes.is_empty() {
            return write(session, input, requests, &writes);
        }
        if prompt.contains("[access]") {
            let looks_only = session.mode != "agent";
            return say(session, &format!("access={}", if looks_only { "read-only" } else { "normal" }));
        }
        if prompt.contains("[env]") {
            let profile = std::env::var("KIMI_CODE_HOME").unwrap_or_else(|_| "(default)".into());
            return say(session, &format!("profile={profile} leaked={:?}", leaked_env(false)));
        }
        if prompt.contains("[session]") {
            return say(session, &format!("session={} resumed={}", session.id, session.resumed));
        }
        if prompt.contains("[model]") {
            return say(session, &format!("model={} effort={}", session.model, session.effort));
        }
        if prompt.contains("[mode]") {
            return say(session, &format!("mode={}", session.mode));
        }
    }
    if prompt.contains("[agy-choose]") {
        return ask_choice(session, input, requests);
    }
    for (cue, form) in
        [("[agy-ask]", agy_form()), ("[foreign-form]", foreign_form()), ("[url-form]", url_form())]
    {
        if prompt.contains(cue) {
            return ask_form(session, input, requests, form);
        }
    }
    let cues = browser_cues(prompt);
    if !cues.is_empty() {
        return browse(session, input, requests, &cues);
    }
    if let Some(reply) = tool_reply(prompt, session.tools.as_ref()) {
        return say(session, &reply);
    }
    if prompt.contains("[auth]") {
        return Turn::Failed(-32000, "Authentication required".into());
    }
    if prompt.contains("[limit]") {
        return Turn::Failed(-32603, USAGE_LIMIT.into());
    }
    if prompt.contains("[quota]") {
        // As Antigravity says a reached limit: as its answer, and the turn
        // ends as any other.
        return say(session, AGY_QUOTA);
    }
    if let Some(command) = marker_value(prompt, "[command:") {
        return run_command(session, input, requests, &command);
    }
    if let Some(tool) = marker_value(prompt, "[own:") {
        return own_tool(session, input, requests, &tool, false);
    }
    if let Some(tool) = marker_value(prompt, "[own-mcp:") {
        return own_tool(session, input, requests, &tool, true);
    }
    if prompt.contains("[crash]") {
        session.chunk("about to fail");
        eprintln!("fake agent: simulated crash");
        return Turn::Exit(3);
    }
    if let Some(reason) = ["max_tokens", "max_turn_requests", "refusal"]
        .into_iter()
        .find(|reason| prompt.contains(&format!("[stop:{reason}]")))
    {
        session.chunk("This is as far as I got.");
        return Turn::Said("This is as far as I got.".into(), reason);
    }
    if prompt.contains("[think]") {
        for piece in ["Let me ", "think."] {
            session.update(json!({ "sessionUpdate": "agent_thought_chunk",
                                   "content": { "type": "text", "text": piece } }));
        }
        return say(session, &format!("You said: {full}"));
    }
    if let Some(command) = marker_value(prompt, "[run:") {
        return run(session, input, requests, &command);
    }
    if prompt.contains("[tool]") || prompt.contains("[run]") {
        return run(session, input, requests, "echo hi");
    }
    if prompt.contains("[slow]") {
        return slow(session, input);
    }
    say(session, &format!("You said: {full}"))
}

/// The form Antigravity's `ask_question` sends (as T3 Code's tests of it
/// have it, `AntigravityProtocol.test.ts`): each question a choice `qN`
/// with an "Other" text field `qN_other`, the question in the title.
fn agy_form() -> Value {
    let other = json!({ "type": "string", "title": "Other", "description": "Optional free-form answer" });
    json!({ "mode": "form", "message": "The agent has 2 questions.",
            "requestedSchema": { "type": "object", "properties": {
                "q1": { "type": "string", "title": "Which deploy target should we use?",
                        "oneOf": [{ "const": "1", "title": "staging" }, { "const": "2", "title": "production" }] },
                "q1_other": other,
                "q2": { "type": "array", "title": "Which verification stages should run automatically?",
                        "items": { "anyOf": [{ "const": "1", "title": "Type checking" },
                                             { "const": "2", "title": "Unit tests" },
                                             { "const": "3", "title": "Fuzzing" }] } },
                "q2_other": other
            } } })
}

/// A form of another shape: named fields, one of them a secret.
fn foreign_form() -> Value {
    json!({ "mode": "form", "message": "Sign in to the notes server.",
            "requestedSchema": { "type": "object", "required": ["token"], "properties": {
                "token": { "type": "string", "title": "API token" },
                "remember": { "type": "boolean", "title": "Remember it" } } } })
}

/// A page to open instead of a form.
fn url_form() -> Value {
    json!({ "mode": "url", "elicitationId": "fake-url-1", "url": "https://example.invalid/authorize",
            "message": "Open this page to sign in." })
}

/// Ask with `elicitation/create` and say what was answered. Written down
/// (`elicited`: the request's id, with its `result` or `error`). A stop
/// while it waits ends the turn as cancelled once the form is answered.
fn ask_form(session: &Session, input: &Receiver<Value>, requests: &mut u64, mut params: Value) -> Turn {
    *requests += 1;
    let request = *requests;
    params["sessionId"] = json!(session.id);
    send(json!({ "id": request, "method": "elicitation/create", "params": params }));
    let mut stopped = false;
    loop {
        let Ok(message) = input.recv() else { return Turn::Exit(0) };
        if message["method"] == "session/cancel" {
            record(&json!({ "method": "session/cancel", "params": message["params"] }));
            stopped = true;
            continue;
        }
        if message["id"] == request && message.get("method").is_none() {
            record(&json!({ "elicited": request, "result": message["result"], "error": message["error"] }));
            if stopped {
                return Turn::Said(String::new(), "cancelled");
            }
            let said = match message["error"].is_null() {
                true => message["result"].to_string(),
                false => format!("an error: {}", message["error"]),
            };
            return say(session, &format!("The form was answered: {said}"));
        }
    }
}

/// Ask a question the way Antigravity asks some of its own: a permission
/// request whose tool call's id starts with `interaction_` and whose options
/// are the answers (T3 Code's `questionRequest`,
/// `AntigravityProtocol.test.ts` 144-156), and say what was answered.
/// Written down (`chosen`: the request's id, with its `result` or `error`).
/// A stop while it waits ends the turn as cancelled once it is answered.
fn ask_choice(session: &Session, input: &Receiver<Value>, requests: &mut u64) -> Turn {
    *requests += 1;
    let request = *requests;
    send(json!({ "id": request, "method": "session/request_permission",
                 "params": { "sessionId": session.id,
                     "toolCall": { "toolCallId": "interaction_9960062f", "status": "pending",
                                   "title": "Which result label should be used for the verification?",
                                   "rawInput": {} },
                     "options": [ { "optionId": "1", "name": "Verified", "kind": "allow_once" },
                                  { "optionId": "2", "name": "Needs review", "kind": "allow_once" } ] } }));
    let mut stopped = false;
    loop {
        let Ok(message) = input.recv() else { return Turn::Exit(0) };
        if message["method"] == "session/cancel" {
            record(&json!({ "method": "session/cancel", "params": message["params"] }));
            stopped = true;
            continue;
        }
        if message["id"] == request && message.get("method").is_none() {
            record(&json!({ "chosen": request, "result": message["result"], "error": message["error"] }));
            if stopped {
                return Turn::Said(String::new(), "cancelled");
            }
            let said = match message["error"].is_null() {
                true => message["result"].to_string(),
                false => format!("an error: {}", message["error"]),
            };
            return say(session, &format!("The question was answered: {said}"));
        }
    }
}

/// `[run:<command>]` → the command.
fn marker_value(prompt: &str, marker: &str) -> Option<String> {
    let start = prompt.find(marker)? + marker.len();
    let end = start + prompt[start..].find(']')?;
    Some(prompt[start..end].trim().to_string())
}

/// `[browser:…]` cues: Octet's browser tools, each asked about first the
/// way these programs ask about any tool of a tool server (the call titled
/// `<tool> (octet MCP Server)`, of kind `other`), then called.
fn browse(session: &Session, input: &Receiver<Value>, requests: &mut u64, cues: &[(String, Value)]) -> Turn {
    let Some(server) = &session.tools else { return say(session, "No tool server here.") };
    let mut tools = match ToolSession::start(server) {
        Ok(tools) => tools,
        Err(problem) => return say(session, &problem),
    };
    let mut told = Vec::new();
    for (n, (tool, arguments)) in cues.iter().enumerate() {
        let id = format!("browser-{}", n + 1);
        let call = json!({ "toolCallId": id, "title": format!("{tool} (octet MCP Server)"), "kind": "other",
                           "rawInput": arguments });
        let (text, failed) = match ask_permission(session, input, requests, call.clone()) {
            Answer::Allowed => {
                let mut started = call;
                started["sessionUpdate"] = json!("tool_call");
                started["status"] = json!("in_progress");
                session.update(started);
                let (text, failed) = tools.call(tool, arguments);
                session.update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": id,
                                       "status": if failed { "failed" } else { "completed" },
                                       "content": [{ "type": "content", "content": { "type": "text", "text": text } }] }));
                (text, failed)
            }
            Answer::Refused => ("The program asked, and was refused.".to_string(), true),
            Answer::Stopped => return Turn::Said(String::new(), "cancelled"),
            Answer::Gone => return Turn::Exit(0),
        };
        told.push(browser_said(tool, &text, failed));
    }
    say(session, &told.join("\n\n"))
}

/// `[tool]` / `[run]`: a command, asked about first.
fn run(session: &Session, input: &Receiver<Value>, requests: &mut u64, command: &str) -> Turn {
    let call = json!({ "toolCallId": "run-1", "title": command, "kind": "execute",
                       "rawInput": { "command": command } });
    match ask_permission(session, input, requests, call.clone()) {
        Answer::Allowed => {
            let mut started = call;
            started["sessionUpdate"] = json!("tool_call");
            started["status"] = json!("in_progress");
            session.update(started);
            session.update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "run-1", "status": "completed",
                                   "content": [{ "type": "content", "content": { "type": "text", "text": "hi\n" } }] }));
            say(session, "The command printed hi.")
        }
        Answer::Refused => {
            // Never announced as a `tool_call`: the update is the first
            // anybody hears of it.
            session.update(
                json!({ "sessionUpdate": "tool_call_update", "toolCallId": "run-1", "status": "failed",
                                   "title": command, "kind": "execute", "rawInput": { "command": command },
                                   "rawOutput": "The user declined this action." }),
            );
            say(session, "I did not run the command.")
        }
        Answer::Stopped => Turn::Said(String::new(), "cancelled"),
        Answer::Gone => Turn::Exit(0),
    }
}

/// `[command:<c>]`: a command the way Antigravity 1.5.17 runs one: its tool
/// `run_command`, titled with the bare command, the command in
/// `rawInput.CommandLine` (never `command`).
fn run_command(session: &Session, input: &Receiver<Value>, requests: &mut u64, command: &str) -> Turn {
    let raw =
        json!({ "CommandLine": command, "WaitMsBeforeAsync": 5000, "toolSummary": "Run a command (fake)" });
    let call = json!({ "toolCallId": "command-1", "title": command, "kind": "execute", "name": "run_command",
                       "rawInput": raw, "args": raw });
    match ask_permission(session, input, requests, call.clone()) {
        Answer::Allowed => {
            let mut started = call;
            started["sessionUpdate"] = json!("tool_call");
            started["status"] = json!("in_progress");
            session.update(started);
            let output = format!("Command exited with code 0.\n\nCommand output:\n{command}\r\n");
            session.update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "command-1",
                                   "status": "completed", "rawOutput": { "output": output, "exit_code": 0 },
                                   "content": [{ "type": "content", "content": { "type": "text", "text": output } }] }));
            say(session, "The command ran.")
        }
        Answer::Refused => {
            session.update(
                json!({ "sessionUpdate": "tool_call_update", "toolCallId": "command-1", "status": "failed" }),
            );
            say(session, "I did not run the command.")
        }
        Answer::Stopped => Turn::Said(String::new(), "cancelled"),
        Answer::Gone => Turn::Exit(0),
    }
}

/// `[own:<tool>]`, `[own-mcp:<tool>]`: a tool of Octet's own tool server,
/// asked about the way Antigravity 1.5.17 asks about it (`Run
/// mcp_octet_<tool>`, of kind `other`, with only a summary as its input),
/// or the way its `call_mcp_tool` names one (`MCP Tool <tool>`, the server
/// and the tool in its input). It is not called: the answer says whether
/// it was allowed.
fn own_tool(
    session: &Session,
    input: &Receiver<Value>,
    requests: &mut u64,
    tool: &str,
    through_mcp: bool,
) -> Turn {
    let call = if through_mcp {
        json!({ "toolCallId": "own-1", "title": format!("MCP Tool {tool}"), "kind": "other", "name": "call_mcp_tool",
                "rawInput": { "ServerName": "octet", "ToolName": tool, "Arguments": {} } })
    } else {
        json!({ "toolCallId": "own-1", "title": format!("Run mcp_octet_{tool}"), "kind": "other",
                "name": format!("mcp_octet_{tool}"), "rawInput": { "toolSummary": "Use a tool (fake)" } })
    };
    match ask_permission(session, input, requests, call.clone()) {
        Answer::Allowed => {
            let mut started = call;
            started["sessionUpdate"] = json!("tool_call");
            started["status"] = json!("in_progress");
            session.update(started);
            session.update(
                json!({ "sessionUpdate": "tool_call_update", "toolCallId": "own-1", "status": "completed" }),
            );
            say(session, &format!("The tool {tool} was allowed."))
        }
        Answer::Refused => say(session, &format!("The tool {tool} was refused.")),
        Answer::Stopped => Turn::Said(String::new(), "cancelled"),
        Answer::Gone => Turn::Exit(0),
    }
}

/// `[write:<file>=<text>]`: file edits, each asked about first.
fn write(
    session: &Session,
    input: &Receiver<Value>,
    requests: &mut u64,
    writes: &[(String, String)],
) -> Turn {
    let mut told = Vec::new();
    for (index, (name, text)) in writes.iter().enumerate() {
        let tool = format!("write-{}", index + 1);
        let path = session.cwd.join(name);
        let call = json!({ "toolCallId": tool, "title": format!("Write {name}"), "kind": "edit",
                           "locations": [{ "path": path }], "rawInput": { "content": text } });
        match ask_permission(session, input, requests, call.clone()) {
            Answer::Allowed => {
                let mut started = call;
                started["sessionUpdate"] = json!("tool_call");
                started["status"] = json!("in_progress");
                session.update(started);
                let old = std::fs::read_to_string(&path).ok();
                if let Some(folder) = path.parent() {
                    let _ = std::fs::create_dir_all(folder);
                }
                let written = std::fs::write(&path, text);
                let status = if written.is_ok() { "completed" } else { "failed" };
                if antigravity() {
                    // As 1.5.17 ends an edit: the path as `/C:/…` in the
                    // title, the place and the change, and no old text at
                    // all for a new file.
                    let path = agy_path(&path);
                    let mut diff = json!({ "type": "diff", "path": path, "newText": text });
                    if let Some(old) = old {
                        diff["oldText"] = json!(old);
                    }
                    session.update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": tool, "status": status,
                                           "kind": "edit", "title": format!("File {path}"),
                                           "locations": [{ "path": path }], "rawOutput": {}, "content": [diff] }));
                } else {
                    session.update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": tool, "status": status,
                                           "content": [{ "type": "diff", "path": path, "oldText": old, "newText": text }] }));
                }
                told.push(match written {
                    Ok(()) => format!("Wrote {name}."),
                    Err(err) => format!("Could not write {name}: {err}"),
                });
            }
            Answer::Refused => {
                session.update(
                    json!({ "sessionUpdate": "tool_call_update", "toolCallId": tool, "status": "failed",
                                       "title": format!("Write {name}"), "kind": "edit",
                                       "locations": [{ "path": path }],
                                       "rawOutput": "The user declined this action." }),
                );
                told.push(format!("Did not write {name}."));
            }
            Answer::Stopped => return Turn::Said(told.join(" "), "cancelled"),
            Answer::Gone => return Turn::Exit(0),
        }
    }
    say(session, &told.join(" "))
}

/// A path the way Antigravity 1.5.17 names a file it has finished editing
/// on Windows: `/C:/Users/…` (elsewhere as it is).
fn agy_path(path: &std::path::Path) -> String {
    let path = path.display().to_string();
    if cfg!(windows) {
        format!("/{}", path.replace('\\', "/"))
    } else {
        path
    }
}

/// `[slow]`: streams for a few seconds and can be stopped. Antigravity
/// takes a second `session/prompt` while it works, as 1.5.17 does: the
/// first is answered at once (`end_turn`, no usage), the work carries on,
/// and the second's answer ends the turn after it says what it was told.
fn slow(session: &mut Session, input: &Receiver<Value>) -> Turn {
    let mut text = String::new();
    let mut steered = Vec::new();
    for step in 1..=20 {
        let piece = format!("step {step} ");
        session.chunk(&piece);
        text.push_str(&piece);
        match input.recv_timeout(Duration::from_millis(150)) {
            Ok(message) if message["method"] == "session/cancel" => {
                record(&json!({ "method": "session/cancel", "params": message["params"] }));
                return Turn::Said(text, "cancelled");
            }
            Ok(message) if message["method"] == "session/prompt" && antigravity() => {
                record(&json!({ "method": "session/prompt", "params": message["params"] }));
                respond(&session.prompt_id, json!({ "stopReason": "end_turn" }));
                session.prompt_id = message["id"].clone();
                steered.push(message["params"]["prompt"][0]["text"].as_str().unwrap_or_default().to_string());
            }
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Turn::Exit(0),
        }
        hold_half_way(step);
        if step == 10 && limited() {
            // The account ran out in the middle of the work.
            return Turn::Failed(-32603, USAGE_LIMIT.into());
        }
    }
    for told in steered {
        let piece = format!("\n\nAlso told: {told}");
        session.chunk(&piece);
        text.push_str(&piece);
    }
    Turn::Said(text.trim_end().to_string(), "end_turn")
}
