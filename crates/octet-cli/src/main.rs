//! The `octet` command.

mod account;
mod automation;
mod browser;
mod browser_setup;
mod cloudflared;
mod common;
mod computer;
mod connect;
mod ctrl_c;
mod github;
mod guard_hook;
mod info;
mod library;
mod mcp;
mod mcp_threads;
mod phone_app;
mod project_servers;
mod publish;
mod reach;
mod release_tools;
mod review;
mod rewind;
mod run;
mod secrets;
mod send;
mod servers;
mod settings;
mod skills;
mod terminal;
mod tui;
mod uninstall;
mod update;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};
use octet_core::paths::Paths;

#[derive(Parser)]
#[command(
    name = "octet",
    version,
    about = "One harness for all your AI coding subscriptions",
    long_about = "One harness for all your AI coding subscriptions.\n\n\
                  Run `octet` in a project folder to open the interactive screen.",
    propagate_version = true
)]
struct Cli {
    /// Project folder to open (default: the current folder).
    #[arg(long, global = true)]
    cwd: Option<PathBuf>,
    /// Work with Octet on another of your computers instead of this one:
    /// its name in your Connect (see `octet machines`). A folder is then a
    /// folder of that computer.
    #[arg(long, global = true, value_name = "MACHINE")]
    on: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run one task without the interactive screen and print the answer.
    Run(run::RunArgs),
    /// Send a message to a thread you already have, for scripts. It never
    /// interrupts: a busy thread gets it next. With --wait it prints the
    /// answer and ends with 0 done, 1 failed, 2 the AI waits for your
    /// answer, 3 Octet waits to carry on, 130 stopped.
    Send(send::SendArgs),
    /// List your threads.
    Threads {
        /// Include archived threads.
        #[arg(long)]
        all: bool,
        /// Print the threads as JSON (with what each one waits for, if it does).
        #[arg(long)]
        json: bool,
    },
    /// Connect, list or remove provider accounts.
    Account {
        #[command(subcommand)]
        action: Option<account::AccountAction>,
    },
    /// The GitHub accounts git and gh act as for your projects: list, add
    /// (a token, or one of the gh program's logins), remove.
    Github {
        #[command(subcommand)]
        action: Option<github::GithubAction>,
    },
    /// A project's repository on GitHub and the account that acts on it.
    Project {
        #[command(subcommand)]
        action: github::ProjectAction,
    },
    /// A project's servers: the AI runs commands and sends files there
    /// through Octet, with an SSH key it never sees.
    Server {
        #[command(subcommand)]
        action: Option<project_servers::ServerAction>,
    },
    /// This computer's secrets: API keys, passwords and the like the AI can
    /// use by name in a command, without seeing them.
    Secret {
        #[command(subcommand)]
        action: Option<secrets::SecretAction>,
    },
    /// Show the models your connected providers offer.
    Models {
        /// Ask the providers again instead of using the remembered list.
        #[arg(long)]
        refresh: bool,
    },
    /// Model Profiles: lists of models a thread works down as usage runs out.
    Profile {
        #[command(subcommand)]
        action: Option<settings::ProfileAction>,
    },
    /// Show or change Octet's switches, e.g. `octet settings failover on`.
    Settings {
        /// Which switch (leave out to see them all).
        name: Option<String>,
        /// on or off (for `connect`: everything, look or copy).
        value: Option<String>,
    },
    /// Show the agents the AI can hand jobs to, and choose their models.
    Agents {
        #[command(subcommand)]
        action: Option<settings::AgentAction>,
    },
    /// Your own tool servers (MCP): programs or web addresses that give
    /// the AI extra tools. List, add, remove, switch on or off, try out.
    Mcp {
        #[command(subcommand)]
        action: Option<servers::McpAction>,
    },
    /// The terminals opened for your threads: list them, see what one has
    /// printed, close one.
    Terminals {
        #[command(subcommand)]
        action: Option<terminal::TerminalAction>,
    },
    /// Octet Connect: reach the threads of one of your computers from
    /// another. Set it up, add devices, join, see how it is going.
    Connect {
        #[command(subcommand)]
        action: Option<connect::ConnectAction>,
    },
    /// The computers of your Connect that run threads: which are on, and
    /// which one this is. Reach one with: octet --on <name> …
    Machines,
    /// The browser the threads' AI uses: which one and why, and for a
    /// computer without one, Google's browser for testing downloaded into
    /// Octet's own folder (`octet browser install`) and removed again.
    Browser {
        #[command(subcommand)]
        action: Option<browser_setup::BrowserAction>,
    },
    /// Opt-in desktop Computer Use: status, turn on/off, default mode, remote
    /// control, visible windows, emergency stop, and desktop sandboxes.
    Computer {
        #[command(subcommand)]
        action: Option<computer::ComputerAction>,
    },
    /// Inspect or stop Octet's background engine.
    Engine {
        #[command(subcommand)]
        action: Option<info::EngineAction>,
    },
    /// Install the newest version of Octet. Safe while threads are working.
    Update(update::UpdateArgs),
    /// Set Octet up on this computer (run once after downloading it).
    Install(update::InstallArgs),
    /// Remove Octet from this computer. Your chats and settings are kept
    /// unless you say otherwise.
    Uninstall(uninstall::UninstallArgs),
    /// Print the version.
    Version,
    /// The background coordinator (started automatically).
    #[command(name = "__engine", hide = true)]
    EngineProcess {
        /// Started by the system to keep Octet on (the switch `stay-on`):
        /// while another engine is serving, wait for it to go instead of
        /// leaving.
        #[arg(long)]
        stay: bool,
        /// Started by an earlier engine handing over after a self-update:
        /// wait briefly for the previous engine to release its socket, then
        /// serve normally.
        #[arg(long)]
        wait: bool,
    },
    /// The background worker for one thread (started automatically).
    #[command(name = "__runner", hide = true)]
    RunnerProcess {
        #[arg(long)]
        thread: String,
    },
    /// The program that holds one terminal open (started automatically).
    #[command(name = "__terminal", hide = true)]
    TerminalHost(terminal::HostArgs),
    /// The program that owns the browser the threads' AI uses (started
    /// automatically, one per Octet home).
    #[command(name = "__browser", hide = true)]
    BrowserHost,
    /// Start a command of the AI's held to the folders it may change
    /// (started automatically).
    #[command(name = "__confined", hide = true)]
    Confined {
        /// A folder the command may change files in.
        #[arg(long = "write")]
        write: Vec<PathBuf>,
        /// The folder for its temporary files.
        #[arg(long)]
        scratch: PathBuf,
        /// The command and its arguments.
        #[arg(last = true, required = true)]
        command: Vec<std::ffi::OsString>,
    },
    /// Octet's own tools for the AI in one thread (started automatically).
    #[command(name = "__mcp", hide = true)]
    ToolServer {
        #[arg(long)]
        thread: String,
        /// Octet's home folder, when it is not the default one.
        #[arg(long)]
        home: Option<PathBuf>,
        /// Whether the tool for starting sub-agents is offered. Runners say
        /// so either way; one from before skills says nothing, and such a
        /// runner only ever started this for threads that may delegate.
        #[arg(long, action = clap::ArgAction::Set)]
        delegate: Option<bool>,
        /// Defer non-core Octet tools behind `tool_search` and `tool_call`.
        #[arg(long)]
        deferred: bool,
    },
    /// One of your own tool servers, started for the AI's program
    /// (started automatically).
    #[command(name = "__mcp-run", hide = true)]
    RunToolServer {
        /// Whose list it is on: `user` or `project`.
        #[arg(long)]
        source: String,
        /// The project folder, for a project's tool server.
        #[arg(long)]
        project: Option<PathBuf>,
        /// Octet's home folder, when it is not the default one.
        #[arg(long)]
        home: Option<PathBuf>,
        name: String,
    },
    /// On-demand gateway for non-eager stdio user tool servers (started automatically).
    #[command(name = "__mcp-gateway", hide = true)]
    McpGateway {
        /// Octet's home folder, when it is not the default one.
        #[arg(long)]
        home: Option<PathBuf>,
        /// The project folder, when any gateway server comes from a project's `.mcp.json`.
        #[arg(long)]
        project: Option<PathBuf>,
        /// Servers to expose, each formatted as `user:<name>` or `project:<name>`.
        #[arg(long = "server")]
        servers: Vec<String>,
    },
    /// Octet Connect itself, on the computer it runs on (started by
    /// `octet connect start`).
    #[command(name = "__hub", hide = true)]
    HubProcess,
    /// Connects this computer outward to its Connect (started
    /// automatically by the engine).
    #[command(name = "__link", hide = true)]
    LinkProcess,
    /// Turns speech into text for the app (started automatically).
    #[command(name = "__transcribe", hide = true)]
    Transcribe {
        /// Octet's home folder, when it is not the default one.
        #[arg(long)]
        home: Option<PathBuf>,
    },
    /// The guard against catastrophic commands, as a vendor program's hook
    /// (installed by Octet; usually taken before anything else in `main`).
    #[command(name = "__guard", hide = true)]
    GuardHook {
        /// Whose hook: `claude` or `codex`.
        dialect: String,
        /// The file that is there while the guard is off.
        switch: Option<PathBuf>,
    },
    /// Antigravity's status line, during a check of its limits: what it is
    /// handed goes into this file (taken before anything else in `main`).
    #[command(name = "__status-line", hide = true)]
    StatusLine { file: PathBuf },
    /// Open an http(s) URL in a thread's built-in Octet browser (used by the
    /// Linux terminal `BROWSER` helper).
    #[command(name = "__open-url", hide = true)]
    OpenUrl {
        #[arg(long)]
        thread: String,
        url: String,
    },
    #[command(flatten)]
    Review(review::ReviewCommand),
    #[command(flatten)]
    Rewind(rewind::RewindCommand),
    #[command(flatten)]
    Skills(skills::SkillsCommand),
    #[command(flatten)]
    Release(release_tools::ReleaseTool),
    #[command(flatten)]
    Library(library::LibraryCommand),
    #[command(flatten)]
    Automation(automation::AutomationCommand),
}

fn main() -> ExitCode {
    // A secret's value is only ever the one command's it was given to: an
    // `octet` started from inside such a command does not pass it on to
    // anything it starts (an engine, a runner, a vendor's program, a hook).
    // Done first, while this is one thread. Not by the helper that starts
    // that very command behind walls: what it carries is the command's.
    if std::env::args_os().nth(1).is_none_or(|first| first != octet_sandbox::HELPER) {
        octet_backend::process::forget_secret_vars();
    }
    // Started in place of a browser by a vendor's sign-in program that
    // Octet is following: write down the address it wants opened, and
    // leave (see `octet_accounts::guided`). Nothing is opened.
    if let Some(file) = std::env::var_os(octet_accounts::guided::REPORT_ENV).filter(|file| !file.is_empty()) {
        let reported = octet_accounts::guided::report_address(Path::new(&file), std::env::args().skip(1));
        return ExitCode::from(u8::from(!reported));
    }
    // A vendor program asks the guard about a command before it runs it:
    // answered at once, before Octet's home, the launcher or a runtime.
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|first| first == "__guard") {
        let dialect = args.next().map(|word| word.to_string_lossy().into_owned()).unwrap_or_default();
        let switch = args.next().map(PathBuf::from);
        return ExitCode::from(guard_hook::run(&dialect, switch.as_deref()));
    }
    // Antigravity's status line hands over its text during a check of its
    // limits (`octet_backend::agy_status`): taken into the check's file, at
    // once, before Octet's home, the launcher or a runtime.
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|first| first == octet_backend::agy_status::COMMAND) {
        let taken = args.next().is_some_and(|file| {
            octet_backend::agy_status::take(Path::new(&file), std::io::stdin().lock()).is_ok()
        });
        return ExitCode::from(u8::from(!taken));
    }
    let paths = match Paths::resolve() {
        Ok(paths) => paths,
        Err(err) => return fail(&err),
    };
    // `~/.octet/bin/octet` is only a stable front door: it hands over to
    // whichever installed version is marked current.
    if let Some(target) = octet_update::install::launcher_target(&paths) {
        return hand_over(&target);
    }

    let cli = Cli::parse();
    match dispatch(&paths, cli) {
        Ok(Outcome::Exit(code)) => ExitCode::from(code),
        // The window was open while Octet was updated: reopen it on the new
        // version, with the same arguments.
        Ok(Outcome::Reopen) => hand_over(&octet_core::proc::current_binary(&paths)),
        Err(err) => fail(&err),
    }
}

pub enum Outcome {
    Exit(u8),
    Reopen,
}

fn fail(err: &anyhow::Error) -> ExitCode {
    eprintln!("octet: {err:#}");
    ExitCode::from(1)
}

/// The commands that do something on the computer they are typed at
/// (store a key, start a vendor's sign-in in this terminal, write a file
/// under Octet's home, read a folder of this computer, update, install,
/// remove, run or stop a background program): what each is called, for the
/// sentence that refuses it with `--on`. `None`: the command only talks to
/// the engine, so it works with another computer's just as well.
///
/// Every command is named here, with no "everything else": one that is
/// added later does not build until somebody has decided.
fn here_only(command: Option<&Command>) -> Option<&'static str> {
    use account::AccountAction as Account;
    use servers::McpAction as Mcp;
    match command? {
        Command::Run(_)
        | Command::Send(_)
        | Command::Threads { .. }
        | Command::Models { .. }
        | Command::Profile { .. }
        | Command::Settings { .. }
        | Command::Agents { .. }
        | Command::Terminals { .. }
        | Command::Review(_)
        | Command::Rewind(_)
        | Command::Skills(_)
        | Command::Automation(_)
        // The engine of the computer reached says, downloads and removes
        // (with `--on`, onto that computer, as its windows can).
        | Command::Browser { .. } => None,
        Command::Library(library) => match library {
            // It asks every computer from this one.
            library::LibraryCommand::Search { everywhere: true, .. } => Some("search --everywhere"),
            library::LibraryCommand::Search { everywhere: false, .. }
            | library::LibraryCommand::Export { .. }
            | library::LibraryCommand::Pin { .. }
            | library::LibraryCommand::Unpin { .. }
            | library::LibraryCommand::Archive { .. }
            | library::LibraryCommand::Unarchive { .. }
            | library::LibraryCommand::Usage { .. }
            | library::LibraryCommand::Import { .. } => None,
        },
        Command::Account { action } => match action.as_ref().unwrap_or(&Account::List) {
            // The key is stored, or the vendor's sign-in runs, where this is typed.
            Account::Add { .. } => Some("account add"),
            Account::SignIn { .. } => Some("account sign-in"),
            Account::List
            | Account::Rename { .. }
            | Account::Remove { .. }
            | Account::Pause { .. }
            | Account::Resume { .. } => None,
        },
        // Enabling Computer Use or remote desktop control requires sitting at
        // that machine; checking status, listing windows, stopping, or turning
        // it off works over `--on`.
        Command::Computer { action } => action.as_ref().and_then(computer::here_only),
        // A pasted token is stored where this is typed.
        Command::Github { action } => action.as_ref().and_then(github::here_only),
        // The folder is passed on as typed; the engine reached reads it.
        Command::Project { .. } => None,
        // A key is written into this computer's key store, and a passphrase
        // goes only to this computer's engine.
        Command::Server { action } => action.as_ref().and_then(project_servers::here_only),
        // A value or a passphrase goes only to this computer's engine.
        Command::Secret { action } => action.as_ref().and_then(secrets::here_only),
        Command::Mcp { action } => match action.as_ref() {
            // These write the list of tool servers under Octet's home, or
            // look at a folder of this computer.
            Some(Mcp::Add { .. }) => Some("mcp add"),
            Some(Mcp::Remove { .. }) => Some("mcp remove"),
            Some(Mcp::Trust { .. }) => Some("mcp trust"),
            None
            | Some(Mcp::List { .. })
            | Some(Mcp::Enable { .. })
            | Some(Mcp::Disable { .. })
            | Some(Mcp::KeepHere { .. })
            | Some(Mcp::Share { .. })
            | Some(Mcp::Test { .. }) => None,
        },
        Command::Connect { .. } => Some("connect"),
        Command::Machines => Some("machines"),
        Command::Engine { .. } => Some("engine"),
        Command::Update(args) if args.is_local_only() => Some("update"),
        Command::Update(_) => None,
        Command::Install(_) => Some("install"),
        Command::Uninstall(_) => Some("uninstall"),
        Command::Version => Some("version"),
        Command::EngineProcess { .. } => Some("__engine"),
        Command::RunnerProcess { .. } => Some("__runner"),
        Command::TerminalHost(_) => Some("__terminal"),
        Command::BrowserHost => Some("__browser"),
        Command::Confined { .. } => Some("__confined"),
        Command::ToolServer { .. } => Some("__mcp"),
        Command::RunToolServer { .. } => Some("__mcp-run"),
        Command::McpGateway { .. } => Some("__mcp-gateway"),
        Command::HubProcess => Some("__hub"),
        Command::LinkProcess => Some("__link"),
        Command::Transcribe { .. } => Some("__transcribe"),
        Command::GuardHook { .. } => Some("__guard"),
        Command::StatusLine { .. } => Some("__status-line"),
        Command::OpenUrl { .. } => Some("__open-url"),
        Command::Release(_) => Some("__keygen, __sign and __verify"),
    }
}

/// The commands that only read threads: with `--on`, a machine that is off
/// (or closed to other devices) is read from Connect's copy of its
/// conversations for them, and any other command is refused with the
/// copy's sentence. `Some(false)`: the screen, which shows the copy's line
/// itself; `Some(true)`: a command that prints it first.
fn only_reads(command: Option<&Command>) -> Option<bool> {
    match command {
        None => Some(false),
        Some(Command::Threads { .. })
        | Some(Command::Library(library::LibraryCommand::Search { everywhere: false, .. }))
        | Some(Command::Automation(automation::AutomationCommand::Inbox)) => Some(true),
        Some(_) => None,
    }
}

fn dispatch(paths: &Paths, cli: Cli) -> Result<Outcome> {
    let done = |result: Result<()>| result.map(|()| Outcome::Exit(0));
    // `--on <machine>`: the command talks to that computer's engine. One
    // that does something on the computer it runs on says so instead.
    reach::choose(paths, cli.on)?;
    if let (Some(name), Some(command)) = (reach::machine(), here_only(cli.command.as_ref())) {
        return Err(reach::refuse(command, &name));
    }
    if let Some(say) = only_reads(cli.command.as_ref()) {
        reach::only_reads(say);
    }
    match cli.command {
        Some(Command::Version) => {
            println!("octet {} ({})", octet_core::VERSION, octet_update::TARGET);
            Ok(Outcome::Exit(0))
        }
        Some(Command::Release(tool)) => done(release_tools::run(tool)),
        // Becomes the command (or waits for it) and ends with its exit code.
        Some(Command::Confined { write, scratch, command }) => {
            octet_sandbox::run(&octet_sandbox::Walls { writable: write, scratch }, &command)
        }
        Some(Command::Install(args)) => done(update::install(paths, args)),
        // (Only reached with a global flag before it; see `main`.)
        Some(Command::GuardHook { dialect, switch }) => {
            Ok(Outcome::Exit(guard_hook::run(&dialect, switch.as_deref())))
        }
        Some(Command::StatusLine { file }) => {
            let taken = octet_backend::agy_status::take(&file, std::io::stdin().lock()).is_ok();
            Ok(Outcome::Exit(u8::from(!taken)))
        }
        Some(Command::McpGateway { home, project, servers }) => {
            let paths = home.map_or_else(|| paths.clone(), Paths::at);
            let code = servers::gateway(&paths, project.as_deref(), &servers).clamp(0, 255) as u8;
            Ok(Outcome::Exit(code))
        }
        // The sound comes in on the input and the text goes out on the
        // output; nothing else is written there, and no engine is involved.
        Some(Command::Transcribe { home }) => {
            let paths = home.map_or_else(|| paths.clone(), Paths::at);
            octet_speech::helper::serve(
                &paths,
                std::io::stdin(),
                std::io::stdout(),
                &octet_speech::engine::open,
                octet_speech::helper::IDLE,
            )?;
            Ok(Outcome::Exit(0))
        }
        command => {
            // Windows gives the main thread a 1 MiB stack (vs 8 MiB on
            // Linux/macOS). Match the 8 MiB stack on both the driving thread
            // and Tokio workers, and heap-box each subcommand's future so
            // debug builds never overflow the stack.
            const STACK_BYTES: usize = 8 * 1024 * 1024;
            let paths = paths.clone();
            let cwd = cli.cwd;
            let handle = std::thread::Builder::new()
                .name("octet-main".into())
                .stack_size(STACK_BYTES)
                .spawn(move || {
                    let runtime = tokio::runtime::Builder::new_multi_thread()
                        .enable_all()
                        .thread_stack_size(STACK_BYTES)
                        .build()?;
                    let outcome = runtime.block_on(command_future(paths, cwd, command));
                    // Background tasks (connection readers) must not hold the exit up.
                    runtime.shutdown_background();
                    outcome
                })?;
            match handle.join() {
                Ok(outcome) => outcome,
                Err(payload) => std::panic::resume_unwind(payload),
            }
        }
    }
}

fn command_future(
    paths: Paths,
    cwd: Option<PathBuf>,
    command: Option<Command>,
) -> Pin<Box<dyn Future<Output = Result<Outcome>>>> {
    let done = |result: Result<()>| result.map(|()| Outcome::Exit(0));
    match command {
        None => Box::pin(async move { tui::run(&paths, &reach::folder(cwd)?).await }),
        Some(Command::Run(args)) => Box::pin(async move { run::run(&paths, args).await.map(Outcome::Exit) }),
        Some(Command::Send(args)) => {
            Box::pin(async move { send::run(&paths, args).await.map(Outcome::Exit) })
        }
        Some(Command::Threads { all, json }) => {
            Box::pin(async move { done(info::threads(&paths, all, json).await) })
        }
        Some(Command::Account { action }) => Box::pin(async move {
            done(account::run(&paths, action.unwrap_or(account::AccountAction::List)).await)
        }),
        Some(Command::Github { action }) => {
            Box::pin(
                async move { done(github::run(&paths, action.unwrap_or(github::GithubAction::List)).await) },
            )
        }
        Some(Command::Project { action }) => {
            Box::pin(async move { done(github::project(&paths, action).await) })
        }
        Some(Command::Server { action }) => Box::pin(async move {
            let action = match action {
                Some(action) => action,
                None => project_servers::ServerAction::List { folder: reach::folder(cwd)? },
            };
            done(project_servers::run(&paths, action).await)
        }),
        Some(Command::Secret { action }) => Box::pin(async move {
            done(secrets::run(&paths, action.unwrap_or(secrets::SecretAction::List)).await)
        }),
        Some(Command::Models { refresh }) => {
            Box::pin(async move { done(info::models(&paths, refresh).await) })
        }
        Some(Command::Engine { action }) => {
            Box::pin(
                async move { done(info::engine(&paths, action.unwrap_or(info::EngineAction::Status)).await) },
            )
        }
        Some(Command::Connect { action }) => Box::pin(async move {
            done(connect::run(&paths, action.unwrap_or(connect::ConnectAction::Status)).await)
        }),
        Some(Command::Machines) => Box::pin(async move { done(connect::machines(&paths).await) }),
        Some(Command::Browser { action }) => Box::pin(async move {
            done(
                browser_setup::run(
                    &paths,
                    action.unwrap_or(browser_setup::BrowserAction::Status { json: false }),
                )
                .await,
            )
        }),
        Some(Command::Computer { action }) => Box::pin(async move {
            done(
                computer::run(&paths, action.unwrap_or(computer::ComputerAction::Status { json: false }))
                    .await,
            )
        }),
        Some(Command::HubProcess) => Box::pin(async move { done(connect::hub(&paths).await) }),
        Some(Command::LinkProcess) => Box::pin(async move { done(connect::link(&paths).await) }),
        Some(Command::Terminals { action }) => {
            Box::pin(async move { done(terminal::run(&paths, action).await) })
        }
        Some(Command::TerminalHost(args)) => {
            Box::pin(async move { done(terminal::host(&paths, args).await) })
        }
        // (The multi-threaded runtime is what keeps the browser
        // alive on Linux: see `browser::Helper::open`.)
        Some(Command::BrowserHost) => Box::pin(async move { done(browser::host(&paths).await) }),
        Some(Command::Profile { action }) => {
            Box::pin(async move { done(settings::profile(&paths, action).await) })
        }
        Some(Command::Settings { name, value }) => {
            Box::pin(async move { done(settings::settings(&paths, name, value).await) })
        }
        Some(Command::Agents { action }) => {
            Box::pin(async move { done(settings::agents(&paths, &reach::folder(cwd)?, action).await) })
        }
        Some(Command::Mcp { action }) => Box::pin(async move {
            done(
                servers::run(&paths, cwd, action.unwrap_or(servers::McpAction::List { project: None })).await,
            )
        }),
        Some(Command::OpenUrl { thread, url }) => Box::pin(async move {
            let validated = validate_open_url(&url)?;
            if let Ok((client, _)) = octet_engine::connect(&paths).await {
                let _ = client.browser_open(&thread, octet_engine::BrowserAddress::Address(&validated)).await;
            }
            Ok(Outcome::Exit(0))
        }),
        Some(Command::ToolServer { thread, home, delegate, deferred }) => Box::pin(async move {
            let paths = home.map_or_else(|| paths.clone(), Paths::at);
            done(mcp::serve(&paths, thread, delegate.unwrap_or(true), deferred).await)
        }),
        Some(Command::RunToolServer { source, project, home, name }) => Box::pin(async move {
            let paths = home.map_or_else(|| paths.clone(), Paths::at);
            // (Does not come back on systems where the tool
            // server takes this process's place.)
            std::process::exit(servers::launch(&paths, &source, project.as_deref(), &name))
        }),
        Some(Command::Skills(command)) => {
            Box::pin(async move { done(skills::run(&paths, &reach::folder(cwd)?, command).await) })
        }
        Some(Command::Review(command)) => Box::pin(async move { done(review::run(&paths, command).await) }),
        Some(Command::Rewind(command)) => Box::pin(async move { done(rewind::run(&paths, command).await) }),
        Some(Command::Library(command)) => Box::pin(async move { done(library::run(&paths, command).await) }),
        Some(Command::Automation(command)) => {
            Box::pin(async move { done(automation::run(&paths, cwd, command).await) })
        }
        Some(Command::Update(args)) => Box::pin(async move { done(update::run(&paths, args).await) }),
        Some(Command::Uninstall(args)) => Box::pin(async move { done(uninstall::run(&paths, args).await) }),
        Some(Command::EngineProcess { stay: false, wait: false }) => {
            Box::pin(async move { done(octet_engine::serve(paths).await) })
        }
        Some(Command::EngineProcess { stay: false, wait: true }) => {
            Box::pin(async move { done(octet_engine::serve_waiting(paths).await) })
        }
        Some(Command::EngineProcess { stay: true, .. }) => {
            Box::pin(async move { done(octet_engine::serve_staying(paths).await) })
        }
        Some(Command::RunnerProcess { thread }) => Box::pin(async move {
            // What the thread's AI starts from here on is the
            // thread's: its servers are listed by it.
            let _mark = octet_engine::programs::mark(&paths, &thread, "runner")
                .map_err(|err| eprintln!("could not mark this thread's programs: {err:#}"))
                .ok();
            done(octet_runner::run(paths, thread).await)
        }),
        Some(
            Command::Version
            | Command::Release(_)
            | Command::Install(_)
            | Command::Transcribe { .. }
            | Command::GuardHook { .. }
            | Command::StatusLine { .. }
            | Command::McpGateway { .. }
            | Command::Confined { .. },
        ) => unreachable!(),
    }
}

/// Become `program`, with the arguments this process was given.
fn hand_over(program: &Path) -> ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = std::process::Command::new(program).args(&args).exec();
        eprintln!("octet: could not start {}: {err}", program.display());
        ExitCode::from(1)
    }
    #[cfg(windows)]
    {
        // The program started here is handed this one's input and output;
        // nothing it starts in the background must get a copy of its own.
        octet_core::proc::keep_own_output_private();
        extern "system" {
            fn GetConsoleWindow() -> *mut std::ffi::c_void;
        }
        // When the launcher has no attached console (started from the desktop
        // app or a GUI), prevent a console window from flashing. When it DOES
        // have a console (interactive CLI), keep inheriting that console.
        let no_console = unsafe { GetConsoleWindow().is_null() };
        let wait = async {
            let mut cmd = tokio::process::Command::new(program);
            cmd.args(&args);
            if no_console {
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }
            let mut child = cmd.spawn()?;
            loop {
                tokio::select! {
                    status = child.wait() => return status,
                    // Ctrl+C reaches the child too; it decides what that
                    // means. This process only waits for it.
                    _ = tokio::signal::ctrl_c() => {}
                }
            }
        };
        let status = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .and_then(|rt| rt.block_on(wait));
        match status {
            Ok(status) => ExitCode::from(status.code().unwrap_or(1).clamp(0, 255) as u8),
            Err(err) => {
                eprintln!("octet: could not start {}: {err}", program.display());
                ExitCode::from(1)
            }
        }
    }
}

/// Validate that a URL passed to `octet __open-url` is strictly `http://` or
/// `https://` with a non-empty host and no control characters.
fn validate_open_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        anyhow::bail!("Refusing to open URL: expected an http:// or https:// address.");
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .ok_or_else(|| anyhow::anyhow!("Refusing to open URL: only http:// and https:// are allowed."))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty() {
        anyhow::bail!("Refusing to open URL: missing host.");
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    /// Catches commands whose options clash, which would otherwise only show
    /// up when that command is run.
    #[test]
    fn the_command_line_is_consistent() {
        super::Cli::command().debug_assert();
    }

    #[test]
    fn bare_group_commands_parse_without_subcommand() {
        for args in [
            vec!["octet", "account"],
            vec!["octet", "github"],
            vec!["octet", "server"],
            vec!["octet", "secret"],
            vec!["octet", "mcp"],
            vec!["octet", "connect"],
            vec!["octet", "browser"],
            vec!["octet", "computer"],
            vec!["octet", "computer", "sandbox"],
            vec!["octet", "engine"],
            vec!["octet", "usage", "--json"],
            vec!["octet", "usage", "--days", "7", "--json"],
        ] {
            let parsed = super::Cli::try_parse_from(&args);
            assert!(parsed.is_ok(), "failed to parse {args:?}: {:?}", parsed.err());
        }
        let parsed = super::Cli::try_parse_from(["octet", "usage", "--json"]).unwrap();
        assert!(matches!(
            parsed.command,
            Some(super::Command::Library(super::library::LibraryCommand::Usage { days: 30, json: true }))
        ));
    }

    #[test]
    fn open_url_accepts_only_http_and_https() {
        assert_eq!(
            super::validate_open_url("https://example.com/path?a=1").unwrap(),
            "https://example.com/path?a=1"
        );
        assert_eq!(super::validate_open_url("http://localhost:3000/").unwrap(), "http://localhost:3000/");
        assert_eq!(super::validate_open_url("HTTPS://Example.COM").unwrap(), "HTTPS://Example.COM");
        for bad in [
            "",
            "   ",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<h1>hi</h1>",
            "ftp://example.com/file",
            "http://",
            "https:///no-host",
            "https://example.com/has space",
            "https://example.com/\nnewline",
        ] {
            assert!(super::validate_open_url(bad).is_err(), "should reject {bad:?}");
        }
    }
}
