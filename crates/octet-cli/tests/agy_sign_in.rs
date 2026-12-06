//! Whether Antigravity is signed in on this computer, as
//! `octet account add antigravity --existing` asks it: only the program's
//! own words, or a session it refuses as needing a sign-in, may say "no
//! login"; an answer that does not tell (as on a cold start) says that
//! Octet could not tell. The real engine, with the fake agent playing
//! `agy` (see its `agy::models` and `acp`).

mod common;

use common::*;

/// Shorter waits for every test of this program (debug builds only): each
/// half of the check 3 s instead of 45, a session's start 6 s instead of
/// 150.
const WAITS: [(&str, &str); 2] = [("OCTET_AGY_SIGN_IN_WAIT_MS", "3000"), ("OCTET_ACP_START_UNIT_MS", "40")];

const NO_LOGIN: &str = "This computer has no Antigravity login yet.";
const COULD_NOT_TELL: &str = "Octet could not tell whether Antigravity is signed in on this computer: ";
const CONNECTED: &str = "Connected Antigravity account";

/// A test's engine, with the fake Antigravity signed in (or not) and these
/// cues in Octet's home (a cue with a number holds seconds).
async fn start(name: &str, signed_in: bool, cues: &[(&str, &str)]) -> Harness {
    let h = Harness::start_with(name, &WAITS).await;
    std::fs::create_dir_all(h.agy_home()).unwrap();
    if signed_in {
        std::fs::write(h.agy_home().join("fake-login.json"), r#"{"email":"fake@example.com"}"#).unwrap();
    }
    for (cue, text) in cues {
        std::fs::write(h.paths.root().join(cue), text).unwrap();
    }
    h
}

/// `octet account add antigravity --existing`: whether it succeeded, and
/// what it printed.
fn add_existing(h: &Harness) -> (bool, String) {
    h.octet(&["account", "add", "antigravity", "--existing"])
}

/// It failed, saying that Octet could not tell, with this reason.
fn could_not_tell(said: (bool, String), why: &str) {
    let (ok, said) = said;
    assert!(!ok, "{said}");
    assert!(!said.contains(NO_LOGIN), "a check that did not tell said \"no login\": {said}");
    assert!(said.contains(&format!("{COULD_NOT_TELL}{why}. Try again.")), "{said}");
    assert!(!said.contains("could not check the Antigravity sign-in"), "said twice: {said}");
}

/// It connected the computer's sign-in.
fn connected(said: (bool, String)) {
    let (ok, said) = said;
    assert!(ok && said.contains(CONNECTED), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_its_own_words_or_a_refused_session_mean_no_login() {
    // Its words from `agy models`.
    let h = start("agy-signin-out", false, &[]).await;
    let (ok, said) = add_existing(&h);
    assert!(!ok && said.contains(NO_LOGIN), "{said}");
    h.finish().await;
    // A list that does not tell, and a session refused as needing a sign-in
    // (code -32603, "No browser is available here…").
    let h = start("agy-signin-refused", false, &[("fake-agy-models-empty", "")]).await;
    let (ok, said) = add_existing(&h);
    assert!(!ok && said.contains(NO_LOGIN), "{said}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_is_a_sign_in_whatever_else_it_says() {
    // A cold start that renewed a sign-in that had run out, and said so.
    let h = start("agy-signin-noisy", true, &[("fake-agy-models-noisy", "")]).await;
    connected(add_existing(&h));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_that_does_not_tell_is_followed_by_a_session() {
    for (name, cue) in
        [("agy-signin-failed", "fake-agy-models-fail"), ("agy-signin-empty", "fake-agy-models-empty")]
    {
        let h = start(name, true, &[(cue, "")]).await;
        connected(add_existing(&h));
        h.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_list_is_said_as_not_known() {
    let h = start("agy-signin-slow-list", true, &[("fake-agy-models-slow", "8")]).await;
    could_not_tell(add_existing(&h), "it took too long to list its models");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_does_not_open_is_said_as_not_known() {
    // Slower than the check waits.
    let h = start(
        "agy-signin-slow-session",
        true,
        &[("fake-agy-models-fail", ""), ("fake-acp-slow-session", "8")],
    )
    .await;
    could_not_tell(add_existing(&h), "it took too long to open a session");
    h.finish().await;
    // Refused for another reason than a sign-in.
    let h = start(
        "agy-signin-session-fails",
        true,
        &[("fake-agy-models-empty", ""), ("fake-agy-session-fails", "")],
    )
    .await;
    could_not_tell(add_existing(&h), "it could not open a session (the model service is busy (fake))");
    h.finish().await;
    // Its ACP mode stops before the handshake.
    let h =
        start("agy-signin-acp-broken", true, &[("fake-agy-models-fail", ""), ("fake-agy-acp-broken", "")])
            .await;
    could_not_tell(add_existing(&h), "it stopped before it opened a session");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_its_acp_mode_a_list_that_does_not_tell_is_not_known() {
    let h = start("agy-signin-no-acp", true, &[("fake-agy-models-fail", ""), ("fake-agy-no-acp", "")]).await;
    could_not_tell(
        add_existing(&h),
        "it did not list its models (Error: could not fetch the models: context deadline exceeded (fake))",
    );
    h.finish().await;
}
