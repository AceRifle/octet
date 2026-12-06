//! Dictation below the app: the speech helper as a process of its own.
//!
//! `octet_speech::client::Helper` is what the app will use. Here it is
//! pointed at the stand-in (the fake agent started as `__transcribe`, with
//! a pretend engine) and at the real `octet __transcribe`. No speech model,
//! no microphone and no network are involved.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use common::*;
use octet_speech::client::{Helper, Request, STOPPED};

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// A scratch Octet home for one test. (No engine is started: the helper
/// needs none.)
fn home(name: &str) -> PathBuf {
    let unique = format!("speech-{name}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed));
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(unique).join("home");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    home
}

fn request<'a>(
    model: &'a str,
    language: Option<&'a str>,
    words: &'a [String],
    samples: &'a [i16],
) -> Request<'a> {
    Request { model, language, words, samples }
}

/// Wait until a helper's process is gone (seen while the helper held it:
/// its number is not handed on before).
fn gone(seen: process::Seen) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while seen.runs() {
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

#[test]
fn a_recording_comes_back_as_text_from_one_helper() {
    let home = home("text");
    let mut helper = Helper::new(fake_agent(), Some(home.clone()));
    assert_eq!(helper.pid(), None, "nothing is started before it is needed");

    let sound = vec![0i16; 16_000];
    let words = ["Octet".to_string(), "Codex".to_string()];
    let text = helper.transcribe(&request("canary-1b-v2", Some("sv"), &words, &sound), PATIENCE).unwrap();
    assert_eq!(text, "heard 16000 samples in sv; words: Octet, Codex");
    let pid = helper.pid().expect("the helper is kept");
    let held = process::Seen::now(pid);

    // The next one goes to the same helper.
    let text = helper.transcribe(&request("parakeet-ultra", None, &[], &sound[..800]), PATIENCE).unwrap();
    assert_eq!(text, "heard 800 samples in any language");
    assert_eq!(helper.pid(), Some(pid));

    // A long recording (five minutes) arrives whole.
    let long = vec![1i16; 16_000 * 300];
    let text = helper.transcribe(&request("parakeet-ultra", Some("en"), &[], &long), PATIENCE).unwrap();
    assert_eq!(text, "heard 4800000 samples in en");
    assert_eq!(helper.pid(), Some(pid));

    helper.stop();
    assert_eq!(helper.pid(), None);
    assert!(gone(held), "stopping the helper ends its process");
}

#[test]
fn a_helper_that_does_not_answer_is_stopped_and_the_next_request_works() {
    let home = home("hang");
    let mut helper = Helper::new(fake_agent(), Some(home.clone()));
    let sound = vec![0i16; 1_600];
    helper.transcribe(&request("parakeet-ultra", None, &[], &sound), PATIENCE).unwrap();
    let pid = helper.pid().unwrap();
    let held = process::Seen::now(pid);

    std::fs::write(home.join("fake-speech-hang"), "").unwrap();
    let started = Instant::now();
    let err =
        helper.transcribe(&request("parakeet-ultra", None, &[], &sound), Duration::from_secs(1)).unwrap_err();
    assert_eq!(err, "The speech helper did not answer in time and was stopped. Try again.");
    assert!(started.elapsed() >= Duration::from_secs(1));
    assert!(started.elapsed() < Duration::from_secs(8), "it took {:?}", started.elapsed());
    assert_eq!(helper.pid(), None);
    assert!(gone(held), "the helper that hung is gone");

    std::fs::remove_file(home.join("fake-speech-hang")).unwrap();
    let text = helper.transcribe(&request("parakeet-ultra", None, &[], &sound), PATIENCE).unwrap();
    assert_eq!(text, "heard 1600 samples in any language");
    assert_ne!(helper.pid(), Some(pid), "a fresh helper answered");
}

#[test]
fn a_transcription_is_stopped_from_another_thread_and_the_next_request_works() {
    let home = home("stop");
    let mut helper = Helper::new(fake_agent(), Some(home.clone()));
    let stopper = helper.stopper();
    // Nothing runs yet: stopping does nothing, and is not held against the next request.
    stopper.stop();
    let sound = vec![0i16; 1_600];
    let text = helper.transcribe(&request("parakeet-ultra", None, &[], &sound), PATIENCE).unwrap();
    assert_eq!(text, "heard 1600 samples in any language");
    let pid = helper.pid().unwrap();
    let held = process::Seen::now(pid);

    // A helper that would never answer, waited for on a thread of its own.
    std::fs::write(home.join("fake-speech-hang"), "").unwrap();
    let waiting = std::thread::spawn(move || {
        let sound = vec![0i16; 1_600];
        let answer = helper.transcribe(&request("parakeet-ultra", None, &[], &sound), PATIENCE);
        (helper, answer)
    });
    std::thread::sleep(Duration::from_millis(500));
    assert!(!waiting.is_finished(), "it is still being waited for");
    let stopped_at = Instant::now();
    stopper.stop();
    let (mut helper, answer) = waiting.join().unwrap();
    assert_eq!(answer, Err(STOPPED.to_string()));
    assert_eq!(STOPPED, "Stopped.");
    assert!(stopped_at.elapsed() < Duration::from_secs(2), "it took {:?}", stopped_at.elapsed());
    assert_eq!(helper.pid(), None);
    assert!(gone(held), "the helper that was stopped is gone");

    std::fs::remove_file(home.join("fake-speech-hang")).unwrap();
    let text = helper.transcribe(&request("parakeet-ultra", Some("en"), &[], &sound), PATIENCE).unwrap();
    assert_eq!(text, "heard 1600 samples in en");
    let fresh = helper.pid().expect("a fresh helper answered");
    let fresh_held = process::Seen::now(fresh);
    assert_ne!(fresh, pid);

    // Stopped while it had nothing to do: the next request starts another.
    stopper.stop();
    assert!(gone(fresh_held));
    let text = helper.transcribe(&request("parakeet-ultra", None, &[], &sound), PATIENCE).unwrap();
    assert_eq!(text, "heard 1600 samples in any language");
}

#[test]
fn a_helper_that_falls_over_is_said_plainly_and_the_next_request_works() {
    let home = home("die");
    let mut helper = Helper::new(fake_agent(), Some(home.clone()));
    let sound = vec![0i16; 1_600];

    std::fs::write(home.join("fake-speech-die"), "").unwrap();
    let started = Instant::now();
    let err = helper.transcribe(&request("parakeet-ultra", None, &[], &sound), PATIENCE).unwrap_err();
    assert_eq!(err, "The speech helper stopped unexpectedly. Try again.");
    assert!(started.elapsed() < Duration::from_secs(30), "it did not wait for the limit");
    assert_eq!(helper.pid(), None);

    std::fs::remove_file(home.join("fake-speech-die")).unwrap();
    let text = helper.transcribe(&request("parakeet-ultra", Some("en"), &[], &sound), PATIENCE).unwrap();
    assert_eq!(text, "heard 1600 samples in en");

    // Falling over in the middle of things, with a helper that had answered.
    let pid = helper.pid().unwrap();
    let held = process::Seen::now(pid);
    std::fs::write(home.join("fake-speech-die"), "").unwrap();
    let err = helper.transcribe(&request("parakeet-ultra", None, &[], &sound), PATIENCE).unwrap_err();
    assert_eq!(err, "The speech helper stopped unexpectedly. Try again.");
    assert!(gone(held));
}

#[test]
fn the_real_helper_says_what_it_cannot_do_and_keeps_running() {
    let home = home("real");
    let mut helper = Helper::new(octet_binary(), Some(home.clone()));
    let sound = vec![0i16; 1_600];

    let err = helper.transcribe(&request("huge", None, &[], &sound), PATIENCE).unwrap_err();
    assert_eq!(err, "Octet does not know a speech model called \"huge\".");
    let pid = helper.pid().expect("an answer that is an error leaves the helper running");
    let held = process::Seen::now(pid);

    for model in ["parakeet-ultra", "whisper-tiny.en"] {
        let err = helper.transcribe(&request(model, Some("sv"), &[], &sound), PATIENCE).unwrap_err();
        assert_eq!(err, "That speech model is not downloaded yet. Download it in Settings → Voice.");
    }
    assert_eq!(helper.pid(), Some(pid), "the same helper answered all three");

    // The helper made nothing in the home folder it was given.
    assert_eq!(std::fs::read_dir(&home).unwrap().count(), 0);

    // Letting go of the helper stops it.
    drop(helper);
    assert!(gone(held));
}
