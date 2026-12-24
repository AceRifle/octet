//! The providers Octet knows how to drive.

use std::time::Duration;

/// How long a program started over ACP usually gets to answer `initialize`.
const START_LIMIT: Duration = Duration::from_secs(60);

/// A program's own sign-in over ACP in which the program itself opens the
/// browser and receives the answer on the computer (`authenticate` with
/// [`method`](Self::method)): nobody pastes a code, and Octet is never
/// handed an address or a code. Asked only by the sign-in dialog
/// (`octet_accounts::guided`, at the computer), never by a thread.
#[derive(Debug)]
pub struct BrowserSignIn {
    /// The `authenticate` method, when the program lists it in its answer
    /// to `initialize`.
    pub method: &'static str,
    /// How the program's error answer begins when it cannot open a browser
    /// where it runs: the sign-in then turns into the code way.
    pub no_browser: &'static str,
}

/// Static facts about one provider's CLI.
#[derive(Debug)]
pub struct ProviderSpec {
    /// Short key used everywhere in Octet (`claude`, `codex`).
    pub id: &'static str,
    /// Name shown to the user.
    pub name: &'static str,
    /// Program name looked up on `PATH`.
    pub bin: &'static str,
    /// Separate executable name for ACP mode when the provider ships one
    /// (for example `vibe-acp` alongside `vibe`). Empty when [`bin`](Self::bin)
    /// itself speaks ACP via [`acp_args`](Self::acp_args).
    pub acp_bin: &'static str,
    /// Environment variable that overrides the program (used by tests).
    pub bin_env: &'static str,
    /// Environment variable that points the CLI at a private profile folder.
    /// This is what keeps several accounts of one provider apart. Empty when
    /// the CLI has no such thing: it then has one login for the whole
    /// computer, so Octet can connect only one account of it.
    pub profile_env: &'static str,
    pub install_hint: &'static str,
    /// The maker's page that says how to install the program: the link a
    /// window offers for a program Octet does not install itself.
    pub page: &'static str,
    /// The maker's own installer, which Octet runs after a yes (capability
    /// `provider_install`). None: Octet only links to [`page`](Self::page).
    pub installer: Option<Installer>,
    /// Other names the program is installed under, tried after `bin`.
    pub alt_bins: &'static [&'static str],
    /// The arguments that start the program as an Agent Client Protocol
    /// (ACP) agent on its standard input and output. Empty for the
    /// providers that have an adapter of their own.
    pub acp_args: &'static [&'static str],
    /// Flags passed after `acp_args` at every ACP start when the help of
    /// the program's ACP mode (`<acp_args> --help`, asked once per program
    /// file) lists them: an older version without one still starts.
    pub acp_flags_if_listed: &'static [&'static str],
    /// Variables set for the program when Octet starts it for a thread
    /// (after the scrub of `process::clean_env`).
    pub env: &'static [(&'static str, &'static str)],
    /// Variables taken out of its environment as well, whatever their
    /// letter case: ones that would change which account or project the
    /// program uses.
    pub env_remove: &'static [&'static str],
    /// Each start over ACP gets a folder of its own for temporary files
    /// (`TEMP`/`TMP` on Windows, `TMPDIR` elsewhere) under Octet's home,
    /// removed with what is in it once the program has stopped.
    pub own_temp: bool,
    /// When the program says nobody is signed in, Octet may ask it once to
    /// pick up the login it keeps (ACP's `authenticate`). Off where that
    /// would start the vendor's own sign-in instead.
    pub authenticate: bool,
    /// The program has an adapter of its own as well, used when it cannot
    /// be run over ACP (a version without it, or a start that fails).
    pub old_adapter: bool,
    /// The arguments of the vendor's own sign-in command. Empty when
    /// starting the program itself is how one signs in.
    pub sign_in_args: &'static [&'static str],
    /// The vendor's sign-in can be followed without a terminal: Octet
    /// starts it, reads the address (and code) it prints, and hands a
    /// pasted code on (`octet_accounts::guided`). Only set where that was
    /// tried with the real program; the others sign in in a terminal.
    pub guided_sign_in: bool,
    /// The program can sign in without a code at the computer itself
    /// ([`BrowserSignIn`]); the code way of `guided_sign_in` stays for
    /// another device and as the fallback.
    pub browser_sign_in: Option<BrowserSignIn>,
    /// How long it may take to answer ACP's `initialize`, wherever Octet
    /// starts it over ACP (a thread, a look at its models, a sign-in).
    pub start_limit: Duration,
    /// Where in the vendor's documentation the values above come from.
    pub docs: &'static str,
    /// Nobody on this project has tried Octet with the real program yet:
    /// it is tested against a stand-in only. The one place that says so.
    pub untried: bool,
    /// How the program's version is read and how it is updated, as its
    /// maker documents it. None: Octet neither reads its version nor
    /// offers to update it.
    pub upkeep: Option<Upkeep>,
}

/// How a program is kept up to date, as its maker documents it
/// (`octet_backend::upkeep`). Which of these applies depends on how the
/// program was installed, which is told from where its file is.
#[derive(Debug)]
pub struct Upkeep {
    /// The arguments that make it print its version and end.
    pub version_args: &'static [&'static str],
    /// The package it is published as on npm: an npm install is updated
    /// with `npm install -g <package>@latest`, and its newest version is
    /// the registry's `latest`.
    pub npm_package: &'static str,
    /// The program's own update command for an install made by its maker's
    /// own installer (`claude update`); empty where none is documented.
    pub self_update: &'static [&'static str],
    /// Where its maker's own installer puts it: parts of a path, in lower
    /// case with forward slashes, `{bin}` standing for the program's name.
    /// A program found there (or whose file leads there) was installed so.
    pub own_install: &'static [&'static str],
    /// Where its maker's own installer says which version is the newest,
    /// with `{channel}` for the channel: a page that answers with the
    /// version alone, or (`tag_prefix` set) JSON whose `tag_name` is the
    /// version after that prefix.
    pub releases: &'static str,
    /// The text before the version in `tag_name` (`rust-v`); empty when
    /// `releases` answers with the version alone.
    pub tag_prefix: &'static str,
    /// The variable that points `releases` at a stand-in (debug builds
    /// only, for the tests).
    pub releases_env: &'static str,
    /// Its package on winget (`Anthropic.ClaudeCode`); empty for none.
    pub winget_id: &'static str,
    /// Its casks on Homebrew, each with the channel of `releases` it
    /// follows.
    pub brew_casks: &'static [(&'static str, &'static str)],
    /// Where in the maker's documentation the values above come from.
    pub docs: &'static str,
}

/// A program's own installer, as its maker documents it
/// (`octet_backend::upkeep::prepare_install`): a script fetched from the
/// maker's address into a file and run with the system's shell for it, never
/// piped. Each text is said to the person before the yes. The values for
/// Linux and macOS come first, those for Windows after.
#[derive(Debug)]
pub struct Installer {
    /// Whose installer it is ("Anthropic").
    pub maker: &'static str,
    /// The script's address.
    pub script: &'static str,
    pub script_windows: &'static str,
    /// The maker's own command, word for word as they print it.
    pub command: &'static str,
    pub command_windows: &'static str,
    /// The shell the script is written for (`bash`, `sh`); on Windows it is
    /// always PowerShell.
    pub shell: &'static str,
    /// Where the program lands, as a person reads it.
    pub lands: &'static str,
    pub lands_windows: &'static str,
    /// What else the installer changes, in one sentence; empty for nothing.
    pub changes: &'static str,
    pub changes_windows: &'static str,
    /// The hosts the address may lead to (its redirects), all over HTTPS.
    pub hosts: &'static [&'static str],
    /// Variables set for the installer after the scrub of
    /// `process::clean_env`.
    pub env: &'static [(&'static str, &'static str)],
    /// What is said when the installer is killed by the system for lack of
    /// memory (code 137 on Linux); empty where the maker says nothing.
    pub low_memory: &'static str,
    /// The variable that points the address at a stand-in (debug builds
    /// only, for the tests).
    pub script_env: &'static str,
    /// Where in the maker's documentation the values above come from.
    pub docs: &'static str,
}

impl Installer {
    /// The values for the system this build runs on: (script, command,
    /// lands, changes).
    pub fn here(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        if cfg!(windows) {
            (self.script_windows, self.command_windows, self.lands_windows, self.changes_windows)
        } else {
            (self.script, self.command, self.lands, self.changes)
        }
    }
}

/// What the providers with an adapter of their own leave empty (and the
/// ACP programs that need nothing more in their environment).
const OWN_ADAPTER: ProviderSpec = ProviderSpec {
    id: "",
    name: "",
    bin: "",
    acp_bin: "",
    bin_env: "",
    profile_env: "",
    install_hint: "",
    page: "",
    installer: None,
    alt_bins: &[],
    acp_args: &[],
    acp_flags_if_listed: &[],
    env: &[],
    env_remove: &[],
    own_temp: false,
    authenticate: false,
    old_adapter: false,
    sign_in_args: &[],
    guided_sign_in: false,
    browser_sign_in: None,
    start_limit: START_LIMIT,
    docs: "",
    untried: false,
    upkeep: None,
};

pub const CLAUDE: ProviderSpec = ProviderSpec {
    id: "claude",
    name: "Claude Code",
    bin: "claude",
    bin_env: "OCTET_CLAUDE_BIN",
    profile_env: "CLAUDE_CONFIG_DIR",
    install_hint: "Install it from https://claude.com/claude-code",
    page: "https://claude.com/claude-code",
    // Anthropic's setup page (code.claude.com/docs/en/setup, read on
    // 2026-12-01; stage 11's research `r4-research.md`): the native
    // install puts `claude` in `~/.local/bin` (`%USERPROFILE%\.local\bin` on
    // Windows), changes neither PATH nor a profile, needs no administrator
    // rights, and is killed by Linux for lack of memory below about 512 MB
    // (it says so and ends with 137). `claude.ai` sends the script on from
    // `downloads.claude.ai`.
    installer: Some(Installer {
        maker: "Anthropic",
        script: "https://claude.ai/install.sh",
        script_windows: "https://claude.ai/install.ps1",
        command: "curl -fsSL https://claude.ai/install.sh | bash",
        command_windows: "irm https://claude.ai/install.ps1 | iex",
        shell: "bash",
        lands: "~/.local/bin",
        lands_windows: r"%USERPROFILE%\.local\bin",
        changes: "",
        changes_windows: "",
        hosts: &["claude.ai", "downloads.claude.ai"],
        env: &[],
        low_memory: "Claude Code needs about 512 MB of free memory to install.",
        script_env: "OCTET_CLAUDE_INSTALL_URL",
        docs: "code.claude.com/docs/en/setup (2026-12-01)",
    }),
    // Tried with Claude Code 2.1.326 (see docs/protocols.md).
    guided_sign_in: true,
    // Anthropic's setup page (code.claude.com/docs/en/setup, read on
    // 2026-11-26): `claude --version` prints `2.1.211 (Claude Code)`;
    // `claude update` updates a native install; an npm install is updated
    // with `npm install -g @anthropic-ai/claude-code@latest` ("Avoid
    // `npm update -g`"); WinGet with `winget upgrade Anthropic.ClaudeCode`;
    // Homebrew with `brew upgrade claude-code` (the stable channel) or
    // `brew upgrade claude-code@latest`. The newest version of each channel
    // is the one Claude Code's own installer reads (T3 Code's
    // `ClaudeMaintenance.ts`, `downloads.claude.ai/claude-code-releases/`).
    upkeep: Some(Upkeep {
        version_args: &["--version"],
        npm_package: "@anthropic-ai/claude-code",
        self_update: &["update"],
        // `~/.local/bin/claude.exe`, or a file under `~/.local/share/claude/`
        // (T3 Code).
        own_install: &["/.local/bin/{bin}.exe", "/.local/share/{bin}/", "/{bin}/versions/"],
        releases: "https://downloads.claude.ai/claude-code-releases/{channel}",
        tag_prefix: "",
        releases_env: "OCTET_CLAUDE_RELEASES_URL",
        winget_id: "Anthropic.ClaudeCode",
        brew_casks: &[("claude-code", "stable"), ("claude-code@latest", "latest")],
        docs: "code.claude.com/docs/en/setup (2026-11-26)",
    }),
    ..OWN_ADAPTER
};

pub const CODEX: ProviderSpec = ProviderSpec {
    id: "codex",
    name: "Codex",
    bin: "codex",
    bin_env: "OCTET_CODEX_BIN",
    profile_env: "CODEX_HOME",
    // OpenAI's own installer, which needs no Node (npm stays the way to
    // update a Codex that npm installed).
    install_hint: if cfg!(windows) {
        "Install it with `powershell -ExecutionPolicy ByPass -c \"irm https://chatgpt.com/codex/install.ps1 | iex\"`"
    } else {
        "Install it with `curl -fsSL https://chatgpt.com/codex/install.sh | sh`"
    },
    page: "https://learn.chatgpt.com/docs/codex/cli",
    // OpenAI's CLI page (learn.chatgpt.com/docs/codex/cli) and the scripts
    // themselves (read on 2026-12-01; `r4-research.md`): the standalone
    // install puts `codex` in `~/.local/bin` (a link into
    // `~/.codex/packages/standalone`), on Windows in
    // `%LOCALAPPDATA%\Programs\OpenAI\Codex\bin`; it adds its folder to PATH
    // in the shell's profile (Windows: the user's Path) when it is not there;
    // no administrator rights. It reads `CODEX_HOME` (taken out by the
    // scrub, so it installs into the usual `~/.codex`), and
    // `CODEX_NON_INTERACTIVE=1` (named in its own `--help`) skips its
    // questions. `chatgpt.com` sends the script on from `releases.openai.com`.
    installer: Some(Installer {
        maker: "OpenAI",
        script: "https://chatgpt.com/codex/install.sh",
        script_windows: "https://chatgpt.com/codex/install.ps1",
        command: "curl -fsSL https://chatgpt.com/codex/install.sh | sh",
        command_windows:
            "powershell -ExecutionPolicy ByPass -c \"irm https://chatgpt.com/codex/install.ps1 | iex\"",
        shell: "sh",
        lands: "~/.local/bin",
        lands_windows: r"%LOCALAPPDATA%\Programs\OpenAI\Codex\bin",
        changes: "It adds ~/.local/bin to PATH in your shell's profile (~/.bashrc, ~/.zshrc or ~/.profile) \
                  when it is not there yet.",
        changes_windows: "It adds that folder to your user Path.",
        hosts: &["chatgpt.com", "releases.openai.com"],
        env: &[("CODEX_NON_INTERACTIVE", "1")],
        low_memory: "",
        script_env: "OCTET_CODEX_INSTALL_URL",
        docs: "learn.chatgpt.com/docs/codex/cli (2026-12-01)",
    }),
    // Tried with codex-cli 0.169.0 (see docs/protocols.md).
    guided_sign_in: true,
    // OpenAI's CLI page (learn.chatgpt.com/docs/codex/cli and its CLI
    // reference, read on 2026-12-01) installs it with its own installer or
    // npm. A standalone install updates itself with `codex update` ("Check
    // for and apply a Codex CLI update when the installed release supports
    // self-update", Stable); an npm one with npm. The newest version of the
    // standalone install is read from Codex's own release channel (T3
    // Code's `CodexDriver.ts`), of an npm install from npm.
    upkeep: Some(Upkeep {
        version_args: &["--version"],
        npm_package: "@openai/codex",
        self_update: &["update"],
        // `~/.local/bin/codex` leads into `~/.codex/packages/standalone/`
        // (T3 Code); on Windows its own folder.
        own_install: &["/packages/standalone/", "/programs/openai/codex/bin/{bin}.exe"],
        releases: "https://releases.openai.com/codex/channels/{channel}",
        tag_prefix: "rust-v",
        releases_env: "OCTET_CODEX_RELEASES_URL",
        winget_id: "",
        brew_casks: &[],
        docs: "learn.chatgpt.com/docs/codex/cli (2026-11-26)",
    }),
    ..OWN_ADAPTER
};

/// Antigravity is driven through the ACP adapter (`agy acp`) when its
/// program has that mode, and through `antigravity.rs` (its headless JSON
/// lines) when it has not or its ACP start fails; never because of a
/// model's name. Its values were read in `agy --help` and `agy acp --help`
/// of versions 1.5.13 and 1.5.17 and in their answers to `initialize`
/// (1.5.13 on 2026-11-24, nobody signed in; `docs/protocols.md`), and in T3
/// Code's notes (LEARNED §4.1). On 2026-12-02 version 1.5.17 was run over
/// ACP signed in (stage 12, `docs/protocols.md`, *Antigravity 1.5.17 signed
/// in*): `initialize` in 0.2 s, `session/new` in 1.6 to 12 s; its `model`
/// setting holds families (`gemini-4-neon`) and `thought_level` the levels
/// of the model chosen (`low` … `xhigh`, none for an orchestrator), while
/// `agy models` and `models.availableModels` list one variant per level
/// (`gemini-4-neon-high`); edits, permission requests (Allow and Deny
/// only), resuming, loading and cancelling worked. A later run that day
/// (*Antigravity's commands, its own tools, instructions, …*) saw a
/// command (`run_command`: the command only in `rawInput.CommandLine`, the
/// bare command as the title), a tool server's tool asked about as `Run
/// mcp_octet_<tool>`, the `_meta.antigravity.systemPrompt.append` of a
/// session obeyed all session long, the plan in `_meta.antigravity.tier`,
/// and a second `session/prompt` while it worked (the first answered at
/// once with `end_turn`, the second ending the turn). Octet reads all of
/// these (`acp/permission.rs`, `acp/translate.rs`, `acp/mod.rs`). Not seen
/// there: a quota or rate-limit answer (read as T3 Code and Cloudroom read
/// it), a signed-out start, a file sent in a message.
pub const ANTIGRAVITY: ProviderSpec = ProviderSpec {
    id: "antigravity",
    name: "Antigravity",
    bin: "agy",
    acp_bin: "",
    bin_env: "OCTET_AGY_BIN",
    // One sign-in for the whole computer, kept where Antigravity keeps it:
    // Octet does not move it (no `--gemini-dir`, no pretended SSH session,
    // no `AGY_ACP_FORCE_FILE_STORAGE`), so it is started with its own
    // folders and uses the sign-in and settings it already has.
    profile_env: "",
    install_hint: "Install it from https://antigravity.google",
    page: "https://antigravity.google",
    // Google's Quickstart (antigravity.google/docs/getting-started?tab=cli)
    // and the scripts themselves (read on 2026-12-02, never run): the
    // script puts `agy` in `~/.local/bin` (`install.sh`: `TARGET_DIR=
    // "$HOME/.local/bin"`), on Windows in `%LOCALAPPDATA%\agy\bin`
    // (`install.ps1`: `Join-Path $env:LOCALAPPDATA "agy\bin"`), checks its
    // SHA-512 against Google's manifest, and then runs `agy install`, which
    // appends the folder to PATH in the shell's profile and purges or
    // updates old `agy`/`antigravity` aliases there (the install page's
    // `--skip-path` and `--skip-aliases`, antigravity.google/docs/install).
    // Neither script reads the keyboard; both end at once, changing
    // nothing, when `agy` is already there. No administrator rights. Both
    // addresses answer directly, without a redirect. Joined on the owner's
    // word: the real run is still to be made (README, *What only you can
    // try*).
    installer: Some(Installer {
        maker: "Google",
        script: "https://antigravity.google/cli/install.sh",
        script_windows: "https://antigravity.google/cli/install.ps1",
        command: "curl -fsSL https://antigravity.google/cli/install.sh | bash",
        command_windows: "irm https://antigravity.google/cli/install.ps1 | iex",
        shell: "bash",
        lands: "~/.local/bin",
        lands_windows: r"%LOCALAPPDATA%\agy\bin",
        changes: "It adds ~/.local/bin to PATH in your shell's profile, and removes or updates old agy and \
                  antigravity aliases there.",
        changes_windows:
            "It adds that folder to PATH in your shell's profile, and removes or updates old agy \
                          and antigravity aliases there.",
        hosts: &["antigravity.google"],
        env: &[],
        low_memory: "",
        script_env: "OCTET_AGY_INSTALL_URL",
        docs: "antigravity.google/docs/getting-started?tab=cli (2026-12-02)",
    }),
    acp_args: &["acp"],
    // Listed by `agy acp --help` of 1.5.17 ("If true, disable telemetry"),
    // taken at the signed-in run of 2026-12-02; Cloudroom passes it too.
    acp_flags_if_listed: &["--disable-telemetry"],
    // Nothing that is running is overwritten: it does not update itself
    // while Octet runs it. `true`, not `1`: T3 Code's note says "agy's
    // troubleshooting docs specify "true"; the interactive CLI keeps
    // self-updating with "1"" (T3 Code `antigravityAuthSupport.ts`,
    // 2026-11-25). Read there, not tried with the real program.
    env: &[("AGY_CLI_DISABLE_AUTO_UPDATE", "true")],
    // A stray key, project or sign-in switch of the shell Octet was started
    // from must not change which account or project it uses (T3 Code's
    // list; `GEMINI_*` goes in the scrub already).
    env_remove: &[
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "GOOGLE_APPLICATION_CREDENTIALS",
        "GOOGLE_CLOUD_PROJECT",
        "GOOGLE_CLOUD_LOCATION",
        "GOOGLE_CLOUD_QUOTA_PROJECT",
        "GOOGLE_GENAI_USE_VERTEXAI",
        "GCLOUD_PROJECT",
        "CLOUDSDK_CORE_PROJECT",
        "AGY_ACP_CCPA_PROJECT",
        "AGY_ACP_ENABLE_OAUTH",
        "AGY_ACP_FORCE_FILE_STORAGE",
        "ANTIGRAVITY_HARNESS_PATH",
    ],
    // Each start of older versions unpacks about 1 GB into the temporary
    // folder (T3 Code); 1.5.17 wrote nothing there in four starts.
    own_temp: true,
    // Its first way of signing in (`oauth-personal`, "Log in with Google")
    // would start a Google sign-in of its own: a thread never asks for it
    // (a thread never opens a browser by itself) and only says to sign in.
    // The sign-in dialog asks for it, on its own separate and explicit path
    // (`browser_sign_in`), when the person asked to sign in.
    authenticate: false,
    old_adapter: true,
    // Starting the program itself is how one signs in.
    sign_in_args: &[],
    // Followed in the app with `agy acp --login`. Tried with agy 1.5.17 on
    // 2026-11-25, every home and temporary folder pointed at a scratch
    // folder (docs/protocols.md): it prints Google's sign-in page on its
    // standard output, opens the default browser by itself on Windows
    // (`BROWSER` is not asked), and reads the code the page shows on its
    // standard input; with its input closed it ends with exit code 1, a
    // made-up code ends it with exit code 1 too. Not tried: a whole sign-in
    // with a real Google account, and any other system than Windows.
    guided_sign_in: true,
    // At the computer, without a code: `authenticate` with the method it
    // lists as "Log in with Google" makes `agy acp` open the browser itself
    // and receive Google's answer on the computer (T3 Code's
    // `AntigravityAuth.ts` and `antigravityAuthSupport.ts`, 2026-11-25,
    // where it says that without a display it answers "No browser is
    // available here…", code -32603). Read in T3 Code only: nobody has
    // tried a whole sign-in this way with the real program.
    browser_sign_in: Some(BrowserSignIn {
        method: "oauth-personal",
        no_browser: "No browser is available here",
    }),
    // Older versions unpack themselves on every start, "about a minute on
    // Windows", before they answer `initialize` (T3 Code's
    // `AntigravityAuth.ts`); T3 Code waits 90 seconds before it even shows
    // a hint. The same limit holds for `session/new`, `session/resume` and
    // `session/load` (1.5.17 signed in: 0.2 s and 1.6 to 12 s).
    start_limit: Duration::from_secs(150),
    docs: "agy acp --help (1.5.13, 1.5.17)",
    untried: false,
    alt_bins: &[],
    // It updates itself (outside Octet's threads, see `env`); Octet does
    // not start it only to read its version (every start unpacks it),
    // except once right after its installer ran (`upkeep::installed_version`,
    // `agy --version`, the check Google's Quickstart names).
    upkeep: None,
};

// ───────────── the programs driven through the one ACP adapter ─────────────
//
// Everything Octet assumes about these programs is in this table, so a
// wrong value is a one-line fix. For the five below, each value was read in
// the vendor's own documentation on 2026-11-16 (`docs` says where) unless a
// comment next to it says otherwise; none of them has been tried with the
// real program. (Antigravity, above, is the sixth.)
//
// `profile_env` is filled in only where the vendor documents a variable
// that moves the program's whole configuration and login folder; the others
// have one login for the whole computer.

pub const CURSOR: ProviderSpec = ProviderSpec {
    id: "cursor",
    name: "Cursor",
    bin: "agent",
    // Not in the documentation: the name older installs used.
    alt_bins: &["cursor-agent"],
    bin_env: "OCTET_CURSOR_BIN",
    // The documentation names no variable that moves the login.
    profile_env: "",
    acp_args: &["acp"],
    acp_flags_if_listed: &["--disable-project-configs", "--trust"],
    sign_in_args: &["login"],
    // Install page: https://cursor.com/docs/cli/installation
    install_hint: "Install it from https://cursor.com/docs/cli/installation",
    page: "https://cursor.com/docs/cli/installation",
    docs: "https://cursor.com/docs/cli/acp",
    guided_sign_in: false,
    untried: true,
    authenticate: true,
    ..OWN_ADAPTER
};

pub const OPENCODE: ProviderSpec = ProviderSpec {
    id: "opencode",
    name: "OpenCode",
    bin: "opencode",
    alt_bins: &[],
    bin_env: "OCTET_OPENCODE_BIN",
    // `OPENCODE_DB` moves its database only, not the whole folder: not used.
    profile_env: "",
    acp_args: &["acp"],
    // Disable OpenCode 2's built-in interactive `question` tool in headless
    // ACP mode so sessions never stall; Octet's own `ask` MCP tool handles
    // questions cleanly.
    env: &[("OPENCODE_CONFIG_CONTENT", r#"{"permission":{"question":"deny"}}"#)],
    // Sign-in command: https://opencode.ai/docs/cli/providers/
    sign_in_args: &["auth", "login"],
    // The install page itself was not found; this is the vendor's site.
    install_hint: "Install it from https://opencode.ai",
    page: "https://opencode.ai",
    docs: "https://opencode.ai/docs/acp",
    guided_sign_in: false,
    untried: true,
    authenticate: true,
    ..OWN_ADAPTER
};

pub const COPILOT: ProviderSpec = ProviderSpec {
    id: "copilot",
    name: "GitHub Copilot",
    bin: "copilot",
    alt_bins: &[],
    bin_env: "OCTET_COPILOT_BIN",
    // `COPILOT_HOME` moves its settings folder, but the login is kept in the
    // system's credential store, which it does not move: not used.
    profile_env: "",
    acp_args: &["--acp", "--stdio"],
    // Sign-in command (`copilot login`):
    // https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-command-reference
    sign_in_args: &["login"],
    // https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli
    install_hint: "Install it with `npm install -g @github/copilot`",
    page: "https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli",
    docs: "https://docs.github.com/en/copilot/reference/copilot-cli-reference/acp-server",
    guided_sign_in: false,
    untried: true,
    authenticate: true,
    ..OWN_ADAPTER
};

pub const KIMI: ProviderSpec = ProviderSpec {
    id: "kimi",
    name: "Kimi Code",
    bin: "kimi",
    alt_bins: &[],
    bin_env: "OCTET_KIMI_BIN",
    // "Moves all Kimi Code data", OAuth credentials included:
    // https://moonshotai.github.io/kimi-code/en/configuration/data-locations.html
    profile_env: "KIMI_CODE_HOME",
    acp_args: &["acp"],
    sign_in_args: &["login"],
    // From https://github.com/MoonshotAI/kimi-cli (which points to Kimi Code).
    install_hint: "Install it with `npm install -g @moonshot-ai/kimi-code`",
    page: "https://moonshotai.github.io/kimi-code/en/guides/getting-started.html",
    docs: "https://moonshotai.github.io/kimi-code/en/reference/kimi-command.html",
    guided_sign_in: false,
    untried: true,
    authenticate: true,
    ..OWN_ADAPTER
};

pub const GROK: ProviderSpec = ProviderSpec {
    id: "grok",
    name: "Grok",
    bin: "grok",
    alt_bins: &[],
    bin_env: "OCTET_GROK_BIN",
    // The documentation names no variable that moves `~/.grok`.
    profile_env: "",
    acp_args: &["agent", "stdio"],
    // `grok login` is named on that page only in an example's error text
    // ("Run `grok login` first"); no page describing the command was found.
    sign_in_args: &["login"],
    install_hint: "Install it from https://docs.x.ai/build/overview",
    page: "https://docs.x.ai/build/overview",
    docs: "https://docs.x.ai/build/cli/headless-scripting",
    guided_sign_in: false,
    untried: true,
    authenticate: true,
    ..OWN_ADAPTER
};

pub const KIRO: ProviderSpec = ProviderSpec {
    id: "kiro",
    name: "Kiro",
    bin: "kiro-cli",
    alt_bins: &[],
    bin_env: "OCTET_KIRO_BIN",
    // Kiro manages its own login per computer.
    profile_env: "",
    acp_args: &["acp"],
    sign_in_args: &["login"],
    install_hint: "Install it from https://kiro.dev/cli/",
    page: "https://kiro.dev/cli/",
    docs: "https://kiro.dev/docs/cli/acp/",
    guided_sign_in: false,
    untried: true,
    authenticate: true,
    ..OWN_ADAPTER
};

pub const CLINE: ProviderSpec = ProviderSpec {
    id: "cline",
    name: "Cline",
    bin: "cline",
    alt_bins: &[],
    bin_env: "OCTET_CLINE_BIN",
    // Cline stores credentials in the system keychain.
    profile_env: "",
    acp_args: &["--acp"],
    sign_in_args: &["auth"],
    install_hint: "Install it with `npm install -g cline`",
    page: "https://docs.cline.bot/cline-cli/overview",
    docs: "https://docs.cline.bot/cline-cli/acp-editor-integrations",
    guided_sign_in: false,
    untried: true,
    authenticate: true,
    ..OWN_ADAPTER
};

pub const KILO: ProviderSpec = ProviderSpec {
    id: "kilo",
    name: "Kilo Code",
    bin: "kilo",
    alt_bins: &["kilocode"],
    bin_env: "OCTET_KILO_BIN",
    // Kilo Code manages its own login per computer.
    profile_env: "",
    acp_args: &["acp"],
    sign_in_args: &["auth", "login"],
    install_hint: "Install it with `npm install -g @kilocode/cli`",
    page: "https://kilo.ai/docs/cli",
    docs: "https://kilo.ai/docs/cli",
    guided_sign_in: false,
    untried: true,
    authenticate: true,
    ..OWN_ADAPTER
};

pub const HERMES: ProviderSpec = ProviderSpec {
    id: "hermes",
    name: "Hermes",
    bin: "hermes",
    alt_bins: &[],
    bin_env: "OCTET_HERMES_BIN",
    // Hermes manages its own login per computer.
    profile_env: "",
    acp_args: &["acp"],
    sign_in_args: &["setup"],
    install_hint: "Install it from https://hermesagent.com",
    page: "https://hermesagent.com",
    docs: "https://hermesagent.com",
    guided_sign_in: false,
    untried: true,
    authenticate: true,
    ..OWN_ADAPTER
};

pub const DROID: ProviderSpec = ProviderSpec {
    id: "droid",
    name: "Factory Droid",
    bin: "droid",
    alt_bins: &[],
    bin_env: "OCTET_DROID_BIN",
    // Factory Droid manages its own login per computer.
    profile_env: "",
    acp_args: &["exec", "--output-format", "acp"],
    // Starting `droid` itself runs interactive device-pairing login / `/login`.
    sign_in_args: &[],
    install_hint: "Install it from https://docs.factory.ai/cli/getting-started/quickstart",
    page: "https://docs.factory.ai/cli/getting-started/quickstart",
    docs: "https://docs.factory.ai/cli/droid-exec/overview",
    guided_sign_in: false,
    untried: true,
    authenticate: true,
    ..OWN_ADAPTER
};

pub const VIBE: ProviderSpec = ProviderSpec {
    id: "vibe",
    name: "Mistral Vibe",
    bin: "vibe",
    acp_bin: "vibe-acp",
    alt_bins: &[],
    bin_env: "OCTET_VIBE_BIN",
    // Mistral Vibe manages its own login per computer.
    profile_env: "",
    acp_args: &[],
    // Starting `vibe` itself runs interactive setup/sign-in.
    sign_in_args: &[],
    install_hint:
        "Install it with `uv tool install mistral-vibe` or from https://github.com/mistralai/mistral-vibe",
    page: "https://github.com/mistralai/mistral-vibe",
    docs: "https://github.com/mistralai/mistral-vibe",
    guided_sign_in: false,
    untried: true,
    authenticate: true,
    ..OWN_ADAPTER
};

pub const PI: ProviderSpec = ProviderSpec {
    id: "pi",
    name: "Pi",
    bin: "pi",
    alt_bins: &[],
    bin_env: "OCTET_PI_BIN",
    // Pi manages its own `/login` credentials per computer.
    profile_env: "",
    // Pi uses its own documented `--mode rpc` JSONL protocol, not ACP.
    acp_args: &[],
    // Starting `pi` interactively lets the user run `/login`.
    sign_in_args: &[],
    install_hint: "Install it with `npm install -g @earendil-works/pi-coding-agent` or from https://pi.dev",
    page: "https://pi.dev",
    docs: "https://github.com/earendil-works/pi",
    guided_sign_in: false,
    untried: true,
    authenticate: false,
    ..OWN_ADAPTER
};

/// The programs that share the ACP adapter (Antigravity when its program
/// can; see [`ANTIGRAVITY`]).
pub const ACP_PROVIDERS: [&ProviderSpec; 12] =
    [&CURSOR, &OPENCODE, &COPILOT, &KIMI, &GROK, &KIRO, &CLINE, &KILO, &HERMES, &DROID, &VIBE, &ANTIGRAVITY];

/// Every subscription provider, in the order they are offered.
pub const PROVIDERS: [&ProviderSpec; 15] = [
    &CLAUDE,
    &CODEX,
    &ANTIGRAVITY,
    &CURSOR,
    &OPENCODE,
    &COPILOT,
    &KIMI,
    &GROK,
    &KIRO,
    &CLINE,
    &KILO,
    &HERMES,
    &DROID,
    &VIBE,
    &PI,
];

impl ProviderSpec {
    /// Whether several accounts of this provider can be kept apart.
    pub fn has_profiles(&self) -> bool {
        !self.profile_env.is_empty()
    }

    /// Whether this program is driven through the shared ACP adapter (for
    /// one with an [`old_adapter`](Self::old_adapter): when it can be).
    pub fn is_acp(&self) -> bool {
        !self.acp_args.is_empty() || !self.acp_bin.is_empty()
    }

    /// Whether a variable of this name is one [`env_remove`](Self::env_remove)
    /// takes out, whatever its letter case.
    pub fn removes(&self, name: &str) -> bool {
        self.env_remove.iter().any(|removed| removed.eq_ignore_ascii_case(name))
    }

    /// [`start_limit`](Self::start_limit) as this build counts it. A debug
    /// build reads `OCTET_ACP_START_UNIT_MS`, how long one of its seconds
    /// is, so that a test can see which program gets how long.
    pub fn start_wait(&self) -> Duration {
        #[cfg(debug_assertions)]
        if let Some(unit) =
            std::env::var("OCTET_ACP_START_UNIT_MS").ok().and_then(|unit| unit.parse::<u64>().ok())
        {
            return Duration::from_millis(self.start_limit.as_secs().saturating_mul(unit));
        }
        self.start_limit
    }
}

pub fn provider(id: &str) -> Option<&'static ProviderSpec> {
    PROVIDERS.into_iter().find(|spec| spec.id == id)
}

/// How Octet talks to a service it reaches with an API key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wire {
    /// Anthropic's Messages API (`/v1/messages`).
    Anthropic,
    /// OpenAI's Chat Completions API (`/chat/completions`), which many
    /// other services speak too.
    OpenAi,
}

/// Static facts about one service Octet reaches with an API key. There is
/// no vendor program here: Octet talks to the model itself (`crate::api`).
#[derive(Debug)]
pub struct ApiSpec {
    /// Short key used everywhere in Octet (`anthropic-api`, `openrouter`).
    /// Distinct from the subscription providers' keys.
    pub id: &'static str,
    /// Name shown to the user.
    pub name: &'static str,
    pub wire: Wire,
    /// The service's usual address. Empty when the user has to give one.
    pub base_url: &'static str,
}

impl ApiSpec {
    /// Whether an account of this provider cannot do without an address.
    pub fn needs_base_url(&self) -> bool {
        self.base_url.is_empty()
    }
}

pub const API_PROVIDERS: [ApiSpec; 7] = [
    ApiSpec {
        id: "anthropic-api",
        name: "Anthropic API",
        wire: Wire::Anthropic,
        base_url: "https://api.anthropic.com",
    },
    ApiSpec {
        id: "openai-api",
        name: "OpenAI API",
        wire: Wire::OpenAi,
        base_url: "https://api.openai.com/v1",
    },
    ApiSpec {
        id: "gemini-api",
        name: "Gemini API",
        wire: Wire::OpenAi,
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
    },
    ApiSpec { id: "xai-api", name: "xAI API", wire: Wire::OpenAi, base_url: "https://api.x.ai/v1" },
    ApiSpec {
        id: "moonshot-api",
        name: "Moonshot (Kimi) API",
        wire: Wire::OpenAi,
        base_url: "https://api.moonshot.ai/v1",
    },
    ApiSpec {
        id: "openrouter",
        name: "OpenRouter",
        wire: Wire::OpenAi,
        base_url: "https://openrouter.ai/api/v1",
    },
    ApiSpec { id: "compatible", name: "Other (OpenAI-compatible)", wire: Wire::OpenAi, base_url: "" },
];

/// The API-key provider with exactly this id.
pub fn api_provider(id: &str) -> Option<&'static ApiSpec> {
    API_PROVIDERS.iter().find(|spec| spec.id == id)
}

/// Whether this provider is reached with an API key (Octet's own agent
/// loop) rather than through a vendor's program.
pub fn is_api(id: &str) -> bool {
    api_provider(id).is_some()
}

/// Whether Octet knows a provider with this id, of either kind. The one
/// place that answers it for adding accounts and for Model Profile rows.
pub fn is_known(id: &str) -> bool {
    provider(id).is_some() || is_api(id)
}

/// The name shown to the user for a provider of either kind.
pub fn provider_name(id: &str) -> Option<&'static str> {
    provider(id).map(|spec| spec.name).or_else(|| api_provider(id).map(|spec| spec.name))
}

/// The id of the provider this text names: a subscription provider by its
/// key or a common alias, or an API-key provider by its exact id.
pub fn resolve_provider_id(text: &str) -> Option<&'static str> {
    let text = text.trim().to_ascii_lowercase();
    resolve_provider(&text).map(|spec| spec.id).or_else(|| api_provider(&text).map(|spec| spec.id))
}

/// Accepts the key or a common alias (`anthropic`, `openai`, `gpt`, …).
/// These always mean the subscription providers.
pub fn resolve_provider(text: &str) -> Option<&'static ProviderSpec> {
    match text.trim().to_ascii_lowercase().as_str() {
        "claude" | "anthropic" | "claude-code" | "claudecode" => Some(&CLAUDE),
        "codex" | "openai" | "gpt" | "chatgpt" => Some(&CODEX),
        "antigravity" | "agy" | "gemini" | "google" => Some(&ANTIGRAVITY),
        "cursor" | "cursor-agent" => Some(&CURSOR),
        "opencode" => Some(&OPENCODE),
        "copilot" | "github" => Some(&COPILOT),
        "kimi" | "moonshot" => Some(&KIMI),
        "grok" | "xai" => Some(&GROK),
        "kiro" | "kiro-cli" => Some(&KIRO),
        "cline" | "cline-cli" => Some(&CLINE),
        "kilo" | "kilocode" | "kilo-code" => Some(&KILO),
        "hermes" | "hermes-agent" => Some(&HERMES),
        "droid" | "factory" | "factory-droid" => Some(&DROID),
        "vibe" | "mistral" | "mistral-vibe" | "vibe-acp" => Some(&VIBE),
        "pi" | "pi-coding-agent" => Some(&PI),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_acp_programs_are_known_everywhere_a_provider_is_looked_up() {
        for spec in ACP_PROVIDERS {
            assert!(spec.is_acp(), "{}", spec.id);
            assert!(!is_api(spec.id) && is_known(spec.id), "{}", spec.id);
            assert_eq!(provider(spec.id).map(|found| found.id), Some(spec.id));
            assert_eq!(provider_name(spec.id), Some(spec.name));
            assert_eq!(resolve_provider_id(spec.id), Some(spec.id));
            // Antigravity's values come from its own program, which was run
            // the old way with a real account; the others from the web.
            if spec.old_adapter {
                assert!(!spec.untried && spec.docs.starts_with("agy acp --help"), "{}", spec.id);
            } else {
                assert!(spec.untried && spec.docs.starts_with("https://"), "{}", spec.id);
            }
            // Asked to pick up its login itself wherever that is not a
            // sign-in of the vendor's own.
            assert_eq!(spec.authenticate, spec.id != "antigravity", "{}", spec.id);
        }
        for spec in [&CLAUDE, &CODEX] {
            assert!(!spec.is_acp() && !spec.untried && !spec.old_adapter, "{}", spec.id);
        }
        // Only Antigravity has an adapter of its own besides ACP.
        let old: Vec<&str> = PROVIDERS.iter().filter(|spec| spec.old_adapter).map(|spec| spec.id).collect();
        assert_eq!(old, ["antigravity"]);
        // Signing in without a terminal: only where it was tried for real.
        let guided: Vec<&str> =
            PROVIDERS.iter().filter(|spec| spec.guided_sign_in).map(|spec| spec.id).collect();
        assert_eq!(guided, ["claude", "codex", "antigravity"]);
        // Only a documented variable makes several accounts possible.
        let several: Vec<&str> =
            ACP_PROVIDERS.iter().filter(|spec| spec.has_profiles()).map(|spec| spec.id).collect();
        assert_eq!(several, ["kimi"]);
    }

    #[test]
    fn antigravity_keeps_its_own_sign_in_and_loses_the_stray_google_variables() {
        let spec = &ANTIGRAVITY;
        assert_eq!(spec.acp_args, ["acp"], "no folder of Octet's is handed over");
        // Only telemetry is switched off, never its asking (no
        // `--dangerously-skip-permissions`): Octet's guard sees every request.
        assert_eq!(spec.acp_flags_if_listed, ["--disable-telemetry"]);
        assert!(PROVIDERS.iter().all(|other| {
            matches!(other.id, "antigravity" | "cursor") || other.acp_flags_if_listed.is_empty()
        }));
        assert!(!spec.has_profiles(), "one account per computer");
        assert_eq!(spec.env, [("AGY_CLI_DISABLE_AUTO_UPDATE", "true")]);
        assert!(!spec.env.iter().any(|(name, _)| ["SSH_CONNECTION", "BROWSER", "GEMINI_HOME"]
            .iter()
            .any(|never| never.eq_ignore_ascii_case(name))));
        for name in [
            "GEMINI_API_KEY",
            "google_api_key",
            "Google_Application_Credentials",
            "GOOGLE_CLOUD_PROJECT",
            "GOOGLE_CLOUD_LOCATION",
            "GOOGLE_CLOUD_QUOTA_PROJECT",
            "GOOGLE_GENAI_USE_VERTEXAI",
            "GCLOUD_PROJECT",
            "CLOUDSDK_CORE_PROJECT",
            "AGY_ACP_CCPA_PROJECT",
            "AGY_ACP_ENABLE_OAUTH",
            "agy_acp_force_file_storage",
            "ANTIGRAVITY_HARNESS_PATH",
        ] {
            assert!(spec.removes(name), "{name}");
        }
        for kept in ["PATH", "HOME", "USERPROFILE", "TEMP", "BROWSER", "SSH_CONNECTION"] {
            assert!(!spec.removes(kept), "{kept}");
        }
        assert!(
            spec.own_temp && !CURSOR.own_temp && CURSOR.env.is_empty() && !CURSOR.removes("GOOGLE_API_KEY")
        );
    }

    #[test]
    fn only_antigravity_gets_longer_to_start_and_signs_in_without_a_code() {
        for spec in PROVIDERS {
            let (limit, browser) = match spec.id {
                // It unpacks itself on every start.
                "antigravity" => (150, Some(("oauth-personal", "No browser is available here"))),
                _ => (60, None),
            };
            assert_eq!(spec.start_limit, Duration::from_secs(limit), "{}", spec.id);
            let way = spec.browser_sign_in.as_ref().map(|way| (way.method, way.no_browser));
            assert_eq!(way, browser, "{}", spec.id);
        }
        // A thread never signs Antigravity in: only the sign-in dialog does.
        assert_eq!((ANTIGRAVITY.authenticate, ANTIGRAVITY.guided_sign_in), (false, true));
    }

    #[test]
    fn claude_code_codex_and_antigravity_are_installed_and_every_program_has_a_page() {
        for spec in PROVIDERS {
            assert!(spec.page.starts_with("https://"), "{}", spec.id);
        }
        let installed: Vec<&str> =
            PROVIDERS.iter().filter(|spec| spec.installer.is_some()).map(|spec| spec.id).collect();
        assert_eq!(installed, ["claude", "codex", "antigravity"]);
        for spec in [&CLAUDE, &CODEX, &ANTIGRAVITY] {
            let installer = spec.installer.as_ref().unwrap();
            // The makers' own addresses, over HTTPS, and a command that names
            // the same address.
            for (script, command) in
                [(installer.script, installer.command), (installer.script_windows, installer.command_windows)]
            {
                assert!(script.starts_with("https://") && command.contains(script), "{}", spec.id);
                let host = script.trim_start_matches("https://").split('/').next().unwrap();
                assert!(installer.hosts.contains(&host), "{}", spec.id);
            }
            assert!(installer.script.ends_with(".sh") && installer.script_windows.ends_with(".ps1"));
            assert!(!installer.command.contains("npm") && !installer.command_windows.contains("npm"));
            // Nothing set for it would be taken out again by the scrub
            // before it runs: the variables are set after it.
            assert!(installer.script_env.starts_with("OCTET_"), "{}", spec.id);
        }
        assert_eq!(CODEX.installer.as_ref().unwrap().env, [("CODEX_NON_INTERACTIVE", "1")]);
        assert!(CLAUDE.installer.as_ref().unwrap().env.is_empty());
        // Google's scripts ask nothing, and are fetched from Google's own
        // address alone (no redirect).
        let google = ANTIGRAVITY.installer.as_ref().unwrap();
        assert!(google.env.is_empty());
        assert_eq!(google.hosts, ["antigravity.google"]);
        // Codex's hint is its own installer's line, not npm's.
        assert!(
            !CODEX.install_hint.contains("npm") && CODEX.install_hint.contains("chatgpt.com/codex/install")
        );
    }

    #[test]
    fn aliases_name_the_new_programs_without_changing_the_old_ones() {
        let id = |text: &str| resolve_provider_id(text);
        for (text, expected) in [
            ("cursor", "cursor"),
            ("cursor-agent", "cursor"),
            ("OpenCode", "opencode"),
            ("copilot", "copilot"),
            ("github", "copilot"),
            ("kimi", "kimi"),
            ("moonshot", "kimi"),
            ("grok", "grok"),
            ("xai", "grok"),
            ("kiro", "kiro"),
            ("kiro-cli", "kiro"),
            ("cline", "cline"),
            ("cline-cli", "cline"),
            ("kilo", "kilo"),
            ("kilocode", "kilo"),
            ("kilo-code", "kilo"),
            ("hermes", "hermes"),
            ("hermes-agent", "hermes"),
            ("droid", "droid"),
            ("factory", "droid"),
            ("factory-droid", "droid"),
            ("vibe", "vibe"),
            ("mistral", "vibe"),
            ("mistral-vibe", "vibe"),
            ("vibe-acp", "vibe"),
            ("pi", "pi"),
            ("pi-coding-agent", "pi"),
            // What these meant before the ACP programs came.
            ("anthropic", "claude"),
            ("openai", "codex"),
            ("gpt", "codex"),
            ("gemini", "antigravity"),
            ("google", "antigravity"),
            ("xai-api", "xai-api"),
            ("moonshot-api", "moonshot-api"),
        ] {
            assert_eq!(id(text), Some(expected), "{text}");
        }
        assert_eq!(id("nobody"), None);
    }

    #[test]
    fn cline_uses_acp_flag_and_auth_subcommand_with_computer_wide_login() {
        let spec = provider("cline").expect("cline is registered");
        assert_eq!(spec.id, "cline");
        assert_eq!(spec.name, "Cline");
        assert_eq!(spec.bin, "cline");
        assert!(spec.alt_bins.is_empty());
        assert_eq!(spec.bin_env, "OCTET_CLINE_BIN");
        assert_eq!(spec.profile_env, "");
        assert!(!spec.has_profiles());
        assert_eq!(spec.acp_args, ["--acp"]);
        assert_eq!(spec.sign_in_args, ["auth"]);
        assert!(spec.is_acp());
        assert!(!spec.guided_sign_in);
        assert!(spec.untried);
        assert!(spec.authenticate);
        assert!(spec.installer.is_none());
        assert!(spec.upkeep.is_none());
    }

    #[test]
    fn kilo_uses_acp_subcommand_and_auth_login_with_computer_wide_login() {
        let spec = provider("kilo").expect("kilo is registered");
        assert_eq!(spec.id, "kilo");
        assert_eq!(spec.name, "Kilo Code");
        assert_eq!(spec.bin, "kilo");
        assert_eq!(spec.alt_bins, ["kilocode"]);
        assert_eq!(spec.bin_env, "OCTET_KILO_BIN");
        assert_eq!(spec.profile_env, "");
        assert!(!spec.has_profiles());
        assert_eq!(spec.acp_args, ["acp"]);
        assert_eq!(spec.sign_in_args, ["auth", "login"]);
        assert!(spec.is_acp());
        assert!(!spec.guided_sign_in);
        assert!(spec.untried);
        assert!(spec.authenticate);
        assert!(spec.installer.is_none());
        assert!(spec.upkeep.is_none());
    }

    #[test]
    fn hermes_uses_acp_and_setup_subcommands_with_computer_wide_login() {
        let spec = provider("hermes").expect("hermes is registered");
        assert_eq!(spec.id, "hermes");
        assert_eq!(spec.name, "Hermes");
        assert_eq!(spec.bin, "hermes");
        assert!(spec.alt_bins.is_empty());
        assert_eq!(spec.bin_env, "OCTET_HERMES_BIN");
        assert_eq!(spec.profile_env, "");
        assert!(!spec.has_profiles());
        assert_eq!(spec.acp_args, ["acp"]);
        assert_eq!(spec.sign_in_args, ["setup"]);
        assert_eq!(spec.install_hint, "Install it from https://hermesagent.com");
        assert_eq!(spec.page, "https://hermesagent.com");
        assert_eq!(spec.docs, "https://hermesagent.com");
        assert!(spec.is_acp());
        assert!(!spec.guided_sign_in);
        assert!(spec.untried);
        assert!(spec.authenticate);
        assert!(spec.installer.is_none());
        assert!(spec.upkeep.is_none());
    }

    #[test]
    fn droid_uses_exec_acp_and_empty_sign_in_args_with_computer_wide_login() {
        let spec = provider("droid").expect("droid is registered");
        assert_eq!(spec.id, "droid");
        assert_eq!(spec.name, "Factory Droid");
        assert_eq!(spec.bin, "droid");
        assert!(spec.alt_bins.is_empty());
        assert_eq!(spec.bin_env, "OCTET_DROID_BIN");
        assert_eq!(spec.profile_env, "");
        assert!(!spec.has_profiles());
        assert_eq!(spec.acp_args, ["exec", "--output-format", "acp"]);
        assert!(spec.sign_in_args.is_empty());
        assert_eq!(
            spec.install_hint,
            "Install it from https://docs.factory.ai/cli/getting-started/quickstart"
        );
        assert_eq!(spec.page, "https://docs.factory.ai/cli/getting-started/quickstart");
        assert_eq!(spec.docs, "https://docs.factory.ai/cli/droid-exec/overview");
        assert!(spec.is_acp());
        assert!(!spec.guided_sign_in);
        assert!(spec.untried);
        assert!(spec.authenticate);
        assert!(spec.installer.is_none());
        assert!(spec.upkeep.is_none());
    }

    #[test]
    fn vibe_uses_separate_acp_binary_and_empty_args_with_computer_wide_login() {
        let spec = provider("vibe").expect("vibe is registered");
        assert_eq!(spec.id, "vibe");
        assert_eq!(spec.name, "Mistral Vibe");
        assert_eq!(spec.bin, "vibe");
        assert_eq!(spec.acp_bin, "vibe-acp");
        assert!(spec.alt_bins.is_empty());
        assert_eq!(spec.bin_env, "OCTET_VIBE_BIN");
        assert_eq!(spec.profile_env, "");
        assert!(!spec.has_profiles());
        assert!(spec.acp_args.is_empty());
        assert!(spec.sign_in_args.is_empty());
        assert_eq!(
            spec.install_hint,
            "Install it with `uv tool install mistral-vibe` or from https://github.com/mistralai/mistral-vibe"
        );
        assert_eq!(spec.page, "https://github.com/mistralai/mistral-vibe");
        assert_eq!(spec.docs, "https://github.com/mistralai/mistral-vibe");
        assert!(spec.is_acp());
        assert!(!spec.guided_sign_in);
        assert!(spec.untried);
        assert!(spec.authenticate);
        assert!(spec.installer.is_none());
        assert!(spec.upkeep.is_none());
    }

    #[test]
    fn pi_uses_rpc_adapter_and_computer_wide_login() {
        let spec = provider("pi").expect("pi is registered");
        assert_eq!(spec.id, "pi");
        assert_eq!(spec.name, "Pi");
        assert_eq!(spec.bin, "pi");
        assert!(spec.acp_bin.is_empty());
        assert!(spec.alt_bins.is_empty());
        assert_eq!(spec.bin_env, "OCTET_PI_BIN");
        assert_eq!(spec.profile_env, "");
        assert!(!spec.has_profiles());
        assert!(spec.acp_args.is_empty());
        assert!(!spec.is_acp());
        assert!(!ACP_PROVIDERS.iter().any(|acp| acp.id == "pi"));
        assert!(spec.sign_in_args.is_empty());
        assert_eq!(
            spec.install_hint,
            "Install it with `npm install -g @earendil-works/pi-coding-agent` or from https://pi.dev"
        );
        assert_eq!(spec.page, "https://pi.dev");
        assert_eq!(spec.docs, "https://github.com/earendil-works/pi");
        assert!(spec.docs.starts_with("https://"));
        assert!(!spec.guided_sign_in);
        assert!(spec.untried);
        assert!(!spec.authenticate);
        assert!(!spec.old_adapter);
        assert!(spec.installer.is_none());
        assert!(spec.upkeep.is_none());
        assert_eq!(resolve_provider_id("pi"), Some("pi"));
        assert_eq!(resolve_provider_id("pi-coding-agent"), Some("pi"));
    }

    #[test]
    fn cursor_passes_worktree_and_project_config_safety_flags_when_listed() {
        let spec = provider("cursor").expect("cursor is registered");
        assert!(spec.acp_flags_if_listed.contains(&"--disable-project-configs"));
        assert!(spec.acp_flags_if_listed.contains(&"--trust"));
    }

    #[test]
    fn opencode_disables_interactive_question_tool_in_headless_acp_mode() {
        let spec = provider("opencode").expect("opencode is registered");
        assert!(
            spec.env
                .iter()
                .any(|&(k, v)| k == "OPENCODE_CONFIG_CONTENT" && v == r#"{"permission":{"question":"deny"}}"#),
            "expected OPENCODE_CONFIG_CONTENT in OPENCODE.env, got {:?}",
            spec.env
        );
    }
}
