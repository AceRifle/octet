//! The browser's helper downloads Google's browser into Octet's own folder
//! (`BrowserOp::Install`), says how it goes, stops it when told, and stays
//! while it runs; with no browser at all, what is opened is refused with a
//! sentence for whoever asked.
//!
//! What is downloaded is a small made-up archive from a server on this
//! computer (the debug builds' stand-ins for Google's address, checksum and
//! size), never anything from the internet. One test also runs the real
//! browser from a download, when `OCTET_BROWSER_TEST_ZIP` names an archive
//! of Google's browser for testing for this computer (as Octet pins it);
//! it says in one line that it passes without running otherwise.
//!
//! Not on macOS: Octet downloads no browser there, it uses the one installed.
#![cfg(not(target_os = "macos"))]

mod common;

use std::time::{Duration, Instant};

use common::browser::{browser_log, kept, PretendEngine, Site};
use common::PATIENCE;
use octet_browser::download::testing::{serve, sha256, Serves};
use octet_browser::download::{platform, program_in};
use octet_browser::zip::testing::{archive, Made};
use octet_core::paths::Paths;
use octet_core::proto::{
    BrowserAnswer, BrowserCall, BrowserInstall, BrowserInstallStep, BrowserMessage, BrowserOp,
};

const NO_BROWSER_AI: &str =
    "No browser was found on this computer. Tell the user they can download one from the \
                             browser pane or with `octet browser install`.";
const NO_BROWSER_PERSON: &str =
    "No browser was found on this computer. Open the browser pane to download one.";
const DOWNLOADING: &str =
    "Google's browser is being downloaded for this computer. Try again when it is done.";

/// A made-up browser archive of about `size` bytes for this computer.
fn made_up(size: usize) -> Vec<u8> {
    let platform = platform().expect("these tests run where Octet downloads a browser");
    let program = program_in(platform).to_string_lossy().replace('\\', "/");
    let filler_name = format!("chrome-{platform}/filler.bin");
    let filler: Vec<u8> = (0..size as u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    archive(&[
        Made { name: &program, data: b"not really a browser", mode: Some(0o100755), deflate: false },
        Made { name: &filler_name, data: &filler, mode: Some(0o100644), deflate: false },
    ])
}

/// The helper's settings: download `content` from `url`, look at no
/// installed browser, leave after `idle` seconds with nothing open.
fn settings(url: &str, content: &[u8], version: &str, idle: &str) -> Vec<(String, String)> {
    [
        ("OCTET_BROWSER_DOWNLOAD_URL", url.to_string()),
        ("OCTET_BROWSER_DOWNLOAD_SHA256", sha256(content)),
        ("OCTET_BROWSER_DOWNLOAD_SIZE", content.len().to_string()),
        ("OCTET_BROWSER_DOWNLOAD_VERSION", version.to_string()),
        ("OCTET_BROWSER_IGNORE_INSTALLED", "1".to_string()),
        // A browser a person named for the tests is not this one.
        ("OCTET_BROWSER_BIN", String::new()),
        ("OCTET_BROWSER_IDLE_SECS", idle.to_string()),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_string(), value))
    .collect()
}

async fn start(paths: &Paths, settings: &[(String, String)]) -> PretendEngine {
    let env: Vec<(&str, &str)> =
        settings.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
    PretendEngine::start_with(paths, &env).await
}

fn home(name: &str) -> Paths {
    let root =
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    Paths::at(root.join("home"))
}

/// What is in the home's `browser` folder.
fn left(paths: &Paths) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(paths.root().join("browser"))
        .map(|entries| {
            entries.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Download, and wait until it is done.
async fn downloaded(engine: &mut PretendEngine) -> Result<BrowserAnswer, String> {
    let id = engine.send(BrowserOp::Install {}).await;
    engine.answer(id).await
}

fn install_said(step: BrowserInstallStep) -> impl Fn(&BrowserMessage) -> bool {
    move |message| matches!(message, BrowserMessage::Install(BrowserInstall { step: said, .. }) if *said == step)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_helper_downloads_says_how_it_goes_and_stays_while_it_runs() {
    common::setup(&[]);
    let paths = home("browser-download");
    // About four seconds at the server's pace, longer than the
    // helper stays with nothing open.
    let content = made_up(1_600_000);
    let url = serve(content.clone(), Serves::Slowly);
    let mut engine = start(&paths, &settings(&url, &content, "1.2.3.4", "2")).await;
    let began = Instant::now();

    let id = engine.send(BrowserOp::Install {}).await;
    // While it runs, the AI's pages are refused with a sentence that says so,
    // and a second download is refused.
    let refused = engine.ai("a", BrowserCall::Open { address: "http://127.0.0.1:9/".into() }).await;
    assert_eq!(refused.unwrap_err(), DOWNLOADING);
    let second = engine.ask(BrowserOp::Install {}).await;
    assert_eq!(second.unwrap_err(), "A download of the browser is already under way.");

    assert!(matches!(engine.answer(id).await, Ok(BrowserAnswer::Done {})));
    let took = began.elapsed();
    assert!(took > Duration::from_secs(3), "the made-up download took only {took:?}");
    // How it went was said, in order, its end before the answer.
    let BrowserMessage::Install(first) = engine.said(install_said(BrowserInstallStep::Fetching)).await else {
        unreachable!()
    };
    assert_eq!((first.total, first.version.as_str()), (content.len() as u64, "1.2.3.4"));
    engine.said(install_said(BrowserInstallStep::Checking)).await;
    engine.said(install_said(BrowserInstallStep::Unpacking)).await;
    engine.said(install_said(BrowserInstallStep::Done)).await;
    let platform = platform().unwrap();
    assert!(paths.root().join("browser").join(program_in(platform)).is_file());
    assert!(left(&paths).contains(&"downloaded.json".to_string()));
    assert!(!left(&paths).contains(&"download-temp".to_string()));

    // Done, and nothing open: it leaves (it did not while it downloaded).
    assert!(engine.helper_ended_within(PATIENCE).await, "the helper stayed");
    let log = browser_log(&paths);
    assert!(log.contains("downloading the browser, version 1.2.3.4, from http://127.0.0.1:"), "{log}");
    assert!(log.contains("the browser was downloaded: version 1.2.3.4"), "{log}");
    assert!(log.contains("leaving: no tab was open for 2 seconds"), "{log}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_is_stopped_when_told_and_leaves_nothing() {
    common::setup(&[]);
    let paths = home("browser-download-cancel");
    let content = made_up(2_000_000);
    let url = serve(content.clone(), Serves::Slowly);
    let mut engine = start(&paths, &settings(&url, &content, "1.2.3.4", "30")).await;

    let id = engine.send(BrowserOp::Install {}).await;
    let fetching = |message: &BrowserMessage| matches!(message, BrowserMessage::Install(BrowserInstall { step: BrowserInstallStep::Fetching, have, .. }) if *have > 0);
    engine.said(fetching).await;
    assert!(matches!(engine.ask(BrowserOp::InstallCancel {}).await, Ok(BrowserAnswer::Done {})));
    assert_eq!(engine.answer(id).await.unwrap_err(), "The download was stopped. Nothing was installed.");
    engine.said(install_said(BrowserInstallStep::Cancelled)).await;
    assert_eq!(left(&paths), ["download.lock", "helper.lock"], "nothing half-made is left");

    // A stop with nothing under way is no mistake.
    assert!(matches!(engine.ask(BrowserOp::InstallCancel {}).await, Ok(BrowserAnswer::Done {})));
    // With no browser, the AI and a person are each told what to do.
    let ai = engine.ai("a", BrowserCall::Open { address: "http://127.0.0.1:9/".into() }).await;
    assert_eq!(ai.unwrap_err(), NO_BROWSER_AI);
    let person = engine.person("a", 7, BrowserCall::Open { address: "http://127.0.0.1:9/".into() }).await;
    assert_eq!(person.unwrap_err(), NO_BROWSER_PERSON);
    // Nothing to remove is fine too.
    assert!(matches!(engine.ask(BrowserOp::RemoveDownload {}).await, Ok(BrowserAnswer::Done {})));
    engine.ask(BrowserOp::Quit {}).await.unwrap();
    assert!(engine.helper_ended_within(PATIENCE).await, "the helper stayed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_helper_that_is_told_to_leave_mid_download_leaves_nothing_behind() {
    common::setup(&[]);
    let paths = home("browser-download-quit");
    let content = made_up(2_000_000);
    let url = serve(content.clone(), Serves::Slowly);
    let mut engine = start(&paths, &settings(&url, &content, "1.2.3.4", "30")).await;
    let _id = engine.send(BrowserOp::Install {}).await;
    let fetching = |message: &BrowserMessage| matches!(message, BrowserMessage::Install(BrowserInstall { step: BrowserInstallStep::Fetching, have, .. }) if *have > 0);
    engine.said(fetching).await;
    let _ = engine.send(BrowserOp::Quit {}).await;
    assert!(engine.helper_ended_within(PATIENCE).await, "the helper stayed");
    assert_eq!(left(&paths), ["download.lock", "helper.lock"], "nothing half-made is left");
}

/// The real browser from a download: it is used, a new download replaces
/// it (its tabs close, with a sentence), and removing it leaves none.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_downloaded_browser_is_used_replaced_and_removed() {
    common::setup(&[]);
    let Some(zip) = std::env::var_os("OCTET_BROWSER_TEST_ZIP").filter(|zip| !zip.is_empty()) else {
        println!("browser-download-real: OCTET_BROWSER_TEST_ZIP names no archive; it passes without running");
        return;
    };
    let content = std::fs::read(zip).expect("cannot read OCTET_BROWSER_TEST_ZIP");
    let site = Site::start();
    let paths = Paths::at(kept("browser-download-real").join("home"));
    let url = serve(content.clone(), Serves::Everything);
    let mut engine = start(&paths, &settings(&url, &content, "158.0.8127.36", "600")).await;
    assert!(matches!(downloaded(&mut engine).await, Ok(BrowserAnswer::Done {})));

    let Ok(BrowserAnswer::Opened { .. }) = engine.ai("a", BrowserCall::Open { address: site.url("/") }).await
    else {
        panic!("the downloaded browser did not open the page")
    };
    let log = browser_log(&paths);
    assert!(!log.contains("OCTET_BROWSER_BIN"), "{log}");

    // A new download takes its place: the tabs close first, with why.
    assert!(matches!(downloaded(&mut engine).await, Ok(BrowserAnswer::Done {})));
    let replaced = "The browser was replaced by a newer one, so this thread's tabs closed. Opening a page starts it again.";
    let said = engine
        .said(|message| matches!(message, BrowserMessage::State(state) if state.thread == "a" && state.said.as_deref() == Some(replaced)))
        .await;
    assert!(matches!(said, BrowserMessage::State(_)));
    let Ok(BrowserAnswer::Tabs { tabs, .. }) = engine.ai("a", BrowserCall::Tabs {}).await else { panic!() };
    assert!(tabs.is_empty());
    // The next page uses the new one, without the helper starting again.
    let Ok(BrowserAnswer::Opened { .. }) = engine.ai("a", BrowserCall::Open { address: site.url("/") }).await
    else {
        panic!("the new browser did not open the page")
    };

    // Removed: its tabs close, and there is no browser any more.
    assert!(matches!(engine.ask(BrowserOp::RemoveDownload {}).await, Ok(BrowserAnswer::Done {})));
    let removed = "The browser Octet downloaded was removed, so this thread's tabs closed.";
    engine
        .said(|message| matches!(message, BrowserMessage::State(state) if state.thread == "a" && state.said.as_deref() == Some(removed)))
        .await;
    let platform = platform().unwrap();
    assert!(!paths.root().join("browser").join(format!("chrome-{platform}")).exists());
    let again = engine.ai("a", BrowserCall::Open { address: site.url("/") }).await;
    assert_eq!(again.unwrap_err(), NO_BROWSER_AI);
    engine.ask(BrowserOp::Quit {}).await.unwrap();
    assert!(engine.helper_ended_within(PATIENCE).await, "the helper stayed");
}
