//! Finding and starting vendor CLIs.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{anyhow, Result};
use tokio::process::Command;

use crate::provider::ProviderSpec;

/// A vendor CLI ready to be started: the program plus any arguments that must
/// come first (used when the real program is `node some/script.js`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub exe: PathBuf,
    pub prefix_args: Vec<OsString>,
}

impl Program {
    fn direct(exe: PathBuf) -> Self {
        Self { exe, prefix_args: Vec::new() }
    }

    /// A command for this program with a clean environment, piped stdio and
    /// no console window.
    pub fn command(&self) -> Command {
        let mut cmd = Command::new(&self.exe);
        cmd.args(&self.prefix_args);
        clean_env(&mut cmd);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd
    }

    /// Same program for a blocking, attached run (sign-in in the terminal).
    pub fn std_command(&self) -> std::process::Command {
        let mut cmd = std::process::Command::new(&self.exe);
        cmd.args(&self.prefix_args);
        for name in leaked_vars() {
            cmd.env_remove(name);
        }
        cmd
    }
}

/// Octet is often started from inside another agent's shell. That shell's
/// variables (API endpoints, tokens, "you are running inside …" markers) must
/// not reach a vendor CLI that is meant to run as a specific account.
pub fn clean_env(cmd: &mut Command) {
    for name in leaked_vars() {
        cmd.env_remove(name);
    }
}

/// What one provider's program needs besides the scrub
/// (`ProviderSpec::env_remove` and `env`): the variables it must not see
/// taken out, whatever their letter case, and its own set.
pub fn provider_env(cmd: &mut Command, spec: &ProviderSpec) {
    for (name, _) in std::env::vars_os() {
        if spec.removes(&name.to_string_lossy()) {
            cmd.env_remove(&name);
        }
    }
    for name in spec.env_remove {
        cmd.env_remove(name);
    }
    for (name, value) in spec.env {
        cmd.env(name, value);
    }
}

/// The names of the variables set right now that [`clean_env`] takes out.
pub fn leaked_vars() -> Vec<OsString> {
    std::env::vars_os().map(|(name, _)| name).filter(|name| is_leak(&name.to_string_lossy())).collect()
}

/// What the variables that carry a secret's value to the one command that
/// uses it start with (`OCTET_SECRET_VALUE_API_TOKEN`). A prefix of their
/// own, which no setting of Octet's has: a secret may be called anything
/// (`store` is `OCTET_SECRET_VALUE_STORE`, never Octet's
/// `OCTET_SECRET_STORE`).
pub const SECRET_VAR_PREFIX: &str = "OCTET_SECRET_VALUE_";

/// Whether a variable of this name carries a secret's value
/// (`OCTET_SECRET_VALUE_<NAME>`, any letter case): only the command with
/// secrets it was made for may see one; every other program Octet starts has
/// it taken out.
pub fn is_secret_var(name: &str) -> bool {
    name.to_uppercase().starts_with(SECRET_VAR_PREFIX)
}

/// The names of the variables set right now that carry a secret's value.
pub fn secret_vars() -> Vec<OsString> {
    std::env::vars_os().map(|(name, _)| name).filter(|name| is_secret_var(&name.to_string_lossy())).collect()
}

/// Take every variable that carries a secret's value out of this process's
/// own environment, so that nothing it starts inherits one: Octet only ever
/// gives one to the command it is for, but an `octet` started from inside
/// such a command would have it. Called first thing, while the program is
/// one thread (not by the helper that starts a command behind walls: what
/// it is given is that command's).
pub fn forget_secret_vars() {
    for name in secret_vars() {
        std::env::remove_var(name);
    }
}

/// Whether a variable of this name is kept from a vendor CLI: the vendors'
/// own settings, keys and configuration folders, in any letter case, and a
/// secret's value ([`is_secret_var`]). An account's own profile folder is
/// set again after the scrub. (`GH_TOKEN` and `GITHUB_TOKEN` stay: the
/// user's own git tools need them.)
fn is_leak(name: &str) -> bool {
    if is_secret_var(name) {
        return true;
    }
    const PREFIXES: [&str; 14] = [
        "CLAUDE",
        "ANTHROPIC_",
        "CODEX_",
        "OPENAI_",
        "GEMINI_",
        "AGY_",
        "ANTIGRAVITY_",
        "CURSOR_",
        "COPILOT_",
        "KIMI_",
        "MOONSHOT_",
        "XAI_",
        "GROK_",
        "OPENCODE_",
    ];
    let upper = name.to_uppercase();
    PREFIXES.iter().any(|prefix| upper.starts_with(prefix))
}

/// Stop a program and everything it started. On unix the program must
/// have been started in a process group of its own (`process_group(0)`).
pub async fn kill_tree(pid: Option<u32>, child: &mut tokio::process::Child) {
    if let Some(pid) = pid {
        #[cfg(windows)]
        {
            let mut kill = Command::new("taskkill");
            kill.args(["/T", "/F", "/PID", &pid.to_string()]);
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            kill.creation_flags(CREATE_NO_WINDOW);
            kill.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            let _ = tokio::time::timeout(Duration::from_secs(10), kill.status()).await;
        }
        #[cfg(not(windows))]
        {
            let mut kill = Command::new("kill");
            kill.args(["-KILL", "--", &format!("-{pid}")]);
            kill.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            let _ = tokio::time::timeout(Duration::from_secs(10), kill.status()).await;
        }
    }
    let _ = child.kill().await;
}

/// Ends a program and everything it started when it is dropped before
/// [`EndsTree::ended`] was called: a caller that gives up waiting (its time
/// ran out) leaves nothing running. `kill_on_drop` ends only the program
/// itself. On unix the program must lead a process group of its own.
pub(crate) struct EndsTree {
    pid: Option<u32>,
}

impl EndsTree {
    pub fn new(pid: Option<u32>) -> Self {
        Self { pid }
    }

    /// The program was ended (or ended by itself): nothing more to do.
    pub fn ended(mut self) {
        self.pid = None;
    }
}

impl Drop for EndsTree {
    fn drop(&mut self) {
        let Some(pid) = self.pid else { return };
        // Not waited for: a drop cannot wait, and the command does it all.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let _ = std::process::Command::new("taskkill")
                .args(["/T", "/F", "/PID", &pid.to_string()])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        #[cfg(not(windows))]
        {
            let _ = std::process::Command::new("kill")
                .args(["-KILL", "--", &format!("-{pid}")])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
    }
}

/// [`kill_tree`] for a caller that is not async and holds no handle of the
/// program: stop the process `pid` and everything it started, and wait (at
/// most ten seconds) for that to be done. On unix `pid` must lead a process
/// group of its own.
pub fn kill_tree_now(pid: u32) {
    #[cfg(windows)]
    let mut kill = {
        use std::os::windows::process::CommandExt;
        let mut kill = std::process::Command::new("taskkill");
        kill.args(["/T", "/F", "/PID", &pid.to_string()]);
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        kill.creation_flags(CREATE_NO_WINDOW);
        kill
    };
    #[cfg(not(windows))]
    let mut kill = {
        let mut kill = std::process::Command::new("kill");
        kill.args(["-KILL", "--", &format!("-{pid}")]);
        kill
    };
    kill.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let Ok(mut running) = kill.spawn() else { return };
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < until {
        if !matches!(running.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = running.kill();
}

/// Locate a provider's CLI: an explicit override first, then `PATH`, then the
/// usual install folders.
pub fn find_program(spec: &ProviderSpec) -> Result<Program> {
    locate(spec).map(resolve)
}

/// The file [`find_program`] starts the CLI from, as it was found (an npm
/// wrapper is not looked into): where it sits tells how it was installed.
pub fn locate(spec: &ProviderSpec) -> Result<PathBuf> {
    if let Some(path) = std::env::var_os(spec.bin_env).filter(|v| !v.is_empty()) {
        let path = PathBuf::from(path);
        if !path.is_file() {
            return Err(anyhow!("{} points to {}, which does not exist", spec.bin_env, path.display()));
        }
        return Ok(path);
    }
    let names = || std::iter::once(spec.bin).chain(spec.alt_bins.iter().copied());
    names().find_map(which).or_else(|| names().find_map(|name| well_known(spec, name))).ok_or_else(|| {
        anyhow!("{} is not installed (looked for `{}`). {}", spec.name, spec.bin, spec.install_hint)
    })
}

/// A folder as the provider table writes it for a person (`~/.local/bin`,
/// `%LOCALAPPDATA%\Programs\…`), on this computer; None when a variable it
/// names is not set.
fn expand(place: &str) -> Option<PathBuf> {
    if let Some(rest) = place.strip_prefix("~/") {
        return Some(dirs::home_dir()?.join(rest));
    }
    let mut out = String::new();
    let mut rest = place;
    while let Some(start) = rest.find('%') {
        let end = rest[start + 1..].find('%')? + start + 1;
        out.push_str(&rest[..start]);
        out.push_str(&std::env::var(&rest[start + 1..end]).ok()?);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(PathBuf::from(out))
}

fn candidates(dir: &Path, name: &str) -> Vec<PathBuf> {
    if cfg!(windows) {
        ["exe", "cmd", "bat"].iter().map(|ext| dir.join(format!("{name}.{ext}"))).collect()
    } else {
        vec![dir.join(name)]
    }
}

pub(crate) fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).flat_map(|dir| candidates(&dir, name)).find(|candidate| candidate.is_file())
}

/// The usual install folders, and the one the maker's own installer puts
/// the program in (Codex's on Windows is on no `PATH` an engine that is
/// already running has: it is found there right after Octet installed it).
fn well_known(spec: &ProviderSpec, name: &str) -> Option<PathBuf> {
    well_known_dirs(spec)
        .into_iter()
        .flat_map(|dir| candidates(&dir, name))
        .find(|candidate| candidate.is_file())
}

/// The folders [`well_known`] looks in, in order.
fn well_known_dirs(spec: &ProviderSpec) -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else { return Vec::new() };
    let mut dirs_to_try = vec![home.join(".local").join("bin"), home.join(".npm-global").join("bin")];
    if let Some(appdata) = std::env::var_os("APPDATA") {
        dirs_to_try.push(PathBuf::from(appdata).join("npm"));
    }
    dirs_to_try.push(PathBuf::from("/usr/local/bin"));
    if let Some(lands) = spec.installer.as_ref().and_then(|installer| expand(installer.here().2)) {
        if !dirs_to_try.contains(&lands) {
            dirs_to_try.push(lands);
        }
    }
    dirs_to_try
}

/// On Windows an npm-installed CLI is a `.cmd` wrapper around
/// `node …\script.js`. Starting node directly avoids `cmd.exe` and its
/// quoting rules, which mangle arguments.
pub fn resolve(path: PathBuf) -> Program {
    let is_cmd = path
        .extension()
        .map(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
        .unwrap_or(false);
    if !is_cmd {
        return Program::direct(path);
    }
    let Some(dir) = path.parent() else {
        return Program::direct(path);
    };
    let Some(script) = std::fs::read_to_string(&path).ok().as_deref().and_then(npm_shim_script) else {
        return Program::direct(path);
    };
    let script = dir.join(script);
    if !script.is_file() {
        return Program::direct(path);
    }
    let bundled_node = dir.join("node.exe");
    let node = if bundled_node.is_file() { bundled_node } else { PathBuf::from("node") };
    Program { exe: node, prefix_args: vec![script.into_os_string()] }
}

/// Extract `node_modules\…\x.js` from the text of an npm `.cmd` wrapper.
fn npm_shim_script(text: &str) -> Option<String> {
    let marker = "%dp0%\\";
    let mut search = text;
    while let Some(start) = search.find(marker) {
        let rest = &search[start + marker.len()..];
        let end = rest.find('"').unwrap_or(rest.len());
        let candidate = rest[..end].trim();
        if candidate.to_ascii_lowercase().ends_with(".js") {
            return Some(candidate.to_string());
        }
        search = rest;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vendor_variables_are_scrubbed_and_the_rest_is_kept() {
        for kept in ["PATH", "GH_TOKEN", "GITHUB_TOKEN", "OCTET_KIMI_BIN", "OCTET_CURSOR_BIN", "HOME"] {
            assert!(!is_leak(kept), "{kept}");
        }
        for removed in [
            "CURSOR_API_KEY",
            "kimi_code_home",
            "Kimi_Code_Home",
            "XAI_API_KEY",
            "OPENCODE_CONFIG",
            "COPILOT_GITHUB_TOKEN",
            "MOONSHOT_API_KEY",
            "GROK_HOME",
            "CLAUDE_CONFIG_DIR",
            "CODEX_HOME",
            "OPENAI_API_KEY",
            "AGY_CLI_DISABLE_AUTO_UPDATE",
            "ANTIGRAVITY_HOME",
            "OCTET_SECRET_VALUE_API_TOKEN",
            "octet_secret_value_db",
            "OCTET_SECRET_VALUE_STORE",
        ] {
            assert!(is_leak(removed), "{removed}");
        }
        // Octet's own settings are no secret's value, whatever their name.
        for kept in ["OCTET_SECRET_STORE", "octet_secret_store", "OCTET_SECRET_X", "OCTET_SECRETS"] {
            assert!(!is_leak(kept) && !is_secret_var(kept), "{kept}");
        }
        assert!(!is_secret_var("MY_OCTET_SECRET_VALUE_X"));
    }

    #[test]
    fn the_folders_the_makers_installers_use_are_read_as_a_person_writes_them() {
        let home = dirs::home_dir().unwrap();
        assert_eq!(expand("~/.local/bin"), Some(home.join(".local/bin")));
        // (A variable every system has, set by the test runner too.)
        let path = std::env::var("PATH").unwrap();
        assert_eq!(expand(r"%PATH%\x"), Some(PathBuf::from(format!(r"{path}\x"))));
        assert_eq!(expand(r"%OCTET_NOBODY_SETS_THIS%\x"), None);
        assert_eq!(expand("/usr/local/bin"), Some(PathBuf::from("/usr/local/bin")));
        // Codex's own folder on Windows is one of the places looked in.
        let codex = crate::provider::CODEX.installer.as_ref().unwrap();
        assert_eq!(codex.lands_windows, r"%LOCALAPPDATA%\Programs\OpenAI\Codex\bin");
        if cfg!(windows) {
            let local = std::env::var("LOCALAPPDATA").unwrap();
            assert_eq!(
                expand(codex.here().2),
                Some(PathBuf::from(format!(r"{local}\Programs\OpenAI\Codex\bin")))
            );
        }
        // Google's installer puts `agy` in `~/.local/bin`, on Windows in
        // `%LOCALAPPDATA%\agy\bin`: both are looked in, on no PATH as well.
        let agy = crate::provider::ANTIGRAVITY.installer.as_ref().unwrap();
        assert_eq!((agy.lands, agy.lands_windows), ("~/.local/bin", r"%LOCALAPPDATA%\agy\bin"));
        let looked = well_known_dirs(&crate::provider::ANTIGRAVITY);
        assert!(looked.contains(&home.join(".local").join("bin")), "{looked:?}");
        if cfg!(windows) {
            let local = std::env::var("LOCALAPPDATA").unwrap();
            assert!(looked.contains(&PathBuf::from(local).join("agy").join("bin")), "{looked:?}");
        }
    }

    /// A program that reads its input to the end and then ends by itself
    /// (`sort`, on Windows and elsewhere), its output going nowhere.
    fn reader_to_the_end() -> tokio::process::Child {
        let mut cmd = Command::new("sort");
        cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
        cmd.spawn().expect("could not start sort")
    }

    /// Why every program's input is closed by giving its handle up: tokio's
    /// `shutdown` of a child's input only flushes it on Windows, so the
    /// program never sees its input end and waits until it is killed.
    #[tokio::test]
    async fn a_program_sees_its_input_end_only_when_the_handle_is_given_up() {
        use tokio::io::AsyncWriteExt;

        // The old way: `shutdown`, and the handle kept.
        let mut child = reader_to_the_end();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(b"b\na\n").await.unwrap();
        stdin.shutdown().await.unwrap();
        let after_shutdown = tokio::time::timeout(Duration::from_millis(1500), child.wait()).await;
        if cfg!(windows) {
            assert!(after_shutdown.is_err(), "the program ended after `shutdown`: {after_shutdown:?}");
        }
        // Giving the handle up then ends it.
        drop(stdin);
        let ended = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
        assert!(matches!(ended, Ok(Ok(status)) if status.success()), "{ended:?}");

        // The new way: the handle given up at once.
        let mut child = reader_to_the_end();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(b"b\na\n").await.unwrap();
        let closed = std::time::Instant::now();
        drop(stdin);
        let ended = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
        assert!(matches!(ended, Ok(Ok(status)) if status.success()), "{ended:?}");
        assert!(closed.elapsed() < Duration::from_secs(1), "it took {:?} to end", closed.elapsed());
    }

    #[test]
    fn reads_npm_wrappers() {
        let text = "@ECHO off\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n)\r\n\"%_prog%\"  \"%dp0%\\node_modules\\@openai\\codex\\bin\\codex.js\" %*\r\n";
        assert_eq!(npm_shim_script(text).as_deref(), Some("node_modules\\@openai\\codex\\bin\\codex.js"));
        assert_eq!(npm_shim_script("@echo off\r\nfoo.exe %*"), None);
    }
}
