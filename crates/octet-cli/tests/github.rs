//! GitHub accounts (capability `github_accounts`): adding, listing and
//! removing them, a project's repository and account, git and `gh` run as
//! that account, GitHub's list of repositories, a new repository, a clone
//! as an account, what GitHub got meanwhile and bringing it in, sharing,
//! and the terminal's commands.
//!
//! Nothing here reaches GitHub or the person's own `gh`:
//!
//! - GitHub is a stand-in server of this file ([`Hub`]) on 127.0.0.1, one
//!   for the whole test program: its API (`/user`, `/user/repos`) through
//!   `OCTET_GITHUB_API`, and git over http through `git http-backend` on
//!   bare repositories in a scratch folder. Every request is written down
//!   (in memory only) with its `Authorization` header. The accounts' host is
//!   `127.0.0.1:<port>`, so that a debug build reaches it over http.
//! - `gh` is the stand-in (`tests/fake-agent/src/gh.rs`, its folder
//!   `fake-gh` in each test's home): `OCTET_GH_BIN` names it for every test
//!   of this file. Its record holds only the last six characters of a
//!   token.
//! - The surroundings have a `GH_TOKEN` of their own, which must never
//!   reach `gh` when it is asked for a login's token.
//! - Pushes go to the stand-in's bare repositories or to a bare repository
//!   beside the test's project; nothing changes Octet's own repository.

mod common;

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use base64::Engine as _;
use common::*;
use octet_accounts::secrets;
use octet_core::proto::{GithubAccountKind, GithubRepository, Notification, ProjectInfo};
use serde_json::{json, Value};

/// The token of the account `alice-h1` (kept in the key store).
const TOKEN_A: &str = "ghp_h1AliceTokenQ7wX2kVb";
/// The tokens of the accounts of the list, the pull and the terminal tests
/// (each test has its own login on the one stand-in).
const TOKEN_C: &str = "ghp_h1CarolTokenM2nB6vXq";
const TOKEN_D: &str = "ghp_h1DaveTokenW9eR3tYp";
const TOKEN_F: &str = "ghp_h1FrankTokenJ4kL8hGz";
/// The token `gh` has for its login `bob-h1`.
const TOKEN_B: &str = "gho_h1BobTokenZ3pL9mNc";
/// The token `gh` has for another login, never to be used.
const TOKEN_OTHER: &str = "gho_h1OtherTokenR8sD4f";
/// The token of the account that is shared.
const TOKEN_SHARED: &str = "ghp_h1SharedTokenK5tY7u";
/// The token in Octet's own surroundings.
const AMBIENT: &str = "ambient-gh-token-000000";

const NOT_ACCEPTED: &str = "GitHub did not accept this token.";
const NOT_GIT_YET: &str = "This folder is not a git repository yet.";
const NEEDS_ACCOUNT: &str =
    "Choose a GitHub account to clone owner/name with, or give the repository's whole address.";
const PULL_BOTH: &str =
    "This folder and GitHub both have new work. Push or merge yours first, or combine them \
                         yourself.";
const PULL_UNCOMMITTED: &str =
    "This folder has changes that are not committed. Commit them first, then bring in the new work.";

// ───────────────────────── the stand-in GitHub ─────────────────────────

/// A request the stand-in got.
#[derive(Clone, Debug)]
struct Seen {
    method: String,
    path: String,
    query: String,
    auth: Option<String>,
}

#[derive(Default)]
struct State {
    /// Token → login.
    tokens: HashMap<String, String>,
    /// Login → the repositories `/user/repos` lists for it.
    repos: HashMap<String, Vec<Value>>,
    /// `owner/name` a push to is refused.
    refused: HashSet<String>,
    seen: Vec<Seen>,
    /// What `POST /user/repos` was asked: (login, its body).
    created: Vec<(String, Value)>,
}

struct Hub {
    port: u16,
    /// Where the bare repositories are: `<owner>/<name>.git`.
    root: PathBuf,
    state: Arc<Mutex<State>>,
}

impl Hub {
    fn host(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    fn api(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// The address git reaches `owner/name` at.
    fn address(&self, owner: &str, name: &str) -> String {
        format!("http://127.0.0.1:{}/{owner}/{name}.git", self.port)
    }

    fn token(&self, token: &str, login: &str) {
        self.state.lock().unwrap().tokens.insert(token.to_string(), login.to_string());
    }

    /// A bare repository `owner/name` on the stand-in (empty, on `main`).
    fn bare(&self, owner: &str, name: &str) -> PathBuf {
        let bare = self.root.join(owner).join(format!("{name}.git"));
        std::fs::create_dir_all(&bare).unwrap();
        git(&bare, &["init", "--quiet", "--bare", "--initial-branch=main"]);
        bare
    }

    /// The requests about `owner/name` so far.
    fn seen_for(&self, owner: &str, name: &str) -> Vec<Seen> {
        let prefix = format!("/{owner}/{name}.git/");
        self.state
            .lock()
            .unwrap()
            .seen
            .iter()
            .filter(|seen| seen.path.starts_with(&prefix))
            .cloned()
            .collect()
    }
}

fn basic(token: &str) -> String {
    format!("basic {}", base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}")))
}

fn hub() -> &'static Hub {
    static HUB: OnceLock<Hub> = OnceLock::new();
    HUB.get_or_init(|| {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("github-hub-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(State::default()));
        let (served_root, served) = (root.clone(), state.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (root, state) = (served_root.clone(), served.clone());
                std::thread::spawn(move || serve(stream, &root, &state));
            }
        });
        Hub { port, root, state }
    })
}

/// One request (the stand-in closes after each).
fn serve(mut stream: TcpStream, root: &Path, state: &Mutex<State>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => return,
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split_whitespace();
    let (method, target) =
        (first.next().unwrap_or_default().to_string(), first.next().unwrap_or_default().to_string());
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect();
    let header = |name: &str| headers.iter().find(|(found, _)| found == name).map(|(_, value)| value.clone());
    let body = read_body(&mut stream, &header("content-length"), &header("transfer-encoding"));
    let (path, query) = target
        .split_once('?')
        .map_or((target.clone(), String::new()), |(path, query)| (path.to_string(), query.to_string()));
    let auth = header("authorization");
    state.lock().unwrap().seen.push(Seen {
        method: method.clone(),
        path: path.clone(),
        query: query.clone(),
        auth: auth.clone(),
    });

    let bearer = auth.as_deref().and_then(|auth| auth.strip_prefix("Bearer ")).map(str::to_string);
    let login_of = |token: &Option<String>| {
        token.as_ref().and_then(|token| state.lock().unwrap().tokens.get(token).cloned())
    };
    let reply = match (method.as_str(), path.as_str()) {
        ("GET", "/user") => match login_of(&bearer) {
            Some(login) => (200, Vec::new(), json!({ "login": login, "id": 1 }).to_string().into_bytes()),
            None => (401, Vec::new(), json!({ "message": "Bad credentials" }).to_string().into_bytes()),
        },
        ("GET", "/user/repos") => match login_of(&bearer) {
            Some(login) => {
                let page: usize = query
                    .split('&')
                    .find_map(|pair| pair.strip_prefix("page="))
                    .and_then(|page| page.parse().ok())
                    .unwrap_or(1);
                let all = state.lock().unwrap().repos.get(&login).cloned().unwrap_or_default();
                let part: Vec<Value> = all.into_iter().skip((page - 1) * 100).take(100).collect();
                (200, Vec::new(), Value::Array(part).to_string().into_bytes())
            }
            None => (401, Vec::new(), json!({ "message": "Bad credentials" }).to_string().into_bytes()),
        },
        ("POST", "/user/repos") => match login_of(&bearer) {
            Some(login) => {
                let asked: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                let name = asked["name"].as_str().unwrap_or_default().to_string();
                let bare = root.join(&login).join(format!("{name}.git"));
                std::fs::create_dir_all(&bare).unwrap();
                git(&bare, &["init", "--quiet", "--bare", "--initial-branch=main"]);
                state.lock().unwrap().created.push((login.clone(), asked.clone()));
                let made = json!({ "name": name, "owner": { "login": login }, "private": asked["private"] });
                (201, Vec::new(), made.to_string().into_bytes())
            }
            None => (401, Vec::new(), json!({ "message": "Bad credentials" }).to_string().into_bytes()),
        },
        _ if path.contains(".git/") => {
            git_over_http(root, state, &method, &path, &query, &headers, auth, body)
        }
        _ => (404, Vec::new(), b"not here".to_vec()),
    };
    let (status, extra, body) = reply;
    let mut answer = format!("HTTP/1.1 {status} Stand-in\r\n");
    for (name, value) in extra {
        answer.push_str(&format!("{name}: {value}\r\n"));
    }
    answer.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()));
    let _ = stream.write_all(answer.as_bytes());
    let _ = stream.write_all(&body);
    common::http::finish(&stream);
}

fn read_body(stream: &mut TcpStream, length: &Option<String>, encoding: &Option<String>) -> Vec<u8> {
    if encoding.as_deref().is_some_and(|encoding| encoding.eq_ignore_ascii_case("chunked")) {
        let mut body = Vec::new();
        loop {
            let mut line = Vec::new();
            let mut byte = [0u8; 1];
            while !line.ends_with(b"\r\n") {
                if stream.read(&mut byte).unwrap_or(0) == 0 {
                    return body;
                }
                line.push(byte[0]);
            }
            let size = String::from_utf8_lossy(&line[..line.len() - 2]).trim().to_string();
            let size = usize::from_str_radix(size.split(';').next().unwrap_or("0"), 16).unwrap_or(0);
            let mut chunk = vec![0u8; size + 2];
            if stream.read_exact(&mut chunk).is_err() {
                return body;
            }
            if size == 0 {
                return body;
            }
            body.extend_from_slice(&chunk[..size]);
        }
    }
    let length: usize = length.as_deref().and_then(|length| length.parse().ok()).unwrap_or(0);
    let mut body = vec![0u8; length];
    let _ = stream.read_exact(&mut body);
    body
}

type Reply = (u16, Vec<(String, String)>, Vec<u8>);

/// git's smart http, through `git http-backend`, for those with a token
/// the stand-in knows (as GitHub, the token as the password of a basic
/// header); a push to a repository marked refused is answered 403.
#[allow(clippy::too_many_arguments)]
fn git_over_http(
    root: &Path,
    state: &Mutex<State>,
    method: &str,
    path: &str,
    query: &str,
    headers: &[(String, String)],
    auth: Option<String>,
    body: Vec<u8>,
) -> Reply {
    let token = auth
        .as_deref()
        .and_then(|auth| auth.strip_prefix("Basic ").or_else(|| auth.strip_prefix("basic ")))
        .and_then(|encoded| base64::engine::general_purpose::STANDARD.decode(encoded).ok())
        .and_then(|decoded| String::from_utf8(decoded).ok())
        .and_then(|pair| pair.split_once(':').map(|(_, token)| token.to_string()));
    let login = token.as_ref().and_then(|token| state.lock().unwrap().tokens.get(token).cloned());
    let Some(login) = login else {
        return (
            401,
            vec![("WWW-Authenticate".into(), "Basic realm=\"stand-in\"".into())],
            b"Authentication failed".to_vec(),
        );
    };
    let repository = path.trim_start_matches('/').split(".git/").next().unwrap_or_default().to_string();
    let pushing = path.ends_with("/git-receive-pack") || query.contains("service=git-receive-pack");
    if pushing && state.lock().unwrap().refused.contains(&repository) {
        return (403, Vec::new(), format!("Permission to {repository}.git denied to {login}.").into_bytes());
    }
    let mut cgi = std::process::Command::new("git");
    cgi.arg("http-backend")
        .env("GIT_PROJECT_ROOT", root)
        .env("GIT_HTTP_EXPORT_ALL", "1")
        .env("PATH_INFO", path)
        .env("QUERY_STRING", query)
        .env("REQUEST_METHOD", method)
        .env("REMOTE_USER", &login)
        .env("REMOTE_ADDR", "127.0.0.1")
        .env("CONTENT_LENGTH", body.len().to_string())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    for (name, value) in headers {
        match name.as_str() {
            "content-type" => {
                cgi.env("CONTENT_TYPE", value);
            }
            "content-encoding" => {
                cgi.env("HTTP_CONTENT_ENCODING", value);
            }
            "git-protocol" => {
                cgi.env("HTTP_GIT_PROTOCOL", value);
            }
            _ => {}
        }
    }
    let mut child = cgi.spawn().expect("could not start git http-backend");
    let mut input = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || {
        let _ = input.write_all(&body);
    });
    let output = child.wait_with_output().unwrap();
    let _ = writer.join();
    let out = output.stdout;
    let split = out
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|at| (at, 4))
        .or_else(|| out.windows(2).position(|window| window == b"\n\n").map(|at| (at, 2)));
    let Some((at, gap)) = split else {
        return (500, Vec::new(), output.stderr);
    };
    let mut status = 200;
    let mut extra = Vec::new();
    for line in String::from_utf8_lossy(&out[..at]).lines() {
        let Some((name, value)) = line.split_once(':') else { continue };
        let value = value.trim().to_string();
        if name.eq_ignore_ascii_case("status") {
            status = value.split_whitespace().next().and_then(|code| code.parse().ok()).unwrap_or(500);
        } else if !name.eq_ignore_ascii_case("content-length") {
            extra.push((name.trim().to_string(), value));
        }
    }
    (status, extra, out[at + gap..].to_vec())
}

// ───────────────────────── the test's Octet ─────────────────────────

/// Every Octet of this file: GitHub is the stand-in, `gh` the stand-in,
/// and the surroundings have a token of their own.
fn set_up() -> &'static Hub {
    let hub = hub();
    let agent = fake_agent();
    let api = hub.api();
    setup(&[("OCTET_GITHUB_API", &api), ("OCTET_GH_BIN", agent.to_str().unwrap()), ("GH_TOKEN", AMBIENT)]);
    hub
}

async fn start(name: &str) -> (Harness, &'static Hub) {
    let hub = set_up();
    let h = Harness::start(name).await;
    std::fs::create_dir_all(gh_folder(&h)).unwrap();
    (h, hub)
}

fn gh_folder(h: &Harness) -> PathBuf {
    h.paths.root().join("fake-gh")
}

/// The logins the stand-in `gh` has from now on: (login, token, active).
fn gh_logins(h: &Harness, hub: &Hub, logins: &[(&str, &str, bool)]) {
    let listed: Vec<Value> = logins
        .iter()
        .map(|(login, token, active)| json!({ "host": hub.host(), "login": login, "token": token, "active": active }))
        .collect();
    std::fs::write(gh_folder(h).join("logins.json"), Value::Array(listed).to_string()).unwrap();
}

/// Every call of the stand-in `gh` so far, with what it was given.
fn gh_calls(h: &Harness) -> Vec<Value> {
    std::fs::read_to_string(gh_folder(h).join("env.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn tail(token: &str) -> &str {
    &token[token.len() - 6..]
}

/// A token account, added the way the app adds one: the token into the key
/// store first, under the account's id.
async fn add_token_account(
    h: &Harness,
    hub: &Hub,
    id: &str,
    label: &str,
    token: &str,
) -> octet_core::proto::GithubAccount {
    secrets::set_github_token(&h.paths, id, token).unwrap();
    h.client.github_account_add(id, label, &hub.host(), "", GithubAccountKind::Token).await.unwrap()
}

fn project_of(projects: &[ProjectInfo], dir: &Path) -> ProjectInfo {
    projects
        .iter()
        .find(|project| project.dir == dir)
        .unwrap_or_else(|| panic!("{} is not listed: {projects:?}", dir.display()))
        .clone()
}

async fn project_now(h: &Harness, dir: &Path) -> ProjectInfo {
    project_of(&h.client.project_list().await.unwrap(), dir)
}

/// A new repository beside the test's project (one commit, on `main`).
fn another_repo(h: &Harness, name: &str) -> PathBuf {
    let dir = h.scratch().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    make_repo(&dir);
    dir
}

fn commit(dir: &Path, file: &str, text: &str) {
    std::fs::write(dir.join(file), text).unwrap();
    git(dir, &["add", "--all"]);
    git(dir, &["commit", "--quiet", "-m", &format!("Write {file}")]);
}

/// A commit (with no change) by someone else, in their own clone.
fn other_commit(dir: &Path, message: &str) {
    let who = ["-c", "user.name=Other", "-c", "user.email=other@example.com", "-c", "commit.gpgsign=false"];
    git(dir, &[&who[..], &["commit", "--quiet", "--allow-empty", "-m", message]].concat());
}

/// Run `octet` in the test's project with `input` on its input.
fn octet_with_input(h: &Harness, args: &[&str], input: &str) -> (bool, String) {
    let mut child = std::process::Command::new(octet_binary())
        .args(args)
        .current_dir(&h.project)
        .env("OCTET_HOME", h.paths.root())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("could not run octet");
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    let said =
        format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    (output.status.success(), said)
}

/// Every file under `dir`.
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

/// The token, in any form git or GitHub would be given it, is in no file
/// under `dirs` but `allowed` (the key store's own file).
fn token_nowhere(dirs: &[&Path], token: &str, allowed: &[PathBuf]) {
    let forms = [
        token.to_string(),
        base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}")),
    ];
    let mut files = Vec::new();
    for dir in dirs {
        every_file(dir, &mut files);
    }
    assert!(files.len() > 10, "too few files to search: {files:?}");
    for file in files {
        if allowed.contains(&file) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&file) else { continue };
        for form in &forms {
            let found = bytes.windows(form.len()).any(|window| window == form.as_bytes());
            assert!(!found, "the token is in {}", file.display());
        }
    }
}

// ───────────────────────── the tests ─────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn accounts_are_checked_kept_listed_and_removed() {
    let (mut h, hub) = start("github-accounts").await;
    hub.token(TOKEN_A, "alice-h1");
    gh_logins(&h, hub, &[("bob-h1", TOKEN_B, true), ("other-h1", TOKEN_OTHER, false)]);
    assert!(h.client.github_accounts().await.unwrap().is_empty());

    // A token GitHub takes: kept, with the login GitHub names.
    let added = add_token_account(&h, hub, "acct-a", "Work", TOKEN_A).await;
    assert_eq!(
        (added.label.as_str(), added.login.as_str(), added.host.as_str()),
        ("Work", "alice-h1", hub.host().as_str())
    );
    assert_eq!((added.kind, added.usable), (GithubAccountKind::Token, true));
    // The window that asked for the list is told of changes.
    let told = h.notice(|notice| matches!(notice, Notification::GithubAccounts(_))).await;
    let Notification::GithubAccounts(told) = told else { unreachable!() };
    assert_eq!(told.len(), 1);

    // One GitHub does not take: nothing is kept, not even the token.
    secrets::set_github_token(&h.paths, "acct-bad", "ghp_not_a_token_h1").unwrap();
    let err = h
        .client
        .github_account_add("acct-bad", "Bad", &hub.host(), "", GithubAccountKind::Token)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(err, NOT_ACCEPTED);
    assert_eq!(secrets::github_token(&h.paths, "acct-bad"), None);
    // A name taken already.
    secrets::set_github_token(&h.paths, "acct-again", TOKEN_A).unwrap();
    let err = h
        .client
        .github_account_add("acct-again", "work", &hub.host(), "", GithubAccountKind::Token)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(err, "There is already a GitHub account called work.");
    secrets::clear_github_token(&h.paths, "acct-again").unwrap();

    // gh's logins, without a token; one of them as an account.
    let logins = h.client.github_logins().await.unwrap();
    let mut named: Vec<(String, bool)> =
        logins.iter().map(|login| (login.login.clone(), login.active)).collect();
    named.sort();
    assert_eq!(named, [("bob-h1".to_string(), true), ("other-h1".to_string(), false)]);
    let bob = h
        .client
        .github_account_add("acct-b", "Bob", &hub.host(), "bob-h1", GithubAccountKind::Gh)
        .await
        .unwrap();
    assert_eq!((bob.kind, bob.usable, bob.login.as_str()), (GithubAccountKind::Gh, true, "bob-h1"));
    let err = h
        .client
        .github_account_add("acct-c", "Nobody", &hub.host(), "nobody-h1", GithubAccountKind::Gh)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(err, format!("The gh program on this computer has no login nobody-h1 on {}.", hub.host()));
    // gh never changed: it was only asked about its logins.
    for call in gh_calls(&h) {
        let args: Vec<&str> = call["args"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(args.starts_with(&["auth", "status"]) || args.starts_with(&["auth", "token"]), "{call}");
        assert_eq!(call["token_tail"], Value::Null, "the surroundings' token reached gh: {call}");
        assert_eq!(call["host"], Value::Null, "{call}");
    }

    // A login gh no longer has: listed, not usable.
    gh_logins(&h, hub, &[("other-h1", TOKEN_OTHER, true)]);
    let listed = h.client.github_accounts().await.unwrap();
    let usable: Vec<(&str, bool)> =
        listed.iter().map(|account| (account.id.as_str(), account.usable)).collect();
    assert_eq!(usable, [("acct-a", true), ("acct-b", false)]);

    // A project that names the account; removed, the key goes and the
    // project names none.
    make_repo(&h.project);
    let projects = h.client.project_repository_set(&h.project, None, None, Some("acct-a")).await.unwrap();
    assert_eq!(project_of(&projects, &h.project).github_account.as_deref(), Some("acct-a"));
    // Its token gone from the key store (the tests' file store): not usable,
    // and nothing runs as it.
    secrets::clear_github_token(&h.paths, "acct-a").unwrap();
    let err = h.client.github_repositories("acct-a", None).await.unwrap_err().to_string();
    assert_eq!(err, "The token of the GitHub account Work is not in this computer's key store.");
    let usable: Vec<(String, bool)> =
        h.client.github_accounts().await.unwrap().into_iter().map(|a| (a.id, a.usable)).collect();
    assert_eq!(usable, [("acct-a".to_string(), false), ("acct-b".to_string(), false)]);
    h.client.github_account_remove("acct-a").await.unwrap();
    assert_eq!(secrets::github_token(&h.paths, "acct-a"), None);
    assert_eq!(project_now(&h, &h.project).await.github_account, None);
    let ids: Vec<String> =
        h.client.github_accounts().await.unwrap().into_iter().map(|account| account.id).collect();
    assert_eq!(ids, ["acct-b"]);
    let err = h.client.github_account_remove("acct-a").await.unwrap_err().to_string();
    assert_eq!(err, "There is no such GitHub account.");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_projects_repository_is_read_set_and_made() {
    let (h, hub) = start("github-repository").await;
    hub.token(TOKEN_A, "alice-h1");
    add_token_account(&h, hub, "acct-a", "Work", TOKEN_A).await;

    // Read from origin, in both forms, and from upstream before origin.
    let https = another_repo(&h, "https");
    git(&https, &["remote", "add", "origin", "https://github.com/me-h1/https-app.git"]);
    let ssh = another_repo(&h, "ssh");
    git(&ssh, &["remote", "add", "origin", "git@github.com:me-h1/ssh-app.git"]);
    let forked = another_repo(&h, "forked");
    git(&forked, &["remote", "add", "origin", "https://github.com/me-h1/fork.git"]);
    git(&forked, &["remote", "add", "upstream", "https://github.com/them-h1/original"]);
    for dir in [&https, &ssh, &forked] {
        h.client.project_set(dir, None, None).await.unwrap();
    }
    let projects = h.client.project_list().await.unwrap();
    let repo = |owner: &str, name: &str| {
        Some(GithubRepository { host: "github.com".into(), owner: owner.into(), name: name.into() })
    };
    let read = project_of(&projects, &https);
    assert_eq!(
        (read.repository, read.remote.as_deref(), read.over_ssh),
        (repo("me-h1", "https-app"), Some("origin"), false)
    );
    let read = project_of(&projects, &ssh);
    assert_eq!(
        (read.repository, read.remote.as_deref(), read.over_ssh),
        (repo("me-h1", "ssh-app"), Some("origin"), true)
    );
    let read = project_of(&projects, &forked);
    assert_eq!((read.repository, read.remote.as_deref()), (repo("them-h1", "original"), Some("upstream")));

    // One that differs from the remote is refused; the one it names is not.
    let err = h
        .client
        .project_repository_set(&https, Some("me-h1/other"), None, None)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        err,
        "This folder already points at me-h1/https-app. Choose that one, or change the remote yourself."
    );
    let projects = h.client.project_repository_set(&forked, Some("me-h1/fork"), None, None).await.unwrap();
    let read = project_of(&projects, &forked);
    assert_eq!((read.repository, read.remote.as_deref()), (repo("me-h1", "fork"), Some("origin")));
    // The account must be on the repository's GitHub.
    let err =
        h.client.project_repository_set(&https, None, None, Some("acct-a")).await.unwrap_err().to_string();
    assert_eq!(
        err,
        format!("The GitHub account Work is on {}, and this repository is on github.com.", hub.host())
    );

    // Set where there is no remote: origin is added; nothing is pushed.
    let plain = another_repo(&h, "plain");
    let projects = h
        .client
        .project_repository_set(&plain, Some("alice-h1/plain"), Some(hub.host().as_str()), Some("acct-a"))
        .await
        .unwrap();
    let read = project_of(&projects, &plain);
    assert_eq!(
        read.repository,
        Some(GithubRepository { host: hub.host(), owner: "alice-h1".into(), name: "plain".into() })
    );
    assert_eq!((read.remote.as_deref(), read.github_account.as_deref()), (Some("origin"), Some("acct-a")));
    assert_eq!(git(&plain, &["remote", "get-url", "origin"]), hub.address("alice-h1", "plain"));
    assert!(hub.seen_for("alice-h1", "plain").is_empty());

    // Not a git repository.
    let bare_folder = h.scratch().join("not-git");
    std::fs::create_dir_all(&bare_folder).unwrap();
    let err = h
        .client
        .project_repository_set(&bare_folder, Some("alice-h1/x"), None, None)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(err, NOT_GIT_YET);
    let err =
        h.client.project_repository_create(&bare_folder, "x", true, "acct-a").await.unwrap_err().to_string();
    assert_eq!(err, NOT_GIT_YET);

    // Made on GitHub (private unless said otherwise), then origin.
    let fresh = another_repo(&h, "fresh");
    let projects = h.client.project_repository_create(&fresh, "fresh-h1", true, "acct-a").await.unwrap();
    let read = project_of(&projects, &fresh);
    assert_eq!(
        read.repository,
        Some(GithubRepository { host: hub.host(), owner: "alice-h1".into(), name: "fresh-h1".into() })
    );
    assert_eq!(read.github_account.as_deref(), Some("acct-a"));
    assert_eq!(git(&fresh, &["remote", "get-url", "origin"]), hub.address("alice-h1", "fresh-h1"));
    let created = hub.state.lock().unwrap().created.clone();
    assert_eq!(created, [("alice-h1".to_string(), json!({ "name": "fresh-h1", "private": true }))]);
    let asked: Vec<Seen> =
        hub.state.lock().unwrap().seen.iter().filter(|seen| seen.path == "/user/repos").cloned().collect();
    let bearer = format!("Bearer {TOKEN_A}");
    let made: Vec<&str> = asked
        .iter()
        .filter(|seen| seen.auth.as_deref() == Some(bearer.as_str()))
        .map(|seen| seen.method.as_str())
        .collect();
    assert_eq!(made, ["POST"]);
    // The request leaves `private` out: private.
    let request: octet_core::proto::Request = serde_json::from_value(
        json!({ "project_repository_create": { "dir": fresh, "name": "x", "account": "acct-a" } }),
    )
    .unwrap();
    assert!(matches!(request, octet_core::proto::Request::ProjectRepositoryCreate { private: true, .. }));
    // A folder with a remote gets no new repository.
    let err = h
        .client
        .project_repository_create(&fresh, "again-h1", false, "acct-a")
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(err, "This folder already has a remote, so no new repository was made. Choose the repository it points at instead.");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn git_and_gh_run_as_the_projects_account_and_the_token_goes_nowhere_else() {
    let (mut h, hub) = start("github-as").await;
    hub.token(TOKEN_A, "alice-h1");
    hub.token(TOKEN_B, "bob-h1");
    hub.token(TOKEN_OTHER, "other-h1");
    gh_logins(&h, hub, &[("other-h1", TOKEN_OTHER, true), ("bob-h1", TOKEN_B, false)]);
    let seen_a = basic(TOKEN_A);
    h.client.github_accounts().await.unwrap();
    add_token_account(&h, hub, "acct-a", "Work", TOKEN_A).await;
    h.client.github_account_add("acct-b", "Bob", &hub.host(), "bob-h1", GithubAccountKind::Gh).await.unwrap();

    // The test's project, as the token account.
    make_repo(&h.project);
    let bare = hub.bare("alice-h1", "app-h1");
    h.client
        .project_repository_set(
            &h.project,
            Some("alice-h1/app-h1"),
            Some(hub.host().as_str()),
            Some("acct-a"),
        )
        .await
        .unwrap();
    let pushed = h.client.project_push(&h.project).await.unwrap();
    assert!(pushed.starts_with("Pushed main"), "{pushed}");
    assert_eq!(git(&bare, &["rev-parse", "main"]), git(&h.project, &["rev-parse", "main"]));
    let seen = hub.seen_for("alice-h1", "app-h1");
    assert!(
        !seen.is_empty() && seen.iter().all(|seen| seen.auth.as_deref() == Some(seen_a.as_str())),
        "{seen:?}"
    );
    assert!(seen.iter().any(|seen| seen.path.ends_with("/git-receive-pack")), "{seen:?}");

    // A thread's Push and pull request (on a branch of its own); the look
    // for the pull request.
    h.account("claude", "main").await;
    git(&h.project, &["checkout", "--quiet", "-b", "feature-h1"]);
    let thread = h.thread().await;
    commit(&h.project, "b.txt", "two\n");
    let before = hub.seen_for("alice-h1", "app-h1").len();
    h.client.push(&thread).await.unwrap();
    assert_eq!(git(&bare, &["rev-parse", "feature-h1"]), git(&h.project, &["rev-parse", "feature-h1"]));
    h.client.pull_requests(&[&thread], true).await.unwrap();
    let deadline = std::time::Instant::now() + PATIENCE;
    while !gh_calls(&h).iter().any(|call| call["args"][1] == "view") {
        assert!(std::time::Instant::now() < deadline, "gh was never asked for the pull request");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    commit(&h.project, "c.txt", "three\n");
    let url = h.client.pull_request(&thread, "As Work").await.unwrap();
    assert_eq!(url, "Pull request opened: https://github.com/octet-test/project/pull/7");
    let seen = hub.seen_for("alice-h1", "app-h1");
    assert!(
        seen.len() > before && seen.iter().all(|seen| seen.auth.as_deref() == Some(seen_a.as_str())),
        "{seen:?}"
    );
    assert!(gh_calls(&h).iter().any(|call| call["args"][1] == "create"));
    for call in gh_calls(&h).iter().filter(|call| call["args"][0] == "pr") {
        assert_eq!(call["token_tail"], tail(TOKEN_A), "{call}");
        assert_eq!(call["enterprise_tail"], tail(TOKEN_A), "{call}");
        assert_eq!(call["host"], hub.host().as_str(), "{call}");
    }

    // A gh account: the token gh has for that login, and no other.
    let second = another_repo(&h, "second");
    let bare_b = hub.bare("bob-h1", "tool-h1");
    h.client
        .project_repository_set(&second, Some("bob-h1/tool-h1"), Some(hub.host().as_str()), Some("acct-b"))
        .await
        .unwrap();
    h.client.project_push(&second).await.unwrap();
    assert_eq!(git(&bare_b, &["rev-parse", "main"]), git(&second, &["rev-parse", "main"]));
    let seen = hub.seen_for("bob-h1", "tool-h1");
    assert!(
        !seen.is_empty() && seen.iter().all(|seen| seen.auth.as_deref() == Some(basic(TOKEN_B).as_str())),
        "{seen:?}"
    );
    let asked: Vec<Value> = gh_calls(&h).into_iter().filter(|call| call["args"][1] == "token").collect();
    assert!(!asked.is_empty());
    for call in &asked {
        assert_eq!(
            call["args"],
            json!(["auth", "token", "--hostname", hub.host(), "--user", "bob-h1"]),
            "{call}"
        );
        assert_eq!(call["token_tail"], Value::Null, "{call}");
    }

    // A project without an account runs as before: no header, and gh with
    // the surroundings' own token.
    let own = another_repo(&h, "own");
    let own_bare = h.scratch().join("own.git");
    std::fs::create_dir_all(&own_bare).unwrap();
    git(&own_bare, &["init", "--quiet", "--bare", "--initial-branch=main"]);
    git(&own, &["remote", "add", "origin", &own_bare.to_string_lossy()]);
    h.client.project_set(&own, None, None).await.unwrap();
    assert_eq!(h.client.project_push(&own).await.unwrap(), "Pushed main: 1 commit.");
    let own_thread = h
        .client
        .start_thread(octet_engine::NewThread { project_dir: own.clone(), ..Default::default() })
        .await
        .unwrap()
        .meta
        .id;
    let calls = gh_calls(&h).len();
    h.client.pull_request(&own_thread, "Own").await.unwrap();
    let call = gh_calls(&h)[calls..].iter().find(|call| call["args"][1] == "create").cloned().unwrap();
    assert_eq!(call["token_tail"].as_str(), Some(tail(AMBIENT)), "{call}");
    assert_eq!(call["host"], Value::Null, "{call}");

    // A refusal names the account.
    let locked = another_repo(&h, "locked");
    hub.bare("alice-h1", "locked-h1");
    hub.state.lock().unwrap().refused.insert("alice-h1/locked-h1".into());
    h.client
        .project_repository_set(
            &locked,
            Some("alice-h1/locked-h1"),
            Some(hub.host().as_str()),
            Some("acct-a"),
        )
        .await
        .unwrap();
    let err = h.client.project_push(&locked).await.unwrap_err().to_string();
    assert!(err.starts_with("GitHub refused the push as Work: "), "{err}");
    assert!(err.contains("403"), "{err}");

    // The token is in no file but the key store's own: not the database,
    // the logs, the events, the projects' git settings, gh's record.
    let notices = h.notices_for(Duration::from_millis(300)).await;
    let notices = serde_json::to_string(&notices).unwrap();
    assert!(!notices.contains(TOKEN_A) && !notices.contains(TOKEN_B));
    let listed = serde_json::to_string(&h.client.github_accounts().await.unwrap()).unwrap();
    assert!(!listed.contains(TOKEN_A) && !listed.contains(TOKEN_B));
    let kept = h.paths.root().join("keys").join(".github-acct-a");
    assert_eq!(std::fs::read_to_string(&kept).unwrap().trim(), TOKEN_A);
    let gh_store = gh_folder(&h).join("logins.json");
    let scratch = h.scratch();
    h.finish().await;
    token_nowhere(&[&scratch], TOKEN_A, &[kept]);
    // (gh's own store, the stand-in's file, holds its login's token.)
    token_nowhere(&[&scratch], TOKEN_B, &[gh_store]);
}

#[tokio::test(flavor = "multi_thread")]
async fn githubs_list_and_a_clone_as_an_account() {
    let (mut h, hub) = start("github-list").await;
    hub.token(TOKEN_C, "carol-h1");
    add_token_account(&h, hub, "acct-a", "Work", TOKEN_C).await;
    let repo = |name: &str, private: bool, pushed: &str| {
        json!({ "name": name, "owner": { "login": "carol-h1" }, "private": private, "pushed_at": pushed,
                "description": format!("The {name}"), "default_branch": "main" })
    };
    hub.state.lock().unwrap().repos.insert(
        "carol-h1".into(),
        vec![
            repo("older-app", false, "2026-01-02T00:00:00Z"),
            repo("newest-tool", true, "2026-11-30T00:00:00Z"),
            repo("middle-app", false, "2026-06-01T00:00:00Z"),
        ],
    );

    // Newest first, the private one marked; a search keeps the names that
    // hold it.
    let listed = h.client.github_repositories("acct-a", None).await.unwrap();
    let names: Vec<(&str, bool)> = listed.iter().map(|repo| (repo.name.as_str(), repo.private)).collect();
    assert_eq!(names, [("newest-tool", true), ("middle-app", false), ("older-app", false)]);
    assert_eq!(listed[0].description.as_deref(), Some("The newest-tool"));
    let found = h.client.github_repositories("acct-a", Some("APP")).await.unwrap();
    let names: Vec<&str> = found.iter().map(|repo| repo.name.as_str()).collect();
    assert_eq!(names, ["middle-app", "older-app"]);
    let asked: Vec<Seen> =
        hub.state.lock().unwrap().seen.iter().filter(|seen| seen.path == "/user/repos").cloned().collect();
    let bearer = format!("Bearer {TOKEN_C}");
    let listings =
        asked.iter().filter(|seen| seen.method == "GET" && seen.auth.as_deref() == Some(bearer.as_str()));
    assert_eq!(listings.count(), 2, "{asked:?}");
    let err = h.client.github_repositories("acct-none", None).await.unwrap_err().to_string();
    assert_eq!(err, "There is no such GitHub account.");

    // A clone of owner/name as the account lands in the projects folder
    // and is recorded with its repository and account.
    let origin = hub.bare("carol-h1", "middle-app");
    let source = another_repo(&h, "source");
    git(&source, &["push", "--quiet", &origin.to_string_lossy(), "main"]);
    let projects = h.scratch().join("projects");
    let mut settings = h.client.settings().await.unwrap();
    settings.projects_dir = Some(projects.clone());
    h.client.set_settings(settings).await.unwrap();
    let err = h.client.project_clone("carol-h1/middle-app", None, None).await.unwrap_err().to_string();
    assert_eq!(err, NEEDS_ACCOUNT);
    let (id, path) =
        h.client.project_clone_as("carol-h1/middle-app", None, None, Some("acct-a")).await.unwrap();
    assert_eq!(path, projects.join("middle-app"));
    let done = h
        .notice(|notice| matches!(notice, Notification::ProjectCloneDone { id: done, .. } if *done == id))
        .await;
    let Notification::ProjectCloneDone { path: cloned, error, .. } = done else { unreachable!() };
    assert_eq!((cloned.as_ref(), error), (Some(&path), None));
    assert_eq!(git(&path, &["rev-parse", "HEAD"]), git(&source, &["rev-parse", "HEAD"]));
    let seen = hub.seen_for("carol-h1", "middle-app");
    assert!(
        !seen.is_empty() && seen.iter().all(|seen| seen.auth.as_deref() == Some(basic(TOKEN_C).as_str())),
        "{seen:?}"
    );
    let read = project_now(&h, &path).await;
    assert_eq!(
        read.repository,
        Some(GithubRepository { host: hub.host(), owner: "carol-h1".into(), name: "middle-app".into() })
    );
    assert_eq!(read.github_account.as_deref(), Some("acct-a"));
    assert_eq!(git(&path, &["remote", "get-url", "origin"]), hub.address("carol-h1", "middle-app"));
    let kept = h.paths.root().join("keys").join(".github-acct-a");
    let scratch = h.scratch();
    h.finish().await;
    token_nowhere(&[&scratch], TOKEN_C, &[kept]);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_github_got_meanwhile_is_counted_once_and_brought_in() {
    let (h, hub) = start("github-pull").await;
    hub.token(TOKEN_D, "dave-h1");
    add_token_account(&h, hub, "acct-a", "Work", TOKEN_D).await;
    make_repo(&h.project);
    // Following nothing: nothing to pull is known.
    h.client.project_set(&h.project, None, None).await.unwrap();
    assert_eq!(h.client.project_work(&h.project).await.unwrap().to_pull, None);
    let bare = hub.bare("dave-h1", "both-h1");
    h.client
        .project_repository_set(
            &h.project,
            Some("dave-h1/both-h1"),
            Some(hub.host().as_str()),
            Some("acct-a"),
        )
        .await
        .unwrap();
    h.client.project_push(&h.project).await.unwrap();

    // Someone else pushes twice (straight into the bare repository).
    let other = h.scratch().join("other");
    git(&h.scratch(), &["clone", "--quiet", &bare.to_string_lossy(), "other"]);
    for message in ["x", "y"] {
        other_commit(&other, message);
    }
    git(&other, &["push", "--quiet", "origin", "main"]);

    // Fetched as the account when asked; not again within five minutes.
    let fetches = || {
        hub.seen_for("dave-h1", "both-h1")
            .iter()
            .filter(|seen| {
                seen.path.ends_with("/info/refs") && seen.query.contains("service=git-upload-pack")
            })
            .count()
    };
    let before = fetches();
    let work = h.client.project_work(&h.project).await.unwrap();
    assert_eq!(work.to_pull, Some(2));
    assert_eq!(fetches(), before + 1);
    assert!(hub
        .seen_for("dave-h1", "both-h1")
        .iter()
        .all(|seen| seen.auth.as_deref() == Some(basic(TOKEN_D).as_str())));
    assert_eq!(h.client.project_work(&h.project).await.unwrap().to_pull, Some(2));
    assert_eq!(fetches(), before + 1, "fetched again within five minutes");

    // Not with changes that are not committed.
    std::fs::write(h.project.join("a.txt"), "changed\n").unwrap();
    let err = h.client.project_pull(&h.project).await.unwrap_err().to_string();
    assert_eq!(err, PULL_UNCOMMITTED);
    git(&h.project, &["checkout", "--", "a.txt"]);
    // Brought in, forward only.
    assert_eq!(h.client.project_pull(&h.project).await.unwrap(), "Brought in 2 commits from GitHub.");
    assert_eq!(git(&h.project, &["rev-parse", "main"]), git(&bare, &["rev-parse", "main"]));
    assert_eq!(h.client.project_work(&h.project).await.unwrap().to_pull, Some(0));
    assert_eq!(h.client.project_pull(&h.project).await.unwrap(), "Nothing new on GitHub to bring in.");

    // Both sides have new work: refused, nothing changes.
    commit(&h.project, "mine.txt", "mine\n");
    git(&other, &["pull", "--quiet", "--ff-only"]);
    other_commit(&other, "theirs");
    git(&other, &["push", "--quiet", "origin", "main"]);
    let mine = git(&h.project, &["rev-parse", "main"]);
    let err = h.client.project_pull(&h.project).await.unwrap_err().to_string();
    assert_eq!(err, PULL_BOTH);
    assert_eq!(git(&h.project, &["rev-parse", "main"]), mine);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_token_account_reaches_the_other_computer_sealed_and_a_gh_account_does_not() {
    use common::connect::*;
    let hub = set_up();
    hub.token(TOKEN_SHARED, "erin-h1");
    hub.token(TOKEN_B, "bob-h1");
    let two = Two::start("github-shared").await;
    let (s, p) = (&two.s, &two.p);
    std::fs::create_dir_all(gh_folder(s)).unwrap();
    gh_logins(s, hub, &[("bob-h1", TOKEN_B, true)]);
    soon("both have the key", || async {
        [s, p].iter().all(|h| secrets::connect_key(&h.paths, octet_accounts::sealed::NETWORK).is_some())
    })
    .await;
    add_token_account(s, hub, "acct-shared", "Shared", TOKEN_SHARED).await;
    s.client
        .github_account_add("acct-gh", "Bob", &hub.host(), "bob-h1", GithubAccountKind::Gh)
        .await
        .unwrap();

    // The token account arrives, usable, its token in the key store there.
    soon("the PC has the token account", || async {
        p.client
            .github_accounts()
            .await
            .unwrap()
            .iter()
            .any(|account| account.id == "acct-shared" && account.usable)
    })
    .await;
    assert_eq!(secrets::github_token(&p.paths, "acct-shared").as_deref(), Some(TOKEN_SHARED));
    let arrived = p.client.github_accounts().await.unwrap();
    let arrived: Vec<(&str, &str, &str)> = arrived
        .iter()
        .map(|account| (account.id.as_str(), account.label.as_str(), account.login.as_str()))
        .collect();
    assert_eq!(arrived, [("acct-shared", "Shared", "erin-h1")], "the gh account travelled");
    // Connect holds it sealed only: the token is in none of its files.
    let mut held = Vec::new();
    every_file(&s.paths.connect_shared_dir(), &mut held);
    let mut kinds = Vec::new();
    for file in &held {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        assert!(!text.contains(TOKEN_SHARED), "{}", file.display());
        if let Ok(item) = serde_json::from_str::<Value>(&text) {
            if let Some(kind) = item["head"]["kind"].as_str() {
                kinds.push((kind.to_string(), item["head"]["name"].as_str().unwrap_or_default().to_string()));
            }
        }
    }
    assert!(kinds.contains(&("github_account".to_string(), "acct-shared".to_string())), "{kinds:?}");
    assert!(!kinds.iter().any(|(_, name)| name == "acct-gh"), "{kinds:?}");
    let said = ok(p, &["connect", "shared"]).await;
    assert!(said.contains("1 GitHub account"), "{said}");

    // Removed on the PC, it goes from the server too.
    p.client.github_account_remove("acct-shared").await.unwrap();
    soon("the server forgot it", || async {
        !s.client.github_accounts().await.unwrap().iter().any(|account| account.id == "acct-shared")
    })
    .await;
    assert_eq!(secrets::github_token(&s.paths, "acct-shared"), None);
    two.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_terminal_commands_say_what_they_did() {
    let (h, hub) = start("github-terminal").await;
    hub.token(TOKEN_F, "frank-h1");
    gh_logins(&h, hub, &[("bob-h1", TOKEN_B, true)]);
    let host = hub.host();

    let (done, said) = h.octet(&["github", "list"]);
    assert!(done, "{said}");
    assert_eq!(said, "No GitHub accounts yet. Add one with: octet github add --label <name>\n");
    // The token from the input; refused, nothing is kept.
    let (done, said) =
        octet_with_input(&h, &["github", "add", "--label", "Bad", "--host", &host], "ghp_wrong_h1\n");
    assert!(!done && said.contains(NOT_ACCEPTED), "{said}");
    let (done, said) =
        octet_with_input(&h, &["github", "add", "--label", "Work", "--host", &host], &format!("{TOKEN_F}\n"));
    assert!(done, "{said}");
    assert_eq!(said, format!("Added the GitHub account \"Work\" (frank-h1 on {host}, token).\n"));
    assert!(!said.contains(TOKEN_F));
    let (done, said) = h.octet(&["github", "add", "--gh", "bob-h1", "--host", &host]);
    assert!(done, "{said}");
    assert_eq!(said, format!("Added the GitHub account \"bob-h1\" (bob-h1 on {host}, gh login).\n"));
    let (done, said) = h.octet(&["github", "list"]);
    assert!(done, "{said}");
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines.len(), 2, "{said}");
    assert!(lines[0].starts_with(&format!("Work  frank-h1 on {host}  token  ")), "{said}");
    assert!(lines[1].starts_with(&format!("bob-h1  bob-h1 on {host}  gh login  ")), "{said}");

    // A project's repository and account.
    make_repo(&h.project);
    hub.bare("frank-h1", "term-h1");
    let folder = h.project.to_string_lossy().into_owned();
    let shown = h.project.display().to_string();
    let (done, said) = h.octet(&["project", "repository", &folder]);
    assert!(!done && said.contains("is not one of Octet's projects yet"), "{said}");
    let (done, said) = h.octet(&["project", "repository", &folder, "frank-h1/term-h1", "--account", "work"]);
    assert!(done, "{said}");
    assert_eq!(
        said,
        format!("{shown} is frank-h1/term-h1 on {host} and acts as the GitHub account \"Work\".\n")
    );
    assert_eq!(git(&h.project, &["remote", "get-url", "origin"]), hub.address("frank-h1", "term-h1"));
    let (done, said) = h.octet(&["project", "repository", &folder]);
    assert!(done, "{said}");
    assert_eq!(
        said,
        format!("{shown} is frank-h1/term-h1 on {host} and acts as the GitHub account \"Work\".\n")
    );
    let (done, said) = h.octet(&["project", "repository", &folder, "--none"]);
    assert!(done, "{said}");
    assert_eq!(
        said,
        format!("{shown} is frank-h1/term-h1 on {host} and acts as your own git and gh setup.\n")
    );
    let (done, said) = h.octet(&["project", "repository", &folder, "--account", "Work"]);
    assert!(done, "{said}");
    assert!(said.ends_with("acts as the GitHub account \"Work\".\n"), "{said}");

    let (done, said) = h.octet(&["github", "remove", "Work"]);
    assert!(done, "{said}");
    assert_eq!(said, "Removed the GitHub account \"Work\".\n");
    let (done, said) = h.octet(&["github", "remove", "Work"]);
    assert!(!done && said.contains("No GitHub account matches `Work`."), "{said}");
    let (done, said) = h.octet(&["project", "repository", &folder]);
    assert!(done, "{said}");
    assert!(said.ends_with("acts as your own git and gh setup.\n"), "{said}");
    let scratch = h.scratch();
    h.finish().await;
    token_nowhere(&[&scratch], TOKEN_F, &[]);
}
