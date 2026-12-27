//! The user's own tool servers (Model Context Protocol), as a backend is
//! handed them.
//!
//! They are written down in two files (the user's `mcp.json` under Octet's
//! home and a project's `.mcp.json`; see `octet_routing::mcp`), which may
//! hold secrets in `env` and `headers`. Those values go from the file to
//! the program that needs them and nowhere else: never into the engine's
//! protocol, the database, an event, a log or an error text.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, Result};
use tokio::process::Command;

use crate::api::mcp::McpClient;
use crate::{MCP_GATEWAY_SERVER, TOOL_SERVER};

/// Where a tool server is written down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpSource {
    /// The user's own list.
    User,
    /// The project's `.mcp.json`.
    Project,
}

impl McpSource {
    pub fn as_str(self) -> &'static str {
        match self {
            McpSource::User => "user",
            McpSource::Project => "project",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum McpTransport {
    /// A program on this computer, spoken to over its input and output.
    Stdio { command: String, args: Vec<String>, env: BTreeMap<String, String> },
    /// A tool server on the web.
    Http { url: String, headers: BTreeMap<String, String> },
}

#[derive(Clone, PartialEq, Eq)]
pub struct McpServer {
    pub name: String,
    pub source: McpSource,
    pub transport: McpTransport,
    /// Start this stdio server immediately instead of waiting for the first
    /// tool call (opt-out of the lazy cache proxy).
    pub eager: bool,
}

/// The values of `env` and `headers` are secrets: only their names show.
impl std::fmt::Debug for McpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut out = f.debug_struct("McpServer");
        out.field("name", &self.name).field("source", &self.source).field("summary", &self.summary());
        out.field("keys", &self.keys()).finish()
    }
}

impl McpServer {
    /// `stdio` or `http`.
    pub fn kind(&self) -> &'static str {
        match self.transport {
            McpTransport::Stdio { .. } => "stdio",
            McpTransport::Http { .. } => "http",
        }
    }

    /// The command line, or the address: what a list shows. An argument
    /// with a space or a quote in it is put in double quotes, so that the
    /// line can be taken apart again.
    pub fn summary(&self) -> String {
        match &self.transport {
            McpTransport::Stdio { command, args, .. } => {
                let word = |word: &String| {
                    if word.is_empty() || word.contains(char::is_whitespace) || word.contains(['"', '\'']) {
                        format!("\"{}\"", word.replace('"', "\\\""))
                    } else {
                        word.clone()
                    }
                };
                std::iter::once(command).chain(args).map(word).collect::<Vec<_>>().join(" ")
            }
            McpTransport::Http { url, .. } => url.clone(),
        }
    }

    /// The names of its environment values (a program) or headers (a web
    /// address). Never the values.
    pub fn keys(&self) -> Vec<String> {
        match &self.transport {
            McpTransport::Stdio { env, .. } => env.keys().cloned().collect(),
            McpTransport::Http { headers, .. } => headers.keys().cloned().collect(),
        }
    }
}

/// What is wrong with a tool server's name, as a sentence; `None` when it
/// can be used. (The name becomes part of tool names and of settings keys
/// of the vendors' programs, hence the narrow alphabet.)
pub fn name_problem(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("Give the tool server a name.".into());
    }
    if name.len() > 40 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Some("A tool server's name can only have letters, digits, - and _ (40 at most).".into());
    }
    if name.eq_ignore_ascii_case(TOOL_SERVER) {
        return Some("The name octet is taken by Octet's own tools. Choose another.".into());
    }
    if name.eq_ignore_ascii_case(MCP_GATEWAY_SERVER) {
        return Some(
            "The name octet-mcp is reserved by Octet's on-demand tool gateway. Choose another.".into(),
        );
    }
    None
}

/// The environment values through which Codex is given the headers of a
/// tool server on the web: `OCTET_MCP_SECRET_TOKEN_<n>`.
pub(crate) const HEADER_SECRET: &str = "OCTET_MCP_SECRET_TOKEN_";

/// Octet's own secrets, which a tool server of the user's is not given (a
/// named secret's value among them: `crate::process::is_secret_var`).
pub fn is_octets_secret(name: &str) -> bool {
    let upper = name.to_uppercase();
    upper.starts_with("OCTET_API_KEY_")
        || upper.starts_with(HEADER_SECRET)
        || upper == "OCTET_UPDATE_TOKEN"
        || upper == "OCTET_TOKEN"
        || crate::process::is_secret_var(name)
}

/// The names of Octet's own secrets in this process's environment.
pub fn octets_secrets() -> Vec<OsString> {
    std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| is_octets_secret(&name.to_string_lossy()))
        .collect()
}

// ───────────────────────── ${VAR} in an entry ─────────────────────────

/// Fill in `${VAR}` and `${VAR:-default}` in `text` from `lookup`. `Err`
/// is the name of a variable that is not set and has no default. Anything
/// else with a `$` in it (a lone `$`, `$VAR`, an unclosed `${`, a name
/// that is not one) stays as it is written.
pub fn expand(text: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        let inside = &rest[at + 2..];
        let Some(end) = inside.find('}') else {
            out.push_str(&rest[at..]);
            return Ok(out);
        };
        let (name, default) = match inside[..end].split_once(":-") {
            Some((name, default)) => (name, Some(default)),
            None => (&inside[..end], None),
        };
        let is_name = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !is_name {
            out.push_str(&rest[at..at + 2 + end + 1]);
        } else {
            match lookup(name).or_else(|| default.map(str::to_string)) {
                Some(value) => out.push_str(&value),
                None => return Err(name.to_string()),
            }
        }
        rest = &inside[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// A value of this process's environment, as [`expand`] looks it up.
pub fn from_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// The sentence for a tool server that needs a variable which is not set.
pub fn missing_variable(server: &str, variable: &str) -> String {
    format!(
        "The tool server {server} was left out: its entry uses ${{{variable}}}, and {variable} is not set \
         on this computer."
    )
}

/// How a vendor's program starts a tool server of the user's that is a
/// program: through Octet itself (`octet __mcp-run …`), which reads the
/// entry from its file and starts it. That way no value of the entry's
/// `env` is ever written on a command line or into a settings file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpLauncher {
    /// The `octet` program.
    pub command: PathBuf,
    /// Octet's home folder.
    pub home: PathBuf,
    /// The project folder whose `.mcp.json` the project's servers are in.
    pub project_dir: PathBuf,
}

impl McpLauncher {
    /// The arguments that start `server`.
    pub fn args(&self, server: &McpServer) -> Vec<String> {
        let mut args = vec![
            "__mcp-run".to_string(),
            "--home".into(),
            self.home.to_string_lossy().into_owned(),
            "--source".into(),
            server.source.as_str().into(),
        ];
        if server.source == McpSource::Project {
            args.push("--project".into());
            args.push(self.project_dir.to_string_lossy().into_owned());
        }
        args.push(server.name.clone());
        args
    }

    /// The arguments that start the on-demand stdio user MCP gateway
    /// (`octet __mcp-gateway`) for `servers`. Carries only `--home`,
    /// optional `--project` (when any server is a project server), and
    /// `--server <source>:<name>` pairs — never commands, args, env keys/values,
    /// URLs, or headers.
    pub fn gateway_args(&self, servers: &[&McpServer]) -> Vec<String> {
        let mut args =
            vec!["__mcp-gateway".to_string(), "--home".into(), self.home.to_string_lossy().into_owned()];
        if servers.iter().any(|server| server.source == McpSource::Project) {
            args.push("--project".into());
            args.push(self.project_dir.to_string_lossy().into_owned());
        }
        for server in servers {
            args.push("--server".into());
            args.push(format!("{}:{}", server.source.as_str(), server.name));
        }
        args
    }
}

/// A tool server of the user's as a vendor's program is handed it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Handed {
    /// A program: Octet's launcher, which carries no secret.
    Program { name: String, command: PathBuf, args: Vec<String> },
    /// A web address, with `${VAR}` filled in. The header values are secrets.
    Web { name: String, url: String, headers: BTreeMap<String, String> },
}

/// The user's tool servers as a vendor's program is handed them, and a
/// sentence for each one that cannot be handed over.
pub(crate) fn hand_over(
    servers: &[McpServer],
    launcher: Option<&McpLauncher>,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> (Vec<Handed>, Vec<String>) {
    let (mut handed, mut left_out) = (Vec::new(), Vec::new());
    for server in servers {
        let name = server.name.clone();
        match &server.transport {
            McpTransport::Stdio { .. } => match launcher {
                Some(launcher) => handed.push(Handed::Program {
                    name,
                    command: launcher.command.clone(),
                    args: launcher.args(server),
                }),
                None => left_out.push(format!("The tool server {name} could not be handed over.")),
            },
            McpTransport::Http { .. } => match server.expanded(lookup).map(|filled| filled.transport) {
                Ok(McpTransport::Http { url, headers }) => handed.push(Handed::Web { name, url, headers }),
                Ok(McpTransport::Stdio { .. }) => {}
                Err(variable) => left_out.push(missing_variable(&name, &variable)),
            },
        }
    }
    (handed, left_out)
}

/// Like [`hand_over`], but when `gateway` is true folds non-eager stdio
/// servers into a single [`MCP_GATEWAY_SERVER`] (`octet-mcp`) entry started
/// via `octet __mcp-gateway`. Eager stdio servers and HTTP servers stay direct.
pub(crate) fn hand_over_with_gateway(
    servers: &[McpServer],
    launcher: Option<&McpLauncher>,
    gateway: bool,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> (Vec<Handed>, Vec<String>) {
    if !gateway {
        return hand_over(servers, launcher, lookup);
    }
    let (mut handed, mut left_out) = (Vec::new(), Vec::new());
    let mut deferred_stdio = Vec::new();
    for server in servers {
        let name = server.name.clone();
        match &server.transport {
            McpTransport::Stdio { .. } if server.eager => match launcher {
                Some(launcher) => handed.push(Handed::Program {
                    name,
                    command: launcher.command.clone(),
                    args: launcher.args(server),
                }),
                None => left_out.push(format!("The tool server {name} could not be handed over.")),
            },
            McpTransport::Stdio { .. } => {
                if launcher.is_some() {
                    deferred_stdio.push(server);
                } else {
                    left_out.push(format!("The tool server {name} could not be handed over."));
                }
            }
            McpTransport::Http { .. } => match server.expanded(lookup).map(|filled| filled.transport) {
                Ok(McpTransport::Http { url, headers }) => handed.push(Handed::Web { name, url, headers }),
                Ok(McpTransport::Stdio { .. }) => {}
                Err(variable) => left_out.push(missing_variable(&name, &variable)),
            },
        }
    }
    if !deferred_stdio.is_empty() {
        if let Some(launcher) = launcher {
            handed.push(Handed::Program {
                name: MCP_GATEWAY_SERVER.into(),
                command: launcher.command.clone(),
                args: launcher.gateway_args(&deferred_stdio),
            });
        }
    }
    (handed, left_out)
}

impl McpServer {
    /// This entry with `${VAR}` filled in everywhere a value may stand:
    /// the program, its arguments and environment, the address and its
    /// headers. `Err` is the name of a variable that is not set.
    pub fn expanded(&self, lookup: &dyn Fn(&str) -> Option<String>) -> Result<McpServer, String> {
        let all = |pairs: &BTreeMap<String, String>| {
            pairs
                .iter()
                .map(|(key, value)| Ok((key.clone(), expand(value, lookup)?)))
                .collect::<Result<BTreeMap<_, _>, String>>()
        };
        let transport = match &self.transport {
            McpTransport::Stdio { command, args, env } => McpTransport::Stdio {
                command: expand(command, lookup)?,
                args: args.iter().map(|arg| expand(arg, lookup)).collect::<Result<_, _>>()?,
                env: all(env)?,
            },
            McpTransport::Http { url, headers } => {
                McpTransport::Http { url: expand(url, lookup)?, headers: all(headers)? }
            }
        };
        Ok(McpServer { name: self.name.clone(), source: self.source, transport, eager: self.eager })
    }
}

/// Give `cmd` the environment a tool server of the user's runs in when
/// Octet itself starts it: the user's own environment (it is their
/// program, not a vendor's: nothing of theirs is scrubbed), minus Octet's
/// own secrets, plus what the entry sets.
pub(crate) fn user_env(cmd: &mut Command, env: &BTreeMap<String, String>) {
    for name in octets_secrets() {
        cmd.env_remove(name);
    }
    cmd.envs(env);
}

/// The program to start for `command`: found on `PATH` when it is a bare
/// name (on Windows that finds `npx.cmd` for `npx`), else as given.
pub fn program(command: &str) -> PathBuf {
    let bare = !command.contains(['/', '\\']);
    bare.then(|| crate::process::which(command)).flatten().unwrap_or_else(|| PathBuf::from(command))
}

/// How long a tool server gets to answer when it is tried out.
const TEST_TIMEOUT: Duration = Duration::from_secs(20);

/// Try a tool server out: start it, ask which tools it has, stop it again.
/// `Ok` is one sentence ("Works: 2 tools (echo, add)."); `Err` says in
/// plain words why not. Neither ever holds a value of `env` or `headers`.
pub async fn test(server: &McpServer) -> Result<String> {
    if server.kind() == "http" {
        return Err(anyhow!(
            "{} is a tool server on the web. Octet cannot try those out itself yet; the AI's own program \
             connects to it when a thread starts.",
            server.name
        ));
    }
    let filled = server.expanded(&from_env).map_err(|variable| {
        anyhow!("{} uses ${{{variable}}}, and {variable} is not set on this computer.", server.name)
    })?;
    let McpTransport::Stdio { command, args, env } = &filled.transport else {
        return Err(anyhow!("{} is not a program.", server.name));
    };
    let client = McpClient::start_user(&server.name, command, args, env, TEST_TIMEOUT).await?;
    let names: Vec<&str> = client.tools.iter().map(|tool| tool.name.as_str()).collect();
    let told = match names.len() {
        0 => "Works, but it offers no tools.".to_string(),
        1 => format!("Works: 1 tool ({}).", names[0]),
        count => {
            let shown = names.iter().take(8).copied().collect::<Vec<_>>().join(", ");
            let more = if count > 8 { ", …" } else { "" };
            format!("Works: {count} tools ({shown}{more}).")
        }
    };
    client.stop().await;
    Ok(told)
}

/// What the adapters' tests hand over: a program with secrets in its
/// arguments' neighbourhood (`env`) and one on the web with a secret header.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    pub const ENV_SECRET: &str = "env-s3cret";
    pub const HEADER_SECRET_VALUE: &str = "Bearer hdr-s3cret";

    pub fn servers() -> Vec<McpServer> {
        vec![
            McpServer {
                name: "notes".into(),
                source: McpSource::User,
                transport: McpTransport::Stdio {
                    command: "npx".into(),
                    args: vec!["-y".into(), "notes server".into()],
                    env: [("TOKEN".to_string(), ENV_SECRET.to_string())].into(),
                },
                eager: false,
            },
            McpServer {
                name: "docs".into(),
                source: McpSource::Project,
                transport: McpTransport::Http {
                    url: "https://example.com/mcp".into(),
                    headers: [("Authorization".to_string(), HEADER_SECRET_VALUE.to_string())].into(),
                },
                eager: false,
            },
        ]
    }

    pub fn handed() -> Vec<Handed> {
        let launcher = McpLauncher {
            command: "/opt/octet/octet".into(),
            home: "/home/me/.octet".into(),
            project_dir: "/work/app".into(),
        };
        let (handed, left_out) = hand_over(&servers(), Some(&launcher), &|_| None);
        assert!(left_out.is_empty(), "{left_out:?}");
        handed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stdio(command: &str, args: &[&str], env: &[(&str, &str)]) -> McpServer {
        McpServer {
            name: "notes".into(),
            source: McpSource::User,
            transport: McpTransport::Stdio {
                command: command.into(),
                args: args.iter().map(|arg| arg.to_string()).collect(),
                env: env.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect(),
            },
            eager: false,
        }
    }

    #[test]
    fn a_summary_can_be_taken_apart_again_and_shows_no_secret() {
        let server = stdio("npx", &["-y", "my server", "say \"hi\"", ""], &[("TOKEN", "s3cret-value")]);
        assert_eq!(server.summary(), r#"npx -y "my server" "say \"hi\"" """#);
        assert_eq!(server.keys(), ["TOKEN"]);
        assert_eq!(server.kind(), "stdio");
        let shown = format!("{server:?}");
        assert!(shown.contains("TOKEN") && !shown.contains("s3cret-value"), "{shown}");

        let web = McpServer {
            name: "docs".into(),
            source: McpSource::Project,
            transport: McpTransport::Http {
                url: "https://example.com/mcp".into(),
                headers: [("Authorization".to_string(), "Bearer s3cret-value".to_string())].into(),
            },
            eager: false,
        };
        assert_eq!((web.summary().as_str(), web.kind()), ("https://example.com/mcp", "http"));
        assert_eq!(web.keys(), ["Authorization"]);
        assert!(!format!("{web:?}").contains("s3cret-value"));
    }

    #[test]
    fn names_are_kept_to_a_narrow_alphabet() {
        for fine in ["github", "my-db_2", "A"] {
            assert_eq!(name_problem(fine), None, "{fine}");
        }
        for bad in [
            "",
            "octet",
            "Octet",
            "octet-mcp",
            "Octet-MCP",
            "has space",
            "dot.ted",
            "a/b",
            "ü",
            &"x".repeat(41),
        ] {
            assert!(name_problem(bad).is_some(), "{bad}");
        }
        assert_eq!(
            name_problem("octet-mcp").as_deref(),
            Some("The name octet-mcp is reserved by Octet's on-demand tool gateway. Choose another.")
        );
    }

    #[test]
    fn octets_own_secrets_are_kept_from_a_tool_server() {
        for secret in ["OCTET_API_KEY_ACCT_A", "octet_api_key_x", "OCTET_UPDATE_TOKEN", "OCTET_TOKEN"] {
            assert!(is_octets_secret(secret), "{secret}");
        }
        assert!(is_octets_secret("OCTET_MCP_SECRET_TOKEN_0"));
        assert!(is_octets_secret("OCTET_SECRET_VALUE_API_TOKEN"));
        for kept in
            ["PATH", "GITHUB_TOKEN", "OPENAI_API_KEY", "OCTET_HOME", "OCTET_TOKENS", "OCTET_SECRET_STORE"]
        {
            assert!(!is_octets_secret(kept), "{kept}");
        }
    }

    fn lookup(name: &str) -> Option<String> {
        match name {
            "TOKEN" => Some("s3cret".into()),
            "HOST" => Some("example.com".into()),
            "EMPTY" => Some(String::new()),
            _ => None,
        }
    }

    #[test]
    fn variables_in_an_entry_are_filled_in() {
        let fill = |text: &str| expand(text, &lookup);
        assert_eq!(fill("plain"), Ok("plain".into()));
        assert_eq!(fill("${TOKEN}"), Ok("s3cret".into()));
        assert_eq!(fill("Bearer ${TOKEN}"), Ok("Bearer s3cret".into()));
        // Several in one text.
        assert_eq!(
            fill("https://${HOST}/mcp?key=${TOKEN}&x=${HOST}"),
            Ok("https://example.com/mcp?key=s3cret&x=example.com".into())
        );
        // Not set: the default, or the name of what is missing.
        assert_eq!(fill("${NOPE:-fallback}"), Ok("fallback".into()));
        assert_eq!(fill("${NOPE:-}"), Ok(String::new()));
        assert_eq!(fill("${TOKEN:-fallback}"), Ok("s3cret".into()));
        assert_eq!(fill("${EMPTY}"), Ok(String::new()));
        assert_eq!(fill("a ${NOPE} b"), Err("NOPE".into()));
        assert_eq!(fill("${TOKEN} ${ALSO_NOT}"), Err("ALSO_NOT".into()));
        // What is not a variable stays as written.
        assert_eq!(fill("costs 5$"), Ok("costs 5$".into()));
        assert_eq!(fill("$TOKEN and $ {TOKEN}"), Ok("$TOKEN and $ {TOKEN}".into()));
        assert_eq!(fill("open ${TOKEN"), Ok("open ${TOKEN".into()));
        assert_eq!(fill("${TOKEN} then ${HOST"), Ok("s3cret then ${HOST".into()));
        assert_eq!(fill("${}"), Ok("${}".into()));
        assert_eq!(fill("${not a name} ${TOKEN}"), Ok("${not a name} s3cret".into()));
        assert_eq!(fill("${1X}"), Ok("${1X}".into()));
        // A filled-in value is not looked at again.
        assert_eq!(expand("${A}", &|_| Some("${B}".into())), Ok("${B}".into()));
    }

    #[test]
    fn an_entry_is_filled_in_whole_and_its_summary_stays_as_written() {
        let server = stdio("${HOST}-server", &["--token", "${TOKEN}"], &[("KEY", "x-${TOKEN}")]);
        assert_eq!(server.summary(), "${HOST}-server --token ${TOKEN}");
        let filled = server.expanded(&lookup).unwrap();
        assert!(
            filled.transport
                == McpTransport::Stdio {
                    command: "example.com-server".into(),
                    args: vec!["--token".into(), "s3cret".into()],
                    env: [("KEY".to_string(), "x-s3cret".to_string())].into(),
                }
        );
        let needy = stdio("run", &[], &[("KEY", "${MISSING}")]);
        assert_eq!(needy.expanded(&lookup).unwrap_err(), "MISSING");
        assert_eq!(
            missing_variable("notes", "MISSING"),
            "The tool server notes was left out: its entry uses ${MISSING}, and MISSING is not set on this \
             computer."
        );
    }

    #[test]
    fn a_vendors_program_is_handed_the_launcher_and_no_secret() {
        let launcher = McpLauncher {
            command: "/bin/octet".into(),
            home: "/home/me/.octet".into(),
            project_dir: "/work/app".into(),
        };
        let mine = stdio("npx", &["--token", "arg-s3cret"], &[("TOKEN", "env-s3cret")]);
        let mut theirs = mine.clone();
        theirs.name = "db".into();
        theirs.source = McpSource::Project;
        let web = |header: &str| McpServer {
            name: "docs".into(),
            source: McpSource::User,
            transport: McpTransport::Http {
                url: "https://${HOST}/mcp".into(),
                headers: [("Authorization".to_string(), header.to_string())].into(),
            },
            eager: false,
        };
        let (handed, left_out) =
            hand_over(&[mine.clone(), theirs, web("Bearer ${TOKEN}")], Some(&launcher), &lookup);
        assert!(left_out.is_empty(), "{left_out:?}");
        let args = |args: &[&str]| args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        assert!(
            handed
                == [
                    Handed::Program {
                        name: "notes".into(),
                        command: "/bin/octet".into(),
                        args: args(&["__mcp-run", "--home", "/home/me/.octet", "--source", "user", "notes"]),
                    },
                    Handed::Program {
                        name: "db".into(),
                        command: "/bin/octet".into(),
                        args: args(&[
                            "__mcp-run",
                            "--home",
                            "/home/me/.octet",
                            "--source",
                            "project",
                            "--project",
                            "/work/app",
                            "db",
                        ]),
                    },
                    Handed::Web {
                        name: "docs".into(),
                        url: "https://example.com/mcp".into(),
                        headers: [("Authorization".to_string(), "Bearer s3cret".to_string())].into(),
                    },
                ]
        );
        // One on the web that needs a variable which is not set is left
        // out, in a sentence; without a launcher, so is a program.
        let (handed, left_out) = hand_over(&[mine, web("Bearer ${MISSING}")], None, &lookup);
        assert!(handed.is_empty());
        assert_eq!(
            left_out,
            [
                "The tool server notes could not be handed over.".to_string(),
                missing_variable("docs", "MISSING")
            ]
        );
    }

    #[test]
    fn gateway_args_includes_project_only_when_needed_and_never_leaks_secrets() {
        let launcher = McpLauncher {
            command: "/bin/octet".into(),
            home: "/home/me/.octet".into(),
            project_dir: "/work/app".into(),
        };
        let user_srv = stdio("npx", &["--token", "arg-s3cret"], &[("TOKEN", "env-s3cret")]);
        let mut proj_srv = user_srv.clone();
        proj_srv.name = "db".into();
        proj_srv.source = McpSource::Project;

        let user_only = launcher.gateway_args(&[&user_srv]);
        assert_eq!(user_only, ["__mcp-gateway", "--home", "/home/me/.octet", "--server", "user:notes"]);
        assert!(!user_only.iter().any(|arg| arg.contains("s3cret") || arg.contains("TOKEN") || arg == "npx"));

        let with_project = launcher.gateway_args(&[&user_srv, &proj_srv]);
        assert_eq!(
            with_project,
            [
                "__mcp-gateway",
                "--home",
                "/home/me/.octet",
                "--project",
                "/work/app",
                "--server",
                "user:notes",
                "--server",
                "project:db",
            ]
        );
        assert!(!with_project.iter().any(|arg| arg.contains("s3cret") || arg.contains("TOKEN")));
    }

    #[test]
    fn hand_over_with_gateway_folds_non_eager_stdio_and_keeps_eager_and_http_direct() {
        let launcher = McpLauncher {
            command: "/bin/octet".into(),
            home: "/home/me/.octet".into(),
            project_dir: "/work/app".into(),
        };
        let args = |items: &[&str]| items.iter().map(|item| item.to_string()).collect::<Vec<_>>();

        let deferred_user = stdio("npx", &["--secret", "arg-s3cret"], &[("TOKEN", "env-s3cret")]);
        let mut deferred_proj = deferred_user.clone();
        deferred_proj.name = "db".into();
        deferred_proj.source = McpSource::Project;

        let mut eager_user = deferred_user.clone();
        eager_user.name = "live".into();
        eager_user.eager = true;

        let web = |header: &str| McpServer {
            name: "docs".into(),
            source: McpSource::User,
            transport: McpTransport::Http {
                url: "https://${HOST}/mcp".into(),
                headers: [("Authorization".to_string(), header.to_string())].into(),
            },
            eager: false,
        };

        // Gateway off: delegates to hand_over directly (no octet-mcp).
        let (off_handed, off_left) = hand_over_with_gateway(
            &[deferred_user.clone(), eager_user.clone(), web("Bearer ${TOKEN}")],
            Some(&launcher),
            false,
            &lookup,
        );
        let (plain_handed, plain_left) = hand_over(
            &[deferred_user.clone(), eager_user.clone(), web("Bearer ${TOKEN}")],
            Some(&launcher),
            &lookup,
        );
        assert!(off_handed == plain_handed && off_left == plain_left);

        // Gateway on with mixed eager + non-eager stdio + http.
        let (handed, left_out) = hand_over_with_gateway(
            &[deferred_user.clone(), eager_user.clone(), deferred_proj.clone(), web("Bearer ${TOKEN}")],
            Some(&launcher),
            true,
            &lookup,
        );
        assert!(left_out.is_empty(), "{left_out:?}");
        assert!(
            handed
                == [
                    Handed::Program {
                        name: "live".into(),
                        command: "/bin/octet".into(),
                        args: args(&["__mcp-run", "--home", "/home/me/.octet", "--source", "user", "live"]),
                    },
                    Handed::Web {
                        name: "docs".into(),
                        url: "https://example.com/mcp".into(),
                        headers: [("Authorization".to_string(), "Bearer s3cret".to_string())].into(),
                    },
                    Handed::Program {
                        name: MCP_GATEWAY_SERVER.into(),
                        command: "/bin/octet".into(),
                        args: args(&[
                            "__mcp-gateway",
                            "--home",
                            "/home/me/.octet",
                            "--project",
                            "/work/app",
                            "--server",
                            "user:notes",
                            "--server",
                            "project:db",
                        ]),
                    },
                ]
        );

        // Zero non-eager stdio emits no octet-mcp.
        let (no_gateway, left_out) = hand_over_with_gateway(
            &[eager_user.clone(), web("Bearer ${TOKEN}")],
            Some(&launcher),
            true,
            &lookup,
        );
        assert!(left_out.is_empty());
        assert_eq!(no_gateway.len(), 2);
        assert!(no_gateway
            .iter()
            .all(|h| !matches!(h, Handed::Program { name, .. } if name == MCP_GATEWAY_SERVER)));

        // Missing launcher + missing variable on http: all reported cleanly in left_out.
        let (handed, left_out) = hand_over_with_gateway(
            &[deferred_user, eager_user, web("Bearer ${MISSING}")],
            None,
            true,
            &lookup,
        );
        assert!(handed.is_empty());
        assert_eq!(
            left_out,
            [
                "The tool server notes could not be handed over.".to_string(),
                "The tool server live could not be handed over.".to_string(),
                missing_variable("docs", "MISSING"),
            ]
        );
    }
}
