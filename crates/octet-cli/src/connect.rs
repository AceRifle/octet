//! `octet connect …`: Octet Connect on this computer, and this computer as
//! a part of one. Also the two hidden programs behind it: `octet __hub`
//! (Connect itself) and `octet __link` (what connects a computer that runs
//! threads outward to it; started by the engine).
//!
//! The private keys are kept by `octet_accounts::secrets` and handed to
//! `octet-connect` from here; nothing else sees them. So is the network key
//! the machines seal their secrets with: the link reads and keeps it
//! through [`KeyStore`].

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use clap::{Args, Subcommand, ValueEnum};
use octet_accounts::connect::{self as membership, computer_name};
use octet_accounts::secrets;
use octet_backend::provider::{CLAUDE, CODEX};
use octet_connect::admin::{self, Question, Reply};
use octet_connect::files::{self, HubFile, Joined, TailscaleServe};
use octet_connect::grants::{self, Keeper};
use octet_connect::Rights;
use octet_connect::{
    link, Address, Answer, Ask, Asking, Device, HubOptions, Kind, PrivateKey, Session, SessionOptions,
    SharedHead, SharedKept, SharedOverview, State, Tries,
};
use octet_core::paths::Paths;
use octet_core::proc;
use octet_core::proto::Notification;
use octet_core::shared::NetworkKey;
use octet_engine::{ConnectService, Registered};
use serde_json::Value;

use crate::common::ago;

/// The port Connect listens on (on this computer only) unless told otherwise.
const DEFAULT_PORT: u16 = 47600;
const ONCE: &str = "It works once, for 5 minutes.";

#[derive(Subcommand)]
pub enum ConnectAction {
    /// Start Octet Connect on this computer, the one your other devices
    /// connect to. Safe to run again: it keeps what is there.
    Setup(SetupArgs),
    /// Start Connect on this computer again after it was stopped.
    Start,
    /// Stop Connect on this computer. Nothing is forgotten.
    Stop,
    /// Let your devices reach Connect at a name on your own domain
    /// (wss://<name>), through a tunnel run by Cloudflare's own program:
    /// nothing is opened on your router. The domain's DNS must be managed
    /// at Cloudflare (the free plan will do).
    Publish {
        /// The name, for example octet.example.com.
        name: String,
        /// Answer every question with yes (except replacing a DNS record
        /// the name has already, which is only done when typed).
        #[arg(long, short = 'y')]
        yes: bool,
        /// Print the sign-in's address without the QR code.
        #[arg(long)]
        no_qr: bool,
    },
    /// Take Connect off the name it was published at. Every device but
    /// this computer loses its way in until it is published again or
    /// reached another way.
    Unpublish {
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Take Connect off this computer again: it is stopped, and its list
    /// of devices and its keys are deleted. Threads stay.
    Remove {
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Print a one-time link that lets a new device join (in a terminal,
    /// also as a QR code for a phone). When new devices have to be let in,
    /// it then waits here for the device to ask, and asks you.
    Pair {
        /// The new device may only look, not change anything.
        #[arg(long)]
        look: bool,
        /// Print the link only, without the QR code.
        #[arg(long)]
        no_qr: bool,
        /// Print the link and end, without waiting for the device to ask
        /// to be let in.
        #[arg(long)]
        no_wait: bool,
    },
    /// Whether a new device has to be let in after its pairing link (from a
    /// device that may do everything, or at this computer), showing the
    /// same code as the device. Always on while Connect's address is public.
    Approval {
        #[arg(value_enum)]
        setting: Switch,
    },
    /// Join this computer to a Connect, with a link from `octet connect pair`.
    Join {
        link: String,
        /// What this computer is called there (default: its own name).
        #[arg(long)]
        name: Option<String>,
        /// Only reach the other computers from here; this one cannot be
        /// reached.
        #[arg(long)]
        window_only: bool,
    },
    /// Take this computer out of its Connect again. Threads stay.
    Leave,
    /// Whether Connect runs here, who is connected, and what this computer
    /// is joined to.
    Status,
    /// The devices that may come in, and those that wait to be let in.
    Devices {
        /// Remove a device (by name): it is cut off at once.
        #[arg(long, conflicts_with_all = ["let_in", "refuse"])]
        remove: Option<String>,
        /// Let in a device that waits (by name). Check first that it shows
        /// the same code as the list here.
        #[arg(long, value_name = "NAME", conflicts_with = "refuse")]
        let_in: Option<String>,
        /// Refuse a device that waits (by name).
        #[arg(long, value_name = "NAME")]
        refuse: Option<String>,
    },
    /// What your computers have in common (Model Profiles, settings,
    /// working rules, skills, agents, commands), and the versions that
    /// were kept when the same thing was changed on two computers.
    Shared {
        /// Use a kept version (its number in the list): it replaces the
        /// one in use, on all your computers.
        #[arg(long = "use", value_name = "N", conflicts_with = "drop")]
        use_kept: Option<usize>,
        /// Throw a kept version away (its number in the list).
        #[arg(long, value_name = "N")]
        drop: Option<usize>,
    },
    /// Make a new key for sharing secrets (API keys, tool servers) and give
    /// it to every computer that is joined now. From then on they are
    /// sealed with it: a device you removed before cannot open them.
    NewKey,
    /// The phone app Connect keeps for your phones (it fetches the newest
    /// from GitHub by itself, every six hours), and when it last looked.
    App {
        /// Look for a newer one now.
        #[arg(long)]
        check: bool,
    },
}

/// On or off.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Switch {
    On,
    Off,
}

#[derive(Args)]
pub struct SetupArgs {
    /// What this Connect is called on your devices (default: this
    /// computer's name).
    #[arg(long)]
    name: Option<String>,
    /// The port on this computer that Connect listens on.
    #[arg(long)]
    port: Option<u16>,
    /// The address your other devices reach this computer at (wss://…),
    /// when you have set that up yourself.
    #[arg(long)]
    address: Option<String>,
    /// Let your devices reach this computer at a name on your own domain,
    /// through Cloudflare (as `octet connect publish <NAME>`), without
    /// being asked how.
    #[arg(long, value_name = "NAME", conflicts_with_all = ["address", "tailscale"])]
    public: Option<String>,
    /// Let your devices reach this computer through Tailscale, without
    /// being asked.
    #[arg(long, conflicts_with_all = ["no_tailscale", "address"])]
    tailscale: bool,
    /// Leave Tailscale alone.
    #[arg(long)]
    no_tailscale: bool,
    /// The port Tailscale passes on to Connect (default: 443).
    #[arg(long, value_name = "N")]
    https_port: Option<u16>,
    /// Print the first pairing link without the QR code.
    #[arg(long)]
    no_qr: bool,
}

pub async fn run(paths: &Paths, action: ConnectAction) -> Result<()> {
    match action {
        ConnectAction::Setup(args) => setup(paths, args).await,
        ConnectAction::Remove { yes } => remove(paths, yes).await,
        ConnectAction::Publish { name, yes, no_qr } => {
            let asked = crate::publish::Asked { yes, no_qr, in_setup: false };
            crate::publish::publish(paths, &name, asked).await
        }
        ConnectAction::Unpublish { yes } => crate::publish::unpublish(paths, yes).await,
        ConnectAction::Start => {
            if admin::is_running(paths).await {
                println!("Connect is already running on this computer.");
                return Ok(());
            }
            let port = start(paths).await?;
            println!("Connect is running on this computer (port {port}).");
            if let Some(note) = not_with_the_computer(octet_engine::connect_service(paths)) {
                println!("{note}");
            }
            Ok(())
        }
        ConnectAction::Stop => {
            if !stop(paths).await? {
                println!("Connect is not running on this computer.");
                return Ok(());
            }
            println!("Connect is stopped. Your devices cannot reach each other until it runs again.");
            println!("Start it with: octet connect start");
            Ok(())
        }
        ConnectAction::Pair { look, no_qr, no_wait } => pair(paths, look, no_qr, no_wait).await,
        ConnectAction::Approval { setting } => approval(paths, setting == Switch::On).await,
        ConnectAction::Join { link, name, window_only } => join(paths, &link, name, window_only).await,
        ConnectAction::Leave => leave(paths).await,
        ConnectAction::Status => status(paths).await,
        ConnectAction::Devices { remove, let_in, refuse } => devices(paths, remove, let_in, refuse).await,
        ConnectAction::Shared { use_kept, drop } => shared(paths, use_kept, drop).await,
        ConnectAction::NewKey => new_key(paths).await,
        ConnectAction::App { check } => app(paths, check).await,
    }
}

// ───────────────────────── the two hidden programs ─────────────────────────

/// How often `octet __hub` checks whether a newer Octet binary was installed
/// on disk so it can hand over cleanly to the new version.
const HUB_UPDATE_POLL: Duration = Duration::from_secs(30);
/// Grace window after detecting a newer binary on disk before stopping the
/// hub, so any in-flight remote `OctetUpdate` reply from the local engine
/// crosses the hub back to remote clients before connections close.
const HUB_HANDOFF_DELAY: Duration = Duration::from_secs(1);

fn hub_update_poll() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(secs) = std::env::var("OCTET_HUB_UPDATE_POLL_SECS").ok().and_then(|v| v.parse::<u64>().ok()) {
        return Duration::from_secs(secs.max(1));
    }
    HUB_UPDATE_POLL
}

/// `octet __hub`: Connect itself, until it is told to stop.
pub async fn hub(paths: &Paths) -> Result<()> {
    let key = stored_key(paths, "hub")?.ok_or_else(|| {
        anyhow!("Connect is not set up on this computer yet. Run `octet connect setup` first.")
    })?;
    // Beside the hub: the newest phone app, fetched and checked for the
    // phones (the hub hands it out from `connect/app/`).
    let keeper = tokio::spawn(crate::phone_app::keep(paths.clone()));
    // Watch for a newer Octet installed side by side (by auto-update or
    // remote update) and hand over cleanly once one lands on disk.
    let restart_for_update = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watch_paths = paths.clone();
    let watch_flag = Arc::clone(&restart_for_update);
    let watcher = tokio::spawn(async move {
        let mut interval = tokio::time::interval(hub_update_poll());
        interval.tick().await;
        loop {
            interval.tick().await;
            let Some(installed) = proc::current_version(&watch_paths) else { continue };
            if !octet_update::is_newer(&installed, octet_core::version()) {
                continue;
            }
            if !watch_paths.version_dir(&installed).join(proc::binary_name()).is_file() {
                continue;
            }
            eprintln!("[{}] Connect hub switching to Octet {installed}", chrono::Utc::now());
            tokio::time::sleep(HUB_HANDOFF_DELAY).await;
            watch_flag.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = admin::ask(&watch_paths, &Question::Stop).await;
            break;
        }
    });
    let mut options = HubOptions::new(paths.clone(), key);
    // The tunnel in front of it while it is published (`octet connect
    // publish`): Cloudflare's program, run by the hub.
    options.tunnel = Some(Arc::new(crate::cloudflared::Runner::new(paths.clone())));
    let served = octet_connect::hub::serve(options).await;
    keeper.abort();
    watcher.abort();
    let _ = watcher.await;
    if restart_for_update.load(std::sync::atomic::Ordering::SeqCst)
        && octet_engine::connect_service(paths) != ConnectService::BySystem
    {
        // Wait briefly for the tunnel (if any) to release before spawning the
        // new version. Where systemd/LaunchAgent keeps Connect (`BySystem`),
        // the system starts `~/.octet/bin/octet __hub` again by itself.
        crate::publish::tunnel_ended(&crate::cloudflared::Place::of(paths)).await;
        let exe = proc::current_binary(paths);
        let log = paths.logs_dir().join("hub.log");
        let home = paths.root().to_string_lossy().into_owned();
        if let Err(err) = proc::spawn_detached(&exe, &["__hub"], &[("OCTET_HOME", &home)], &log) {
            eprintln!(
                "[{}] could not start updated Connect hub ({}): {err}",
                chrono::Utc::now(),
                exe.display()
            );
        }
    }
    served
}

/// Restart a locally running Connect hub onto the current version (called
/// after `octet update` finishes on disk). Does nothing if Connect is not
/// running on this computer.
pub(crate) async fn restart_if_running(paths: &Paths) -> Result<()> {
    if !admin::is_running(paths).await {
        return Ok(());
    }
    if octet_engine::connect_service(paths) == ConnectService::BySystem {
        let _ = stop_loose(paths).await;
        return Ok(());
    }
    if stop_loose(paths).await? {
        let _ = start_loose(paths).await;
    }
    Ok(())
}

/// `octet __link`: connects this computer outward to its Connect, for as
/// long as the engine that started it runs.
pub async fn link(paths: &Paths) -> Result<()> {
    match files::read_joined(paths)? {
        Some(joined) if joined.machine => {}
        _ => return Ok(()),
    }
    let key = stored_key(paths, "device")?.ok_or_else(|| {
        anyhow!("This computer's key for Connect is missing. Leave and join again: octet connect leave")
    })?;
    link::run(paths.clone(), key, Arc::new(KeyStore(paths.clone()))).await?;
    // It waited to be let in and was refused: it forgot what it joined, and
    // this computer forgets its keys for that Connect, as after a join
    // that failed.
    if link::turned_away(paths) {
        forget_here(paths);
    }
    Ok(())
}

/// What a computer that was not let in keeps of that Connect goes:
/// `joined.json`, its key, and the network key (it never had one).
fn forget_here(paths: &Paths) {
    let _ = files::clear_joined(paths);
    let _ = secrets::clear_connect_key(paths, membership::DEVICE);
    let _ = secrets::clear_connect_key(paths, NETWORK);
}

/// The name the network key has in the key store.
const NETWORK: &str = octet_accounts::sealed::NETWORK;

/// Where the link keeps the network key: this computer's key store.
struct KeyStore(Paths);

impl Keeper for KeyStore {
    fn read(&self) -> Result<Option<String>, String> {
        secrets::connect_key_checked(&self.0, NETWORK).map_err(|err| format!("{err:#}"))
    }

    fn keep(&self, text: &str) -> Result<(), String> {
        secrets::set_connect_key(&self.0, NETWORK, text).map_err(|err| format!("{err:#}"))
    }
}

pub(crate) fn stored_key(paths: &Paths, which: &str) -> Result<Option<PrivateKey>> {
    membership::stored_key(paths, which)
}

// ───────────────────────── starting and stopping ─────────────────────────

/// Start Connect on this computer and wait until it answers: through the
/// system where it keeps Connect, as a background program of its own
/// everywhere else. Gives the port it listens on.
async fn start(paths: &Paths) -> Result<u16> {
    if files::read_hub(paths)?.is_none() {
        bail!("Connect is not set up on this computer yet. Run `octet connect setup` first.");
    }
    if octet_engine::connect_service(paths) == ConnectService::BySystem {
        if let Err(why) = octet_engine::run_connect_service(true) {
            bail!("This system would not start Connect ({why}).");
        }
        return answering(paths, None).await;
    }
    start_loose(paths).await
}

/// Said after Connect was started on a system that has nothing to start
/// it with the computer (Windows above all): it is gone after a restart.
/// Not on Linux, where the system keeps it, or the sentences about the
/// service that could not be registered say what to do.
fn not_with_the_computer(kept: ConnectService) -> Option<&'static str> {
    (cfg!(not(any(target_os = "linux", target_os = "macos"))) && kept == ConnectService::NotHere).then_some(
        "On this system Connect is not started with the computer. After a restart, start it with: octet connect start",
    )
}

/// Start Connect as a background program of its own.
async fn start_loose(paths: &Paths) -> Result<u16> {
    let exe = proc::current_binary(paths);
    let log = paths.logs_dir().join("hub.log");
    let home = paths.root().to_string_lossy().into_owned();
    proc::spawn_detached(&exe, &["__hub"], &[("OCTET_HOME", &home)], &log)
        .with_context(|| format!("could not start {}", exe.display()))?;
    answering(paths, Some(&log)).await
}

/// Wait until Connect answers on this computer: the port it listens on.
/// `log`: where it writes when it was started as a program of its own.
async fn answering(paths: &Paths, log: Option<&Path>) -> Result<u16> {
    for _ in 0..150 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if let Ok(Reply::Status(status)) = admin::ask(paths, &Question::Status).await {
            return Ok(status.port);
        }
    }
    let Some(log) = log else {
        bail!("Connect did not start. What it said is shown by: journalctl --user -u octet-connect.service");
    };
    // What the program said when it gave up is the last line of its log.
    let said = std::fs::read_to_string(log).ok().and_then(|text| {
        text.lines().rev().find_map(|line| line.strip_prefix("octet: ").map(str::to_string))
    });
    match said {
        Some(said) => bail!("Connect did not start. {said}"),
        None => bail!("Connect did not start. Details are in {}", log.display()),
    }
}

/// Stop Connect on this computer and wait until it has gone. False when it
/// was not running. Where the system keeps Connect the system is asked: it
/// would start a Connect that merely ended again.
async fn stop(paths: &Paths) -> Result<bool> {
    if octet_engine::connect_service(paths) == ConnectService::BySystem {
        let was_running = admin::is_running(paths).await;
        if let Err(why) = octet_engine::run_connect_service(false) {
            bail!("This system would not stop Connect ({why}).");
        }
        // (One that was started by hand before the system kept it.)
        let _ = stop_loose(paths).await;
        return Ok(was_running);
    }
    stop_loose(paths).await
}

/// Tell the Connect that runs here to end, and wait until it has.
async fn stop_loose(paths: &Paths) -> Result<bool> {
    match admin::ask(paths, &Question::Stop).await {
        Ok(_) => {}
        Err(err) if err.to_string() == admin::NOT_RUNNING => return Ok(false),
        Err(err) => return Err(err),
    }
    for _ in 0..100 {
        if !admin::is_running(paths).await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // And its tunnel with it: the hub ends that after it has stopped
    // answering, and a Connect started next must not find it still running.
    crate::publish::tunnel_ended(&crate::cloudflared::Place::of(paths)).await;
    Ok(true)
}

/// One line typed at the terminal, without the blanks around it.
fn typed(question: &str) -> Result<String> {
    print!("{question}");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    Ok(answer.trim().to_string())
}

// ───────────────────────── setup ─────────────────────────

/// How the other devices are to reach this computer.
enum Way {
    /// At an address the user gave.
    Given(String),
    /// At a name of the user's own domain, through Cloudflare
    /// (`octet connect publish`).
    Public(String),
    /// Through Tailscale, with this program.
    Tailscale(PathBuf),
    /// Through Tailscale, which is not on this computer.
    NotFound,
    /// Nothing is changed: the user sets it up, or has done so.
    Later,
}

async fn setup(paths: &Paths, args: SetupArgs) -> Result<()> {
    let SetupArgs { name, port, address, public, tailscale, no_tailscale, https_port, no_qr } = args;
    // Refused before anything is made: an address Octet would not go to,
    // a name Connect cannot be published at, and a computer that already
    // belongs to another Connect.
    let address = match address {
        Some(address) => Some(Address::parse(&address)?.text()),
        None => None,
    };
    let public = match public {
        Some(name) => Some(crate::publish::check_name(&name)?),
        None => None,
    };
    let published = files::read_cloudflare(paths)?;
    if let Some(published) = &published {
        if address.is_some() || tailscale {
            bail!(
                "Connect is published at {}. To reach it another way, unpublish it first: octet connect unpublish",
                published.name
            );
        }
    }
    let before = files::read_hub(paths)?;
    let joined = files::read_joined(paths)?;
    let own = |joined: &Joined| before.as_ref().is_some_and(|hub| hub.public_key == joined.hub_key);
    if let Some(joined) = joined.as_ref().filter(|joined| !own(joined)) {
        bail!(
            "This computer is joined to another Connect ({}). Leave it first with: octet connect leave",
            joined.address
        );
    }

    // The two questions, asked only of somebody at a terminal: what this
    // computer is called, and how the other devices reach it.
    let at_terminal = std::io::stdin().is_terminal();
    let name = match name {
        None if before.is_none() && at_terminal => {
            let own = computer_name();
            let answer = typed(&format!("What should this computer be called on your devices? [{own}] "))?;
            Some(if answer.is_empty() { own } else { answer })
        }
        name => name,
    };
    let recorded = before.as_ref().and_then(|hub| hub.tailscale);
    // An address that was given by hand stays, unless Tailscale is asked for.
    let by_hand = before.as_ref().is_some_and(|hub| hub.address.is_some()) && recorded.is_none();
    let way = match (address, public) {
        (Some(address), _) => Way::Given(address),
        (None, Some(name)) => Way::Public(name),
        // (What is published stays as it is.)
        (None, None) if published.is_some() => Way::Later,
        (None, None) if no_tailscale || (by_hand && !tailscale) => Way::Later,
        (None, None) => match tailscale_program() {
            None if !at_terminal || tailscale => Way::NotFound,
            None => match ask_the_way(false)? {
                Chosen::Public(name) => Way::Public(name),
                _ => Way::NotFound,
            },
            Some(program) if tailscale || recorded.is_some() || !at_terminal => Way::Tailscale(program),
            Some(program) => match ask_the_way(true)? {
                Chosen::Public(name) => Way::Public(name),
                Chosen::Tailscale => Way::Tailscale(program),
                Chosen::Later => Way::Later,
            },
        },
    };

    // The hub's key and its settings.
    let key = match stored_key(paths, "hub")? {
        Some(key) => key,
        None => {
            let key = PrivateKey::new();
            secrets::set_connect_key(paths, "hub", &key.to_text())?;
            if before.is_some() {
                println!(
                    "The key of Connect on this computer was missing, so a new one was made. Devices that \
                     joined before have to join again."
                );
            }
            key
        }
    };
    let hub = HubFile {
        port: port.or(before.as_ref().map(|hub| hub.port)).unwrap_or(DEFAULT_PORT),
        address: before.as_ref().and_then(|hub| hub.address.clone()),
        name: files::tidy_name(
            &name.or(before.as_ref().map(|hub| hub.name.clone())).unwrap_or_else(computer_name),
        ),
        public_key: key.public(),
        tailscale: recorded,
        // (Connect itself writes this down, when this computer is added.)
        own_device: before.as_ref().and_then(|hub| hub.own_device.clone()),
        // (Kept as they are: `octet connect approval` and the public
        // address change them.)
        approval: before.as_ref().is_some_and(|hub| hub.approval),
        public: before.as_ref().is_some_and(|hub| hub.public),
    };
    if before.as_ref() != Some(&hub) {
        // A running Connect keeps its settings in mind: it is started
        // again with the new ones.
        if before.is_some() && stop(paths).await? {
            println!("Connect was stopped to take its new settings.");
        }
        files::write_hub(paths, &hub)?;
        println!("Connect is set up on this computer as {} (port {}).", hub.name, hub.port);
    } else {
        println!("Connect is already set up on this computer as {} (port {}).", hub.name, hub.port);
    }

    // The engine stays on, so that this computer can take work at any hour.
    let (engine, mut notes) = octet_engine::connect(paths).await?;
    let mut settings = engine.settings().await?;
    if settings.stay_on {
        println!("Octet already keeps running in the background here.");
    } else {
        settings.stay_on = true;
        engine.set_settings(settings).await?;
        println!("{}", crate::settings::stay_on_means());
        while let Ok(note) = notes.try_recv() {
            if let Notification::Alert { thread: None, text, .. } = note {
                println!("{text}");
            }
        }
    }

    // Connect itself: started and kept up by the system where there is one
    // to ask, a background program of its own everywhere else.
    let kept = octet_engine::connect_service(paths);
    if kept == ConnectService::Absent && stop_loose(paths).await.unwrap_or(false) {
        println!("Connect was stopped for a moment, to be started anew.");
    }
    let registered = octet_engine::set_connect_service(paths, true).unwrap_or_else(|err| Registered {
        notes: vec![format!(
            "Octet could not write what has this system start Connect with the computer ({err:#})."
        )],
        by_system: false,
    });
    for note in &registered.notes {
        println!("{note}");
    }
    let port = match admin::ask(paths, &Question::Status).await {
        Ok(Reply::Status(status)) => {
            println!("Connect is already running (port {}).", status.port);
            status.port
        }
        _ => {
            let port = match registered.by_system {
                true => answering(paths, None).await?,
                false => start_loose(paths).await?,
            };
            println!("Connect is running (port {port}).");
            port
        }
    };
    if registered.by_system {
        println!("This system starts it with the computer, and starts it again if it stops.");
    } else if kept != ConnectService::NotHere {
        println!("It runs until this computer is restarted. After that, start it with: octet connect start");
    } else if let Some(note) = not_with_the_computer(kept) {
        println!("{note}");
    }

    // This computer is a machine of its own Connect, without a pairing link.
    let device_key = match stored_key(paths, "device")? {
        Some(key) => key,
        None => {
            let key = PrivateKey::new();
            secrets::set_connect_key(paths, "device", &key.to_text())?;
            key
        }
    };
    let question = Question::AddMachine { name: hub.name.clone(), public_key: device_key.public() };
    let Reply::Added { device } = admin::ask(paths, &question).await? else {
        bail!("Connect on this computer gave an answer Octet did not expect.");
    };
    let called = match admin::ask(paths, &Question::Devices).await? {
        Reply::Devices(devices) => {
            devices.into_iter().find(|known| known.id == device).map(|known| known.name)
        }
        _ => None,
    };
    let member = Joined {
        address: format!("ws://127.0.0.1:{port}"),
        hub_key: key.public(),
        device,
        name: called.unwrap_or_else(|| hub.name.clone()),
        machine: true,
    };
    if joined.as_ref() == Some(&member) {
        println!("This computer is already part of it as {}.", member.name);
    } else {
        link::clear_status(paths);
        files::write_joined(paths, &member)?;
        println!(
            "This computer is part of it as {}: its threads can be reached from your other devices.",
            member.name
        );
    }

    // Where the other devices find it. An address given by hand is public
    // unless it is on this computer or Tailscale's (`public_host`); a
    // public one always lets in, one that is not any more clears `public`
    // (letting in stays on).
    let mut public_reason = None;
    let (new_address, told) = match &way {
        Way::Given(address) => {
            public_reason = by_hand_address(paths, address).await?;
            (Some(address.clone()), false)
        }
        Way::Public(name) => {
            println!();
            // (`--public` named it: that is the yes when nobody is at a
            // terminal to give one.)
            let asked = crate::publish::Asked { yes: !at_terminal, no_qr, in_setup: true };
            match crate::publish::publish(paths, name, asked).await {
                Ok(()) => {}
                // Published, but not yet reachable from outside: what to
                // do about it was said; setup goes on.
                Err(err) if files::read_cloudflare(paths)?.is_some() => println!("{err:#}"),
                Err(err) => return Err(err),
            }
            println!();
            (files::read_hub(paths)?.and_then(|hub| hub.address), true)
        }
        Way::Tailscale(program) => {
            println!();
            (through_tailscale(paths, program, port, https_port, recorded).await?, true)
        }
        Way::NotFound => {
            println!(
                "\nTailscale was not found on this computer. When it is installed, run `octet connect setup` \
                 again. Or give an address by hand with: octet connect setup --address wss://…"
            );
            (None, true)
        }
        Way::Later => {
            // An address given by hand before (also by an Octet that did
            // not yet tell public ones apart) is held to the same rule.
            if let Some(address) = hub.address.clone().filter(|_| by_hand && published.is_none()) {
                public_reason = by_hand_address(paths, &address).await?;
            }
            (None, false)
        }
    };
    match new_address.or(hub.address.clone()) {
        Some(reached_at) => {
            println!("Your other devices reach Connect at {reached_at}.");
            if let Some(now) = files::read_hub(paths)? {
                println!("{}", approval_line(&now));
                if let Some(host) = public_reason.as_deref().filter(|_| now.public) {
                    println!("{}", treated_as_public(host));
                }
            }
            if let Reply::Pairing { link, .. } = admin::ask(paths, &Question::Pair { look: false }).await? {
                println!("\nTo add a device, run this on it:\n  octet connect join {link}");
                if !no_qr {
                    print_code(&link);
                }
                println!("{ONCE} For another device: octet connect pair");
            }
        }
        // (What to do about it was said just above.)
        None if told => {}
        None => {
            println!(
                "\nYour other devices need an address to reach this computer. When you have one, give it with:"
            );
            println!("  octet connect setup --address wss://…");
        }
    }

    // What is still missing for threads to run here.
    let accounts = engine.accounts().await?;
    let vendors: Vec<Vendor> = [&CLAUDE, &CODEX]
        .into_iter()
        .map(|spec| Vendor {
            id: spec.id,
            name: spec.name,
            not_found: octet_backend::process::find_program(spec).err().map(|err| err.to_string()),
            installable: spec.installer.is_some() && engine.can("provider_install"),
            accounts: accounts.iter().filter(|account| account.provider == spec.id).count(),
        })
        .collect();
    println!();
    for line in still_missing(&vendors) {
        println!("{line}");
    }
    // Whether projects can be fetched onto this computer.
    let (git, gh) =
        tokio::task::spawn_blocking(|| (octet_workspace::git_version(), octet_workspace::gh_status()))
            .await
            .unwrap_or((None, octet_workspace::GhStatus::Missing));
    println!();
    for line in fetching_lines(git.as_deref(), &gh) {
        println!("{line}");
    }
    Ok(())
}

/// Whether git is here to fetch projects with, and, when the GitHub CLI is
/// here, whether it is signed in: each with the command that puts it right.
fn fetching_lines(git: Option<&str>, gh: &octet_workspace::GhStatus) -> Vec<String> {
    use octet_workspace::GhStatus;
    let mut lines = Vec::new();
    lines.push(match git {
        Some(version) => format!("git is ready to fetch projects onto this computer ({version})."),
        None => format!(
            "git is not installed, so no project can be fetched onto this computer. Install it with: {}",
            if cfg!(windows) {
                "winget install --id Git.Git -e"
            } else if cfg!(target_os = "macos") {
                "xcode-select --install"
            } else {
                "sudo apt install git (or your system's own way)"
            }
        ),
    });
    match gh {
        GhStatus::Missing => {}
        GhStatus::SignedIn => lines.push("The GitHub CLI is signed in to GitHub.".into()),
        GhStatus::SignedOut(_) => lines.push(
            "The GitHub CLI is not signed in, so private GitHub projects cannot be fetched yet. Sign this \
             computer in once with: gh auth login"
                .into(),
        ),
    }
    lines
}

// ───────────────────────── what threads need here ─────────────────────────

/// One of the vendors' programs, as it is on this computer.
struct Vendor {
    id: &'static str,
    name: &'static str,
    /// Why its program was not found, in Octet's own words.
    not_found: Option<String>,
    /// Octet can install it (`octet account add` offers to).
    installable: bool,
    /// How many accounts Octet has for it.
    accounts: usize,
}

/// What is still missing for threads to run on this computer: a line per
/// vendor, with the command for what is missing; one line when nothing is.
fn still_missing(vendors: &[Vendor]) -> Vec<String> {
    if vendors.iter().all(|vendor| vendor.not_found.is_none() && vendor.accounts > 0) {
        let names: Vec<&str> = vendors.iter().map(|vendor| vendor.name).collect();
        return vec![format!("{} are ready on this computer: threads can run here.", names.join(" and "))];
    }
    let mut lines =
        vec!["For threads to run on this computer, an AI needs its program and an account here:".to_string()];
    for vendor in vendors {
        let add = format!("octet account add {}", vendor.id);
        lines.push(match (&vendor.not_found, vendor.accounts) {
            (Some(_), _) if vendor.installable => {
                format!("  {} is not installed. Install it and sign in with: {add}", vendor.name)
            }
            (Some(why), _) => {
                format!("  {}. Then add an account with: {add}", why.trim_end_matches('.'))
            }
            (None, 0) => format!(
                "  {} is installed, but Octet has no account for it yet. Add one with: {add}",
                vendor.name
            ),
            (None, _) => format!("  {} is ready.", vendor.name),
        });
    }
    lines
}

// ───────────────────────── Tailscale ─────────────────────────
//
// Tailscale makes this computer reachable for the user's own devices, and
// for nobody else. Octet only ever uses `tailscale status` and `tailscale
// serve` (inside the user's own Tailscale network), never `funnel` (the
// public internet).

/// Tailscale's own program: the one a test names, else `tailscale` on the
/// PATH (and on macOS, the Tailscale app bundle CLI when it is not on PATH).
/// A test's program that is not there is not looked for elsewhere.
fn tailscale_program() -> Option<PathBuf> {
    if let Some(named) = std::env::var_os("OCTET_TAILSCALE_BIN").filter(|value| !value.is_empty()) {
        let named = PathBuf::from(named);
        return named.is_file().then_some(named);
    }
    let name = if cfg!(windows) { "tailscale.exe" } else { "tailscale" };
    if let Some(path) = std::env::var_os("PATH") {
        if let Some(found) =
            std::env::split_paths(&path).map(|dir| dir.join(name)).find(|candidate| candidate.is_file())
        {
            return Some(found);
        }
    }
    #[cfg(target_os = "macos")]
    {
        let app_cli = PathBuf::from("/Applications/Tailscale.app/Contents/MacOS/Tailscale");
        if app_cli.is_file() {
            return Some(app_cli);
        }
        if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
            let user_cli = PathBuf::from(home)
                .join("Applications")
                .join("Tailscale.app")
                .join("Contents")
                .join("MacOS")
                .join("Tailscale");
            if user_cli.is_file() {
                return Some(user_cli);
            }
        }
    }
    None
}

/// How long Tailscale's program gets to answer.
fn tailscale_wait() -> Duration {
    let seconds = std::env::var("OCTET_TAILSCALE_WAIT_SECS").ok().and_then(|text| text.parse().ok());
    Duration::from_secs(seconds.unwrap_or(30))
}

/// The answer to the second question of `setup`.
enum Chosen {
    /// A name of the user's own domain, through Cloudflare.
    Public(String),
    Tailscale,
    Later,
}

/// The second question of `setup`: how the devices reach this computer.
/// Tailscale is an answer only when it is found here; Enter takes it then,
/// and "later" otherwise.
fn ask_the_way(tailscale_found: bool) -> Result<Chosen> {
    println!("How should your devices reach this computer?");
    println!("  1) A name on your own domain (through Cloudflare, nothing opened on your router)");
    let (question, answers) = if tailscale_found {
        println!("  2) Through Tailscale (found on this computer)");
        println!("  3) Later — I will set it up myself");
        ("Type 1, 2 or 3, then Enter [2]: ", [("1", 0), ("", 1), ("2", 1), ("3", 2)].as_slice())
    } else {
        println!("  2) Later — I will set it up myself");
        ("Type 1 or 2, then Enter [2]: ", [("1", 0), ("", 2), ("2", 2)].as_slice())
    };
    let mut chosen = None;
    for _ in 0..3 {
        let answer = typed(question)?;
        if let Some((_, which)) = answers.iter().find(|(typed, _)| *typed == answer) {
            chosen = Some(*which);
            break;
        }
    }
    match chosen {
        Some(0) => {}
        Some(1) => return Ok(Chosen::Tailscale),
        _ => return Ok(Chosen::Later),
    }
    for _ in 0..3 {
        let answer = typed("The name on your domain for Connect (for example octet.example.com): ")?;
        if answer.is_empty() {
            break;
        }
        match crate::publish::check_name(&answer) {
            Ok(name) => return Ok(Chosen::Public(name)),
            Err(err) => println!("{err:#}"),
        }
    }
    println!("No name was given, so nothing is published. Later: octet connect publish <name>");
    Ok(Chosen::Later)
}

/// What Tailscale's program did when it was run.
struct Ran {
    /// It ended, and said it went well.
    ok: bool,
    /// It did not end in time and was stopped.
    stopped: bool,
    out: String,
    err: String,
}

impl Ran {
    /// What it said, as lines to show under a sentence ("" when nothing).
    fn said(&self) -> String {
        let lines: Vec<String> = [&self.err, &self.out]
            .into_iter()
            .flat_map(|text| text.lines())
            .map(str::trim_end)
            .filter(|line| !line.trim().is_empty())
            .take(20)
            .map(|line| format!("\n    {line}"))
            .collect();
        lines.concat()
    }
}

/// Everything a program writes to one of its outputs, as it comes.
fn collect<R>(pipe: Option<R>) -> (Arc<Mutex<Vec<u8>>>, tokio::task::JoinHandle<()>)
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    let kept = Arc::new(Mutex::new(Vec::new()));
    let into = kept.clone();
    let reading = tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let Some(mut pipe) = pipe else { return };
        let mut buffer = [0u8; 4096];
        while let Ok(read) = pipe.read(&mut buffer).await {
            if read == 0 {
                break;
            }
            into.lock().unwrap().extend_from_slice(&buffer[..read]);
        }
    });
    (kept, reading)
}

/// Run Tailscale's program with these words. It is stopped when it has
/// not ended after `wait` (it waits, for one, while a page it names has
/// not been visited); what it said until then is kept.
async fn tailscale(program: &Path, args: &[&str], wait: Duration) -> Ran {
    let mut command = tokio::process::Command::new(program);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    // No console window of its own (`octet connect setup` is also run by a
    // window): what it says is read through the pipes above, and it is
    // given nothing to read, so it works the same from a terminal.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) => {
            let err = format!("It could not be started ({err}).");
            return Ran { ok: false, stopped: false, out: String::new(), err };
        }
    };
    let (out, reading_out) = collect(child.stdout.take());
    let (err, reading_err) = collect(child.stderr.take());
    let ended = tokio::time::timeout(wait, child.wait()).await;
    if ended.is_err() {
        let _ = child.kill().await;
    }
    // (Something it started may still hold its outputs open.)
    for reading in [reading_out, reading_err] {
        let _ = tokio::time::timeout(Duration::from_secs(2), reading).await;
    }
    let text = |kept: Arc<Mutex<Vec<u8>>>| String::from_utf8_lossy(&kept.lock().unwrap()).into_owned();
    Ran {
        ok: matches!(ended, Ok(Ok(status)) if status.success()),
        stopped: ended.is_err(),
        out: text(out),
        err: text(err),
    }
}

/// What `tailscale status --json` says about this computer.
#[derive(Debug, PartialEq)]
enum Network {
    /// Connected, with HTTPS: the name this computer has there.
    Ready(String),
    NotConnected,
    /// No name, or no certificates for it.
    NoHttps,
}

fn network(status: &Value) -> Network {
    if status["BackendState"].as_str() != Some("Running") {
        return Network::NotConnected;
    }
    let name = status["Self"]["DNSName"].as_str().unwrap_or_default().trim().trim_end_matches('.');
    let certificates = status["CertDomains"].as_array().is_some_and(|domains| !domains.is_empty());
    if name.is_empty() || !certificates {
        return Network::NoHttps;
    }
    Network::Ready(name.to_lowercase())
}

/// What Tailscale already passes on from one HTTPS port of this computer.
#[derive(Debug, PartialEq)]
enum Served {
    Nothing,
    /// The whole port goes to this computer's Connect.
    ThisHub,
    SomethingElse,
}

/// Read `tailscale serve status --json` for one port. `target` is this
/// computer's Connect (`http://127.0.0.1:<port>`). Anything on the port
/// that is not plainly this is somebody else's.
fn served(status: &Value, https_port: u16, target: &str) -> Served {
    let on_port = |key: &str| key.rsplit(':').next().and_then(|port| port.parse().ok()) == Some(https_port);
    let mut found = Served::Nothing;
    // What is served for as long as another `tailscale serve` runs is kept
    // in a list of its own, each entry shaped like the whole.
    let lasting = std::iter::once((status, true));
    let passing = status["Foreground"].as_object().into_iter().flatten().map(|(_, config)| (config, false));
    for (config, lasting) in lasting.chain(passing) {
        let sites = config["Web"].as_object().into_iter().flatten().filter(|(key, _)| on_port(key));
        for (_, site) in sites {
            let handlers = site["Handlers"].as_object();
            let whole = handlers.and_then(|handlers| handlers.get("/")).and_then(|all| all["Proxy"].as_str());
            let only_this = handlers.is_some_and(|handlers| handlers.len() == 1)
                && whole.is_some_and(|proxy| proxy.trim_end_matches('/') == target);
            if !(lasting && only_this) {
                return Served::SomethingElse;
            }
            found = Served::ThisHub;
        }
        // A port that is passed on in another way (plain TCP, say).
        let ports = config["TCP"].as_object();
        if found == Served::Nothing && ports.is_some_and(|ports| ports.contains_key(&https_port.to_string()))
        {
            return Served::SomethingElse;
        }
    }
    found
}

/// Ask Tailscale what it passes on from this port. `None` when its answer
/// could not be read (said here).
async fn served_now(program: &Path, https_port: u16, target: &str) -> Option<Served> {
    let asked = tailscale(program, &["serve", "status", "--json"], tailscale_wait()).await;
    let read = match asked.out.trim() {
        // (Nothing at all is what some versions say when nothing is served.)
        "" if asked.ok => Some(Value::Object(Default::default())),
        text if asked.ok => serde_json::from_str::<Value>(text).ok().filter(Value::is_object),
        _ => None,
    };
    if read.is_none() {
        println!(
            "Octet could not see what Tailscale already passes on from this computer, so it changed nothing \
             there.{}",
            asked.said()
        );
    }
    read.map(|status| served(&status, https_port, target))
}

/// The address devices use for a name and a port of Tailscale's.
fn tailscale_address(name: &str, https_port: u16) -> String {
    match https_port {
        443 => format!("wss://{name}"),
        port => format!("wss://{name}:{port}"),
    }
}

/// Publish this computer's Connect to the user's own devices through
/// Tailscale, and tell Connect its address. Every outcome is said; `None`
/// when there is no address (yet).
async fn through_tailscale(
    paths: &Paths,
    program: &Path,
    hub_port: u16,
    wanted: Option<u16>,
    recorded: Option<TailscaleServe>,
) -> Result<Option<String>> {
    let again = "run setup again: octet connect setup";
    let https_port = wanted.or(recorded.map(|record| record.https_port)).unwrap_or(443);
    let wait = tailscale_wait();

    // 1. Is this computer in a Tailscale network, with HTTPS?
    let status = tailscale(program, &["status", "--json"], wait).await;
    let Ok(status_read) = serde_json::from_str::<Value>(status.out.trim()) else {
        println!(
            "Tailscale did not answer the way Octet expected, so nothing was changed there.{}",
            status.said()
        );
        println!("When Tailscale works, {again}");
        return Ok(None);
    };
    let name = match network(&status_read) {
        Network::Ready(name) => name,
        Network::NotConnected => {
            println!("Tailscale is installed on this computer but not connected. Run this, then {again}");
            println!("  sudo tailscale up");
            return Ok(None);
        }
        Network::NoHttps => {
            println!(
                "HTTPS is not switched on for your Tailscale account. Switch on MagicDNS and HTTPS \
                 Certificates, both on the DNS page of Tailscale's admin console \
                 (https://login.tailscale.com/admin/dns). Then {again}"
            );
            return Ok(None);
        }
    };

    // 2. What is passed on from that port already? Nothing of somebody
    // else's is ever replaced.
    let target = format!("http://127.0.0.1:{hub_port}");
    let address = tailscale_address(&name, https_port);
    let shown = address.replacen("wss://", "https://", 1);
    let mut switched_on = None;
    match served_now(program, https_port, &target).await {
        None => return Ok(None),
        Some(Served::SomethingElse) => {
            println!(
                "Port {https_port} of this computer is already in use through Tailscale by something else, so \
                 Octet left it alone. Run setup again with another port, for example:"
            );
            println!("  octet connect setup --https-port {}", if https_port == 8443 { 9443 } else { 8443 });
            return Ok(None);
        }
        Some(Served::ThisHub) => {
            println!("Tailscale already passes {shown} on to Connect, for your own devices only.");
        }
        Some(Served::Nothing) => {
            // 3. Switch it on.
            let port_word = format!("--https={https_port}");
            let ran = tailscale(program, &["serve", "--bg", &port_word, &target], wait).await;
            if !ran.ok {
                match ran.stopped {
                    true => println!(
                        "Tailscale did not finish, so Octet stopped waiting after {} seconds. It said:{}",
                        wait.as_secs(),
                        ran.said()
                    ),
                    false => println!(
                        "Tailscale would not pass port {https_port} on to Connect. It said:{}",
                        ran.said()
                    ),
                }
                println!(
                    "If it names a page, open that page and follow it. If it speaks of permission, run this \
                     once:\n  sudo tailscale set --operator=$USER\nThen {again}"
                );
                return Ok(None);
            }
            println!(
                "Tailscale now passes {shown} on to Connect, for your own devices only (never the public \
                 internet)."
            );
            switched_on = Some(TailscaleServe { https_port });
        }
    }

    // 4. Connect learns its address, and what was switched on for it is
    // written down so that removing Connect switches off exactly that.
    // (Tailscale's own name is not public: a public address given by hand
    // before is no longer one.)
    let public = Some(public_host(&address).is_some());
    let question = Question::SetAddress { address: address.clone(), tailscale: switched_on, public };
    admin::ask(paths, &question).await?;
    // A port that was switched on before, and is no longer the one.
    if let (Some(_), Some(old)) = (switched_on, recorded.filter(|old| old.https_port != https_port)) {
        if switch_off(program, old.https_port, &target).await {
            println!("Port {} is no longer passed on.", old.https_port);
        }
    }
    Ok(Some(address))
}

/// Switch off what was switched on for this computer's Connect on one
/// port, and only that. False when it is (or may be) still on, said here.
async fn switch_off(program: &Path, https_port: u16, target: &str) -> bool {
    match served_now(program, https_port, target).await {
        None => false,
        Some(Served::Nothing) => true,
        Some(Served::SomethingElse) => {
            println!(
                "Port {https_port} is used through Tailscale by something else now, so Octet left it alone."
            );
            true
        }
        Some(Served::ThisHub) => {
            let port_word = format!("--https={https_port}");
            let ran = tailscale(program, &["serve", &port_word, "off"], tailscale_wait()).await;
            if !ran.ok {
                println!(
                    "Tailscale would not switch off port {https_port}.{}\nDo it yourself with: tailscale serve \
                     --https={https_port} off",
                    ran.said()
                );
            }
            ran.ok
        }
    }
}

/// Undo in Tailscale what `setup` switched on there, when it did. False
/// when that is (or may be) still on.
async fn leave_tailscale(hub: &HubFile) -> bool {
    let Some(record) = hub.tailscale else { return true };
    let Some(program) = tailscale_program() else {
        println!(
            "Tailscale was not found, so what Octet had switched on there could not be switched off. When it \
             is back: tailscale serve --https={} off",
            record.https_port
        );
        return false;
    };
    let off = switch_off(&program, record.https_port, &format!("http://127.0.0.1:{}", hub.port)).await;
    if off {
        println!("Tailscale no longer passes port {} on to Connect.", record.https_port);
    }
    off
}

// ───────────────────────── removing it ─────────────────────────

/// Stop Connect on this computer and take it away from the system.
async fn take_down(paths: &Paths) {
    // (Where the system keeps Connect, taking that back also stops it.)
    if let Err(err) = octet_engine::set_connect_service(paths, false) {
        eprintln!("What has this system start Connect could not be removed: {err:#}");
    }
    if let Err(err) = stop_loose(paths).await {
        eprintln!("Connect could not be stopped: {err:#}");
    }
}

/// `octet uninstall`: Connect is stopped and no longer started, and what
/// setup switched on in Tailscale is switched off. Its files stay or go
/// with the rest of Octet's.
pub async fn leave_the_system(paths: &Paths) {
    let Ok(Some(hub)) = files::read_hub(paths) else { return };
    // What is published at Cloudflare: taken back, and what stays in the
    // user's Cloudflare account is said. (Octet's copy of Cloudflare's
    // program goes with the program's files.)
    crate::publish::leave(paths).await;
    let hub = files::read_hub(paths).ok().flatten().unwrap_or(hub);
    if hub.tailscale.is_some() && leave_tailscale(&hub).await {
        let _ = files::write_hub(paths, &HubFile { tailscale: None, ..hub.clone() });
    }
    take_down(paths).await;
}

/// What `octet uninstall` says about Connect before it asks ("" where
/// there is none).
pub fn uninstall_warning(paths: &Paths, everything: bool) -> String {
    let Ok(Some(hub)) = files::read_hub(paths) else { return String::new() };
    let mut text = "Octet Connect is stopped on this computer and no longer started with it".to_string();
    if let Ok(Some(published)) = files::read_cloudflare(paths) {
        text.push_str(&format!(
            "; it is no longer published at {} (the tunnel and the DNS record stay in your Cloudflare account, \
             doing nothing)",
            published.name
        ));
    }
    if let Some(record) = hub.tailscale {
        text.push_str(&format!(
            "; what Octet switched on in Tailscale (port {}) is switched off",
            record.https_port
        ));
    }
    text.push_str(match everything {
        true => ". Its list of devices and its keys are deleted: every device has to join again.\n",
        false => ".\n",
    });
    text
}

fn remove_file(file: &Path) -> Result<()> {
    match std::fs::remove_file(file) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("{} could not be deleted", file.display())),
    }
}

async fn remove(paths: &Paths, yes: bool) -> Result<()> {
    let joined = files::read_joined(paths)?;
    let Some(hub) = files::read_hub(paths)? else {
        match joined {
            Some(joined) => println!(
                "Connect does not run on this computer; this computer only joined one (at {}). To take it out \
                 of that: octet connect leave",
                joined.address
            ),
            None => println!("Connect is not set up on this computer."),
        }
        return Ok(());
    };

    println!(
        "This takes Octet Connect off this computer: it is stopped and no longer started with the computer, \
         and its list of devices and its keys are deleted."
    );
    if let Some(record) = hub.tailscale {
        println!("What Octet switched on in Tailscale (port {}) is switched off.", record.https_port);
    }
    let published = files::read_cloudflare(paths)?;
    if let Some(published) = &published {
        println!(
            "It is no longer published at {}, and Octet's copy of Cloudflare's program is deleted.",
            published.name
        );
    }
    println!(
        "Your threads stay. Every device, this computer included, has to join again if Connect is set up \
         anew."
    );
    if !yes {
        if !std::io::stdin().is_terminal() {
            bail!("Nobody is here to say yes. To remove Connect without being asked: octet connect remove --yes");
        }
        if !matches!(typed("Remove Connect? [y/N] ")?.to_lowercase().as_str(), "y" | "yes") {
            println!("Nothing was removed.");
            return Ok(());
        }
    }

    // What is published: taken back (the hub stops the tunnel), and what
    // is left at Cloudflare said.
    crate::publish::leave(paths).await;
    leave_tailscale(&hub).await;
    take_down(paths).await;
    // Octet's copy of Cloudflare's program, and its folder.
    let _ = std::fs::remove_dir_all(crate::cloudflared::Place::of(paths).folder);

    // This computer is no longer a part of it. Its link ends when it sees
    // that, and lets go of its lock.
    if joined.as_ref().is_some_and(|joined| joined.hub_key == hub.public_key) {
        let link_pid = link::read_status(paths).map(|status| status.pid);
        files::clear_joined(paths)?;
        secrets::clear_connect_key(paths, "device")?;
        secrets::clear_connect_key(paths, NETWORK)?;
        if let Some(pid) = link_pid {
            for _ in 0..150 {
                if !proc::is_alive(pid) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        link::clear_status(paths);
        let _ = std::fs::remove_file(paths.connect_dir().join("link.lock"));
        // What its link had agreed on with this Connect about the things
        // the computers have in common. (The things themselves stay.)
        remove_file(&paths.connect_shared_file())?;
    }

    // The copies Connect kept of every computer's conversations. (The
    // conversations themselves stay where they are, on their computers.)
    let mirror = paths.connect_mirror_dir();
    match std::fs::remove_dir_all(&mirror) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(err).with_context(|| {
                format!("The copies of conversations in {} could not be deleted", mirror.display())
            })
        }
    }

    // Connect's own copy of what the computers have in common, and the
    // versions it kept beside. (Each computer keeps what it has.)
    let shared = paths.connect_shared_dir();
    match std::fs::remove_dir_all(&shared) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(err).with_context(|| {
                format!(
                    "What Connect kept of your shared settings in {} could not be deleted",
                    shared.display()
                )
            })
        }
    }

    // The phone app Connect kept for the phones, and when it last looked
    // for a newer one.
    let app = octet_connect::app::dir(paths);
    match std::fs::remove_dir_all(&app) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(err).with_context(|| {
                format!("The phone app Connect kept in {} could not be deleted", app.display())
            })
        }
    }

    // Who may come in, the sealed grants of the key for sharing secrets,
    // and the key Connect proved itself with.
    remove_file(&grants::grants_file(paths))?;
    remove_file(&files::devices_file(paths))?;
    remove_file(&files::hub_file(paths))?;
    secrets::clear_connect_key(paths, "hub")?;
    #[cfg(not(windows))]
    let _ = std::fs::remove_file(paths.hub_socket());
    // (Goes only when nothing else is in it.)
    let _ = std::fs::remove_dir(paths.connect_dir());

    println!("Connect has been removed from this computer. Your threads stay here, as they are.");
    println!(
        "Octet still keeps running in the background here (`stay-on` was left as it is; switch it off with: \
         octet settings stay-on off)."
    );
    println!("To set Connect up here again: octet connect setup. Every device then has to join again.");
    Ok(())
}

// ───────────────────────── pairing, joining, leaving ─────────────────────────

/// The sentence for a command that only works where Connect runs.
fn only_where_it_runs(paths: &Paths, what: &str) -> anyhow::Error {
    if files::read_hub(paths).ok().flatten().is_some() {
        return anyhow!("Connect is not running on this computer. Start it with: octet connect start");
    }
    match files::read_joined(paths) {
        Ok(Some(joined)) => anyhow!(
            "{what} works on the computer Connect runs on. This computer only joined one (at {}).",
            joined.address
        ),
        _ => anyhow!("Connect is not set up on this computer. To start one here: octet connect setup"),
    }
}

/// Ask Connect on this computer; when there is none, say where the command
/// works instead.
async fn ask_here(paths: &Paths, question: &Question, what: &str) -> Result<Reply> {
    match admin::ask(paths, question).await {
        Err(err) if err.to_string() == admin::NOT_RUNNING => Err(only_where_it_runs(paths, what)),
        other => other,
    }
}

/// Whether a command about Connect itself is asked of the Connect on this
/// computer (over its own line), or, from a computer that only joined one,
/// of the Connect it joined.
fn asks_from_afar(paths: &Paths) -> bool {
    let hub_here = files::read_hub(paths).ok().flatten().is_some();
    !hub_here && files::read_joined(paths).ok().flatten().is_some()
}

/// Ask the Connect this computer joined, as the device it is there. A
/// device that may only look gets the hub's sentence as the error.
async fn ask_afar(paths: &Paths, what: Ask) -> Result<Answer> {
    let arrived = crate::reach::arrive(paths).await?;
    // A Connect of a version that does not keep the shared set says so at
    // once, instead of not understanding the question.
    let shared = matches!(what, Ask::Shared | Ask::SharedUse { .. } | Ask::SharedDrop { .. });
    if shared && !hub_keeps_shared(arrived.session.hub_capabilities()) {
        bail!(SHARED_UNKNOWN);
    }
    match tokio::time::timeout(Duration::from_secs(15), arrived.session.ask(what)).await {
        Ok(answer) => answer,
        Err(_) => bail!("Connect did not answer."),
    }
}

async fn pair(paths: &Paths, look: bool, no_qr: bool, no_wait: bool) -> Result<()> {
    let afar = asks_from_afar(paths);
    let (link, expires) = if afar {
        match ask_afar(paths, Ask::Pair { look }).await? {
            Answer::Pairing { link, expires } => (link, expires),
            _ => bail!("Connect gave an answer Octet did not expect."),
        }
    } else {
        let Reply::Pairing { link, expires } = ask_here(paths, &Question::Pair { look }, "Pairing").await?
        else {
            bail!("Connect on this computer gave an answer Octet did not expect.");
        };
        (link, expires)
    };
    println!("{link}");
    println!("\nOn the new device: octet connect join <this link>");
    if !no_qr {
        print_code(&link);
    }
    if look {
        println!("That device will only be able to look, not change anything.");
    }
    println!("{ONCE}");
    if afar {
        println!("{LET_IN_AFAR}");
        return Ok(());
    }
    // With approval on, at a terminal on the computer Connect runs on: it
    // stays, and asks whether to let the device in when it asks.
    let lets_in =
        matches!(admin::ask(paths, &Question::Status).await, Ok(Reply::Status(status)) if status.approval);
    if !lets_in {
        return Ok(());
    }
    let at_terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    if no_wait || !at_terminal {
        println!("{LET_IN_LATER}");
        return Ok(());
    }
    let known: BTreeSet<String> = asking_here(paths).await?.into_iter().map(|asking| asking.device).collect();
    println!("\nWhen the device has joined, it waits to be let in, and you are asked here. (Ctrl+C stops waiting here; it can still be let in with: octet connect devices)");
    crate::ctrl_c::heed();
    let mut say = |line: &str| println!("{line}");
    let mut answer = |question: &str| typed(question);
    if stay_for_asking(paths, expires, &known, &mut say, &mut answer).await?.is_none() {
        println!("The link ran out, and no device asked to come in.");
    }
    Ok(())
}

/// Said under a pairing link made from a computer that only joined Connect.
const LET_IN_AFAR: &str = "If your Connect lets new devices in only when asked, the new device then waits: \
                           let it in with `octet connect devices` on a device that may do everything, or at the \
                           server.";

/// Said under a pairing link on the computer Connect runs on, when nobody
/// waits here for the device to ask.
const LET_IN_LATER: &str =
    "The new device then waits to be let in. Let it in with: octet connect devices --let-in <name>";

/// The devices that wait to be let in, from Connect on this computer.
async fn asking_here(paths: &Paths) -> Result<Vec<Asking>> {
    match ask_here(paths, &Question::Asking, "Letting devices in").await? {
        Reply::Asking(list) => Ok(list),
        _ => bail!("Connect on this computer gave an answer Octet did not expect."),
    }
}

/// What a device that asks to come in is shown as, and the question.
fn asking_words(asking: &Asking) -> String {
    if asking.already_in {
        format!("{} wants to be let do everything. Its code: {}", asking.name, asking.code)
    } else {
        format!("{} wants to come in. Its code: {}", asking.name, asking.code)
    }
}

const LET_IT_IN: &str = "Let it in? [y/N] ";

/// `y` (or `yes`) lets in; anything else refuses.
fn says_yes(answer: &str) -> bool {
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

/// At the terminal of the computer Connect runs on, while a pairing link
/// can be used: the first device that asks to come in (and was not waiting
/// already, `known`) is shown with its code, `answer` is asked whether to
/// let it in, and it is let in or refused. `Some(true)` when it was let
/// in, `Some(false)` refused, `None` when nobody asked before `until`.
async fn stay_for_asking(
    paths: &Paths,
    until: DateTime<Utc>,
    known: &BTreeSet<String>,
    say: &mut dyn FnMut(&str),
    answer: &mut dyn FnMut(&str) -> Result<String>,
) -> Result<Option<bool>> {
    let asking = loop {
        if let Some(asking) =
            asking_here(paths).await?.into_iter().find(|asking| !known.contains(&asking.device))
        {
            break asking;
        }
        if Utc::now() >= until {
            return Ok(None);
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    let yes = ask_about(&asking, say, answer)?;
    let question = if yes {
        Question::LetIn { device: asking.device.clone() }
    } else {
        Question::Refuse { device: asking.device.clone() }
    };
    ask_here(paths, &question, "Letting devices in").await?;
    if yes {
        say(&format!("{} is in.", asking.name));
    } else {
        say(&format!("{} was not let in.", asking.name));
    }
    Ok(Some(yes))
}

/// Show the device that asks to come in, with its code, and ask whether to
/// let it in.
fn ask_about(
    asking: &Asking,
    say: &mut dyn FnMut(&str),
    answer: &mut dyn FnMut(&str) -> Result<String>,
) -> Result<bool> {
    say(&asking_words(asking));
    Ok(says_yes(&answer(LET_IT_IN)?))
}

/// `octet connect approval on|off`, on the computer Connect runs on.
async fn approval(paths: &Paths, on: bool) -> Result<()> {
    ask_here(paths, &Question::SetApproval { on }, "Switching approval").await?;
    if on {
        println!(
            "New devices now have to be let in after their pairing link: from a device that may do everything \
             (octet connect devices), or here, where octet connect pair waits for them."
        );
    } else {
        println!("New devices are now in as soon as they use their pairing link.");
    }
    Ok(())
}

/// Whether an address Connect is given faces the whole internet, as far as
/// Octet can tell (and then new devices always have to be let in). Not:
/// this computer (`127.0.0.1`, `localhost`, `::1`), and Tailscale's own
/// names (ending in `.ts.net`, which only the person's tailnet reaches).
/// Every other address is: Octet cannot know who can reach it (a reverse
/// proxy, a port opened on the router). `None`: not public; `Some(host)`:
/// public, with the host to name.
fn public_host(address: &str) -> Option<String> {
    let host = match Address::parse(address) {
        Ok(address) => address.host,
        // (Never an address Octet set: one it cannot read counts as public.)
        Err(_) => return Some(address.to_string()),
    };
    let lower = host.to_ascii_lowercase();
    let bare = lower.strip_suffix('.').unwrap_or(&lower);
    let here = matches!(bare, "127.0.0.1" | "localhost" | "::1");
    let tailnet = bare.ends_with(".ts.net");
    (!here && !tailnet).then_some(host)
}

/// Give Connect an address given by hand, public or not by
/// [`public_host`]. The host when it is public.
async fn by_hand_address(paths: &Paths, address: &str) -> Result<Option<String>> {
    let host = public_host(address);
    let question =
        Question::SetAddress { address: address.to_string(), tailscale: None, public: Some(host.is_some()) };
    admin::ask(paths, &question).await?;
    Ok(host)
}

/// Said by setup under the approval line when it marked an address public
/// because Octet cannot tell who reaches it.
fn treated_as_public(host: &str) -> String {
    format!(
        "Octet cannot tell who can reach {host}, so it treats it as public. An address through Tailscale, or \
         on this computer, would not be."
    )
}

/// Whether new devices have to be let in, in one line.
fn approval_line(hub: &HubFile) -> String {
    if hub.public {
        "Its address is public, so new devices always have to be let in.".to_string()
    } else if hub.approval {
        "New devices have to be let in after their pairing link.".to_string()
    } else {
        "New devices are in as soon as they use their pairing link.".to_string()
    }
}

/// The tries Connect refused, in one line; none when there were none.
fn tries_line(tries: &Tries) -> Option<String> {
    if tries.day == 0 {
        return None;
    }
    let last = match (tries.last, tries.from.as_deref()) {
        (Some(at), Some(from)) => format!(" (the last one {} from {from})", clock(at)),
        (Some(at), None) => format!(" (the last one {})", clock(at)),
        _ => String::new(),
    };
    Some(format!("Refused tries in the last day: {}{last}", tries.day))
}

/// A time of today as `14:02`, of another day with the day before it.
pub(crate) fn clock(at: DateTime<Utc>) -> String {
    let local = at.with_timezone(&chrono::Local);
    if local.date_naive() == chrono::Local::now().date_naive() {
        local.format("%H:%M").to_string()
    } else {
        local.format("%b %-d, %H:%M").to_string()
    }
}

/// The line above the code.
const POINT_AT_IT: &str = "Or point Octet on your phone at this code:";

/// A pairing link as a QR code, under the line that says what it is for:
/// only when what is printed goes to a terminal that takes colours (a pipe
/// or a file gets exactly what it got before there was a code), and only
/// as wide as the window is; a window too narrow gets a sentence instead.
fn print_code(link: &str) {
    print_code_as(link, POINT_AT_IT);
}

/// [`print_code`] for any address, under the line `above`.
pub(crate) fn print_code_as(link: &str, above: &str) {
    if !std::io::stdout().is_terminal()
        || std::env::var("TERM").is_ok_and(|term| term == "dumb")
        || !takes_colours()
    {
        return;
    }
    let Ok(squares) = octet_connect::qr::squares(link) else { return };
    let width = octet_connect::qr::terminal_width(&squares);
    println!("{above}");
    if crossterm::terminal::size().is_ok_and(|(columns, _)| usize::from(columns) < width) {
        println!(
            "(This window is too narrow for the code: it needs {width} columns. Make it wider, then run: octet connect pair)"
        );
        return;
    }
    let mut out = std::io::stdout().lock();
    for line in octet_connect::qr::terminal(&squares) {
        let _ = writeln!(out, "{line}");
    }
    let _ = out.flush();
}

/// Whether this terminal draws colours. (On Windows that is switched on
/// for the console first; a console that cannot gets no code.)
fn takes_colours() -> bool {
    #[cfg(windows)]
    {
        crossterm::ansi_support::supports_ansi()
    }
    #[cfg(not(windows))]
    {
        true
    }
}

async fn join(paths: &Paths, link: &str, name: Option<String>, window_only: bool) -> Result<()> {
    let machine = !window_only;
    // (Joining itself is the same code the app uses.)
    let joined_as = membership::join(paths, link, name, machine).await?;
    if let Some(code) = &joined_as.waiting {
        println!(
            "Waiting to be let in. On a device that is already in, or at the server, check that it shows this \
             code: {code}"
        );
        crate::ctrl_c::heed();
        wait_to_be_let_in(paths).await?;
        println!("{} is in.", joined_as.name);
    } else {
        println!("This computer joined {} as {}.", joined_as.hub_name, joined_as.name);
    }
    if joined_as.rights == Rights::Look {
        println!("It may only look at your other computers, not change anything there.");
    }
    if machine {
        println!(
            "Its threads can now be reached from your other devices. If Octet is running here, it connects \
             within a few seconds; otherwise it connects the next time Octet starts."
        );
    } else {
        println!("It can reach your other computers. It cannot be reached itself.");
    }
    println!("See how it is going with: octet connect status");
    Ok(())
}

/// After a join that has to wait: until this computer is let in. Refused
/// (or not let in in time), what it kept of that Connect is forgotten and
/// the hub's sentence is the error. Ctrl+C leaves it waiting: its link goes
/// on by itself.
async fn wait_to_be_let_in(paths: &Paths) -> Result<()> {
    let joined =
        files::read_joined(paths)?.ok_or_else(|| anyhow!("This computer has not joined a Connect."))?;
    let key = stored_key(paths, membership::DEVICE)?.ok_or_else(|| {
        anyhow!("This computer's key for Connect is missing. Leave and join again: octet connect leave")
    })?;
    let session = Session::start(SessionOptions::new(&joined, key, Kind::Window))?;
    let mut state = session.state();
    loop {
        let now = state.borrow_and_update().clone();
        match now {
            State::Up { .. } => return Ok(()),
            // Never let in: what it joined is of no use any more.
            State::Stopped { why } => {
                forget_here(paths);
                bail!(why);
            }
            State::Connecting | State::Waiting { .. } | State::Down { .. } => {}
        }
        if state.changed().await.is_err() {
            bail!("The connection to Connect was lost.");
        }
    }
}

async fn leave(paths: &Paths) -> Result<()> {
    // (Leaving itself is the same code the app uses.)
    let Some(left) = membership::leave(paths).await? else {
        println!("This computer has not joined a Connect.");
        return Ok(());
    };
    // (What the link had agreed on with that Connect means nothing to another.)
    let _ = std::fs::remove_file(paths.connect_shared_file());
    println!("This computer left its Connect. Your threads stay here, as they are.");
    if !left.forgotten {
        println!(
            "Connect could not be told just now, so it still lists this computer as {}. Remove it there with: \
             octet connect devices --remove \"{}\"",
            left.joined.name, left.joined.name
        );
    }
    Ok(())
}

// ───────────────────────── status and devices ─────────────────────────

async fn status(paths: &Paths) -> Result<()> {
    let hub = files::read_hub(paths)?;
    let joined = files::read_joined(paths)?;
    if hub.is_none() && joined.is_none() {
        println!("Connect is not set up on this computer, and this computer has not joined one.");
        println!("To start one here: octet connect setup");
        println!("To join one: octet connect join <link>");
        return Ok(());
    }
    if let Some(hub) = &hub {
        match admin::ask(paths, &Question::Status).await {
            Ok(Reply::Status(status)) => {
                println!("Connect is running on this computer as {} (port {}).", status.name, status.port);
                match &status.address {
                    Some(address) => println!("  Your other devices reach it at {address}."),
                    None => println!(
                        "  It has no address for your other devices yet. Give it one with: octet connect setup \
                         --address wss://…"
                    ),
                }
                if let Some(published) = &status.published {
                    println!("  {}", crate::publish::tunnel_state_line(published));
                }
                let devices = match status.devices {
                    1 => "1 device may come in".to_string(),
                    n => format!("{n} devices may come in"),
                };
                if status.connected.is_empty() {
                    println!("  {devices}. None is connected right now.");
                } else {
                    let connected: Vec<String> = status
                        .connected
                        .iter()
                        .map(|conn| format!("{} ({})", conn.name, kind_word(conn.kind)))
                        .collect();
                    println!("  {devices}. Connected now: {}.", connected.join(", "));
                }
                // (A Connect from before it kept copies says nothing here.)
                if let Some(size) = status.mirror {
                    println!("  {}", copies_line(size.machines, size.threads, size.bytes));
                }
                // (Nor does one from before it held what the computers share.)
                if let Some(count) = status.shared {
                    println!("  {}", shared_count_line(count.items, count.kept));
                }
                println!(
                    "  {}",
                    approval_line(&HubFile {
                        approval: status.approval,
                        public: status.public,
                        ..hub.clone()
                    })
                );
                match status.waiting {
                    0 => {}
                    1 => println!("  1 device waits to be let in: octet connect devices"),
                    n => println!("  {n} devices wait to be let in: octet connect devices"),
                }
                if let Some(line) = status.tries.as_ref().and_then(tries_line) {
                    println!("  {line}");
                }
                if let Some(record) = octet_connect::app::held(paths) {
                    println!("  {}.", crate::phone_app::kept_line(&record));
                }
            }
            _ => {
                println!(
                    "Connect is set up on this computer as {} (port {}) but is not running.",
                    hub.name, hub.port
                );
                if let Ok(Some(published)) = files::read_cloudflare(paths) {
                    println!(
                        "  It is published through Cloudflare as {}; the tunnel runs while Connect does.",
                        published.name
                    );
                }
                println!("  Start it with: octet connect start");
            }
        }
    }
    if let Some(joined) = &joined {
        let own = hub.as_ref().is_some_and(|hub| hub.public_key == joined.hub_key);
        let role = if joined.machine {
            "its threads can be reached from your other devices"
        } else {
            "it reaches your other computers and cannot be reached itself"
        };
        if own {
            println!("This computer is part of it as {}: {role}.", joined.name);
        } else {
            println!(
                "This computer is joined to the Connect at {} as {}: {role}.",
                joined.address, joined.name
            );
        }
        if joined.machine {
            println!("  {}", link_line(paths, joined));
            if let Some(line) = sharing_line(paths, joined) {
                println!("  {line}");
            }
            if let Some(line) = secrets_line(paths, joined) {
                println!("  {line}");
            }
        }
    }
    Ok(())
}

/// How many things Connect holds for all the computers, in one line.
fn shared_count_line(items: usize, kept: usize) -> String {
    let items = match items {
        0 => "none yet".to_string(),
        1 => "1 item".to_string(),
        n => format!("{n} items"),
    };
    match kept {
        0 => format!("Shared settings: {items}."),
        1 => format!("Shared settings: {items}, 1 pair to pick (octet connect shared)."),
        n => format!("Shared settings: {items}, {n} pairs to pick (octet connect shared)."),
    }
}

/// What this computer's link says about the shared settings, when it runs
/// and has said anything.
fn sharing_line(paths: &Paths, joined: &Joined) -> Option<String> {
    let status = link::read_status(paths).filter(|status| status.device == joined.device)?;
    if status.state == "stopped" || !proc::is_alive(status.pid) {
        return None;
    }
    Some(sharing_words(&status.shared?))
}

/// What this computer's link says about the key for sharing secrets.
fn secrets_line(paths: &Paths, joined: &Joined) -> Option<String> {
    let status = link::read_status(paths).filter(|status| status.device == joined.device)?;
    if status.state == "stopped" || !proc::is_alive(status.pid) {
        return None;
    }
    Some(secrets_words(&status.shared?))
}

fn secrets_words(shared: &link::SharedStatus) -> String {
    match (shared.state.as_str(), shared.secrets.as_deref()) {
        ("off", _) => "Secrets for sharing: this computer does not take part.".to_string(),
        (_, Some(link::HAS_KEY)) => "Secrets for sharing: this computer has the key.".to_string(),
        (_, Some(_)) => {
            "Secrets for sharing: this computer is waiting for the key from another of your machines."
                .to_string()
        }
        (_, None) => {
            "Secrets for sharing: this computer does not take part yet: your Connect does not pass the \
                      key on. Update Octet where Connect runs."
                .to_string()
        }
    }
}

fn sharing_words(shared: &link::SharedStatus) -> String {
    let why = shared.why.clone().unwrap_or_default();
    match shared.state.as_str() {
        "in_step" => "Shared settings: in step with your other computers.".to_string(),
        // (The two reasons that are this computer's own switch.)
        "off" if why.starts_with("This computer lets") || why.starts_with("This computer is closed") => {
            format!(
                "Shared settings: this computer does not take part. {why} It takes part when it is set to \
                 everything: octet settings connect everything"
            )
        }
        "off" => format!("Shared settings: this computer does not take part. {why}"),
        _ if why.is_empty() => "Shared settings: catching up.".to_string(),
        _ => format!("Shared settings: catching up. {why}"),
    }
}

// ───────────────────────── what the computers have in common ─────────────────────────

/// What `connect shared` says at once when the Connect this computer
/// joined is of a version that does not keep the shared set.
pub const SHARED_UNKNOWN: &str = "Your Connect does not keep what your computers have in common yet. \
                                  Update Octet on the computer Connect runs on, then try again.";

/// The same when Connect runs on this computer, as an older Octet that is
/// still running.
pub const SHARED_UNKNOWN_HERE: &str =
    "Connect on this computer still runs an older Octet, which does not keep \
                                       what your computers have in common. Start it again: octet connect \
                                       stop, then octet connect start";

/// Whether a Connect said in its welcome that it keeps the shared set.
/// `None`: it has not said (the connection is not up).
fn hub_keeps_shared(capabilities: Option<Vec<String>>) -> bool {
    capabilities.is_some_and(|names| names.iter().any(|name| name == octet_connect::wire::SHARED))
}

/// Ask Connect on this computer about the shared set: one of an older
/// version does not understand the question, and that is said plainly.
async fn ask_here_shared(paths: &Paths, question: &Question) -> Result<Reply> {
    match ask_here(paths, question, "The shared settings").await {
        Err(err) if err.to_string() == "Connect did not understand that question." => {
            bail!(SHARED_UNKNOWN_HERE)
        }
        other => other,
    }
}

async fn shared_overview(paths: &Paths, afar: bool) -> Result<SharedOverview> {
    if afar {
        match ask_afar(paths, Ask::Shared).await? {
            Answer::Shared(overview) => Ok(overview),
            _ => bail!("Connect gave an answer Octet did not expect."),
        }
    } else {
        match ask_here_shared(paths, &Question::Shared).await? {
            Reply::Shared(overview) => Ok(overview),
            _ => bail!("Connect on this computer gave an answer Octet did not expect."),
        }
    }
}

/// API-key accounts by id, as this computer's engine names them.
type Labels = BTreeMap<String, String>;

/// The labels of the API-key accounts among `kinds`. Connect itself cannot
/// know them (the accounts travel sealed); this computer's engine knows
/// those it has. Asked only when an account is to be named; nothing when
/// the engine cannot be asked.
async fn account_labels<'a>(paths: &Paths, mut kinds: impl Iterator<Item = &'a str>) -> Labels {
    if !kinds.any(|kind| kind == octet_core::shared::ACCOUNT) {
        return Labels::new();
    }
    let asked = async {
        let (client, _) = octet_engine::client::connect(paths).await.ok()?;
        client.accounts().await.ok()
    };
    match tokio::time::timeout(Duration::from_secs(10), asked).await {
        Ok(Some(accounts)) => accounts
            .into_iter()
            .filter(|account| !account.label.trim().is_empty())
            .map(|account| (account.id, account.label))
            .collect(),
        _ => Labels::new(),
    }
}

async fn shared(paths: &Paths, use_kept: Option<usize>, drop: Option<usize>) -> Result<()> {
    let afar = asks_from_afar(paths);
    let overview = shared_overview(paths, afar).await?;
    // What this computer's own link has to say about single items.
    let own = files::read_joined(paths)?
        .and_then(|joined| link::read_status(paths).filter(|status| status.device == joined.device))
        .and_then(|status| status.shared);
    let notes = own.iter().flat_map(|own| own.unfit.iter().chain(&own.failed).chain(&own.refused));
    let kinds = overview
        .heads
        .iter()
        .map(|head| head.kind.as_str())
        .chain(overview.kept.iter().map(|kept| kept.kind.as_str()))
        .chain(notes.map(|note| note.kind.as_str()));
    let labels = account_labels(paths, kinds).await;
    if let Some(number) = use_kept.or(drop) {
        let Some(kept) = number.checked_sub(1).and_then(|at| overview.kept.get(at)) else {
            bail!("There is no kept version number {number}. See them with: octet connect shared");
        };
        let id = kept.id.clone();
        let using = use_kept.is_some();
        if afar {
            let what = if using { Ask::SharedUse { id } } else { Ask::SharedDrop { id } };
            ask_afar(paths, what).await?;
        } else {
            let question = if using { Question::SharedUse { id } } else { Question::SharedDrop { id } };
            ask_here_shared(paths, &question).await?;
        }
        let what = thing(&kept.kind, &kept.name, &labels);
        if using {
            println!(
                "{} as it was on {} is in use now, on all your computers that are on (the others get it \
                 when they connect).",
                capital(&what),
                kept.by
            );
        } else {
            println!("The kept version of {what} from {} was thrown away.", kept.by);
        }
        return Ok(());
    }
    for line in shared_lines(&overview, &labels) {
        println!("{line}");
    }
    if let Some(own) = own {
        let notes = local_lines(&own, &labels);
        if !notes.is_empty() {
            println!("\nOn this computer:");
            for line in notes {
                println!("  {line}");
            }
        }
    }
    Ok(())
}

/// What machines tell each other about their subscriptions: listed, never
/// shared, so neither counted nor named among the things in common.
const SIGNED_IN: &str = octet_core::shared::SIGNED_IN;

/// An item the way a person says it: the skill "review". No id and no
/// name only Octet uses is ever shown: an API-key account is named by its
/// label when this computer knows it, a switch by the word the command
/// line has for it.
fn thing(kind: &str, name: &str, labels: &Labels) -> String {
    match kind {
        "profile" => format!("the Model Profile \"{name}\""),
        "setting" => setting_words(name),
        "rules" => "the working rules".to_string(),
        "skill" | "agent" | "command" => format!("the {kind} \"{name}\""),
        "account" => match labels.get(name) {
            Some(label) => format!("the API-key account \"{label}\""),
            None => "an API-key account".to_string(),
        },
        "tool_server" => format!("the tool server \"{name}\""),
        "github_account" => "a GitHub account".to_string(),
        SIGNED_IN => "what a computer says it is signed in to".to_string(),
        other => format!("something of the kind \"{}\"", other.replace('_', " ")),
    }
}

/// A shared setting, by the word `octet settings` has for it.
fn setting_words(name: &str) -> String {
    match name {
        "failover" => "the switch \"failover\"".to_string(),
        "failover_return_to_primary" => "Return to primary model after limit reset".to_string(),
        "notifications" => "the switch \"notifications\"".to_string(),
        "alert_prefs" => "your alert preferences".to_string(),
        "keep_awake" => "the switch \"keep-awake\"".to_string(),
        "keep_awake_on_ac_only" => "the switch \"keep-awake-on-ac-only\"".to_string(),
        "sub_agents" => "the switch \"sub-agents\"".to_string(),
        "house_rules" => "the switch \"house-rules\"".to_string(),
        "agent_models" => "the models your agents run on".to_string(),
        "router_tiers" => "your sub-agent model tiers".to_string(),
        "disabled_skills" => "which skills are switched off".to_string(),
        "disabled_mcp_servers" => "which tool servers are switched off".to_string(),
        "voice_words" => "your own words for dictation".to_string(),
        "voice_language" => "your fixed dictation language".to_string(),
        "voice_languages" => "the languages you speak".to_string(),
        "voice_cleanup" => "whether dictated grammar and spelling are cleaned up".to_string(),
        "guard" => "the switch \"guard\"".to_string(),
        "wait_for_reset" => "the switch \"wait-for-reset\"".to_string(),
        "longest_wait" => "how long Octet waits for a limit to reset".to_string(),
        "written_names" => "the switch \"written-names\"".to_string(),
        "claude_keeps_memory" => "the switch \"claude-keeps-memory\"".to_string(),
        "codex_shared" => "the switch \"codex-shared\"".to_string(),
        "provider_updates" => "the switch \"provider-updates\"".to_string(),
        "auto_update_providers" => "Update AI programs automatically after 24 hours".to_string(),
        "auto_update" => "the switch \"auto-update\"".to_string(),
        "removed_builtins" => "which built-in agents, skills and commands are hidden".to_string(),
        "auto_compact_percent" => "the auto-compact threshold".to_string(),
        "auto_compact_by_provider" => "per-program auto-compact overrides".to_string(),
        "finish_sound" => "the finish chime setting".to_string(),
        "enter_steers" => "the \"Enter steers\" setting".to_string(),
        "shortcuts" => "your keyboard shortcuts".to_string(),
        "diff_layout" => "the diff layout setting".to_string(),
        "list_arrange" => "the thread list ordering".to_string(),
        "show_archived" => "whether archived threads are shown".to_string(),
        "search_archived" => "whether search includes archived threads".to_string(),
        "fast_steer" => "Fast steer interrupts running tools".to_string(),
        "github_owner_rules" => "your GitHub owner account rules".to_string(),
        "side_question_target" => "your default model for side questions".to_string(),
        "favorite_models" => "your favorite models".to_string(),
        "resize_images" => "whether large pasted images are resized".to_string(),
        "tool_search_api" => "whether API-key accounts load tools on demand".to_string(),
        "claude_tool_search" => "whether Claude Code always defers MCP tools".to_string(),
        "mcp_tool_gateway" => "whether other AI programs use the on-demand tool gateway".to_string(),
        _ => "a setting this Octet does not know yet".to_string(),
    }
}

/// Whether an item's name is only Octet's (an id, an inner name) and is
/// never shown as it is.
fn name_unshown(kind: &str) -> bool {
    matches!(kind, "account" | "setting" | "github_account" | SIGNED_IN)
}

/// The engine's sentence about an item, with the item's name as it is
/// shown: an id in it becomes the account's label (or goes).
fn plain_why(kind: &str, name: &str, why: &str, labels: &Labels) -> String {
    if !name_unshown(kind) || name.is_empty() {
        return why.to_string();
    }
    let quoted = format!("`{name}`");
    match labels.get(name).filter(|_| kind == "account") {
        Some(label) => why.replace(&quoted, &format!("\"{label}\"")),
        None => why.replace(&format!(" {quoted}"), "").replace(&quoted, ""),
    }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

/// How many of a kind: "3 skills".
fn counted(kind: &str, count: usize) -> String {
    let (one, many) = match kind {
        "profile" => ("Model Profile".to_string(), "Model Profiles".to_string()),
        "rules" => return "the working rules".to_string(),
        "skill" | "agent" | "command" | "setting" => (kind.to_string(), format!("{kind}s")),
        "account" => ("API-key account".to_string(), "API-key accounts".to_string()),
        "tool_server" => ("tool server".to_string(), "tool servers".to_string()),
        "github_account" => ("GitHub account".to_string(), "GitHub accounts".to_string()),
        other => {
            let plain = other.replace('_', " ");
            return format!("{count} of the kind \"{plain}\"");
        }
    };
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

/// What `octet connect shared` prints about the set: how many of what,
/// what changed last, and the kept versions, numbered.
/// What machines say about their subscriptions is not one of the things
/// in common: it gets a line of its own, only when there is any.
fn shared_lines(overview: &SharedOverview, labels: &Labels) -> Vec<String> {
    let in_common: Vec<&SharedHead> = overview.heads.iter().filter(|head| head.kind != SIGNED_IN).collect();
    let there: Vec<&SharedHead> = in_common.iter().copied().filter(|head| !head.deleted).collect();
    let signed_in = overview.heads.iter().any(|head| head.kind == SIGNED_IN && !head.deleted);
    let mut lines = Vec::new();
    if there.is_empty() {
        lines.push(
            "Your computers have nothing in common yet. What you set up on one of them (Model Profiles, \
             settings, working rules, skills, agents, commands) is on the others within seconds."
                .to_string(),
        );
    } else {
        let mut kinds: Vec<(&str, usize)> = Vec::new();
        for kind in [
            "profile",
            "setting",
            "rules",
            "skill",
            "agent",
            "command",
            "account",
            "tool_server",
            "github_account",
        ] {
            let count = there.iter().filter(|head| head.kind == kind).count();
            if count > 0 {
                kinds.push((kind, count));
            }
        }
        let mut others: Vec<&str> = there.iter().map(|head| head.kind.as_str()).collect();
        others.sort();
        others.dedup();
        for kind in others {
            if !kinds.iter().any(|(known, _)| *known == kind) {
                kinds.push((kind, there.iter().filter(|head| head.kind == kind).count()));
            }
        }
        let each: Vec<String> = kinds.iter().map(|(kind, count)| counted(kind, *count)).collect();
        let total = match there.len() {
            1 => "1 thing".to_string(),
            n => format!("{n} things"),
        };
        lines.push(format!("Your computers have {total} in common: {}.", each.join(", ")));
    }
    if let Some(last) = in_common.iter().max_by_key(|head| head.at) {
        let what = thing(&last.kind, &last.name, labels);
        let by = if last.by.is_empty() { "Connect" } else { last.by.as_str() };
        lines.push(match last.deleted {
            true => format!("Changed last: {what} was removed on {by}, {}.", ago(last.at)),
            false => format!("Changed last: {what}, on {by}, {}.", ago(last.at)),
        });
    }
    if signed_in {
        lines.push(
            "Each computer also says which subscriptions it is signed in to (never the sign-in itself)."
                .to_string(),
        );
    }
    if overview.kept.is_empty() {
        return lines;
    }
    lines.push(String::new());
    lines.push(
        "Kept versions (the same thing was changed on two computers; one is in use, the other is kept here \
         until you pick):"
            .to_string(),
    );
    for (at, kept) in overview.kept.iter().enumerate() {
        lines.push(format!("  {}. {}", at + 1, kept_words(kept, labels)));
    }
    lines.push(String::new());
    lines.push("Use one instead of what is in use: octet connect shared --use <number>".to_string());
    lines.push("Throw one away:                    octet connect shared --drop <number>".to_string());
    lines
}

fn kept_words(kept: &SharedKept, labels: &Labels) -> String {
    let what = thing(&kept.kind, &kept.name, labels);
    // (Connect says whether it lost because its computer was new to the
    // others; one from before it said so is worded as a later change.)
    let instead = match (kept.newcomer == Some(true), kept.lost_to_deletion) {
        (true, true) => format!(
            "{} met your other computers for the first time; it had been removed on {} before.",
            kept.by, kept.lost_to
        ),
        (true, false) => format!(
            "{} met your other computers for the first time; the version from {} was there first and is in \
             use.",
            kept.by, kept.lost_to
        ),
        (false, true) => format!("It was removed on {}.", kept.lost_to),
        (false, false) => format!("In use instead: the version from {}.", kept.lost_to),
    };
    format!("{what} as it was on {}, {}. {instead}", kept.by, ago(kept.at))
}

/// What this computer's link says about single items, a line each.
fn local_lines(own: &link::SharedStatus, labels: &Labels) -> Vec<String> {
    let line = |note: &link::SharedNote, how: &str| {
        let what = capital(&thing(&note.kind, &note.name, labels));
        format!("{what} {how}: {}", plain_why(&note.kind, &note.name, &note.why, labels))
    };
    let mut lines = Vec::new();
    for note in &own.unfit {
        lines.push(line(note, "stays on this computer only"));
    }
    for note in &own.failed {
        lines.push(line(note, "from your other computers could not be taken in here"));
    }
    for note in &own.refused {
        lines.push(line(note, "as it is here was not taken by Connect"));
    }
    lines
}

/// How much Connect keeps of the computers' conversations, in one line.
fn copies_line(machines: usize, threads: usize, bytes: u64) -> String {
    if threads == 0 {
        return "Copies of conversations: none yet.".to_string();
    }
    let count = |n: usize, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    format!(
        "Copies of conversations: {}, {}, {}",
        count(machines, "machine"),
        count(threads, "thread"),
        size_words(bytes)
    )
}

/// A number of bytes the way a person says it.
fn size_words(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;
    let rounded = |unit: u64, name: &str| {
        let tenths = (bytes * 10 + unit / 2) / unit;
        if tenths < 100 && !tenths.is_multiple_of(10) {
            format!("{}.{} {name}", tenths / 10, tenths % 10)
        } else {
            format!("{} {name}", (bytes + unit / 2) / unit)
        }
    };
    match bytes {
        0..KB => "less than 1 KB".to_string(),
        KB..MB => format!("{} KB", (bytes + KB / 2) / KB),
        MB..GB => rounded(MB, "MB"),
        _ => rounded(GB, "GB"),
    }
}

fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Machine => "runs threads",
        Kind::Window => "a window",
    }
}

/// What this computer's link to Connect is doing, in one sentence.
fn link_line(paths: &Paths, joined: &Joined) -> String {
    let not_running = "Its link to Connect is not running. It starts by itself when Octet runs here.";
    let Some(status) = link::read_status(paths).filter(|status| status.device == joined.device) else {
        return not_running.to_string();
    };
    let why = status.why.clone().unwrap_or_default();
    if status.state == "stopped" {
        return format!("Its link to Connect has stopped: {why}");
    }
    if !proc::is_alive(status.pid) {
        return not_running.to_string();
    }
    match status.state.as_str() {
        "up" => "Its link to Connect is up.".to_string(),
        "waiting" => format!("Waiting to be let in (code {}).", status.code.as_deref().unwrap_or("?")),
        "down" => format!("Its link to Connect is down: {why} Octet keeps trying."),
        _ => "Its link to Connect is connecting.".to_string(),
    }
}

/// The computers of the Connect this computer has joined: what each is
/// called, whether it is on, its Octet, and which one this is.
pub async fn machines(paths: &Paths) -> Result<()> {
    let arrived = crate::reach::arrive(paths).await?;
    for line in machine_lines(&arrived.machines, &arrived.you.device) {
        println!("{line}");
    }
    if arrived.machines.iter().all(|machine| machine.id != arrived.you.device) {
        println!(
            "This computer ({}) is not in the list: it reaches the others and cannot be reached itself.",
            arrived.you.name
        );
    }
    if arrived.machines.iter().any(|machine| machine.id != arrived.you.device) {
        println!("\nWork with another one from here with: octet --on <name> …   (for example: octet --on <name> threads)");
    }
    Ok(())
}

/// One line per machine: its name, on, off or closed to other devices, the
/// version of Octet there, a mark for this computer, and, for one that
/// cannot answer itself, whether its conversations can be read from
/// Connect's copy.
fn machine_lines(machines: &[octet_connect::Machine], here: &str) -> Vec<String> {
    if machines.is_empty() {
        return vec!["No computer in your Connect runs threads yet.".to_string()];
    }
    let wide = machines.iter().map(|machine| machine.name.chars().count()).max().unwrap_or(0);
    machines
        .iter()
        .map(|machine| {
            let state = match (machine.online, machine.last_seen) {
                (true, _) if machine.closed => "closed".to_string(),
                (true, _) => "on".to_string(),
                (false, Some(when)) => format!("off (last seen {})", ago(when)),
                (false, None) => "off".to_string(),
            };
            let version = match machine.version.as_str() {
                "" => "Octet version not known yet".to_string(),
                version => format!("Octet {version}"),
            };
            let this = if machine.id == here { "   (this computer)" } else { "" };
            // (One that is on and open answers itself.)
            let copy = match (machine.online && !machine.closed, machine.copy, machine.closed) {
                (true, _, _) => "",
                (false, true, true) => {
                    "   closed to other devices: its conversations can be read from Connect's copy"
                }
                (false, true, false) => "   its conversations can be read from Connect's copy",
                (false, false, true) => "   closed to other devices: nothing of it can be read",
                (false, false, false) => "   Connect keeps no copy of its conversations",
            };
            format!("{:<wide$}  {state:<24} {version}{this}{copy}", machine.name).trim_end().to_string()
        })
        .collect()
}

/// One line per device that may come in, those that wait to be let in
/// first. The computer Connect itself runs on is marked (`afar`: asked from
/// a computer that only joined it); that one cannot be removed.
fn device_lines(devices: &[Device], afar: bool) -> Vec<String> {
    let outside = |device: &&Device| device.waiting.as_ref().is_some_and(|waiting| !waiting.already_in);
    let waiting = devices.iter().filter(outside).map(|device| {
        let wait = device.waiting.as_ref().map(|waiting| (waiting.code.as_str(), ago(waiting.since)));
        let (code, asked) = wait.unwrap_or_default();
        format!(
            "{:<28} {:<13} waiting to be let in, code {code}, asked {asked}",
            device.name,
            if device.machine { "runs threads" } else { "window only" },
        )
    });
    let lines: Vec<String> = waiting.collect();
    lines
        .into_iter()
        .chain(devices.iter().filter(|device| !outside(device)).map(|device| {
            let seen = match (device.online, device.last_seen) {
                (true, _) => "connected now".to_string(),
                (false, Some(when)) => format!("last seen {}", ago(when)),
                (false, None) => "never connected".to_string(),
            };
            let runs = match (device.hub, afar) {
                (false, _) => "",
                (true, false) => "   (Connect runs here)",
                (true, true) => "   (Connect runs there)",
            };
            let more = match &device.waiting {
                Some(waiting) => {
                    format!("   asks to do anything, code {}, asked {}", waiting.code, ago(waiting.since))
                }
                None => String::new(),
            };
            format!(
                "{:<28} {:<13} {:<16} {seen}{runs}{more}",
                device.name,
                if device.machine { "runs threads" } else { "window only" },
                match device.rights {
                    Rights::Everything => "may do anything",
                    Rights::Look => "may only look",
                },
            )
        }))
        .collect()
}

/// The device a name or id given to `--remove` means, as the hub finds it
/// (by id, else by name in any case).
fn named_device<'a>(devices: &'a [Device], wanted: &str) -> Option<&'a Device> {
    let wanted = wanted.trim();
    devices
        .iter()
        .find(|device| device.id == wanted)
        .or_else(|| devices.iter().find(|device| device.name.to_lowercase() == wanted.to_lowercase()))
}

/// What is said after a device was removed. Only a computer that runs
/// threads and may do everything is given the key for sharing secrets, so
/// only for one of those is there anything left to seal again. (`None`:
/// what it was is not known; the sentence is said, to be safe.)
fn removed_lines(name: &str, removed: Option<&Device>) -> Vec<String> {
    let mut lines =
        vec![format!("Removed {name}. It is cut off now, and needs a new pairing link to come back.")];
    if removed.is_none_or(|device| device.machine && device.rights == Rights::Everything) {
        lines.push(
            "API keys and tool servers it was given stay readable to it; to seal them with a key it does not \
             have from now on: octet connect new-key"
                .to_string(),
        );
    }
    lines
}

/// The devices that may come in, from Connect here or from the one this
/// computer joined.
async fn device_list(paths: &Paths, afar: bool) -> Result<Vec<Device>> {
    Ok(if afar {
        match ask_afar(paths, Ask::Devices).await? {
            Answer::Devices(devices) => devices,
            _ => bail!("Connect gave an answer Octet did not expect."),
        }
    } else {
        match ask_here(paths, &Question::Devices, "The list of devices").await? {
            Reply::Devices(devices) => devices,
            _ => bail!("Connect on this computer gave an answer Octet did not expect."),
        }
    })
}

async fn devices(
    paths: &Paths,
    remove: Option<String>,
    let_in: Option<String>,
    refuse: Option<String>,
) -> Result<()> {
    let afar = asks_from_afar(paths);
    if let Some((wanted, yes)) = let_in.map(|wanted| (wanted, true)).or(refuse.map(|wanted| (wanted, false)))
    {
        let wanted = wanted.trim().to_string();
        let before = device_list(paths, afar).await.ok();
        let name = before
            .as_deref()
            .and_then(|devices| named_device(devices, &wanted))
            .map(|device| device.name.clone())
            .unwrap_or_else(|| wanted.clone());
        match (afar, yes) {
            (true, true) => drop(ask_afar(paths, Ask::LetIn { device: wanted }).await?),
            (true, false) => drop(ask_afar(paths, Ask::Refuse { device: wanted }).await?),
            (false, true) => {
                drop(ask_here(paths, &Question::LetIn { device: wanted }, "Letting devices in").await?)
            }
            (false, false) => {
                drop(ask_here(paths, &Question::Refuse { device: wanted }, "Letting devices in").await?)
            }
        }
        if yes {
            println!("{name} is in now.");
        } else {
            println!("{name} was not let in.");
        }
        return Ok(());
    }
    if let Some(wanted) = remove {
        // What it was is found out before it is gone.
        let before = device_list(paths, afar).await.ok();
        let removed = before.as_deref().and_then(|devices| named_device(devices, &wanted)).cloned();
        if afar {
            ask_afar(paths, Ask::RemoveDevice { device: wanted.trim().to_string() }).await?;
        } else {
            ask_here(paths, &Question::Remove { device: wanted.clone() }, "Removing a device").await?;
        }
        for line in removed_lines(wanted.trim(), removed.as_ref()) {
            println!("{line}");
        }
        return Ok(());
    }
    let devices = device_list(paths, afar).await?;
    if devices.is_empty() {
        println!("No device may come in yet. Add one with: octet connect pair");
        return Ok(());
    }
    for line in device_lines(&devices, afar) {
        println!("{line}");
    }
    if devices.iter().any(|device| device.waiting.is_some()) {
        println!(
            "\nCheck that the device shows the same code, then let it in with: octet connect devices --let-in \
             <name>   (or refuse it: --refuse <name>)"
        );
    }
    println!("\nRemove one with: octet connect devices --remove <name>");
    Ok(())
}

// ───────────────────────── the phone app ─────────────────────────

/// `octet connect app`: the phone app Connect keeps, and when it last looked
/// for a newer one; with `--check`, look now. Only on the computer Connect
/// runs on (that is where the update token is, and where the file is kept).
async fn app(paths: &Paths, check: bool) -> Result<()> {
    if files::read_hub(paths)?.is_none() {
        return Err(match files::read_joined(paths)? {
            Some(joined) => anyhow!(
                "The phone app is kept on the computer Connect runs on. This computer only joined one (at {}).",
                joined.address
            ),
            None => anyhow!("Connect is not set up on this computer. To start one here: octet connect setup"),
        });
    }
    if check {
        let looking = paths.clone();
        let found = tokio::task::spawn_blocking(move || crate::phone_app::check_now(&looking)).await?;
        match found {
            Ok(found) => println!("{}", found.said()),
            Err(why) => bail!(why.said),
        }
        return Ok(());
    }
    let held = octet_connect::app::held(paths);
    for line in app_lines(held.as_ref(), crate::phone_app::last_checked(paths).as_ref()) {
        println!("{line}");
    }
    Ok(())
}

/// What `octet connect app` says: what is kept, and when Connect last
/// looked (with what it found then, when that did not work).
fn app_lines(
    held: Option<&octet_connect::app::AppRecord>,
    checked: Option<&crate::phone_app::Checked>,
) -> Vec<String> {
    let mut lines = vec![match held {
        Some(record) => format!("{}.", crate::phone_app::kept_line(record)),
        None => "Connect keeps no phone app yet.".to_string(),
    }];
    match checked {
        None => lines.push(
            "Connect has not looked for one yet. It looks while it runs, every six hours; to look now: \
             octet connect app --check"
                .to_string(),
        ),
        Some(checked) => {
            lines.push(format!("Last looked for a newer one {}.", ago(checked.at)));
            if !checked.ok {
                lines.push(checked.said.clone());
            }
        }
    }
    lines
}

// ───────────────────────── the key for sharing secrets ─────────────────────────

/// `octet connect new-key`: a new network key, granted to every machine
/// that is joined now, sealed to each one's own key. Connect forgets the
/// grants of the key before. Only from a computer that has the current key.
async fn new_key(paths: &Paths) -> Result<()> {
    let joined = files::read_joined(paths)?.ok_or_else(|| {
        anyhow!("This computer has not joined a Connect, so it has no key for sharing secrets.")
    })?;
    if !joined.machine {
        bail!(
            "This computer only reaches your other computers, so it holds no key for sharing secrets. Run this on \
             one of your computers that runs threads."
        );
    }
    let stored = secrets::connect_key_checked(paths, NETWORK)
        .context("The key for sharing secrets could not be read from this computer's key store")?
        .and_then(|text| NetworkKey::from_text(&text));
    let arrived = crate::reach::arrive(paths).await?;
    let ask = |what: Ask| async {
        match tokio::time::timeout(Duration::from_secs(15), arrived.session.ask(what)).await {
            Ok(answer) => answer,
            Err(_) => bail!("Connect did not answer."),
        }
    };
    let Answer::Keys { current, machines } = ask(Ask::Keys).await? else {
        bail!("Connect gave an answer Octet did not expect.");
    };
    if current.is_some() && stored.as_ref().map(|key| &key.id) != current.as_ref() {
        bail!(
            "This computer does not have the key for sharing secrets yet, so it cannot make a new one. Run this on \
             one of your computers that has it (octet connect status says so there)."
        );
    }
    let key = grants::new_key();
    let given: Vec<octet_connect::Grant> =
        machines.iter().filter_map(|machine| grants::grant(&key, machine)).collect();
    // Kept here before Connect hears of it: once Connect has it, this
    // computer must have it too. Put back when Connect says no.
    secrets::set_connect_key(paths, NETWORK, &key.to_text())?;
    if let Err(err) = ask(Ask::NewKey { key: key.id.clone(), grants: given.clone() }).await {
        match &stored {
            Some(before) => secrets::set_connect_key(paths, NETWORK, &before.to_text())?,
            None => secrets::clear_connect_key(paths, NETWORK)?,
        }
        return Err(err);
    }
    let names: Vec<&str> = machines
        .iter()
        .filter(|machine| given.iter().any(|grant| grant.device == machine.device))
        .map(|machine| machine.name.as_str())
        .collect();
    println!(
        "Made a new key for sharing secrets and gave it to {} {}: {}.",
        names.len(),
        if names.len() == 1 { "computer" } else { "computers" },
        names.join(", ")
    );
    println!(
        "Your API keys and tool servers are sealed with it from now on, within a few seconds on each computer. \
         A device removed before now cannot open them."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn device(name: &str, machine: bool, rights: Rights) -> Device {
        Device {
            id: format!("d_{}", name.to_lowercase()),
            name: name.into(),
            machine,
            rights,
            added: chrono::Utc::now(),
            last_seen: None,
            online: false,
            hub: false,
            waiting: None,
        }
    }

    #[test]
    fn removing_a_device_says_more_only_for_one_that_had_the_key() {
        let devices = [
            device("Server", true, Rights::Everything),
            device("Pixel", false, Rights::Everything),
            device("Guest", true, Rights::Look),
        ];
        assert_eq!(named_device(&devices, "d_pixel").map(|d| d.name.as_str()), Some("Pixel"));
        assert_eq!(named_device(&devices, " pixel ").map(|d| d.name.as_str()), Some("Pixel"));
        assert!(named_device(&devices, "Nobody").is_none());

        const KEY: &str =
            "API keys and tool servers it was given stay readable to it; to seal them with a key it \
                           does not have from now on: octet connect new-key";
        let removed = |name: &str| removed_lines(name, named_device(&devices, name));
        assert_eq!(
            removed("Server"),
            ["Removed Server. It is cut off now, and needs a new pairing link to come back.", KEY]
        );
        // A phone (a window only) and a computer that may only look never had the key.
        assert_eq!(
            removed("Pixel"),
            ["Removed Pixel. It is cut off now, and needs a new pairing link to come back."]
        );
        assert_eq!(
            removed("Guest"),
            ["Removed Guest. It is cut off now, and needs a new pairing link to come back."]
        );
        // Not known what it was: said, to be safe.
        assert_eq!(removed_lines("Old", None).len(), 2);
    }

    #[test]
    fn the_phone_app_is_said_with_when_it_was_last_looked_for() {
        use crate::phone_app::Checked;
        let record = octet_connect::app::AppRecord {
            version: "1.5.0".into(),
            size: 3,
            sha256: "a".into(),
            signature: "s".into(),
        };
        let none = app_lines(None, None);
        assert_eq!(none[0], "Connect keeps no phone app yet.");
        assert!(none[1].starts_with("Connect has not looked for one yet."), "{none:?}");
        let ok =
            Checked { at: chrono::Utc::now() - chrono::Duration::minutes(5), said: "fine".into(), ok: true };
        let lines = app_lines(Some(&record), Some(&ok));
        assert_eq!(lines, ["Phone app kept for your phones: 1.5.0.", "Last looked for a newer one 5m ago."]);
        let failed =
            Checked { said: "Could not look for a newer phone app: no network.".into(), ok: false, ..ok };
        let lines = app_lines(Some(&record), Some(&failed));
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[2], "Could not look for a newer phone app: no network.");
    }

    #[test]
    fn what_the_computers_have_in_common_is_said_in_plain_words() {
        use chrono::Utc;
        let head = |kind: &str, name: &str, by: &str, minutes: i64, deleted: bool| SharedHead {
            kind: kind.into(),
            name: name.into(),
            counter: 1,
            hash: "h".into(),
            deleted,
            by: by.into(),
            by_id: "d_1".into(),
            at: Utc::now() - chrono::Duration::minutes(minutes),
        };
        let kept = |id: &str, kind: &str, name: &str, by: &str, lost_to: &str, deletion: bool| SharedKept {
            id: id.into(),
            kind: kind.into(),
            name: name.into(),
            hash: "h2".into(),
            by: by.into(),
            at: Utc::now() - chrono::Duration::minutes(5),
            lost_to: lost_to.into(),
            lost_to_deletion: deletion,
            newcomer: None,
        };
        let labels: Labels = [("01a1eff54c1977bf".to_string(), "Work key".to_string())].into();
        let none = Labels::new();
        let nothing = SharedOverview::default();
        let lines = shared_lines(&nothing, &none);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("Your computers have nothing in common yet."), "{lines:?}");

        // What machines say about their subscriptions is not a thing in
        // common: it is neither counted nor named, only said in a line.
        let only_signed_in = SharedOverview {
            heads: vec![head("signed_in", "d_bb69p4zffnuw.01a1eff3", "PC", 0, false)],
            kept: vec![],
        };
        assert_eq!(
            shared_lines(&only_signed_in, &none)[1..],
            ["Each computer also says which subscriptions it is signed in to (never the sign-in itself)."]
        );
        assert!(
            shared_lines(&only_signed_in, &none)[0].starts_with("Your computers have nothing in common yet.")
        );

        let overview = SharedOverview {
            heads: vec![
                head("skill", "review", "PC", 3, false),
                head("skill", "gone", "PC", 1, true),
                head("skill", "plan", "Server", 50, false),
                head("profile", "coder", "PC", 60, false),
                head("rules", "rules", "PC", 70, false),
                // (The newest change of all, and still not "changed last".)
                head("signed_in", "d_bb69p4zffnuw.01a1eff35bd9775683292d52f68915a9", "Server", 0, false),
                head("account", "01a1eff54c1977bf", "PC", 90, false),
                head("account", "0bad5eed", "PC", 95, false),
                head("setting", "sub_agents", "PC", 100, false),
            ],
            kept: vec![
                kept("k1", "skill", "review", "Server", "PC", false),
                kept("k2", "command", "old", "PC", "Server", true),
                SharedKept { newcomer: Some(true), ..kept("k3", "profile", "coder", "Laptop", "PC", false) },
                SharedKept {
                    newcomer: Some(false),
                    ..kept("k4", "account", "0bad5eed", "PC", "Server", false)
                },
                kept("k5", "signed_in", "d_bb69p4zffnuw.0bad5eed", "PC", "PC", false),
                SharedKept { newcomer: Some(true), ..kept("k6", "agent", "tidy", "Laptop", "PC", true) },
            ],
        };
        let lines = shared_lines(&overview, &labels);
        assert_eq!(
            lines[0],
            "Your computers have 7 things in common: 1 Model Profile, 1 setting, the working rules, 2 skills, 2 \
             API-key accounts."
        );
        assert!(lines[1].starts_with("Changed last: the skill \"gone\" was removed on PC, "), "{}", lines[1]);
        assert_eq!(
            lines[2],
            "Each computer also says which subscriptions it is signed in to (never the sign-in itself)."
        );
        assert!(lines[5].starts_with("  1. the skill \"review\" as it was on Server, "), "{}", lines[5]);
        assert!(lines[5].ends_with("In use instead: the version from PC."), "{}", lines[5]);
        assert!(lines[6].starts_with("  2. the command \"old\" as it was on PC, "), "{}", lines[6]);
        assert!(lines[6].ends_with("It was removed on Server."), "{}", lines[6]);
        // Connect says when a version lost because its computer was new.
        assert!(
            lines[7].starts_with("  3. the Model Profile \"coder\" as it was on Laptop, "),
            "{}",
            lines[7]
        );
        assert!(
            lines[7].ends_with(
                "Laptop met your other computers for the first time; the version from PC was there first and \
                 is in use."
            ),
            "{}",
            lines[7]
        );
        assert!(lines[8].starts_with("  4. an API-key account as it was on PC, "), "{}", lines[8]);
        assert!(lines[8].ends_with("In use instead: the version from Server."), "{}", lines[8]);
        assert!(
            lines[9].starts_with("  5. what a computer says it is signed in to as it was on PC, "),
            "{}",
            lines[9]
        );
        assert!(
            lines[10].ends_with(
                "Laptop met your other computers for the first time; it had been removed on PC before."
            ),
            "{}",
            lines[10]
        );
        assert!(lines.last().unwrap().ends_with("octet connect shared --drop <number>"));
        // No id and no inner name anywhere.
        for raw in ["d_bb69", "01a1eff", "0bad5eed", "sub_agents", "signed in\"", "signed_in"] {
            assert!(lines.iter().all(|line| !line.contains(raw)), "{raw} in {lines:?}");
        }

        // An account is named by its label when this computer knows it.
        let account_last = SharedOverview {
            heads: vec![
                head("account", "01a1eff54c1977bf", "PC", 1, false),
                head("skill", "a", "PC", 9, false),
            ],
            kept: vec![],
        };
        assert!(shared_lines(&account_last, &labels)[1]
            .starts_with("Changed last: the API-key account \"Work key\", on PC, "));
        assert!(
            shared_lines(&account_last, &none)[1].starts_with("Changed last: an API-key account, on PC, ")
        );
        // Every switch by its word, every other setting in words.
        assert_eq!(thing("setting", "sub_agents", &none), "the switch \"sub-agents\"");
        assert_eq!(thing("setting", "house_rules", &none), "the switch \"house-rules\"");
        assert_eq!(thing("setting", "voice_words", &none), "your own words for dictation");
        assert_eq!(thing("setting", "guard", &none), "the switch \"guard\"");
        assert_eq!(thing("setting", "wait_for_reset", &none), "the switch \"wait-for-reset\"");
        assert_eq!(thing("setting", "longest_wait", &none), "how long Octet waits for a limit to reset");
        assert_eq!(thing("setting", "written_names", &none), "the switch \"written-names\"");
        assert_eq!(thing("setting", "from_later", &none), "a setting this Octet does not know yet");
        for name in octet_core::shared::SETTINGS {
            let label = thing("setting", name, &none);
            assert!(!label.contains('_'), "{name}");
            assert_ne!(label, "a setting this Octet does not know yet", "{name} has no label");
        }
        assert_eq!(thing("tool_server", "github", &none), "the tool server \"github\"");
        // (Its name is an id, never shown.)
        assert_eq!(thing("github_account", "0123abcd", &none), "a GitHub account");
        assert_eq!(counted("github_account", 2), "2 GitHub accounts");
        assert_eq!(plain_why("github_account", "0123abcd", "Kept `0123abcd` here.", &none), "Kept here.");
        assert_eq!(thing("from_later", "d_x.y", &none), "something of the kind \"from later\"");

        assert_eq!(shared_count_line(0, 0), "Shared settings: none yet.");
        assert_eq!(shared_count_line(14, 0), "Shared settings: 14 items.");
        assert_eq!(
            shared_count_line(14, 1),
            "Shared settings: 14 items, 1 pair to pick (octet connect shared)."
        );
        assert_eq!(
            shared_count_line(1, 2),
            "Shared settings: 1 item, 2 pairs to pick (octet connect shared)."
        );

        let said = |state: &str, why: Option<&str>| {
            sharing_words(&link::SharedStatus {
                state: state.into(),
                why: why.map(str::to_string),
                ..link::SharedStatus::default()
            })
        };
        assert_eq!(said("in_step", None), "Shared settings: in step with your other computers.");
        assert_eq!(said("catching_up", None), "Shared settings: catching up.");
        assert_eq!(
            said("catching_up", Some("Connect cannot be reached right now.")),
            "Shared settings: catching up. Connect cannot be reached right now."
        );
        assert_eq!(
            said("off", Some("This computer lets other devices only look.")),
            "Shared settings: this computer does not take part. This computer lets other devices only look. It \
             takes part when it is set to everything: octet settings connect everything"
        );
        assert_eq!(
            said("off", Some("This computer may only look in your Connect.")),
            "Shared settings: this computer does not take part. This computer may only look in your Connect."
        );
        let own = link::SharedStatus {
            state: "in_step".into(),
            unfit: vec![link::SharedNote {
                kind: "skill".into(),
                name: "big".into(),
                why: "It is too big.".into(),
            }],
            ..link::SharedStatus::default()
        };
        assert_eq!(
            local_lines(&own, &none),
            ["The skill \"big\" stays on this computer only: It is too big."]
        );
        // The engine's sentence about an account names it by its id: that
        // becomes the label, or goes.
        let note = |name: &str| link::SharedNote {
            kind: "account".into(),
            name: name.into(),
            why: format!(
                "The account `{name}` is not shared yet: This computer has no key for sharing secrets yet."
            ),
        };
        let own = link::SharedStatus {
            state: "in_step".into(),
            unfit: vec![note("01a1eff54c1977bf"), note("0bad5eed")],
            ..link::SharedStatus::default()
        };
        assert_eq!(
            local_lines(&own, &labels),
            [
                "The API-key account \"Work key\" stays on this computer only: The account \"Work key\" is not \
                 shared yet: This computer has no key for sharing secrets yet.",
                "An API-key account stays on this computer only: The account is not shared yet: This computer \
                 has no key for sharing secrets yet.",
            ]
        );
    }

    #[test]
    fn how_much_connect_keeps_is_said_in_one_line() {
        assert_eq!(copies_line(0, 0, 0), "Copies of conversations: none yet.");
        assert_eq!(copies_line(1, 1, 900), "Copies of conversations: 1 machine, 1 thread, less than 1 KB");
        assert_eq!(
            copies_line(2, 214, 18 * 1024 * 1024),
            "Copies of conversations: 2 machines, 214 threads, 18 MB"
        );
        assert_eq!(size_words(1024), "1 KB");
        assert_eq!(size_words(700 * 1024), "700 KB");
        assert_eq!(size_words(1024 * 1024 + 512 * 1024), "1.5 MB");
        assert_eq!(size_words(3 * 1024 * 1024), "3 MB");
        assert_eq!(size_words(214 * 1024 * 1024 + 300 * 1024), "214 MB");
        assert_eq!(size_words(5 * 1024 * 1024 * 1024 / 2), "2.5 GB");
    }

    #[test]
    fn tailscale_says_whether_this_computer_is_ready_for_https() {
        let ready = json!({
            "BackendState": "Running",
            "Self": {"DNSName": "Server.Tail1234.ts.net."},
            "CertDomains": ["server.tail1234.ts.net"],
        });
        assert_eq!(network(&ready), Network::Ready("server.tail1234.ts.net".into()));
        for state in ["Stopped", "NeedsLogin", "Starting", "NoState"] {
            let mut not_connected = ready.clone();
            not_connected["BackendState"] = json!(state);
            assert_eq!(network(&not_connected), Network::NotConnected, "{state}");
        }
        assert_eq!(network(&json!({})), Network::NotConnected);
        // HTTPS certificates off: the list is empty, null or not there.
        for domains in [json!([]), Value::Null] {
            let mut no_https = ready.clone();
            no_https["CertDomains"] = domains;
            assert_eq!(network(&no_https), Network::NoHttps);
        }
        let mut unnamed = ready.clone();
        unnamed["Self"]["DNSName"] = json!("");
        assert_eq!(network(&unnamed), Network::NoHttps);

        assert_eq!(tailscale_address("server.tail1234.ts.net", 443), "wss://server.tail1234.ts.net");
        assert_eq!(tailscale_address("server.tail1234.ts.net", 8443), "wss://server.tail1234.ts.net:8443");
    }

    #[test]
    fn what_tailscale_already_passes_on_is_read_with_care() {
        let hub = "http://127.0.0.1:47600";
        let site = |port: u16, handlers: Value| {
            json!({
                "TCP": {port.to_string(): {"HTTPS": true}},
                "Web": {format!("server.tail1234.ts.net:{port}"): {"Handlers": handlers}},
            })
        };
        // Nothing is served: an empty answer, or other ports only.
        assert_eq!(served(&json!({}), 443, hub), Served::Nothing);
        assert_eq!(served(&site(8443, json!({"/": {"Proxy": hub}})), 443, hub), Served::Nothing);
        // This computer's Connect, and nothing else, on the port.
        assert_eq!(served(&site(443, json!({"/": {"Proxy": hub}})), 443, hub), Served::ThisHub);
        let with_slash = site(443, json!({"/": {"Proxy": "http://127.0.0.1:47600/"}}));
        assert_eq!(served(&with_slash, 443, hub), Served::ThisHub);
        assert_eq!(served(&site(8443, json!({"/": {"Proxy": hub}})), 8443, hub), Served::ThisHub);
        // Somebody else's: another target, a folder, a second path, a
        // plain TCP port, something a running `tailscale serve` holds, or
        // a shape Octet does not know.
        let others = [
            site(443, json!({"/": {"Proxy": "http://127.0.0.1:3000"}})),
            site(443, json!({"/": {"Path": "/srv/www"}})),
            site(443, json!({"/": {"Proxy": hub}, "/files": {"Path": "/srv/www"}})),
            site(443, json!({"/api": {"Proxy": hub}})),
            site(443, json!("unknown")),
            json!({"TCP": {"443": {"TCPForward": "127.0.0.1:5432"}}}),
            json!({"Foreground": {"session": site(443, json!({"/": {"Proxy": hub}}))}}),
        ];
        for other in &others {
            assert_eq!(served(other, 443, hub), Served::SomethingElse, "{other}");
        }
        // Two names on one port, one of them somebody else's.
        let mut two = site(443, json!({"/": {"Proxy": hub}}));
        two["Web"]["other.tail1234.ts.net:443"] = json!({"Handlers": {"/": {"Proxy": "http://127.0.0.1:1"}}});
        assert_eq!(served(&two, 443, hub), Served::SomethingElse);
    }

    #[test]
    fn what_is_still_missing_is_a_line_per_program_with_its_command() {
        let vendor = |id, name, not_found: Option<&str>, accounts| Vendor {
            id,
            name,
            not_found: not_found.map(str::to_string),
            installable: false,
            accounts,
        };
        // Both there and signed in: one line.
        let ready = [vendor("claude", "Claude Code", None, 1), vendor("codex", "Codex", None, 2)];
        assert_eq!(
            still_missing(&ready),
            ["Claude Code and Codex are ready on this computer: threads can run here."]
        );
        // One without an account, one whose program is not there (in the
        // words Octet has for that everywhere).
        let why = octet_backend::process::find_program(&no_such_program()).unwrap_err().to_string();
        let lines = still_missing(&[
            vendor("claude", "Claude Code", None, 0),
            vendor("codex", "Codex", Some(&why), 0),
        ]);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[0].starts_with("For threads to run on this computer"), "{lines:?}");
        assert_eq!(
            lines[1],
            "  Claude Code is installed, but Octet has no account for it yet. Add one with: octet account add \
             claude"
        );
        assert!(lines[2].contains("is not installed (looked for `"), "{lines:?}");
        assert!(lines[2].ends_with(". Then add an account with: octet account add codex"), "{lines:?}");
        // One ready, one not.
        let lines =
            still_missing(&[vendor("claude", "Claude Code", None, 1), vendor("codex", "Codex", None, 0)]);
        assert_eq!(lines[1], "  Claude Code is ready.");
        assert!(lines[2].ends_with("octet account add codex"), "{lines:?}");
        // A program Octet can install: one command does both.
        let lines = still_missing(&[
            vendor("claude", "Claude Code", Some(&why), 0),
            Vendor { installable: true, ..vendor("codex", "Codex", Some(&why), 1) },
        ]);
        assert!(lines[1].ends_with(". Then add an account with: octet account add claude"), "{lines:?}");
        assert_eq!(
            lines[2],
            "  Codex is not installed. Install it and sign in with: octet account add codex"
        );
    }

    #[test]
    fn whether_projects_can_be_fetched_is_a_line_each_with_its_command() {
        use octet_workspace::GhStatus;
        let lines = fetching_lines(Some("git version 2.47.1"), &GhStatus::Missing);
        assert_eq!(lines, ["git is ready to fetch projects onto this computer (git version 2.47.1)."]);
        let lines = fetching_lines(None, &GhStatus::SignedOut("You are not logged in".into()));
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(
            lines[0].starts_with("git is not installed") && lines[0].contains("Install it with: "),
            "{lines:?}"
        );
        assert!(lines[1].ends_with("Sign this computer in once with: gh auth login"), "{lines:?}");
        let lines = fetching_lines(Some("git version 2.47.1"), &GhStatus::SignedIn);
        assert_eq!(lines[1], "The GitHub CLI is signed in to GitHub.");
    }

    /// A program nobody has, to get Octet's own sentence for "not found".
    fn no_such_program() -> octet_backend::provider::ProviderSpec {
        octet_backend::provider::ProviderSpec {
            bin: "octet-test-no-such-program",
            bin_env: "OCTET_TEST_NO_SUCH_PROGRAM_BIN",
            ..CODEX
        }
    }

    #[test]
    fn the_machines_are_listed_with_this_computer_marked() {
        let machine = |id: &str, name: &str, online: bool, version: &str| octet_connect::Machine {
            id: id.to_string(),
            name: name.to_string(),
            online,
            version: version.to_string(),
            capabilities: Vec::new(),
            last_seen: None,
            copy: false,
            closed: false,
        };
        let mut machines = vec![
            machine("d_1", "Server", true, "1.2.0"),
            machine("d_2", "PC", true, "1.1.0"),
            machine("d_3", "Old laptop", false, ""),
        ];
        let lines = machine_lines(&machines, "d_2");
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[2].ends_with("Connect keeps no copy of its conversations"), "{lines:?}");
        // A copy is read while the machine cannot answer itself.
        machines[2].copy = true;
        machines.push(octet_connect::Machine {
            closed: true,
            copy: true,
            ..machine("d_4", "Desk", true, "1.2.0")
        });
        machines.push(octet_connect::Machine { closed: true, ..machine("d_5", "Den", true, "1.2.0") });
        machines[0].copy = true;
        let copies = machine_lines(&machines, "d_2");
        assert!(copies[0].ends_with("Octet 1.2.0"), "a machine that is on answers itself: {copies:?}");
        assert!(
            copies[2]
                .contains("Octet version not known yet   its conversations can be read from Connect's copy"),
            "{copies:?}"
        );
        assert!(
            copies[3].starts_with("Desk        closed")
                && copies[3]
                    .ends_with("closed to other devices: its conversations can be read from Connect's copy"),
            "{copies:?}"
        );
        assert!(copies[4].ends_with("closed to other devices: nothing of it can be read"), "{copies:?}");
        machines.truncate(3);
        machines[0].copy = false;
        machines[2].copy = false;
        let lines: Vec<String> = machine_lines(&machines, "d_2")
            .into_iter()
            .map(|line| line.replace("   Connect keeps no copy of its conversations", ""))
            .collect();
        assert!(lines[0].starts_with("Server      on") && lines[0].ends_with("Octet 1.2.0"), "{lines:?}");
        assert!(
            lines[1].starts_with("PC          on") && lines[1].ends_with("Octet 1.1.0   (this computer)"),
            "{lines:?}"
        );
        assert!(
            lines[2].starts_with("Old laptop  off") && lines[2].ends_with("Octet version not known yet"),
            "{lines:?}"
        );
        assert_eq!(machine_lines(&[], "d_2"), ["No computer in your Connect runs threads yet."]);
    }

    #[test]
    fn what_tailscale_said_is_shown_as_it_is() {
        let ran = Ran {
            ok: false,
            stopped: false,
            out: "To enable, visit:\n\n  https://login.tailscale.com/f/serve?node=abc\n".into(),
            err: "Serve is not enabled on your tailnet.\n".into(),
        };
        assert_eq!(
            ran.said(),
            "\n    Serve is not enabled on your tailnet.\n    To enable, visit:\n      \
             https://login.tailscale.com/f/serve?node=abc"
        );
        let silent = Ran { ok: true, stopped: false, out: String::new(), err: " \n".into() };
        assert_eq!(silent.said(), "");
    }

    #[test]
    fn devices_that_wait_are_listed_first_with_their_code() {
        let mut waiting = device("Laptop", true, Rights::Everything);
        waiting.waiting = Some(octet_connect::DeviceWaiting {
            code: "K7QM-2XFD".into(),
            since: chrono::Utc::now(),
            rights: Rights::Everything,
            already_in: false,
        });
        let mut raising = device("Guest", true, Rights::Look);
        raising.waiting = Some(octet_connect::DeviceWaiting {
            code: "89PR-165T".into(),
            since: chrono::Utc::now() - chrono::Duration::minutes(3),
            rights: Rights::Everything,
            already_in: true,
        });
        let devices = [device("Server", true, Rights::Everything), raising, waiting];
        let lines = device_lines(&devices, false);
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("Laptop"), "{lines:?}");
        assert!(lines[0].ends_with("waiting to be let in, code K7QM-2XFD, asked just now"), "{lines:?}");
        // One that is in already and asks for more keeps its place, and says so.
        assert!(lines[2].starts_with("Guest"), "{lines:?}");
        assert!(lines[2].contains("may only look"), "{lines:?}");
        assert!(lines[2].ends_with("asks to do anything, code 89PR-165T, asked 3m ago"), "{lines:?}");
    }

    #[test]
    fn the_pair_question_lets_in_only_on_yes() {
        let asking = Asking {
            device: "d_laptop".into(),
            name: "Laptop".into(),
            machine: true,
            rights: Rights::Everything,
            code: "K7QM-2XFD".into(),
            since: chrono::Utc::now(),
            already_in: false,
        };
        for (typed, yes) in [
            ("y", true),
            ("Y", true),
            (" yes ", true),
            ("YES", true),
            ("", false),
            ("n", false),
            ("no", false),
            ("yep", false),
        ] {
            let mut said = Vec::new();
            let mut asked = Vec::new();
            let got =
                ask_about(&asking, &mut |line: &str| said.push(line.to_string()), &mut |question: &str| {
                    asked.push(question.to_string());
                    Ok(typed.to_string())
                })
                .unwrap();
            assert_eq!(got, yes, "{typed:?}");
            assert_eq!(said, ["Laptop wants to come in. Its code: K7QM-2XFD"]);
            assert_eq!(asked, ["Let it in? [y/N] "]);
        }
        // No answer at all (the input ended): an error, and nobody is let in.
        let failed = ask_about(&asking, &mut |_: &str| {}, &mut |_: &str| Err(anyhow!("closed")));
        assert!(failed.is_err());
        let raise = Asking { already_in: true, ..asking };
        assert_eq!(asking_words(&raise), "Laptop wants to be let do everything. Its code: K7QM-2XFD");
    }

    #[test]
    fn refused_tries_and_approval_are_said_in_one_line() {
        assert_eq!(tries_line(&Tries::default()), None);
        let at = chrono::Utc::now();
        let line = tries_line(&Tries { day: 7, last: Some(at), from: Some("203.0.113.9".into()) }).unwrap();
        let clock = at.with_timezone(&chrono::Local).format("%H:%M").to_string();
        assert_eq!(line, format!("Refused tries in the last day: 7 (the last one {clock} from 203.0.113.9)"));
        let hub: HubFile =
            serde_json::from_value(json!({"port": 1, "name": "Home", "public_key": "k"})).unwrap();
        assert_eq!(approval_line(&hub), "New devices are in as soon as they use their pairing link.");
        let on = HubFile { approval: true, ..hub.clone() };
        assert_eq!(approval_line(&on), "New devices have to be let in after their pairing link.");
        let public = HubFile { public: true, ..hub };
        assert_eq!(approval_line(&public), "Its address is public, so new devices always have to be let in.");
    }

    #[test]
    fn only_this_computer_and_tailscale_are_not_public() {
        for here in [
            "ws://127.0.0.1:47600",
            "ws://localhost:47600",
            "wss://LocalHost.:47600",
            "ws://[::1]:47600",
            "wss://server.tail1234.ts.net",
            "wss://Server.Tail1234.TS.NET:8443/connect",
        ] {
            assert_eq!(public_host(here), None, "{here}");
        }
        for (public, host) in [
            ("wss://octet.example.com", "octet.example.com"),
            ("wss://192.168.1.10:47600", "192.168.1.10"),
            ("wss://127.0.0.2:47600", "127.0.0.2"),
            ("wss://ts.net.example.com", "ts.net.example.com"),
            ("wss://example.ts.net.evil.com", "example.ts.net.evil.com"),
            ("wss://[2001:db8::1]:47600", "2001:db8::1"),
            ("wss://ts.net", "ts.net"),
        ] {
            assert_eq!(public_host(public).as_deref(), Some(host), "{public}");
        }
        assert_eq!(
            treated_as_public("octet.example.com"),
            "Octet cannot tell who can reach octet.example.com, so it treats it as public. An address through \
             Tailscale, or on this computer, would not be."
        );
    }
}
