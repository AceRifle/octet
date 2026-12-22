//! Asking an ACP program something without running a turn: which models
//! it offers, and whether it is signed in.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use octet_core::model::ModelInfo;
use serde_json::{json, Value};

use super::{connect, open_session, settings, Opened, DEFAULT_MODEL};
use crate::provider::ProviderSpec;

/// The model entry that leaves the choice to the program itself.
pub fn default_model(spec: &ProviderSpec) -> ModelInfo {
    ModelInfo {
        id: DEFAULT_MODEL.into(),
        name: "Default".into(),
        description: format!("the model {} itself is set to", spec.name),
        is_default: true,
        ..ModelInfo::default()
    }
}

/// An empty folder to open a session in when only asking the program
/// something. Removed again when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self> {
        let dir = std::env::temp_dir().join(format!("octet-acp-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Keeps an ACP probe's connection from being cut off if the caller's time
/// runs out before `end` runs: on drop it closes the program's input and
/// gives it [`crate::process::given_up_grace`] in a background task.
struct GentleConnection(Option<super::Connection>);

impl GentleConnection {
    fn get_mut(&mut self) -> &mut super::Connection {
        self.0.as_mut().expect("connection still open")
    }

    async fn end(mut self, session: Option<&str>) {
        if let Some(connection) = self.0.take() {
            connection.end(session).await;
        }
    }
}

impl Drop for GentleConnection {
    fn drop(&mut self) {
        let Some(super::Connection { mut child, rpc, temp, .. }) = self.0.take() else { return };
        let pid = child.id();
        drop(rpc);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                crate::process::end_gently(pid, &mut child, crate::process::given_up_grace()).await;
                drop(temp);
            });
        }
    }
}

/// Open a session in an empty folder, with no tools, and give back what the
/// program said about itself and about the session (`None`: not signed in).
async fn probe(spec: &ProviderSpec, profile_dir: Option<&Path>) -> Result<(Value, Option<Value>)> {
    let scratch = Scratch::new()?;
    // The program is started next to the folder, not in it: a folder a
    // program is running in cannot be removed on Windows, even when the
    // program is being stopped at that very moment.
    let mut connection =
        GentleConnection(Some(connect(spec, profile_dir, &std::env::temp_dir(), None).await?));
    let opened = open_session(spec, connection.get_mut(), &scratch.0, json!([]), None, None).await;
    let about = connection.get_mut().about.clone();
    match opened {
        Ok(Opened::Session { id, answer }) => {
            connection.end(Some(&id)).await;
            Ok((about, Some(answer)))
        }
        Ok(Opened::SignedOut) => {
            connection.end(None).await;
            Ok((about, None))
        }
        Err(err) => {
            connection.end(None).await;
            Err(err)
        }
    }
}

/// What the help of a program's ACP mode said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Help {
    /// It has the mode.
    acp: bool,
    /// The flags of its row's `acp_flags_if_listed` that the help lists.
    flags: Vec<&'static str>,
}

/// Ask the program for the help of its ACP mode (`<acp_args> --help`).
/// Asked once per program file, remembered by its path and its time of
/// change, without starting a session. `Err` when the program cannot be
/// found; `None` when it could not be asked (asked again next time).
async fn help(spec: &ProviderSpec) -> Result<Option<Help>> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::SystemTime;
    type Seen = HashMap<PathBuf, (Option<SystemTime>, Help)>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

    let program = crate::process::find_acp(spec)?;
    let file = program.prefix_args.first().map(PathBuf::from).unwrap_or_else(|| program.exe.clone());
    let changed = std::fs::metadata(&file).and_then(|meta| meta.modified()).ok();
    let known = SEEN.lock().unwrap().get_or_insert_with(HashMap::new).get(&file).cloned();
    if let Some((_, help)) = known.filter(|(when, _)| changed.is_some() && *when == changed) {
        return Ok(Some(help));
    }
    let mut cmd = program.command();
    cmd.current_dir(std::env::temp_dir())
        .args(spec.acp_args)
        .arg("--help")
        .stdin(std::process::Stdio::null());
    crate::process::provider_env(&mut cmd, spec);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut run = match cmd.spawn() {
        Ok(child) => crate::process::ShortRun::new(child),
        Err(_) => return Ok(None),
    };
    let (Some(mut stdout), Some(mut stderr)) = (run.child().stdout.take(), run.child().stderr.take()) else {
        run.end().await;
        return Ok(None);
    };
    let asked = async {
        use tokio::io::AsyncReadExt;
        let read_out = async {
            let mut bytes = Vec::new();
            let _ = stdout.read_to_end(&mut bytes).await;
            bytes
        };
        let read_err = async {
            let mut bytes = Vec::new();
            let _ = stderr.read_to_end(&mut bytes).await;
            bytes
        };
        let (out, err, status) = tokio::join!(read_out, read_err, run.child().wait());
        status.map(|status| (status, out, err))
    };
    let help = match tokio::time::timeout(Duration::from_secs(15), asked).await {
        Ok(Ok((status, out, err))) => {
            run.end().await;
            let said = format!("{}{}", String::from_utf8_lossy(&out), String::from_utf8_lossy(&err));
            let acp = status.success() && names_the_protocol(&said);
            let flags = if acp { flags_listed(spec, &said) } else { Vec::new() };
            Help { acp, flags }
        }
        Ok(Err(_)) => {
            run.end().await;
            return Ok(None);
        }
        Err(_) => return Ok(None),
    };
    SEEN.lock().unwrap().get_or_insert_with(HashMap::new).insert(file, (changed, help.clone()));
    Ok(Some(help))
}

/// Whether this installed program has its ACP mode, for a provider that
/// can also be run another way (`ProviderSpec::old_adapter`): its
/// `<acp_args> --help` answers and names the protocol. `Err` when the
/// program cannot be found; one that could not be asked is taken as
/// having no ACP mode (and asked again next time).
pub async fn has_acp(spec: &ProviderSpec) -> Result<bool> {
    Ok(help(spec).await?.is_some_and(|help| help.acp))
}

/// The flags of the row's `acp_flags_if_listed` that the program's ACP
/// help lists (Antigravity's `--disable-telemetry`), to be passed at every
/// ACP start; none for a row without such flags (its help is not asked).
pub(crate) async fn listed_flags(spec: &ProviderSpec) -> Vec<&'static str> {
    if spec.acp_flags_if_listed.is_empty() {
        return Vec::new();
    }
    help(spec).await.ok().flatten().map(|help| help.flags).unwrap_or_default()
}

/// Whether the help of the ACP mode is what a program printed. (An `agy`
/// without that mode prints its general help for `agy acp --help`, and
/// succeeds.)
fn names_the_protocol(help: &str) -> bool {
    help.to_lowercase().contains("agent client protocol")
}

/// The flags of the row's `acp_flags_if_listed` that a help text names as
/// a word of its own (`--disable-telemetry`, not `--disable-telemetry-x`).
fn flags_listed(spec: &ProviderSpec, help: &str) -> Vec<&'static str> {
    let words: Vec<&str> =
        help.split(|c: char| c.is_whitespace() || matches!(c, ',' | '=' | '[' | ']')).collect();
    spec.acp_flags_if_listed.iter().copied().filter(|flag| words.contains(flag)).collect()
}

/// The models the program offers, after the entry that lets it choose.
/// Just that entry when it is not signed in or lists none.
pub async fn models(spec: &ProviderSpec, profile_dir: Option<&Path>) -> Result<Vec<ModelInfo>> {
    let (_, session) = probe(spec, profile_dir).await?;
    Ok(match session {
        Some(session) => settings::models(&session, default_model(spec)),
        None => vec![default_model(spec)],
    })
}

/// Whether the program is signed in, said the way an account shows it.
/// The protocol does not say who is signed in, only that someone is.
pub async fn signed_in_identity(spec: &ProviderSpec, profile_dir: Option<&Path>) -> Result<Option<String>> {
    let probed = tokio::time::timeout(Duration::from_secs(45), probe(spec, profile_dir))
        .await
        .map_err(|_| anyhow!("{} took too long to answer", spec.name))?;
    let (about, session) = probed?;
    Ok(session.map(|_| identity_text(&about["agentInfo"])))
}

fn identity_text(info: &Value) -> String {
    let program =
        info["title"].as_str().or_else(|| info["name"].as_str()).map(str::trim).filter(|t| !t.is_empty());
    match (program, info["version"].as_str().map(str::trim).filter(|version| !version.is_empty())) {
        (Some(program), Some(version)) => format!("signed in on this computer ({program} {version})"),
        (Some(program), None) => format!("signed in on this computer ({program})"),
        _ => "signed in on this computer".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_help_of_the_acp_mode_counts() {
        // `agy acp --help` of 1.5.13, and what an `agy` without that mode
        // prints for it (its general help).
        assert!(names_the_protocol(
            "Usage: agy.exe acp [flags]\n\nStart the Agent Client Protocol (ACP) stdio server\n"
        ));
        assert!(!names_the_protocol("Usage of agy.exe:\n  --add-dir   Add a directory to the workspace\n"));
        assert!(!names_the_protocol(""));
    }

    #[test]
    fn a_flag_is_passed_only_when_the_help_lists_it() {
        use crate::provider::{ANTIGRAVITY, CURSOR};
        // `agy acp --help` of 1.5.17 (shortened).
        let help =
            "Usage: agy.exe acp [flags]\n\nStart the Agent Client Protocol (ACP) stdio server\n\nFlags:\n  \
                    --dangerously-skip-permissions    Auto-approve all tool permission requests\n  \
                    --disable-telemetry               If true, disable telemetry\n  \
                    --disable_telemetry               If true, disable telemetry\n";
        assert_eq!(flags_listed(&ANTIGRAVITY, help), ["--disable-telemetry"]);
        assert!(flags_listed(&ANTIGRAVITY, "Usage: agy acp\n  --disable-telemetry-x  no\n").is_empty());
        assert!(flags_listed(&ANTIGRAVITY, "Usage: agy acp [flags]\n").is_empty());
        assert!(flags_listed(&CURSOR, help).is_empty(), "a row without such flags");
    }

    #[test]
    fn says_that_someone_is_signed_in() {
        assert_eq!(identity_text(&Value::Null), "signed in on this computer");
        assert_eq!(
            identity_text(&json!({ "name": "agent", "title": "Cursor Agent", "version": "1.4" })),
            "signed in on this computer (Cursor Agent 1.4)"
        );
        assert_eq!(identity_text(&json!({ "name": "kimi" })), "signed in on this computer (kimi)");
    }
}
