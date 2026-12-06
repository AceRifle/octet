//! Signing in without a code at the computer itself, for a program whose
//! ACP mode can do that (`ProviderSpec::browser_sign_in`: Antigravity).
//!
//! The program is started exactly as a thread starts it, shakes hands, and
//! is asked to sign in with the method it lists itself. It opens the
//! browser and receives the answer on the computer by itself: Octet opens
//! nothing, listens on nothing, and is never handed an address or a code;
//! it only waits. A session then shows whether somebody is signed in, the
//! way a thread would find out, and the program is stopped with everything
//! it started, whatever came of it.
//!
//! Only the sign-in the person asked for does this (`octet_accounts::guided`,
//! at the computer). A thread never does: it never opens a browser by
//! itself (`ProviderSpec::authenticate`).
//!
//! What the program prints besides the protocol is handed on line by line
//! (`Heard::Line`), in memory only, for the caller to pick the vendor's page
//! out of; nothing of it is kept or written to a log here.

use std::future::Future;
use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::mpsc;

use super::{command, initialize, is_auth};
use crate::process::kill_tree;
use crate::provider::{BrowserSignIn, ProviderSpec};
use crate::rpc::{self, Incoming, Rpc, RpcError, METHOD_NOT_FOUND};

/// Where and for how long the sign-in runs.
pub struct BrowserPlace<'a> {
    /// The folder it is started in: the sign-in's own.
    pub cwd: &'a Path,
    /// Where its own folder for temporary files is made, as for a thread.
    pub temp_root: &'a Path,
    /// How long `authenticate` may take: as long as a person needs.
    pub limit: Duration,
}

/// What the caller hears while the sign-in goes on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    /// It shook hands and was asked to sign in: it opens the browser now.
    Asked,
    /// A whole line it printed that is not part of the protocol.
    Line(String),
}

/// Why the program cannot sign in without a code here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Instead {
    /// It answered that it cannot open a browser where it runs.
    NoBrowser,
    /// It has no such way of signing in: it does not list the method, or
    /// answers "method not found" (an older version).
    NoMethod,
    /// It could not be started over ACP, or did not shake hands.
    NotStarted,
}

/// What came of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserEnd {
    /// It signed in, and a session could be opened: somebody is signed in.
    SignedIn,
    /// It cannot sign in this way here: the code way instead.
    CodeInstead(Instead),
    /// It did not go through: one sentence for the person.
    Failed(String),
    /// It was not finished within the limit.
    TimedOut,
    /// It was given up (`stop` came).
    Stopped,
}

/// Sign the program in without a code (see the module's text). `heard`
/// hears that it was asked and what it printed; `stop` gives it up. The
/// program and everything it started are stopped before this returns.
pub async fn sign_in_in_browser(
    spec: &ProviderSpec,
    place: BrowserPlace<'_>,
    heard: mpsc::UnboundedSender<Heard>,
    stop: impl Future<Output = ()>,
) -> BrowserEnd {
    let Some(way) = spec.browser_sign_in.as_ref() else { return BrowserEnd::CodeInstead(Instead::NoMethod) };
    // As a thread starts it: program, arguments, environment, its own
    // folder for temporary files (kept until it has stopped).
    let flags = super::probe::listed_flags(spec).await;
    let Ok((cmd, temp)) = command(spec, &flags, None, place.cwd, Some(place.temp_root)) else {
        return BrowserEnd::CodeInstead(Instead::NotStarted);
    };
    // Its whole tree is stopped at the end.
    #[cfg(unix)]
    let cmd = {
        let mut cmd = cmd;
        cmd.process_group(0);
        cmd
    };
    let (tap, mut lines) = mpsc::unbounded_channel();
    let Ok(rpc::Server { mut child, rpc, mut incoming }) = rpc::start_tapped(cmd, spec.name, true, Some(tap))
    else {
        return BrowserEnd::CodeInstead(Instead::NotStarted);
    };
    let pid = child.id();
    let talk = talk(spec, way, &rpc, &place, &heard);
    tokio::pin!(talk);
    tokio::pin!(stop);
    let ended = loop {
        tokio::select! {
            ended = &mut talk => break ended,
            () = &mut stop => break BrowserEnd::Stopped,
            Some(line) = lines.recv() => {
                let _ = heard.send(Heard::Line(line));
            }
            Some(message) = incoming.recv() => {
                // It has nothing to ask of Octet during a sign-in.
                if let Incoming::Request { id, method, .. } = message {
                    let _ = rpc.respond_error(&id, &format!("Octet does not offer `{method}`")).await;
                }
            }
        }
    };
    kill_tree(pid, &mut child).await;
    drop(temp);
    ended
}

/// The conversation itself: the handshake, the sign-in, and a session to
/// see that somebody is signed in.
async fn talk(
    spec: &ProviderSpec,
    way: &BrowserSignIn,
    rpc: &Rpc,
    place: &BrowserPlace<'_>,
    heard: &mpsc::UnboundedSender<Heard>,
) -> BrowserEnd {
    let Ok(about) = initialize(spec, rpc).await else { return BrowserEnd::CodeInstead(Instead::NotStarted) };
    if !lists(&about, way.method) {
        return BrowserEnd::CodeInstead(Instead::NoMethod);
    }
    let _ = heard.send(Heard::Asked);
    // The call's own limit is a little longer, so that it is this one that
    // ends it.
    let asked =
        rpc.call_for("authenticate", json!({ "methodId": way.method }), place.limit + Duration::from_secs(5));
    match tokio::time::timeout(place.limit, asked).await {
        Err(_) => return BrowserEnd::TimedOut,
        Ok(Err(error)) => return refused(spec, way, &error),
        Ok(Ok(_)) => {}
    }
    // Whether somebody is signed in now, as a thread finds out.
    let opened =
        rpc.call_for("session/new", json!({ "cwd": place.cwd, "mcpServers": [] }), spec.start_wait()).await;
    match opened {
        Ok(answer) if answer["sessionId"].is_string() => BrowserEnd::SignedIn,
        Err(error) if is_auth(&error) => BrowserEnd::Failed(format!(
            "{} said the sign-in went through, but nobody is signed in to it on this computer, so no account was added.",
            spec.name
        )),
        Ok(_) => BrowserEnd::Failed(format!("Octet could not check the {} sign-in.", spec.name)),
        Err(error) => BrowserEnd::Failed(match plain(&error.message) {
            Some(said) => format!("Octet could not check the {} sign-in: {said}", spec.name),
            None => format!("Octet could not check the {} sign-in.", spec.name),
        }),
    }
}

/// Whether the program lists this way of signing in in its handshake.
fn lists(about: &Value, method: &str) -> bool {
    about["authMethods"].as_array().is_some_and(|methods| methods.iter().any(|listed| listed["id"] == method))
}

/// What the program's refusal of `authenticate` means.
fn refused(spec: &ProviderSpec, way: &BrowserSignIn, error: &RpcError) -> BrowserEnd {
    if error.code == Some(METHOD_NOT_FOUND) {
        return BrowserEnd::CodeInstead(Instead::NoMethod);
    }
    if error.message.trim_start().starts_with(way.no_browser) {
        return BrowserEnd::CodeInstead(Instead::NoBrowser);
    }
    // No answer of its own: it went away.
    if error.code.is_none() {
        return BrowserEnd::Failed(format!("{} stopped before the sign-in was finished.", spec.name));
    }
    let said = format!("{} {}", error.message, error.data);
    BrowserEnd::Failed(if said.contains("access_denied") {
        "The sign-in was not approved in the browser.".to_string()
    } else if said.contains("SUBSCRIPTION_REQUIRED") {
        format!("This account has no {} subscription that can be used here.", spec.name)
    } else {
        match plain(&error.message) {
            Some(said) => format!("{} did not finish signing in. It said: {said}", spec.name),
            None => format!("{} did not finish signing in.", spec.name),
        }
    })
}

/// The first line of what the program said, as it may be shown to the
/// person: never one with an address in it, and not too long.
fn plain(message: &str) -> Option<String> {
    let line = message.lines().map(str::trim).find(|line| !line.is_empty())?;
    (!line.contains("http")).then(|| line.chars().take(300).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::ANTIGRAVITY;

    fn error(code: Option<i64>, message: &str) -> RpcError {
        RpcError { code, message: message.to_string(), data: Value::Null }
    }

    #[test]
    fn a_refusal_turns_into_the_code_way_only_when_the_program_cannot_do_it_here() {
        let way = ANTIGRAVITY.browser_sign_in.as_ref().unwrap();
        let said = |code, message| refused(&ANTIGRAVITY, way, &error(code, message));
        // What T3 Code saw agy 1.5 answer without a display, and an older one.
        assert_eq!(
            said(
                Some(-32603),
                "No browser is available here (no graphical display is available to open a browser)."
            ),
            BrowserEnd::CodeInstead(Instead::NoBrowser)
        );
        assert_eq!(
            said(Some(-32601), "Method not found: authenticate"),
            BrowserEnd::CodeInstead(Instead::NoMethod)
        );
        // Anything else ends it, in one sentence, never with an address.
        assert_eq!(
            said(Some(-32603), "oauth2: \"access_denied\""),
            BrowserEnd::Failed("The sign-in was not approved in the browser.".into())
        );
        assert_eq!(
            said(Some(-32603), "token exchange failed\nmore"),
            BrowserEnd::Failed(
                "Antigravity did not finish signing in. It said: token exchange failed".into()
            )
        );
        assert_eq!(
            said(Some(-32603), "open https://accounts.google.com/o/oauth2/v2/auth?state=x"),
            BrowserEnd::Failed("Antigravity did not finish signing in.".into())
        );
        assert_eq!(
            said(None, "Antigravity closed before answering `authenticate`"),
            BrowserEnd::Failed("Antigravity stopped before the sign-in was finished.".into())
        );
    }

    #[test]
    fn only_a_listed_method_is_asked_for() {
        let about = json!({ "authMethods": [{ "id": "oauth-personal" }, { "id": "gemini-api-key" }] });
        assert!(lists(&about, "oauth-personal"));
        assert!(!lists(&about, "oauth-business"));
        assert!(!lists(&json!({}), "oauth-personal"));
    }
}
