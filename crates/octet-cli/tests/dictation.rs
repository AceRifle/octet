//! Dictation for a phone: a recording handed to an engine in pieces
//! (`dictation_put`) and written down there (`dictation_write`), by the
//! speech helper or by a service on the internet with the key of one of
//! the engine's API-key accounts.
//!
//! The helper is the stand-in (the fake agent as `__transcribe`, through
//! `OCTET_TRANSCRIBE_BIN`) or the real `octet __transcribe` without a speech
//! engine; the service is a stand-in on this computer
//! (`OCTET_CLOUD_SPEECH_URL`). No speech model, no microphone and no
//! service on the internet are involved: every engine here is started with
//! a proxy that leads nowhere, so that even the list of an API-key
//! account's models is never asked of the real service.

mod common;

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use common::*;
use octet_core::model::AccountKind;
use octet_core::paths::Paths;
use octet_core::proto::{DictationPlace, Request, Response, ATTACHMENT_PUT_PIECE};
use octet_engine::{Client, NewAccount, Notifications};

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// What the stand-in service answers: a phrase found nowhere else.
const PHRASE: &str = "Seventeen violet herons crossed the quiet harbour";
/// What a recording's sound is made of, so that it can be looked for.
const SOUND: &[u8; 12] = b"SOUND-OF-T8-";

/// One engine of its own, started with what this test says.
struct Machine {
    paths: Paths,
    client: Client,
    _notifications: Notifications,
    engine: std::process::Child,
    /// The first line of every request the engine tried to send out to the
    /// internet: it went to a proxy on this computer that sends nothing on.
    proxied: Arc<Mutex<Vec<String>>>,
}

/// A proxy that takes every request and sends none of it on.
fn nowhere() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let record = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let mut line = String::new();
            let _ = BufReader::new(stream).read_line(&mut line);
            record.lock().unwrap().push(line.trim().to_string());
        }
    });
    (address, seen)
}

impl Machine {
    async fn start(name: &str, env: &[(&str, OsString)]) -> Machine {
        setup(&[]);
        let unique =
            format!("dictation-{name}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed));
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(unique);
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths::at(root.join("home"));
        paths.ensure().unwrap();
        std::fs::create_dir_all(paths.logs_dir()).unwrap();
        let log = std::fs::File::create(paths.logs_dir().join("engine.log")).unwrap();
        let (proxy, proxied) = nowhere();
        let mut command = std::process::Command::new(octet_binary());
        command
            .arg("__engine")
            .env("OCTET_HOME", paths.root())
            // Nothing reaches the internet: not even an API-key account's
            // list of models (asked of the real service when the account has
            // no address of its own).
            .env("HTTPS_PROXY", &proxy)
            .env("HTTP_PROXY", &proxy)
            .env("ALL_PROXY", &proxy)
            .env("NO_PROXY", "127.0.0.1,localhost")
            .env_remove("OCTET_TRANSCRIBE_BIN")
            .env_remove("OCTET_CLOUD_SPEECH_URL")
            .env_remove("OCTET_DICTATION_QUIET_SECS")
            .stdin(std::process::Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log);
        for (key, value) in env {
            command.env(key, value);
        }
        let engine = command.spawn().expect("the engine did not start");
        let deadline = Instant::now() + PATIENCE;
        let (client, notifications) = loop {
            if let Ok(Some(connected)) = octet_engine::client::connect_existing(&paths).await {
                break connected;
            }
            assert!(Instant::now() < deadline, "the engine never answered");
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        Machine { paths, client, _notifications: notifications, engine, proxied }
    }

    async fn ask(&self, request: Request) -> Result<Response, String> {
        self.client.request(request).await.map_err(|err| format!("{err:#}"))
    }

    /// Hand a recording over in pieces, the first one twice (as after a
    /// connection that was lost).
    async fn put(&self, id: &str, sound: &[u8]) {
        let packed = base64::engine::general_purpose::STANDARD.encode(sound);
        let pieces: Vec<&str> = packed
            .as_bytes()
            .chunks(ATTACHMENT_PUT_PIECE)
            .map(|piece| std::str::from_utf8(piece).unwrap())
            .collect();
        for (index, piece) in pieces.iter().enumerate() {
            let put =
                || Request::DictationPut { id: id.into(), index: index as u32, data: piece.to_string() };
            assert!(matches!(self.ask(put()).await, Ok(Response::Ok)), "piece {index}");
            if index == 0 {
                assert!(matches!(self.ask(put()).await, Ok(Response::Ok)), "piece {index} again");
            }
        }
    }

    async fn write(&self, id: &str, place: DictationPlace, language: Option<&str>) -> Result<String, String> {
        let asked = Request::DictationWrite {
            id: id.into(),
            place,
            language: language.map(str::to_string),
            words: vec!["Octet".into()],
        };
        match self.ask(asked).await? {
            Response::Text { text } => Ok(text),
            other => panic!("not an answer of text: {other:?}"),
        }
    }

    async fn api_key_account(&self, provider: &str, name: &str) {
        self.client
            .add_account(NewAccount {
                provider: provider.into(),
                kind: AccountKind::ApiKey,
                label: name.into(),
                id: Some(format!("acct-{name}")),
                profile_dir: None,
                identity: None,
                base_url: None,
            })
            .await
            .expect("could not add the account");
    }

    /// Stop the engine; then nothing of `needles` may be anywhere in its
    /// home: not in a log, the event log, the database or another file.
    async fn finish_and_search(mut self, needles: &[&[u8]]) {
        let _ = octet_engine::stop_engine(&self.paths, false).await;
        let deadline = Instant::now() + PATIENCE;
        while self.engine.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "the engine did not stop");
            std::thread::sleep(Duration::from_millis(50));
        }
        let mut files = Vec::new();
        walk(self.paths.root(), &mut files);
        assert!(files.iter().any(|file| file.ends_with("engine.log")), "the engine's log is searched too");
        for file in files {
            let Ok(bytes) = std::fs::read(&file) else { continue };
            for needle in needles {
                assert!(
                    !bytes.windows(needle.len()).any(|window| window == *needle),
                    "{} holds {:?}",
                    file.display(),
                    String::from_utf8_lossy(needle)
                );
            }
        }
    }
}

fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, files);
        } else {
            files.push(path);
        }
    }
}

/// A recording of `seconds` whose bytes are [`SOUND`] over and over.
fn recording(seconds: usize) -> Vec<u8> {
    SOUND.iter().copied().cycle().take(16_000 * 2 * seconds).collect()
}

/// What of a recording is looked for afterwards: its bytes and its base64.
fn traces(sound: &[u8]) -> Vec<Vec<u8>> {
    let packed = base64::engine::general_purpose::STANDARD.encode(sound);
    vec![SOUND.to_vec(), packed.as_bytes()[..48].to_vec()]
}

fn computer(model: Option<&str>) -> DictationPlace {
    DictationPlace::Computer { model: model.map(str::to_string) }
}

fn by_service(provider: &str, account: &str) -> DictationPlace {
    DictationPlace::Service { provider: provider.into(), account: account.into(), model: None }
}

/// The stand-in for the speech services: answers every recording with
/// [`PHRASE`], after `delay` milliseconds, and remembers what it was sent.
struct Service {
    base: String,
    asked: Arc<Mutex<Vec<Asked>>>,
    delay: Arc<AtomicU64>,
}

#[derive(Clone, Debug)]
struct Asked {
    path: String,
    authorization: String,
    wav: bool,
}

impl Service {
    fn start() -> Service {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked: Arc<Mutex<Vec<Asked>>> = Arc::default();
        let delay = Arc::new(AtomicU64::new(0));
        let (record, wait) = (asked.clone(), delay.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                // Through the stream itself, never a copy of it (see `common::http`).
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap_or_default();
                let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
                let (mut length, mut authorization) = (0usize, String::new());
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                        break;
                    }
                    let (name, value) = header.split_once(':').unwrap_or_default();
                    match name.to_ascii_lowercase().as_str() {
                        "content-length" => length = value.trim().parse().unwrap_or(0),
                        "authorization" => authorization = value.trim().to_string(),
                        _ => {}
                    }
                }
                let mut body = vec![0u8; length];
                let _ = reader.read_exact(&mut body);
                let wav = body.windows(4).any(|window| window == b"RIFF");
                record.lock().unwrap().push(Asked { path, authorization, wav });
                std::thread::sleep(Duration::from_millis(wait.load(Ordering::SeqCst)));
                let answer = serde_json::json!({ "text": PHRASE }).to_string();
                let _ = write!(
                    &stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n{answer}",
                    answer.len()
                );
                common::http::finish(&stream);
            }
        });
        Service { base, asked, delay }
    }

    fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }
}

fn stand_in_helper() -> (&'static str, OsString) {
    ("OCTET_TRANSCRIBE_BIN", fake_agent().into_os_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recording_in_pieces_is_written_down_by_the_helper_and_kept_nowhere() {
    let machine = Machine::start("helper", &[stand_in_helper()]).await;
    // Eight seconds: two pieces.
    let sound = recording(8);
    machine.put("rec-1", &sound).await;
    let text = machine.write("rec-1", computer(Some("parakeet-ultra")), Some("sv")).await;
    assert_eq!(text, Ok("heard 128000 samples in sv; words: Octet".to_string()));
    // Dropped with the answer: asked again, it is not here any more.
    assert_eq!(
        machine.write("rec-1", computer(Some("parakeet-ultra")), None).await,
        Err("That recording is not here any more. Record it again.".into())
    );
    // A piece sent again after the answer is nothing, and holds nothing.
    let again = Request::DictationPut { id: "rec-1".into(), index: 0, data: "AAAA".into() };
    assert!(matches!(machine.ask(again).await, Ok(Response::Ok)));
    assert!(machine.write("rec-1", computer(None), None).await.is_err());

    // No model named, and none on this computer: said plainly, the helper is not asked.
    machine.put("rec-2", &recording(1)).await;
    assert_eq!(
        machine.write("rec-2", computer(None), None).await,
        Err("There is no speech model on this computer yet. Download one in Octet on this computer, \
             under Settings → Voice."
            .into())
    );
    // A model Octet does not know.
    machine.put("rec-3", &recording(1)).await;
    assert_eq!(
        machine.write("rec-3", computer(Some("huge")), None).await,
        Err("Octet does not know a speech model called \"huge\".".into())
    );
    // A piece that did not arrive, and one too large.
    let skipped = Request::DictationPut { id: "rec-4".into(), index: 1, data: "AAAA".into() };
    assert_eq!(
        machine.ask(skipped).await.unwrap_err(),
        "A piece of the recording did not arrive, so the recording was not taken. Record it again."
    );
    let large =
        Request::DictationPut { id: "rec-4".into(), index: 0, data: "A".repeat(ATTACHMENT_PUT_PIECE + 4) };
    assert!(machine.ask(large).await.unwrap_err().contains("larger than 256 KB"));
    // An empty recording is no words, and needs no helper.
    let empty = Request::DictationPut { id: "rec-5".into(), index: 0, data: String::new() };
    assert!(matches!(machine.ask(empty).await, Ok(Response::Ok)));
    assert_eq!(machine.write("rec-5", computer(Some("parakeet-ultra")), None).await, Ok(String::new()));

    // The list of speech models, as a phone's Settings → Voice gets it.
    let Ok(Response::SpeechModels(models)) = machine.ask(Request::SpeechModels {}).await else {
        panic!("no list of speech models")
    };
    let ids: Vec<&str> = models.iter().map(|model| model.id.as_str()).collect();
    assert!(ids.contains(&"parakeet-ultra") && ids.contains(&"canary-1b-v2"), "{ids:?}");
    assert!(models.iter().all(|model| !model.downloaded));

    let mut needles = traces(&sound);
    needles.push(b"heard 128000 samples".to_vec());
    let needles: Vec<&[u8]> = needles.iter().map(Vec::as_slice).collect();
    machine.finish_and_search(&needles).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_service_writes_it_down_with_the_key_of_an_api_key_account_of_this_machine() {
    let service = Service::start();
    let machine = Machine::start("service", &[("OCTET_CLOUD_SPEECH_URL", service.base.clone().into())]).await;
    machine.api_key_account("openai-api", "api-a").await;
    machine.api_key_account("anthropic-api", "api-b").await;
    // The accounts' lists of models were asked for, and went nowhere.
    let deadline = Instant::now() + PATIENCE;
    while !machine.proxied.lock().unwrap().iter().any(|line| line.starts_with("CONNECT api.openai.com:443")) {
        assert!(Instant::now() < deadline, "the list of models was never asked for");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // The wrong kind of account, or one this machine does not have: refused
    // before anything goes to the service.
    let refusal =
        "That account cannot be used for dictation with OpenAI. Choose another in Settings → Voice.";
    for account in ["acct-api-b", "acct-nobody", ""] {
        let id = format!("rec-1{account}");
        machine.put(&id, &recording(1)).await;
        assert_eq!(machine.write(&id, by_service("openai", account), None).await, Err(refusal.into()));
        // The recording went with the answer.
        assert!(machine.write(&id, by_service("openai", "acct-api-a"), None).await.is_err());
    }
    machine.put("rec-2", &recording(1)).await;
    assert_eq!(
        machine.write("rec-2", by_service("azure", "acct-api-a"), None).await,
        Err("Octet does not know a speech service called \"azure\".".into())
    );
    assert!(service.asked().is_empty(), "nothing reached the service: {:?}", service.asked());

    // The right one: the recording goes to the service, with that account's key.
    let sound = recording(3);
    machine.put("rec-3", &sound).await;
    let text = machine.write("rec-3", by_service("openai", "acct-api-a"), Some("en")).await;
    assert_eq!(text, Ok(PHRASE.to_string()));
    let asked = service.asked();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0].path, "/v1/audio/transcriptions");
    assert_eq!(asked[0].authorization, format!("Bearer {API_KEY}"));
    assert!(asked[0].wav, "the recording travelled as a WAV file");

    // OpenRouter's list of speech models is asked by the machine.
    let listed = machine.ask(Request::CloudSpeechModels {}).await;
    assert_eq!(listed.unwrap_err(), "OpenRouter's list of speech models could not be fetched. Try again.");

    let mut needles = traces(&sound);
    needles.push(PHRASE.as_bytes().to_vec());
    needles.push(API_KEY.as_bytes().to_vec());
    let needles: Vec<&[u8]> = needles.iter().map(Vec::as_slice).collect();
    machine.finish_and_search(&needles).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recording_given_up_while_it_is_written_down_answers_stopped() {
    let service = Service::start();
    let machine =
        Machine::start("stop", &[stand_in_helper(), ("OCTET_CLOUD_SPEECH_URL", service.base.clone().into())])
            .await;
    machine.api_key_account("openai-api", "api-a").await;
    let machine = Arc::new(machine);

    // The helper hangs on this one; giving it up stops it.
    std::fs::write(machine.paths.root().join("fake-speech-hang"), "").unwrap();
    machine.put("rec-1", &recording(2)).await;
    let writing = {
        let machine = machine.clone();
        tokio::spawn(async move { machine.write("rec-1", computer(Some("parakeet-ultra")), None).await })
    };
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(!writing.is_finished(), "it is still being written down");
    let stopped_at = Instant::now();
    assert!(matches!(machine.ask(Request::DictationStop { id: "rec-1".into() }).await, Ok(Response::Ok)));
    assert_eq!(writing.await.unwrap(), Err("Stopped.".into()));
    assert!(stopped_at.elapsed() < Duration::from_secs(5), "it took {:?}", stopped_at.elapsed());
    // The next one works: a fresh helper.
    std::fs::remove_file(machine.paths.root().join("fake-speech-hang")).unwrap();
    machine.put("rec-2", &recording(1)).await;
    assert_eq!(
        machine.write("rec-2", computer(Some("parakeet-ultra")), Some("en")).await,
        Ok("heard 16000 samples in en; words: Octet".into())
    );

    // Given up before it was written down: dropped, and the rest refused.
    machine.put("rec-3", &recording(1)).await;
    assert!(matches!(machine.ask(Request::DictationStop { id: "rec-3".into() }).await, Ok(Response::Ok)));
    assert_eq!(machine.write("rec-3", computer(Some("parakeet-ultra")), None).await, Err("Stopped.".into()));

    // A service cannot be stopped half-way: its answer is dropped.
    service.delay.store(1500, Ordering::SeqCst);
    machine.put("rec-4", &recording(1)).await;
    let writing = {
        let machine = machine.clone();
        tokio::spawn(async move { machine.write("rec-4", by_service("openai", "acct-api-a"), None).await })
    };
    let deadline = Instant::now() + PATIENCE;
    while service.asked().is_empty() {
        assert!(Instant::now() < deadline, "the service was never asked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(matches!(machine.ask(Request::DictationStop { id: "rec-4".into() }).await, Ok(Response::Ok)));
    assert_eq!(writing.await.unwrap(), Err("Stopped.".into()));

    let machine = Arc::into_inner(machine).expect("nothing else holds the machine");
    let needles = [PHRASE.as_bytes(), SOUND.as_slice()];
    machine.finish_and_search(&needles).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recording_nobody_finished_is_dropped_after_its_time() {
    let machine =
        Machine::start("quiet", &[stand_in_helper(), ("OCTET_DICTATION_QUIET_SECS", "2".into())]).await;
    machine.put("rec-1", &recording(1)).await;
    // Nothing is heard of it for longer than it may stay.
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(
        machine.write("rec-1", computer(Some("parakeet-ultra")), None).await,
        Err("That recording is not here any more. Record it again.".into())
    );
    // One that is finished in time is written down.
    machine.put("rec-2", &recording(1)).await;
    assert_eq!(
        machine.write("rec-2", computer(Some("parakeet-ultra")), None).await,
        Ok("heard 16000 samples in any language; words: Octet".into())
    );
    machine.finish_and_search(&[SOUND.as_slice()]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_build_without_the_speech_engine_answers_the_helpers_own_sentence() {
    // The real `octet __transcribe` (this test build has no speech engine).
    let machine = Machine::start("real", &[]).await;
    machine.put("rec-1", &recording(1)).await;
    assert_eq!(
        machine.write("rec-1", computer(Some("parakeet-ultra")), Some("sv")).await,
        Err("That speech model is not downloaded yet. Download it in Settings → Voice.".into())
    );
    machine.finish_and_search(&[SOUND.as_slice()]).await;
}
