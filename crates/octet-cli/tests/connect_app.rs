//! The phone app Connect keeps: `octet __hub` fetches it from a stand-in for
//! GitHub on 127.0.0.1 (with the computer's update token), checks it against
//! a scratch release key (a test build may be told to trust one:
//! `OCTET_UPDATE_PUBLIC_KEY`), and `octet connect app` / `status` say so.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use common::connect::*;
use common::*;
use octet_accounts::secrets;
use octet_connect::{Answer, Ask};
use octet_update::sign;

const TOKEN: &str = "ghp_connect_app_test_token";

/// The files of a release: (name, bytes).
type Files = Vec<(String, Vec<u8>)>;

/// GitHub as far as Octet asks it: the newest release with its files.
struct GitHub {
    api: String,
    files: Arc<Mutex<Files>>,
    tag: Arc<Mutex<String>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl GitHub {
    fn start(tag: &str, files: Files) -> GitHub {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let api = format!("http://{}", listener.local_addr().unwrap());
        let github = GitHub {
            api: api.clone(),
            files: Arc::new(Mutex::new(files)),
            tag: Arc::new(Mutex::new(tag.to_string())),
            asked: Arc::default(),
        };
        let (files, tag, asked) = (github.files.clone(), github.tag.clone(), github.asked.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                // Through the stream itself, never a copy of it (see `common::http`).
                let mut reader = BufReader::new(&stream);
                let mut first = String::new();
                if reader.read_line(&mut first).is_err() {
                    continue;
                }
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if line.to_ascii_lowercase().starts_with("authorization:") {
                        asked.lock().unwrap().push(line.trim().to_string());
                    }
                }
                let path = first.split(' ').nth(1).unwrap_or("").to_string();
                asked.lock().unwrap().push(path.clone());
                let (code, body) = if path == "/repos/octet/test/releases/latest" {
                    let assets: Vec<serde_json::Value> = files
                        .lock()
                        .unwrap()
                        .iter()
                        .map(|(name, _)| serde_json::json!({"name": name, "url": format!("{api}/assets/{name}")}))
                        .collect();
                    (
                        200,
                        serde_json::json!({"tag_name": *tag.lock().unwrap(), "assets": assets})
                            .to_string()
                            .into_bytes(),
                    )
                } else if let Some(name) = path.strip_prefix("/assets/") {
                    match files.lock().unwrap().iter().find(|(file, _)| file == name) {
                        Some((_, bytes)) => (200, bytes.clone()),
                        None => (404, Vec::new()),
                    }
                } else {
                    (404, Vec::new())
                };
                let head = format!(
                    "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = (&stream).write_all(head.as_bytes());
                let _ = (&stream).write_all(&body);
                common::http::finish(&stream);
            }
        });
        github
    }

    fn offer(&self, tag: &str, files: Files) {
        *self.tag.lock().unwrap() = tag.to_string();
        *self.files.lock().unwrap() = files;
    }
}

/// `Octet.apk` and its `.sig`, signed with `secret` for `version` and the
/// phone app's target.
fn signed(secret: &str, version: &str, bytes: &[u8]) -> Files {
    let dir = std::env::temp_dir().join(format!("octet-apk-{}", octet_core::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Octet.apk");
    std::fs::write(&file, bytes).unwrap();
    let signature = sign::sign_release_file(secret, &file, version, octet_connect::app::TARGET).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    vec![("Octet.apk".into(), bytes.to_vec()), ("Octet.apk.sig".into(), signature.into_bytes())]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connect_keeps_the_newest_phone_app_and_says_so() {
    let (secret, public) = sign::generate_keypair();
    let first: Vec<u8> = (0..700_000).map(|n| (n % 239) as u8).collect();
    let github = GitHub::start("v1.5.0", signed(&secret, "1.5.0", &first));
    let s = Harness::start_with(
        "connect-app",
        &[
            ("OCTET_UPDATE_API", &github.api),
            ("OCTET_UPDATE_REPO", "octet/test"),
            ("OCTET_UPDATE_PUBLIC_KEY", &public),
        ],
    )
    .await;
    let mut cleanup = Cleanup { homes: vec![s.paths.root().to_path_buf()], done: false };

    // Before there is a Connect here.
    let (worked, said) = octet(&s, &["connect", "app"]).await;
    assert!(!worked && said.contains("Connect is not set up on this computer."), "{said}");

    secrets::set_update_token(&s.paths, TOKEN).unwrap();
    let port = free_port();
    let address = format!("ws://127.0.0.1:{port}");
    ok(
        &s,
        &[
            "connect",
            "setup",
            "--name",
            "Server",
            "--port",
            &port.to_string(),
            "--address",
            &address,
            "--no-qr",
        ],
    )
    .await;

    // Connect looks at once when it starts, and keeps it.
    soon("the phone app to be kept", || async { octet_connect::app::held(&s.paths).is_some() }).await;
    let held = octet_connect::app::held(&s.paths).unwrap();
    assert_eq!((held.version.as_str(), held.size), ("1.5.0", first.len() as u64));
    assert_eq!(std::fs::read(octet_connect::app::file(&s.paths, "1.5.0")).unwrap(), first);
    let status = ok(&s, &["connect", "status"]).await;
    assert!(status.contains("  Phone app kept for your phones: 1.5.0."), "{status}");
    soon("what was found is written down", || async {
        ok(&s, &["connect", "app"]).await.contains("Last looked for a newer one")
    })
    .await;
    let app = ok(&s, &["connect", "app"]).await;
    assert!(
        app.starts_with("Phone app kept for your phones: 1.5.0.\nLast looked for a newer one just now."),
        "{app}"
    );

    // A phone asks Connect for it.
    let session = window(&s.paths);
    session.up().await.unwrap();
    let Answer::App(Some(told)) = session.ask(Ask::App).await.unwrap() else { panic!() };
    assert_eq!(told, held);

    // A newer one that is signed by somebody else: refused, nothing changes.
    let (other, _) = sign::generate_keypair();
    github.offer("v1.6.0", signed(&other, "1.6.0", b"not from Octet"));
    let (worked, said) = octet(&s, &["connect", "app", "--check"]).await;
    assert!(!worked, "{said}");
    assert_eq!(said.trim(), "octet: The phone app 1.6.0 failed its signature check, so it was not kept.");
    assert_eq!(octet_connect::app::held(&s.paths), Some(held.clone()));
    let app = ok(&s, &["connect", "app"]).await;
    assert!(app.contains("The phone app 1.6.0 failed its signature check, so it was not kept."), "{app}");

    // A release without the phone app: said, nothing changes.
    github.offer("v1.6.0", Vec::new());
    let (worked, said) = octet(&s, &["connect", "app", "--check"]).await;
    assert!(!worked && said.contains("The newest release (1.6.0) has no phone app in it"), "{said}");

    // The genuine one: fetched, and the older one goes.
    github.offer("v1.6.0", signed(&secret, "1.6.0", b"Octet 1.6.0 for phones"));
    let said = ok(&s, &["connect", "app", "--check"]).await;
    assert_eq!(said.trim(), "Fetched the phone app 1.6.0 and kept it for your phones.");
    assert!(!octet_connect::app::file(&s.paths, "1.5.0").exists());
    let Answer::App(Some(told)) = session.ask(Ask::App).await.unwrap() else { panic!() };
    assert_eq!(told.version, "1.6.0");
    let said = ok(&s, &["connect", "app", "--check"]).await;
    assert_eq!(said.trim(), "The phone app 1.6.0 is the newest one; Connect keeps it for your phones.");
    assert!(ok(&s, &["connect", "status"]).await.contains("Phone app kept for your phones: 1.6.0."));

    // The token went to GitHub, and nowhere Octet writes.
    assert!(github
        .asked
        .lock()
        .unwrap()
        .iter()
        .any(|line| line == &format!("Authorization: Bearer {TOKEN}")));
    drop(session);
    let _ = octet(&s, &["connect", "stop"]).await;
    let log = std::fs::read_to_string(s.paths.logs_dir().join("hub.log")).unwrap_or_default();
    assert!(
        log.contains(" UTC] connect: phone app: Fetched the phone app 1.5.0 and kept it for your phones."),
        "{log}"
    );
    let mut found = Vec::new();
    for entry in walk(s.paths.root()) {
        // Where the token itself is kept (`OCTET_SECRET_STORE=file`).
        if entry == s.paths.root().join("update-token") {
            continue;
        }
        if std::fs::read(&entry).is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains(TOKEN)) {
            found.push(entry);
        }
    }
    assert!(found.is_empty(), "the token is written in {found:?}");

    // Taking Connect off the computer takes the phone app it kept with it.
    assert!(octet_connect::app::dir(&s.paths).exists());
    let (ok, said) = octet(&s, &["connect", "remove", "--yes"]).await;
    assert!(ok, "{said}");
    assert!(!octet_connect::app::dir(&s.paths).exists(), "the phone app is still kept");
    assert!(!s.paths.connect_dir().exists(), "something of Connect is still there");
    cleanup.done = true;
    s.finish().await;
}

/// Every file under a folder.
fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files
}
