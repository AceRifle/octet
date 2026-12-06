//! API keys and tool servers on all the person's computers, the whole way
//! from real engines: two scratch Octets on this computer (see
//! `common::connect`), S playing the server (Connect and a machine) and P
//! the PC. The machines seal what they share with a key Connect never has;
//! the line between P's link and Connect goes through a forwarder of the
//! test's own, which keeps every byte, so that what travelled can be
//! searched.
//!
//! (Machines that join later, windows, a hub that lies, a key store that
//! fails: those are tried against the same hub and the same carrying in
//! `octet-connect/src/tests/shared/secrets.rs`.) No internet, no
//! Tailscale, no real key store (`OCTET_SECRET_STORE=file`).

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use common::connect::*;
use common::*;
use octet_accounts::sealed::{self, NotOpened};
use octet_accounts::secrets;
use octet_connect::{files, link};
use octet_core::model::{AccountKind, Target};
use octet_core::paths::Paths;
use octet_core::proto::{ConnectAccess, Request, Response};
use octet_core::shared::NetworkKey;
use octet_engine::NewAccount;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The key of the account that is shared. It must turn up on the other
/// computer, and nowhere on the way.
const SEALED_KEY: &str = "sk-sealed-on-the-way-3f9a1c7e5b";
/// The token of the tool server that is shared.
const TOKEN: &str = "tok-sealed-tool-token-8d2e6b4a";
/// The token of a tool server added after a computer was removed.
const LATER_TOKEN: &str = "tok-after-removal-1e5f9c3d";

// ───────────────────────── what a computer has ─────────────────────────

/// What this home's link says about the key for sharing secrets.
fn secrets_said(h: &Harness) -> Option<String> {
    link::read_status(&h.paths).and_then(|status| status.shared).and_then(|shared| shared.secrets)
}

fn has_the_key(h: &Harness) -> bool {
    secrets_said(h).as_deref() == Some(link::HAS_KEY)
}

fn network_key(h: &Harness) -> Option<NetworkKey> {
    secrets::connect_key(&h.paths, sealed::NETWORK).and_then(|text| NetworkKey::from_text(&text))
}

async fn has_account(h: &Harness, id: &str) -> bool {
    h.client.accounts().await.unwrap().iter().any(|account| account.id == id)
}

fn tool_server(h: &Harness, name: &str) -> Option<Value> {
    octet_routing::mcp::user_entries(&h.paths).ok()?.remove(name)
}

/// An API-key account whose key Octet keeps, added the way the app adds
/// one: the key first, under the account's id.
async fn add_kept_account(h: &Harness, api: &FakeApi, id: &str, key: &str) {
    secrets::set_api_key(&h.paths, id, key).unwrap();
    h.client
        .add_account(NewAccount {
            provider: "openai-api".into(),
            kind: AccountKind::ApiKey,
            label: format!("{id} label"),
            id: Some(id.into()),
            profile_dir: None,
            identity: None,
            base_url: Some(api.base("openai-api")),
        })
        .await
        .unwrap();
}

/// The secret items Connect holds: kind, name and the content as it is
/// kept (sealed).
fn hub_secrets(server: &Paths) -> BTreeMap<(String, String), Value> {
    let mut found = BTreeMap::new();
    let mut files = Vec::new();
    every_file(&server.connect_shared_dir(), &mut files);
    for file in files {
        let Some(item) =
            std::fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok())
        else {
            continue;
        };
        let (Some(kind), Some(name)) = (item["head"]["kind"].as_str(), item["head"]["name"].as_str()) else {
            continue;
        };
        if octet_core::shared::is_secret(kind) && item["content"].is_object() {
            found.insert((kind.to_string(), name.to_string()), item["content"].clone());
        }
    }
    found
}

fn hub_secret(server: &Paths, kind: &str, name: &str) -> Option<Value> {
    hub_secrets(server).remove(&(kind.to_string(), name.to_string()))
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

async fn shared_list(h: &Harness) -> Vec<String> {
    match h.client.request(Request::SharedList {}).await.unwrap() {
        Response::SharedList { items } => {
            items.into_iter().map(|entry| format!("{}/{}", entry.kind, entry.name)).collect()
        }
        other => panic!("not a list: {other:?}"),
    }
}

// ───────────────────────── the forwarder ─────────────────────────

type Bytes = Arc<Mutex<Vec<u8>>>;

/// Between a link and Connect: passes every byte on, and keeps them all.
struct Forwarder {
    port: u16,
    /// Per connection: what went to Connect, and what came from it.
    seen: Arc<Mutex<Vec<(Bytes, Bytes)>>>,
    task: tokio::task::JoinHandle<()>,
}

async fn pipe(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    into: Bytes,
) {
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = match from.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        into.lock().unwrap().extend_from_slice(&buffer[..read]);
        if to.write_all(&buffer[..read]).await.is_err() {
            break;
        }
    }
    let _ = to.shutdown().await;
}

impl Forwarder {
    async fn start(to: u16) -> Forwarder {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen: Arc<Mutex<Vec<(Bytes, Bytes)>>> = Arc::default();
        let kept = seen.clone();
        let task = tokio::spawn(async move {
            while let Ok((inside, _)) = listener.accept().await {
                let Ok(outside) = tokio::net::TcpStream::connect(("127.0.0.1", to)).await else { continue };
                let (up, down): (Bytes, Bytes) = (Arc::default(), Arc::default());
                kept.lock().unwrap().push((up.clone(), down.clone()));
                let (inside_read, inside_write) = inside.into_split();
                let (outside_read, outside_write) = outside.into_split();
                tokio::spawn(pipe(inside_read, outside_write, up));
                tokio::spawn(pipe(outside_read, inside_write, down));
            }
        });
        Forwarder { port, seen, task }
    }

    /// Everything that went over the line: the bytes as they were, the
    /// messages in them (WebSocket frames unmasked, the sealed ones as
    /// their bytes), and how many sealed messages there were.
    ///
    /// Every side of every connection is checked to keep to protocol 2:
    /// one plain message, the greeting with a seal in it (a `hello` or
    /// `knock` up, a `challenge` down), plain pings and pongs only before
    /// the first sealed message, and nothing plain after it.
    fn stop(self) -> (Vec<u8>, String, usize) {
        self.task.abort();
        let mut raw = Vec::new();
        let mut messages = Vec::new();
        let mut sealed = 0;
        for (up, down) in self.seen.lock().unwrap().iter() {
            for (side, greetings) in [(up, ["hello", "knock"]), (down, ["challenge", "challenge"])] {
                let bytes = side.lock().unwrap().clone();
                let (mut greeted, mut sealing) = (false, false);
                for message in frames(&bytes) {
                    match message {
                        Frame::Sealed(payload) => {
                            sealing = true;
                            sealed += 1;
                            messages.push(String::from_utf8_lossy(&payload).into_owned());
                        }
                        Frame::Plain(text) => {
                            assert!(!sealing, "a plain message after a sealed one: {text}");
                            messages.push(text.clone());
                            if matches!(text.as_str(), r#"{"ping":{}}"# | r#"{"pong":{}}"#) {
                                continue;
                            }
                            assert!(!greeted, "a second plain message: {text}");
                            greeted = true;
                            let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                            let greeting = greetings.iter().find_map(|name| value.get(*name));
                            assert!(
                                greeting.is_some_and(|greeting| {
                                    greeting["seal"].as_str().is_some_and(|seal| !seal.is_empty())
                                }),
                                "a plain message that is not a greeting with a seal: {text}"
                            );
                        }
                    }
                }
                raw.extend(bytes);
            }
        }
        (raw, messages.join("\n"), sealed)
    }
}

/// One message of a WebSocket connection.
enum Frame {
    Plain(String),
    Sealed(Vec<u8>),
}

/// The messages of one side of a WebSocket connection: after the HTTP
/// upgrade, frame after frame, unmasked, pieces put together.
fn frames(stream: &[u8]) -> Vec<Frame> {
    let Some(start) = stream.windows(4).position(|four| four == b"\r\n\r\n") else { return Vec::new() };
    let header = String::from_utf8_lossy(&stream[..start]).to_ascii_lowercase();
    assert!(
        !header.contains("permessage-deflate"),
        "the line is compressed, so the bytes could not be searched"
    );
    let mut at = start + 4;
    let mut messages = Vec::new();
    let mut message = Vec::new();
    let mut binary = false;
    while at + 2 <= stream.len() {
        let (first, second) = (stream[at], stream[at + 1]);
        at += 2;
        let (last, opcode, masked) = (first & 0x80 != 0, first & 0x0f, second & 0x80 != 0);
        let mut length = (second & 0x7f) as usize;
        if length == 126 {
            let Some(two) = stream.get(at..at + 2) else { break };
            length = u16::from_be_bytes([two[0], two[1]]) as usize;
            at += 2;
        } else if length == 127 {
            let Some(eight) = stream.get(at..at + 8) else { break };
            length = u64::from_be_bytes(eight.try_into().unwrap()) as usize;
            at += 8;
        }
        let mask = if masked {
            let Some(four) = stream.get(at..at + 4) else { break };
            at += 4;
            Some([four[0], four[1], four[2], four[3]])
        } else {
            None
        };
        let Some(payload) = stream.get(at..at + length) else { break };
        at += length;
        let mut payload = payload.to_vec();
        if let Some(mask) = mask {
            for (n, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[n % 4];
            }
        }
        // Text, binary and what continues them; WebSocket pings and
        // closes are not messages.
        if opcode == 1 || opcode == 2 {
            binary = opcode == 2;
        }
        if opcode <= 2 {
            message.extend(payload);
            if last {
                let done = std::mem::take(&mut message);
                messages.push(if binary {
                    Frame::Sealed(done)
                } else {
                    Frame::Plain(String::from_utf8_lossy(&done).into_owned())
                });
            }
        }
    }
    messages
}

// ───────────────────────── searching ─────────────────────────

fn raw_text(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw).into_owned()
}

fn hex(key: &NetworkKey) -> String {
    key.bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A secret as text and as base64 (with and without padding, both
/// alphabets).
fn spellings(secret: &[u8]) -> Vec<String> {
    use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
    let mut all = vec![
        STANDARD.encode(secret),
        STANDARD_NO_PAD.encode(secret),
        URL_SAFE.encode(secret),
        URL_SAFE_NO_PAD.encode(secret),
    ];
    if let Ok(text) = std::str::from_utf8(secret) {
        all.push(text.to_string());
    }
    all
}

fn network_spellings(key: &NetworkKey) -> Vec<String> {
    let mut all = spellings(&key.bytes);
    all.push(hex(key));
    all.push(key.to_text());
    all
}

/// The files of a home that the brief names: everything Connect and the
/// link keep (`connect/`: the hub's set and grants, the mirror, the link's
/// own notes), the logs, and the engine's database.
fn searched_files(home: &Paths) -> Vec<PathBuf> {
    let mut files = Vec::new();
    every_file(&home.connect_dir(), &mut files);
    every_file(&home.logs_dir(), &mut files);
    if let Ok(entries) = std::fs::read_dir(home.root()) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with("octet.db") {
                files.push(entry.path());
            }
        }
    }
    files
}

// ───────────────────────── the tests ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_api_key_and_a_tool_server_reach_the_other_computer_and_nothing_readable_travels() {
    let mut two = Two::start("secrets").await;
    let api = two.p.fake_api();
    let hub_port = two.port;

    // The key is made where Connect runs, and the PC is given it.
    soon("both have the key", || async { has_the_key(&two.s) && has_the_key(&two.p) }).await;
    let first = network_key(&two.s).expect("the server keeps the key");
    assert_eq!(network_key(&two.p), Some(first.clone()), "the PC has the same key");
    let grants = std::fs::read_to_string(two.s.paths.connect_dir().join("grants.json")).unwrap();
    let grants: Value = serde_json::from_str(&grants).unwrap();
    assert_eq!(grants["current"], first.id.as_str());
    assert_eq!(grants["grants"].as_array().map(Vec::len), Some(2), "{grants}");
    for h in [&two.s, &two.p] {
        let status = ok(h, &["connect", "status"]).await;
        assert!(status.contains("Secrets for sharing: this computer has the key."), "{status}");
    }

    // From now on the PC reaches Connect through the forwarder.
    let forwarder = Forwarder::start(hub_port).await;
    let pc_link = link_now(&two.p.paths);
    octet_engine::stop_engine(&two.p.paths, false).await.unwrap();
    soon("the PC's link ended", || async { !pc_link.runs() }).await;
    let mut pc = joined(&two.p.paths);
    pc.address = format!("ws://127.0.0.1:{}", forwarder.port);
    files::write_joined(&two.p.paths, &pc).unwrap();
    two.p.reconnect().await;
    soon("the PC's link is up through the forwarder", || async {
        link_up(&two.p.paths) && has_the_key(&two.p)
    })
    .await;

    let (s, p) = (&mut two.s, &mut two.p);
    // On the PC: an account whose key Octet keeps, one whose key comes from
    // the surroundings, and a tool server with a token.
    p.api_account(&api, "openai-api", "api-a").await;
    add_kept_account(p, &api, "acct-sealed", SEALED_KEY).await;
    let token = format!("TOKEN={TOKEN}");
    ok(p, &["mcp", "add", "github", "--env", &token, "--", "npx", "-y", "server-github"]).await;
    let github = tool_server(p, "github").unwrap();

    // On the server within seconds: the same id, the same key, the same
    // tool server.
    soon("the server has both", || async {
        has_account(s, "acct-sealed").await && tool_server(s, "github").is_some()
    })
    .await;
    assert_eq!(secrets::api_key(&s.paths, "acct-sealed").as_deref(), Some(SEALED_KEY));
    assert_eq!(tool_server(s, "github"), Some(github.clone()), "entry for entry");
    let accounts = s.client.accounts().await.unwrap();
    let arrived = accounts.iter().find(|account| account.id == "acct-sealed").unwrap();
    assert_eq!(arrived.kind, AccountKind::ApiKey);
    assert_eq!((arrived.provider.as_str(), arrived.label.as_str()), ("openai-api", "acct-sealed label"));
    assert_eq!(arrived.base_url.as_deref(), Some(api.base("openai-api").as_str()));
    // The one whose key is not Octet's stays on the PC, and the PC says so.
    assert!(!has_account(s, "acct-api-a").await);
    let said = ok(p, &["connect", "shared"]).await;
    // (Named by its label, which this computer's engine knows; never by
    // its id.)
    assert!(said.contains("The API-key account \"api-a\" stays on this computer only:"), "{said}");
    assert!(said.contains("OCTET_API_KEY_ACCT_API_A"), "{said}");
    assert!(!said.contains("\"acct-") && !said.contains("`acct-"), "{said}");
    // Connect holds both sealed, with the key's id and nothing readable.
    let held = hub_secrets(&s.paths);
    assert_eq!(held.len(), 2, "{held:?}");
    for ((kind, name), content) in &held {
        assert_eq!(sealed::sealed_with(content), Some(first.id.as_str()), "{kind}/{name}");
    }
    let said = ok(s, &["connect", "shared"]).await;
    assert!(said.contains("1 API-key account, 1 tool server"), "{said}");

    // A thread on the server works with it: the fake service is reached
    // with the key that came from the PC.
    let thread = s
        .client
        .create_thread(
            &s.project,
            Some(Target::new("openai-api", "gpt-4o")),
            Some("acct-sealed".into()),
            None,
        )
        .await
        .unwrap();
    assert_eq!(thread.meta.account.as_deref(), Some("acct-sealed"));
    let id = thread.meta.id.clone();
    s.subscribe(&id, 0).await;
    assert!(!answer(&s.ask(&id, "hello with a key from the PC").await).is_empty());
    s.wait_idle(&id).await;
    assert!(api.chats().iter().any(|chat| chat["key"] == SEALED_KEY), "{:?}", api.chats());
    s.client.archive(&id, true).await.unwrap();

    // Removed on the server: gone on the PC, record and key.
    s.client.remove_account("acct-sealed").await.unwrap();
    soon("the PC no longer has it", || async {
        !has_account(p, "acct-sealed").await && secrets::api_key(&p.paths, "acct-sealed").is_none()
    })
    .await;

    // A new key: on both, and what Connect holds is sealed with it; the
    // same content under the new key is no conflict, nothing is kept beside.
    let made = ok(s, &["connect", "new-key"]).await;
    assert!(made.contains("Made a new key for sharing secrets and gave it to 2 computers: "), "{made}");
    assert!(made.contains("Server") && made.contains("PC"), "{made}");
    soon("both have the new key", || async {
        let (here, there) = (network_key(s), network_key(p));
        here.as_ref().is_some_and(|key| key.id != first.id)
            && here == there
            && has_the_key(s)
            && has_the_key(p)
    })
    .await;
    let second = network_key(s).unwrap();
    soon("Connect holds the tool server sealed with the new key", || async {
        hub_secret(&s.paths, "tool_server", "github")
            .is_some_and(|content| sealed::sealed_with(&content) == Some(second.id.as_str()))
    })
    .await;
    let content = hub_secret(&s.paths, "tool_server", "github").unwrap();
    assert_eq!(sealed::open(&second, "tool_server", "github", &content).unwrap(), github);
    assert!(matches!(sealed::open(&first, "tool_server", "github", &content), Err(NotOpened::OtherKey(_))));
    soon("both are in step", || async {
        let said = ok(s, &["connect", "shared"]).await;
        said.contains("1 tool server") && tool_server(p, "github") == Some(github.clone())
    })
    .await;
    let said = ok(s, &["connect", "shared"]).await;
    assert!(!said.contains("Kept versions"), "{said}");
    let grants: Value =
        serde_json::from_str(&std::fs::read_to_string(s.paths.connect_dir().join("grants.json")).unwrap())
            .unwrap();
    assert_eq!(grants["current"], second.id.as_str());
    assert_eq!(
        grants["grants"].as_array().map(Vec::len),
        Some(2),
        "only the grants of the new key: {grants}"
    );

    // The PC is removed; it keeps the key it had. After one more new key,
    // what is put is sealed with a key the PC does not have.
    let kept_by_pc = network_key(p).unwrap();
    let removed = ok(s, &["connect", "devices", "--remove", "PC"]).await;
    assert!(
        removed.contains("to seal them with a key it does not have from now on: octet connect new-key"),
        "{removed}"
    );
    let made = ok(s, &["connect", "new-key"]).await;
    assert!(made.contains("gave it to 1 computer: Server."), "{made}");
    soon("the server has the third key", || async { network_key(s).is_some_and(|key| key.id != second.id) })
        .await;
    let third = network_key(s).unwrap();
    let later = format!("TOKEN={LATER_TOKEN}");
    ok(s, &["mcp", "add", "later", "--env", &later, "--", "npx", "later-server"]).await;
    soon("Connect holds it sealed with the third key", || async {
        hub_secret(&s.paths, "tool_server", "later")
            .is_some_and(|content| sealed::sealed_with(&content) == Some(third.id.as_str()))
    })
    .await;
    let content = hub_secret(&s.paths, "tool_server", "later").unwrap();
    assert_eq!(
        sealed::open(&third, "tool_server", "later", &content).unwrap(),
        tool_server(s, "later").unwrap()
    );
    assert!(matches!(
        sealed::open(&kept_by_pc, "tool_server", "later", &content),
        Err(NotOpened::OtherKey(_))
    ));
    // (Its bytes under the new id do not open it either.)
    let pretending = NetworkKey { id: third.id.clone(), bytes: kept_by_pc.bytes };
    assert!(matches!(sealed::open(&pretending, "tool_server", "later", &content), Err(NotOpened::Damaged)));
    soon("everything Connect holds is sealed with the third key", || async {
        let held = hub_secrets(&s.paths);
        held.len() == 2
            && held.values().all(|content| sealed::sealed_with(content) == Some(third.id.as_str()))
    })
    .await;
    let grants: Value =
        serde_json::from_str(&std::fs::read_to_string(s.paths.connect_dir().join("grants.json")).unwrap())
            .unwrap();
    assert_eq!(grants["current"], third.id.as_str());
    assert_eq!(grants["grants"].as_array().map(Vec::len), Some(1), "{grants}");
    assert_eq!(grants["grants"][0]["device"], two.server.as_str());

    // No trace: in nothing Connect or a link keeps, in no log, in neither
    // database, and in nothing that went over the line, is an API key, a
    // token or a network key readable.
    let (server, pc) = (two.s.paths.clone(), two.p.paths.clone());
    two.finish().await;
    let (raw, messages, sealed) = forwarder.stop();
    // (The line carried the sharing, sealed: the items went from the PC to
    // Connect and back, so there were many sealed messages, and the plain
    // greetings were read, so the search reads what is plain.)
    assert!(sealed > 10, "the forwarder saw {sealed} sealed messages");
    assert!(
        messages.contains("\"challenge\"") && messages.contains("\"seal\""),
        "the forwarder read no greeting"
    );
    // Since protocol 2 not even the names of what is shared, nor that
    // secrets are sealed in it, can be read on the line.
    // (The plain hello names the engine's capabilities, one of which is
    // `github_accounts`: that name is no shared item's, so it is taken out
    // before the tool server's name "github" is looked for.)
    let capability = "\"github_accounts\"";
    let (plain_seen, raw_seen) = (messages.replace(capability, ""), raw_text(&raw).replace(capability, ""));
    for name in ["acct-sealed", "github", "\"grants\"", "\"sealed\""] {
        assert!(!plain_seen.contains(name) && !raw_seen.contains(name), "the line carried {name} readably");
    }
    let mut needles = Vec::new();
    for secret in [SEALED_KEY, TOKEN, LATER_TOKEN] {
        needles.extend(spellings(secret.as_bytes()));
    }
    for key in [&first, &second, &third] {
        needles.extend(network_spellings(key));
    }
    let mut holding = Vec::new();
    for home in [&server, &pc] {
        for file in searched_files(home) {
            let text = String::from_utf8_lossy(&std::fs::read(&file).unwrap_or_default()).into_owned();
            if let Some(needle) = needles.iter().find(|needle| text.contains(needle.as_str())) {
                holding.push(format!("{} holds {needle}", file.display()));
            }
        }
    }
    let raw = raw_text(&raw);
    for needle in &needles {
        if raw.contains(needle.as_str()) || messages.contains(needle.as_str()) {
            holding.push(format!("the line carried {needle}"));
        }
    }
    assert_eq!(holding, Vec::<String>::new());
    // (The search finds what is there: the key stores do hold them.)
    let kept = std::fs::read_to_string(server.root().join("keys").join(".connect-network")).unwrap();
    assert!(kept.contains(&hex(&third)));
    drop(api);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_is_kept_on_one_computer_stays_there_and_one_that_only_lets_look_takes_none() {
    let mut two = Two::start("secrets-here").await;
    let api = two.p.fake_api();
    let (s, p) = (&mut two.s, &mut two.p);
    soon("both have the key", || async { has_the_key(s) && has_the_key(p) }).await;
    // A subscription on the server: never listed, never sealed, never sent.
    s.account("claude", "main").await;

    // A tool server kept on the PC only, marked before it is added.
    let kept = ok(p, &["mcp", "keep-here", "private"]).await;
    assert!(kept.contains("private stays on this computer only"), "{kept}");
    ok(p, &["mcp", "add", "private", "--env", "TOKEN=tok-pc-only-2c4e", "--", "npx", "pc-private"]).await;
    let listed = ok(p, &["mcp", "list"]).await;
    let line = listed.lines().find(|line| line.contains("private")).unwrap_or_default();
    assert!(line.contains("only on this computer"), "{listed}");
    let mine = tool_server(p, "private").unwrap();
    // The server has one of that name of its own, and another one.
    ok(s, &["mcp", "add", "private", "--env", "TOKEN=tok-server-own-7a1b", "--", "npx", "server-private"])
        .await;
    ok(s, &["mcp", "add", "common", "--", "npx", "common-server"]).await;
    let theirs = tool_server(s, "private").unwrap();
    soon("the PC has the other one", || async { tool_server(p, "common") == tool_server(s, "common") }).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(tool_server(p, "private"), Some(mine.clone()), "the PC's own stayed");
    assert_eq!(tool_server(s, "private"), Some(theirs.clone()), "the server's own stayed");
    let held = hub_secret(&s.paths, "tool_server", "private").expect("the server's own is shared");
    let key = network_key(s).unwrap();
    assert_eq!(sealed::open(&key, "tool_server", "private", &held).unwrap(), theirs, "only the server's");
    let said = ok(p, &["connect", "shared"]).await;
    assert!(said.contains("The tool server \"private\" stays on this computer only:"), "{said}");
    assert!(said.contains("octet mcp share private"), "{said}");
    // Shared again (the PC's own gone): the PC takes the server's.
    ok(p, &["mcp", "remove", "private"]).await;
    let shared = ok(p, &["mcp", "share", "private"]).await;
    assert!(shared.contains("private is shared with your other computers again"), "{shared}");
    soon("the PC has the server's", || async { tool_server(p, "private") == Some(theirs.clone()) }).await;

    // The subscription is no shared item anywhere.
    assert!(
        !shared_list(s).await.iter().any(|item| item.starts_with("account/")),
        "{:?}",
        shared_list(s).await
    );
    assert!(!has_account(p, "acct-main").await);
    let mut hub_files = Vec::new();
    every_file(&s.paths.connect_shared_dir(), &mut hub_files);
    // (All Connect holds of it is that the server is signed in to it: the
    // service, the name, who, and the id; nothing of the login.)
    for file in &hub_files {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        assert!(!text.contains("fake@example.com") && !text.contains("profiles"), "{}", file.display());
        if text.contains("acct-main") {
            let held: Value = serde_json::from_str(&text).unwrap();
            let head = if held["head"].is_object() { &held["head"] } else { &held["kept"] };
            assert_eq!(head["kind"], "signed_in", "{text}");
            assert_eq!(head["name"], format!("{}.acct-main", two.server).as_str(), "{text}");
            let content = held["content"].as_object().unwrap();
            let mut fields: Vec<&str> = content.keys().map(String::as_str).collect();
            fields.sort();
            assert_eq!(fields, ["account", "device", "identity", "label", "provider"], "{text}");
        }
    }

    // A computer that lets other devices only look takes no secret and
    // sends none; set back, it catches up.
    let mut settings = p.client.settings().await.unwrap();
    settings.connect = ConnectAccess::Look;
    p.client.set_settings(settings.clone()).await.unwrap();
    soon("the PC says it does not take part", || async {
        ok(p, &["connect", "status"]).await.contains("Secrets for sharing: this computer does not take part.")
    })
    .await;
    add_kept_account(s, &api, "acct-later", "sk-while-the-pc-looks-6b2d").await;
    add_kept_account(p, &api, "acct-pc-looks", "sk-made-while-looking-4e8a").await;
    soon("Connect has the server's", || async { hub_secret(&s.paths, "account", "acct-later").is_some() })
        .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!has_account(p, "acct-later").await, "nothing is taken in meanwhile");
    assert!(hub_secret(&s.paths, "account", "acct-pc-looks").is_none(), "nothing is sent meanwhile");
    settings.connect = ConnectAccess::Everything;
    p.client.set_settings(settings).await.unwrap();
    soon("both caught up", || async {
        has_account(p, "acct-later").await && has_account(s, "acct-pc-looks").await
    })
    .await;
    assert_eq!(secrets::api_key(&p.paths, "acct-later").as_deref(), Some("sk-while-the-pc-looks-6b2d"));
    assert_eq!(secrets::api_key(&s.paths, "acct-pc-looks").as_deref(), Some("sk-made-while-looking-4e8a"));

    two.finish().await;
    drop(api);
}
