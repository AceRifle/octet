//! Accounts: signing in to a provider and checking who is signed in.
//!
//! Octet never handles a subscription login itself. It starts the vendor's
//! own sign-in command (the same one you would run by hand) pointed at a
//! private folder for that account, and the vendor's program stores its own
//! login there. That folder is what keeps several accounts of one provider
//! apart, and it is the only thing Octet remembers about the login.

#[cfg(feature = "connect")]
pub mod connect;
pub mod guided;
pub mod sealed;
pub mod secret_lock;
pub mod secrets;
pub mod server_key;

use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use octet_backend::process::find_program;
use octet_backend::provider::{ProviderSpec, CLAUDE, PROVIDERS};
use octet_core::model::Account;

/// How to run a provider's sign-in.
#[derive(Clone, Copy, Debug, Default)]
pub struct SignInOptions {
    /// Sign in by typing a code on another device instead of opening a
    /// browser on this one (for servers without a screen).
    pub device_code: bool,
}

/// Run the provider's own sign-in in this terminal, storing the login in
/// `profile_dir` (or the CLI's default place when `None`). Blocks until the
/// user has finished.
pub fn sign_in(provider: &ProviderSpec, profile_dir: Option<&Path>, options: SignInOptions) -> Result<()> {
    let program = find_program(provider)
        .with_context(|| format!("{} is not installed. {}", provider.name, provider.install_hint))?;
    let mut command = program.std_command();
    match provider.id {
        "claude" => {
            if let Some(entrypoint) = octet_backend::claude::claude_entrypoint() {
                command.env("CLAUDE_CODE_ENTRYPOINT", entrypoint);
            }
            command.args(["auth", "login", "--claudeai"]);
        }
        "codex" => {
            command.arg("login");
            if options.device_code {
                command.arg("--device-auth");
            }
        }
        // Antigravity has no sign-in command: starting it is what signs in.
        // The user leaves it again once the browser has done its part, which
        // may end it with any exit code, so only the check afterwards counts.
        "antigravity" => {}
        // The programs behind the ACP adapter: the vendor's own sign-in
        // command, from the table in `provider.rs`. One that has none is
        // started itself, like Antigravity.
        _ if provider.is_acp() => {
            command.args(provider.sign_in_args);
        }
        other => bail!("Octet cannot sign in to `{other}` yet"),
    }
    // Where starting the program is the sign-in, the user leaves it by
    // hand, with whatever exit code: only the check afterwards counts.
    let exit_code_counts =
        provider.id != "antigravity" && !(provider.is_acp() && provider.sign_in_args.is_empty());
    if let Some(profile) = profile_dir.filter(|_| provider.has_profiles()) {
        std::fs::create_dir_all(profile)?;
        command.env(provider.profile_env, profile);
    }
    let status = command.status().with_context(|| format!("could not start {}", provider.name))?;
    if !status.success() && exit_code_counts {
        bail!("{} did not finish signing in", provider.name);
    }
    Ok(())
}

/// How an Antigravity account shows who is signed in: the program does not
/// say who, only that someone is.
pub const ANTIGRAVITY_SIGNED_IN: &str = "Google account (signed in to Antigravity on this computer)";

/// Who is signed in to this profile, e.g. `name@example.com (max)`.
/// `None` means nobody is.
pub async fn identity(provider: &ProviderSpec, profile_dir: Option<&Path>) -> Result<Option<String>> {
    match provider.id {
        "claude" => claude_identity(profile_dir).await,
        "codex" => octet_backend::codex::signed_in_identity(profile_dir).await,
        // It does not say who is signed in, only that someone is.
        "antigravity" => {
            Ok(octet_backend::antigravity::signed_in().await?.then(|| ANTIGRAVITY_SIGNED_IN.to_string()))
        }
        // The protocol does not say who is signed in either.
        _ if provider.is_acp() => octet_backend::acp::signed_in_identity(provider, profile_dir).await,
        other => Err(anyhow!("Octet cannot check sign-in for `{other}` yet")),
    }
}

async fn claude_identity(profile_dir: Option<&Path>) -> Result<Option<String>> {
    use tokio::io::AsyncReadExt;

    let mut command = find_program(&CLAUDE)?.command();
    command
        .current_dir(std::env::temp_dir())
        .env("DISABLE_AUTOUPDATER", "1")
        .args(["auth", "status", "--json"])
        .stdin(std::process::Stdio::null());
    if let Some(entrypoint) = octet_backend::claude::claude_entrypoint() {
        command.env("CLAUDE_CODE_ENTRYPOINT", entrypoint);
    }
    if let Some(profile) = profile_dir {
        command.env(CLAUDE.profile_env, profile);
    }
    #[cfg(unix)]
    command.process_group(0);
    let mut run =
        octet_backend::process::ShortRun::new(command.spawn().context("could not start Claude Code")?);
    let mut stdout = run.child().stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let mut stderr = run.child().stderr.take().ok_or_else(|| anyhow!("no stderr"))?;
    let asked = async {
        let read_out = async {
            let mut bytes = Vec::new();
            let _ = stdout.read_to_end(&mut bytes).await;
            bytes
        };
        let drain_err = async {
            let mut bytes = Vec::new();
            let _ = stderr.read_to_end(&mut bytes).await;
        };
        let (out, (), status) = tokio::join!(read_out, drain_err, run.child().wait());
        status.map(|status| (status, out))
    };
    let (status, out) = tokio::time::timeout(std::time::Duration::from_secs(30), asked)
        .await
        .map_err(|_| anyhow!("Claude Code took too long to answer"))?
        .context("could not start Claude Code")?;
    run.end().await;
    Ok(parse_claude_status(&String::from_utf8_lossy(&out), status.success()))
}

fn parse_claude_status(stdout: &str, succeeded: bool) -> Option<String> {
    let Ok(status) = serde_json::from_str::<serde_json::Value>(stdout.trim()) else {
        // An older CLI that answers in plain text: go by its exit code.
        return succeeded.then(|| "signed in".to_string());
    };
    if !status["loggedIn"].as_bool().unwrap_or(false) {
        return None;
    }
    let who = status["email"].as_str().or_else(|| status["authMethod"].as_str()).unwrap_or("signed in");
    Some(match status["subscriptionType"].as_str() {
        Some(plan) => format!("{who} ({plan})"),
        None => who.to_string(),
    })
}

/// Why a program with one sign-in for the whole computer
/// (`!ProviderSpec::has_profiles`) cannot be added a second time.
pub fn connected_already(spec: &ProviderSpec) -> String {
    format!(
        "{name} is connected already. {name} keeps one sign-in for the whole computer, so Octet can use one \
         {name} account per computer. To use another {whose}account, remove this one (octet account remove \
         <name>), sign out inside {name}, and add it again.",
        name = spec.name,
        whose = if spec.id == "antigravity" { "Google " } else { "" }
    )
}

/// The name a new subscription account gets when the user gave none: who
/// signed in (the part of `identity` before any plan, e.g. the email), or
/// the program's name where it does not say who. When that name is taken
/// already, the whole identity (with its plan, e.g. `me@example.com (max)`)
/// is used if it has one and is free; only when that is taken too does it
/// get a number.
pub fn default_label(spec: &ProviderSpec, identity: &str, accounts: &[Account]) -> String {
    // (Antigravity's sign-in is still checked its old way, which says
    // "Google account …".)
    let unnamed = spec.is_acp() && !spec.old_adapter;
    let who = if unnamed {
        spec.name.to_string()
    } else {
        identity.split(" (").next().unwrap_or(identity).trim().to_string()
    };
    let taken = |label: &str| accounts.iter().any(|account| account.label == label);
    if !taken(&who) {
        return who;
    }
    let full = identity.trim();
    if !unnamed && full != who && !taken(full) {
        return full.to_string();
    }
    format!("{who} {}", accounts.iter().filter(|account| account.provider == spec.id).count() + 1)
}

/// The name a subscription is signed in as, from what [`identity`] said
/// (`me@example.com (max)` → `me@example.com`), small letters only. `None`
/// when it names nobody in particular: the programs that only say that
/// somebody is signed in ("signed in on this computer", "Google account …",
/// "ChatGPT account"). Only an address counts as a name, so that two
/// machines are never taken to be signed in as the same person because both
/// said "signed in".
pub fn signed_in_name(identity: &str) -> Option<String> {
    let who = identity.split(" (").next().unwrap_or(identity).trim();
    let (user, domain) = who.split_once('@')?;
    let plain = !user.is_empty() && !domain.is_empty() && !who.contains(char::is_whitespace);
    plain.then(|| who.to_lowercase())
}

/// Whether two machines' subscriptions of one service are the same account:
/// signed in as the same name ([`signed_in_name`]), which neither may lack.
pub fn same_sign_in(one: &str, other: &str) -> bool {
    signed_in_name(one).is_some_and(|name| Some(name) == signed_in_name(other))
}

/// The providers a subscription account can be added for.
pub fn sign_in_providers() -> [&'static ProviderSpec; PROVIDERS.len()] {
    PROVIDERS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_claude_status() {
        assert_eq!(
            parse_claude_status(
                r#"{"loggedIn":true,"email":"me@example.com","subscriptionType":"max"}"#,
                true
            ),
            Some("me@example.com (max)".to_string())
        );
        assert_eq!(parse_claude_status(r#"{"loggedIn":false}"#, false), None);
        assert_eq!(parse_claude_status("Logged in", true), Some("signed in".to_string()));
        assert_eq!(parse_claude_status("Not logged in", false), None);
    }

    #[test]
    fn only_an_address_is_a_name_one_is_signed_in_as() {
        assert_eq!(signed_in_name("Me@Example.com (max)").as_deref(), Some("me@example.com"));
        assert_eq!(signed_in_name(" me@example.com ").as_deref(), Some("me@example.com"));
        for nobody in [
            "",
            "signed in",
            "signed in on this computer (Cursor Agent 1.4)",
            "Google account (signed in to Antigravity on this computer)",
            "ChatGPT account (plus)",
            "API key",
            "@example.com",
            "me@",
            "me @example.com",
        ] {
            assert_eq!(signed_in_name(nobody), None, "{nobody:?}");
        }
        assert!(same_sign_in("me@example.com (max)", "ME@example.com (pro)"), "the plan is no part of it");
        assert!(!same_sign_in("me@example.com", "you@example.com"));
        assert!(!same_sign_in("signed in", "signed in"), "saying nobody twice is not the same person");
    }

    #[test]
    fn default_label_uses_plan_before_a_number() {
        let acct = |id: &str, provider: &str, label: &str| -> Account {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "provider": provider,
                "kind": "subscription",
                "label": label,
                "created_at": "2026-12-01T09:00:00Z"
            }))
            .unwrap()
        };
        // Free name -> the name.
        assert_eq!(default_label(&CLAUDE, "me@example.com (max)", &[]), "me@example.com");
        // Name taken -> name with plan.
        let one = vec![acct("a1", "claude", "me@example.com")];
        assert_eq!(default_label(&CLAUDE, "me@example.com (max)", &one), "me@example.com (max)");
        // Both taken -> the number.
        let two = vec![acct("a1", "claude", "me@example.com"), acct("a2", "claude", "me@example.com (max)")];
        assert_eq!(default_label(&CLAUDE, "me@example.com (max)", &two), "me@example.com 3");
        // No plan part -> the number when taken.
        assert_eq!(default_label(&CLAUDE, "me@example.com", &one), "me@example.com 2");
        // A program that names nobody (ACP without old_adapter) -> as today.
        let cursor = &octet_backend::provider::CURSOR;
        assert!(cursor.is_acp() && !cursor.old_adapter);
        assert_eq!(default_label(cursor, "signed in on this computer (Cursor Agent 1.4)", &[]), "Cursor");
        let has_cursor = vec![acct("c1", "cursor", "Cursor")];
        assert_eq!(
            default_label(cursor, "signed in on this computer (Cursor Agent 1.4)", &has_cursor),
            "Cursor 2"
        );
    }
}
