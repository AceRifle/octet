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
    upper == "FORCE_CODE_TERMINAL" || PREFIXES.iter().any(|prefix| upper.starts_with(prefix))
}

/// How long a vendor program started for a short question gets to end by itself
/// once its input is closed, before it is ended with everything it started.
pub const END_GRACE: Duration = Duration::from_secs(5);
/// The same for a program whose caller gave up waiting: it may be in the middle
/// of renewing its sign-in over a slow network.
pub const GIVEN_UP_GRACE: Duration = Duration::from_secs(20);

/// [`END_GRACE`], shortened in a debug build when `OCTET_END_GRACE_MS` is set.
pub fn end_grace() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("OCTET_END_GRACE_MS").ok().and_then(|ms| ms.parse().ok()) {
        return Duration::from_millis(ms);
    }
    END_GRACE
}

/// [`GIVEN_UP_GRACE`], shortened in a debug build when `OCTET_GIVEN_UP_GRACE_MS`
/// is set.
pub fn given_up_grace() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("OCTET_GIVEN_UP_GRACE_MS").ok().and_then(|ms| ms.parse().ok()) {
        return Duration::from_millis(ms);
    }
    GIVEN_UP_GRACE
}

/// End a vendor program without cutting off what it is saving: wait up to
/// `grace` for it to end by itself (its input must be closed by now), then end
/// whatever is left of it and of what it started.
pub async fn end_gently(pid: Option<u32>, child: &mut tokio::process::Child, grace: Duration) {
    drop(child.stdin.take());
    let _ = tokio::time::timeout(grace, child.wait()).await;
    kill_tree(pid, child).await;
}

/// A vendor program started for a short question. [`ShortRun::end`] closes it
/// gently. Dropped instead (the caller's time ran out), it is not cut off
/// either: a task of its own gives it [`given_up_grace`] to end by itself,
/// and only then ends its tree. What it is [holding](ShortRun::holding) is let
/// go only once the program has ended.
pub struct ShortRun {
    child: Option<tokio::process::Child>,
    pid: Option<u32>,
    cleanup_dir: Option<PathBuf>,
    held: Vec<Box<dyn Send>>,
}

impl ShortRun {
    pub fn new(child: tokio::process::Child) -> Self {
        let pid = child.id();
        Self { child: Some(child), pid, cleanup_dir: None, held: Vec::new() }
    }

    /// Keep `held` until the program has ended, however this run ends (an
    /// account held in use, say, which must not be let go while its program
    /// may still run). Several calls add up. [`ShortRun::into_child`] lets go
    /// of it at once.
    pub fn holding(mut self, held: impl Send + 'static) -> Self {
        self.held.push(Box::new(held));
        self
    }

    /// Remove `dir` after the program is ended if this run is dropped before
    /// [`ShortRun::end`] (on Windows a scratch folder held as the program's
    /// working directory cannot be removed until the program exits).
    pub fn remove_dir_on_drop(mut self, dir: PathBuf) -> Self {
        self.cleanup_dir = Some(dir);
        self
    }

    pub fn child(&mut self) -> &mut tokio::process::Child {
        self.child.as_mut().expect("ShortRun still owns its child")
    }

    /// Take the child back when a start is promoted into a long-lived session.
    pub fn into_child(mut self) -> tokio::process::Child {
        self.pid = None;
        self.cleanup_dir = None;
        // (A long-lived session has guards of its own.)
        self.held.clear();
        self.child.take().expect("ShortRun still owns its child")
    }

    /// End the program gently, giving it [`end_grace`] once its input is closed.
    pub async fn end(mut self) {
        let pid = self.pid.take();
        self.cleanup_dir = None;
        let held = std::mem::take(&mut self.held);
        if let Some(mut child) = self.child.take() {
            end_gently(pid, &mut child, end_grace()).await;
        }
        drop(held);
    }
}

impl Drop for ShortRun {
    fn drop(&mut self) {
        let pid = self.pid.take();
        let cleanup = self.cleanup_dir.take();
        let Some(mut child) = self.child.take() else { return };
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let held = std::mem::take(&mut self.held);
            handle.spawn(async move {
                end_gently(pid, &mut child, given_up_grace()).await;
                drop(held);
                if let Some(dir) = cleanup {
                    let _ = std::fs::remove_dir_all(dir);
                }
            });
        } else if let Some(pid) = pid {
            // (What it holds goes with it.)
            kill_tree_detached(pid);
        }
    }
}

/// Spawn a command to end `pid` and everything it started without waiting for
/// it (used from synchronous `Drop` when no async runtime is available).
fn kill_tree_detached(pid: u32) {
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

/// A Windows Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` bound to a
/// spawned child process so that dropping the job terminates the child and any
/// grandchild processes it spawned (including orphaned shells). On non-Windows
/// platforms this is a zero-sized no-op (Unix uses `process_group(0)` with
/// [`kill_tree`]).
///
/// During `shutdown()`, always close stdin and wait up to [`end_grace`] BEFORE
/// dropping `ChildJob` so a vendor program can finish renewing its sign-in.
pub struct ChildJob {
    #[cfg(windows)]
    handle: *mut std::ffi::c_void,
}

#[cfg(windows)]
// SAFETY: a Win32 Job Object handle may be closed from any thread.
unsafe impl Send for ChildJob {}
#[cfg(windows)]
// SAFETY: `ChildJob` never mutates through `&self`; the handle is closed once in `Drop`.
unsafe impl Sync for ChildJob {}

#[cfg(windows)]
mod win_job {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Default)]
    pub(super) struct BasicLimits {
        pub per_process_user_time_limit: i64,
        pub per_job_user_time_limit: i64,
        pub limit_flags: u32,
        pub minimum_working_set_size: usize,
        pub maximum_working_set_size: usize,
        pub active_process_limit: u32,
        pub affinity: usize,
        pub priority_class: u32,
        pub scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    pub(super) struct ExtendedLimits {
        pub basic: BasicLimits,
        pub io_counters: [u64; 6],
        pub process_memory_limit: usize,
        pub job_memory_limit: usize,
        pub peak_process_memory_used: usize,
        pub peak_job_memory_used: usize,
    }

    pub(super) const EXTENDED_LIMIT_INFORMATION: i32 = 9;
    pub(super) const KILL_ON_JOB_CLOSE: u32 = 0x2000;

    extern "system" {
        pub(super) fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> *mut c_void;
        pub(super) fn SetInformationJobObject(
            job: *mut c_void,
            class: i32,
            info: *const c_void,
            size: u32,
        ) -> i32;
        pub(super) fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
        pub(super) fn CloseHandle(handle: *mut c_void) -> i32;
    }
}

impl ChildJob {
    /// Create an anonymous Windows Job Object with `KILL_ON_JOB_CLOSE` and
    /// assign `child` to it. Returns `None` on non-Windows or if assignment fails.
    pub fn assign(child: &tokio::process::Child) -> Option<Self> {
        #[cfg(windows)]
        {
            let raw = child.raw_handle()?;
            let limits = win_job::ExtendedLimits {
                basic: win_job::BasicLimits { limit_flags: win_job::KILL_ON_JOB_CLOSE, ..Default::default() },
                ..Default::default()
            };
            // SAFETY: Win32 job creation and limit configuration with exact struct size;
            // `raw` is the live child's process handle.
            unsafe {
                let handle = win_job::CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
                if handle.is_null() {
                    return None;
                }
                let job = ChildJob { handle };
                let size = std::mem::size_of::<win_job::ExtendedLimits>() as u32;
                let set = win_job::SetInformationJobObject(
                    job.handle,
                    win_job::EXTENDED_LIMIT_INFORMATION,
                    (&raw const limits).cast(),
                    size,
                );
                (set != 0 && win_job::AssignProcessToJobObject(job.handle, raw.cast()) != 0).then_some(job)
            }
        }
        #[cfg(not(windows))]
        {
            let _ = child;
            None
        }
    }
}

impl Drop for ChildJob {
    fn drop(&mut self) {
        #[cfg(windows)]
        // SAFETY: `self.handle` is owned by this `ChildJob` and closed once.
        unsafe {
            win_job::CloseHandle(self.handle);
        }
    }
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
        kill_tree_detached(pid);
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

/// Locate a provider's ACP executable: an explicit override (`bin_env`) first,
/// then [`ProviderSpec::acp_bin`] when set (on `PATH` and the usual install
/// folders), else the same executable as [`find_program`].
pub fn find_acp(spec: &ProviderSpec) -> Result<Program> {
    locate_acp(spec).map(resolve)
}

/// The file [`find_acp`] starts the ACP server from, as it was found.
pub fn locate_acp(spec: &ProviderSpec) -> Result<PathBuf> {
    if spec.acp_bin.is_empty() {
        return locate(spec);
    }
    if let Some(path) = std::env::var_os(spec.bin_env).filter(|v| !v.is_empty()) {
        let path = PathBuf::from(path);
        if !path.is_file() {
            return Err(anyhow!("{} points to {}, which does not exist", spec.bin_env, path.display()));
        }
        return Ok(path);
    }
    which(spec.acp_bin).or_else(|| well_known(spec, spec.acp_bin)).ok_or_else(|| {
        anyhow!("{} is not installed (looked for `{}`). {}", spec.name, spec.acp_bin, spec.install_hint)
    })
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

/// Whether `path` points to a binary inside a macOS GUI application bundle
/// (`*.app/Contents/MacOS/...`). Running `--version` on such a binary on macOS
/// launches the vendor's desktop app instead of a CLI.
pub fn is_macos_app_bundle_binary(path: &Path) -> bool {
    let parts: Vec<std::borrow::Cow<'_, str>> = path
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(os) => Some(os.to_string_lossy()),
            _ => None,
        })
        .collect();
    parts.windows(3).any(|window| {
        let app = window[0].as_ref();
        app.len() > 4
            && app.as_bytes()[app.len() - 4..].eq_ignore_ascii_case(b".app")
            && window[1].eq_ignore_ascii_case("Contents")
            && window[2].eq_ignore_ascii_case("MacOS")
    })
}

/// Whether `path` or its canonical symlink target lives inside a macOS
/// `*.app/Contents/MacOS/` bundle.
pub(crate) fn is_macos_app_bundle_or_target(path: &Path) -> bool {
    if is_macos_app_bundle_binary(path) {
        return true;
    }
    std::fs::canonicalize(path).ok().is_some_and(|real| is_macos_app_bundle_binary(&real))
}

#[cfg(any(windows, test))]
fn parse_pathext(raw: Option<&str>) -> Vec<String> {
    let parsed: Vec<String> = raw
        .unwrap_or("")
        .split(';')
        .map(|entry| entry.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|ext| !ext.is_empty())
        .collect();
    if parsed.is_empty() {
        vec!["exe".into(), "cmd".into(), "bat".into()]
    } else {
        parsed
    }
}

#[cfg(windows)]
fn pathext_extensions() -> Vec<String> {
    parse_pathext(std::env::var("PATHEXT").ok().as_deref())
}

#[cfg(any(windows, test))]
fn find_in_dir_with_exts(dir: &Path, name: &str, exts: &[String]) -> Option<PathBuf> {
    for ext in exts {
        let candidate = dir.join(format!("{name}.{ext}"));
        if candidate.is_file() && !is_macos_app_bundle_or_target(&candidate) {
            return Some(candidate);
        }
    }
    let entries: Vec<PathBuf> =
        std::fs::read_dir(dir).ok()?.filter_map(|entry| entry.ok().map(|e| e.path())).collect();
    for ext in exts {
        let wanted = format!("{name}.{ext}");
        if let Some(found) = entries.iter().find(|path| {
            path.file_name()
                .and_then(|file| file.to_str())
                .is_some_and(|file| file.eq_ignore_ascii_case(&wanted))
                && path.is_file()
                && !is_macos_app_bundle_or_target(path)
        }) {
            return Some(found.clone());
        }
    }
    None
}

fn find_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let exts = pathext_extensions();
        find_in_dir_with_exts(dir, name, &exts)
    }
    #[cfg(not(windows))]
    {
        let candidate = dir.join(name);
        (candidate.is_file() && !is_macos_app_bundle_or_target(&candidate)).then_some(candidate)
    }
}

pub(crate) fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|dir| find_in_dir(&dir, name))
}

/// The usual install folders, and the one the maker's own installer puts
/// the program in (Codex's on Windows is on no `PATH` an engine that is
/// already running has: it is found there right after Octet installed it).
fn well_known(spec: &ProviderSpec, name: &str) -> Option<PathBuf> {
    well_known_dirs(spec).into_iter().find_map(|dir| find_in_dir(&dir, name))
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
    let lower = text.to_ascii_lowercase();
    let markers = ["%dp0%\\", "%~dp0\\"];
    let mut offset = 0;
    while offset < lower.len() {
        let slice = &lower[offset..];
        let next = markers
            .iter()
            .filter_map(|marker| slice.find(marker).map(|pos| (pos, marker.len())))
            .min_by_key(|&(pos, _)| pos);
        let Some((pos, len)) = next else { break };
        let start = offset + pos + len;
        let rest = &text[start..];
        let end = rest.find('"').unwrap_or(rest.len());
        let candidate = rest[..end].trim();
        if candidate.to_ascii_lowercase().ends_with(".js") {
            return Some(candidate.to_string());
        }
        offset = start;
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

    #[tokio::test]
    async fn end_gently_and_short_run_let_a_program_finish_when_its_input_closes() {
        use tokio::io::AsyncWriteExt;

        // `end_gently` drops any remaining stdin handle and waits for exit.
        let mut child = reader_to_the_end();
        let pid = child.id();
        end_gently(pid, &mut child, Duration::from_secs(5)).await;
        assert!(matches!(child.try_wait(), Ok(Some(status)) if status.success()));

        // `ShortRun::end` lets a program whose input was closed exit by itself.
        let mut run = ShortRun::new(reader_to_the_end());
        let mut stdin = run.child().stdin.take().unwrap();
        stdin.write_all(b"b\na\n").await.unwrap();
        drop(stdin);
        run.end().await;

        // Dropping `ShortRun` inside the runtime hands the child to a task
        // instead of cutting it off at once, and it finishes cleanly.
        let mut run = ShortRun::new(reader_to_the_end());
        let mut stdin = run.child().stdin.take().unwrap();
        stdin.write_all(b"z\na\n").await.unwrap();
        drop(stdin);
        drop(run);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    /// What a `ShortRun` holds lives as long as its program, whether the run
    /// is ended or given up, and goes at once when the run becomes a session.
    #[tokio::test]
    async fn what_a_short_run_holds_is_let_go_only_once_its_program_has_ended() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        /// Says when it is let go.
        struct Held(Arc<AtomicBool>);
        impl Drop for Held {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        async fn let_go(gone: &AtomicBool) {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            while !gone.load(Ordering::SeqCst) {
                assert!(tokio::time::Instant::now() < deadline, "never let go after the program ended");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }

        // Given up: the program runs on (its input is kept open here), and
        // so does what it holds; once the program ends, it is let go.
        let gone = Arc::new(AtomicBool::new(false));
        let mut run = ShortRun::new(reader_to_the_end()).holding(Held(gone.clone())).holding(());
        let input = run.child().stdin.take().unwrap();
        drop(run);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!gone.load(Ordering::SeqCst), "let go while the program still runs");
        drop(input);
        let_go(&gone).await;

        // Ended: the same, while `end` waits for the program.
        let gone = Arc::new(AtomicBool::new(false));
        let mut run = ShortRun::new(reader_to_the_end()).holding(Held(gone.clone()));
        let input = run.child().stdin.take().unwrap();
        let ending = tokio::spawn(run.end());
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!gone.load(Ordering::SeqCst), "let go while the program still runs");
        drop(input);
        ending.await.unwrap();
        assert!(gone.load(Ordering::SeqCst), "still held after `end`");

        // Promoted to a session: let go at once, the program running on.
        let gone = Arc::new(AtomicBool::new(false));
        let run = ShortRun::new(reader_to_the_end()).holding(Held(gone.clone()));
        let mut child = run.into_child();
        assert!(gone.load(Ordering::SeqCst), "still held by a run that became a session");
        drop(child.stdin.take());
        let ended = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
        assert!(matches!(ended, Ok(Ok(status)) if status.success()), "{ended:?}");
    }

    #[test]
    fn reads_npm_wrappers() {
        let text = "@ECHO off\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n)\r\n\"%_prog%\"  \"%dp0%\\node_modules\\@openai\\codex\\bin\\codex.js\" %*\r\n";
        assert_eq!(npm_shim_script(text).as_deref(), Some("node_modules\\@openai\\codex\\bin\\codex.js"));
        let upper = "@ECHO off\r\n\"%_prog%\" \"%DP0%\\node_modules\\@openai\\codex\\bin\\Codex.JS\" %*\r\n";
        assert_eq!(npm_shim_script(upper).as_deref(), Some("node_modules\\@openai\\codex\\bin\\Codex.JS"));
        let tilde = "@ECHO off\r\nnode \"%~dp0\\node_modules\\@anthropic-ai\\claude\\cli.js\" %*\r\n";
        assert_eq!(npm_shim_script(tilde).as_deref(), Some("node_modules\\@anthropic-ai\\claude\\cli.js"));
        assert_eq!(npm_shim_script("@echo off\r\nfoo.exe %*"), None);
    }

    #[test]
    fn macos_app_bundle_binaries_are_rejected() {
        assert!(!is_macos_app_bundle_binary(Path::new("/usr/local/bin/claude")));
        assert!(!is_macos_app_bundle_binary(Path::new("~/.local/bin/codex")));
        assert!(!is_macos_app_bundle_binary(Path::new(r"C:\Users\me\AppData\Local\agy\bin\agy.exe")));
        assert!(!is_macos_app_bundle_binary(Path::new("/Applications/Codex.app/Contents/Resources/cli")));
        assert!(is_macos_app_bundle_binary(Path::new("/Applications/Codex.app/Contents/MacOS/Codex")));
        assert!(is_macos_app_bundle_binary(Path::new("/Applications/Claude.app/Contents/MacOS/claude")));
        assert!(is_macos_app_bundle_binary(Path::new("/Users/me/Apps/Tool.APP/contents/macos/helper/bin")));
    }

    #[test]
    fn pathext_and_case_insensitive_lookup_work() {
        assert_eq!(parse_pathext(Some(".COM;.EXE;.CMD")), vec!["com", "exe", "cmd"]);
        assert_eq!(parse_pathext(Some("")), vec!["exe", "cmd", "bat"]);
        assert_eq!(parse_pathext(None), vec!["exe", "cmd", "bat"]);

        let dir = std::env::temp_dir().join(format!("octet-pathext-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("CLAUDE.CMD");
        std::fs::write(&file, "@echo off\r\n").unwrap();
        let exts = parse_pathext(Some(".EXE;.CMD"));
        let found = find_in_dir_with_exts(&dir, "claude", &exts).expect("should find CLAUDE.CMD");
        assert!(found.file_name().unwrap().to_string_lossy().eq_ignore_ascii_case("claude.cmd"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_acp_respects_bin_env_and_separate_acp_bin() {
        // Without `bin_env` set, `find_acp` looks for `acp_bin` and names it
        // in the install hint, while `find_program` looks for `bin`.
        let missing = ProviderSpec {
            bin: "octet-test-missing-main-bin",
            acp_bin: "octet-test-missing-acp-bin",
            bin_env: "OCTET_TEST_UNSET_ACP_BIN_ENV",
            ..crate::provider::VIBE
        };
        let acp_err = find_acp(&missing).unwrap_err().to_string();
        assert!(acp_err.contains("Mistral Vibe"), "{acp_err}");
        assert!(acp_err.contains("octet-test-missing-acp-bin"), "{acp_err}");
        assert!(acp_err.contains(missing.install_hint), "{acp_err}");
        let main_err = find_program(&missing).unwrap_err().to_string();
        assert!(main_err.contains("octet-test-missing-main-bin"), "{main_err}");

        // With `bin_env` set to an existing file, `find_acp` respects `bin_env`
        // first even when `acp_bin` is non-empty.
        let dir = std::env::temp_dir().join(format!("octet-find-acp-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("fake-vibe-acp.exe");
        std::fs::write(&fake, b"").unwrap();
        let env_var = "OCTET_TEST_FIND_ACP_OVERRIDE_BIN";
        std::env::set_var(env_var, &fake);
        let overridden = ProviderSpec {
            bin: "octet-test-missing-main-bin",
            acp_bin: "octet-test-missing-acp-bin",
            bin_env: env_var,
            ..crate::provider::VIBE
        };
        let program = find_acp(&overridden).expect("bin_env override should win");
        assert_eq!(program.exe, fake);
        std::env::remove_var(env_var);
        let _ = std::fs::remove_dir_all(&dir);

        // With `VIBE` fenced by `.cargo/config.toml` (`OCTET_VIBE_BIN`),
        // `find_acp(&VIBE)` respects the fence and fails cleanly.
        let fenced = find_acp(&crate::provider::VIBE).unwrap_err().to_string();
        assert!(fenced.contains("OCTET_VIBE_BIN"), "{fenced}");
    }

    #[test]
    fn is_leak_strips_force_code_terminal_case_insensitively() {
        assert!(is_leak("FORCE_CODE_TERMINAL"));
        assert!(is_leak("force_code_terminal"));
        assert!(is_leak("Force_Code_Terminal"));
        assert!(!is_leak("FORCE_CODE_TERMINAL_EXTRA"));
        assert!(!is_leak("PATH"));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn child_job_kills_orphaned_grandchild_on_drop() {
        use tokio::io::{AsyncBufReadExt, BufReader};

        let mut cmd = Command::new("powershell");
        cmd.args([
            "-NoProfile",
            "-Command",
            "$p = Start-Process -FilePath 'cmd.exe' -ArgumentList '/c ping -n 30 127.0.0.1 >nul' -WindowStyle Hidden -PassThru; Write-Output $p.Id",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000);
        let mut child = cmd.spawn().expect("spawn parent powershell");
        let job = ChildJob::assign(&child).expect("assign child to ChildJob");

        let stdout = child.stdout.take().unwrap();
        let mut lines = BufReader::new(stdout).lines();
        let pid_line = tokio::time::timeout(Duration::from_secs(15), lines.next_line())
            .await
            .expect("read grandchild pid in time")
            .expect("io ok")
            .expect("got pid line");
        let grandchild_pid: u32 = pid_line.trim().parse().expect("valid pid");
        // Wait for parent powershell to exit cleanly on its own (leaving grandchild orphaned).
        let status = tokio::time::timeout(Duration::from_secs(10), child.wait())
            .await
            .expect("parent exits in time")
            .expect("wait ok");
        assert!(status.success());
        assert!(
            octet_core::proc::is_alive(grandchild_pid),
            "grandchild should still be alive before job drop"
        );

        // Dropping ChildJob must terminate the orphaned grandchild promptly.
        drop(job);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while octet_core::proc::is_alive(grandchild_pid) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "grandchild {grandchild_pid} still alive after ChildJob drop"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
}
