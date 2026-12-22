//! `octet account …`: connect, list, rename and remove provider accounts.

use anyhow::{anyhow, bail, Result};
use clap::Subcommand;
use octet_accounts::{secrets, SignInOptions};
use octet_backend::provider::ProviderSpec;
use octet_backend::provider::{api_provider, resolve_provider, ApiSpec, API_PROVIDERS, PROVIDERS};
use octet_backend::ApiAccess;
use octet_core::model::{AccountKind, CodexSharing};
use octet_core::paths::Paths;
use octet_core::proto::{AccountElsewhere, Notification, ProviderVersion, Request, Response, SignInStep};
use octet_engine::{Client, NewAccount, Notifications};
use tokio::sync::mpsc;

use crate::common::{find_account, short_id, usage_summary};

#[derive(Subcommand)]
pub enum AccountAction {
    /// Connect an account: sign in with your subscription (claude, codex,
    /// antigravity, cursor, opencode, copilot, kimi, grok), or give an API
    /// key (anthropic-api, openai-api,
    /// gemini-api, xai-api, moonshot-api, openrouter, compatible).
    Add {
        /// Which provider, e.g. claude or openai-api.
        provider: String,
        /// A name for this account, e.g. "work". Defaults to its email, or
        /// to the provider's name for an API key.
        #[arg(long)]
        label: Option<String>,
        /// For an API key: read the key from standard input instead of
        /// asking for it (for scripts).
        #[arg(long)]
        key_stdin: bool,
        /// For an API key: the address of the service, when it is not the
        /// provider's usual one. Needed for `compatible`.
        #[arg(long)]
        base_url: Option<String>,
        /// For an API key: do not check the key by asking for the model list.
        #[arg(long)]
        no_check: bool,
        /// Use the login this computer already has for the provider's own
        /// app, instead of signing in again.
        #[arg(long)]
        existing: bool,
        /// Sign in on another device (for a computer you are not sitting
        /// at, or one without a browser): nothing is opened here.
        #[arg(long)]
        device: bool,
        /// Let the provider's own sign-in program talk to you in this
        /// terminal, as Octet always did. For when signing in the usual
        /// way does not work.
        #[arg(long)]
        terminal: bool,
        /// Wait for Enter at the end (the desktop app opens this in a window
        /// of its own only with an engine from before `sign_in_terminal`;
        /// that window would otherwise close before it can be read).
        #[arg(long, hide = true)]
        pause: bool,
        /// Sign in to a subscription you have on another of your computers
        /// (as `octet account list` shows it), under the same id, so that
        /// Model Profiles naming it work here too. Its login is not copied:
        /// you sign in here yourself.
        #[arg(long, value_name = "ID", conflicts_with_all = ["existing", "terminal", "key_stdin", "base_url", "no_check"])]
        account: Option<String>,
        /// When the program is not installed and Octet can install it
        /// (Claude Code, Codex, Antigravity): install it with its maker's own installer
        /// without asking first.
        #[arg(long)]
        install: bool,
    },
    /// Show your connected accounts and their usage.
    List,
    /// Sign an account in again when its sign-in ran out. It stays the same
    /// account: nothing is added.
    SignIn {
        account: String,
        /// Sign in on another device (for a computer you are not sitting
        /// at, or one without a browser): nothing is opened here.
        #[arg(long)]
        device: bool,
    },
    /// Give an account a new name.
    Rename { account: String, label: String },
    /// Disconnect an account and delete its stored login.
    Remove { account: String },
    /// Set an account aside: Octet stops using it until you resume it.
    /// Threads working on it carry on with the next one, where they can.
    Pause { account: String },
    /// Take an account that was set aside back into use.
    Resume { account: String },
}

pub async fn run(paths: &Paths, action: AccountAction) -> Result<()> {
    match action {
        AccountAction::Add {
            provider,
            label,
            key_stdin,
            base_url,
            no_check,
            existing,
            device,
            terminal,
            pause,
            account,
            install,
        } => {
            let mut typed = Typed::default();
            let result = match api_provider(&provider.trim().to_ascii_lowercase()) {
                Some(spec) if account.is_some() => Err(anyhow!(
                    "--account is for a subscription of another of your computers; {} is an API key.",
                    spec.name
                )),
                Some(spec) => add_api(paths, spec, label, key_stdin, base_url, no_check).await,
                None => {
                    let how = How { existing, device, terminal, install };
                    add(paths, &provider, label, how, account, &mut typed).await
                }
            };
            if pause {
                if let Err(err) = &result {
                    println!("\nThat did not work: {err:#}");
                }
                println!("\nPress Enter to continue.");
                typed.enter().await;
                return Ok(());
            }
            result
        }
        AccountAction::List => {
            let (client, mut notifications) = crate::reach::connect(paths).await?;
            let accounts = client.accounts().await?;
            // (An engine of an older version does not know them either.)
            let versions = match client.can("provider_updates") {
                true => program_versions(&client, &mut notifications).await,
                false => Vec::new(),
            };
            // (An engine of an older version does not know them.)
            let elsewhere = match client.can("accounts_elsewhere") {
                true => client.accounts_elsewhere().await.unwrap_or_default(),
                false => Vec::new(),
            };
            if accounts.is_empty() {
                println!(
                    "No accounts yet. Connect one{} with: octet account add claude",
                    crate::reach::there()
                );
            }
            for account in accounts {
                let kind = match account.kind {
                    AccountKind::Subscription => "subscription",
                    AccountKind::ApiKey => "API key",
                };
                let untried =
                    octet_backend::provider::provider(&account.provider).is_some_and(|spec| spec.untried);
                println!(
                    "{:<13} {:<13} {:<24} {:<34} {}   [{}]{}",
                    account.provider,
                    kind,
                    account.label,
                    account.identity.as_deref().or(account.base_url.as_deref()).unwrap_or("-"),
                    usage_summary(&account),
                    short_id(&account.id),
                    if untried { "   not yet tried with the real program" } else { "" },
                );
                // A Codex account: whether it shares its conversations.
                if let Some(sharing) = &account.sharing {
                    println!("{:<13} {}", "", sharing.describe());
                }
            }
            if !elsewhere.is_empty() {
                let names = crate::reach::names(paths, NAMES_WAIT).await;
                print!("{}", elsewhere_text(&elsewhere, &names, &crate::reach::there()));
            }
            print!("{}", versions_text(&versions, &crate::reach::there()));
            Ok(())
        }
        AccountAction::SignIn { account, device } => {
            let mut typed = Typed::default();
            sign_in_again(paths, &account, device, &mut typed).await
        }
        AccountAction::Rename { account, label } => {
            let (client, _) = crate::reach::connect(paths).await?;
            let id = find_account(&client.accounts().await?, &account)?.id.clone();
            client.rename_account(&id, &label).await?;
            println!("Renamed to {}.", label.trim());
            Ok(())
        }
        AccountAction::Remove { account } => {
            let (client, _) = crate::reach::connect(paths).await?;
            let found = find_account(&client.accounts().await?, &account)?.clone();
            let local = crate::reach::there().is_empty();
            let was_shared = shares(paths, local, &found);
            client.remove_account(&found.id).await?;
            println!("Disconnected {} ({}).", found.label, found.provider);
            // The conversations the Codex accounts shared are never removed
            // with an account: say where they are once none shares them.
            if was_shared {
                let left = client.accounts().await.unwrap_or_default();
                // (On another computer a last Codex account that still uses
                // the store says nothing of it: then nothing is said.)
                let in_use = left.iter().any(|account| {
                    shares(paths, local, account)
                        || (!local
                            && account.provider == "codex"
                            && account.kind == AccountKind::Subscription)
                });
                if !in_use {
                    let place = match crate::reach::there() {
                        there if there.is_empty() => paths.codex_shared_dir().display().to_string(),
                        there => format!("the folder codex-shared of Octet's home folder{there}"),
                    };
                    println!(
                        "No Codex account shares its conversations any more. They stay in {place}; remove that \
                         folder yourself when you no longer want them."
                    );
                }
            }
            Ok(())
        }
        AccountAction::Pause { account } => {
            let (client, _) = crate::reach::connect(paths).await?;
            let found = find_account(&client.accounts().await?, &account)?.clone();
            client.pause_account(&found.id, true).await?;
            println!(
                "Set {} aside. Take it back with: octet account resume \"{}\"",
                found.label, found.label
            );
            Ok(())
        }
        AccountAction::Resume { account } => {
            let (client, _) = crate::reach::connect(paths).await?;
            let found = find_account(&client.accounts().await?, &account)?.clone();
            client.pause_account(&found.id, false).await?;
            println!("{} is in use again.", found.label);
            Ok(())
        }
    }
}

/// How long `account list` waits for Connect to say what the other
/// computers are called (they are named by their ids otherwise).
const NAMES_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// The subscriptions' programs here and their versions. The engine answers
/// at once with what it knows and reads the rest beside: what it finds is
/// waited for a moment (until nothing more comes for a while, at most a
/// few seconds), so that the first list after a start says it too.
async fn program_versions(client: &Client, notifications: &mut Notifications) -> Vec<ProviderVersion> {
    use std::time::{Duration, Instant};
    let Ok(mut found) = client.provider_versions(false).await else { return Vec::new() };
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut quiet = if found.is_empty() { Duration::from_secs(3) } else { Duration::from_millis(300) };
    loop {
        let wait = quiet.min(deadline.saturating_duration_since(Instant::now()));
        match tokio::time::timeout(wait, notifications.recv()).await {
            Ok(Some(Notification::ProviderVersion(version))) => {
                found.retain(|known| known.provider != version.provider);
                found.push(version);
                quiet = Duration::from_millis(600);
            }
            Ok(Some(_)) => {}
            _ => break,
        }
    }
    found.sort_by_key(|version| PROVIDERS.iter().position(|spec| spec.id == version.provider));
    found
}

/// The versions of the programs whose version is known, each with the
/// newest one when that is newer, and how it is updated; then the programs
/// that are not installed, with how to install them (`there`: " on ‹name›").
fn versions_text(versions: &[ProviderVersion], there: &str) -> String {
    let known: Vec<&ProviderVersion> =
        versions.iter().filter(|version| version.installed.is_some() || version.missing()).collect();
    if known.is_empty() {
        return String::new();
    }
    let mut text = format!("\nThe AI programs{there}:\n");
    for version in known {
        let name = octet_backend::provider::provider_name(&version.provider).unwrap_or(&version.provider);
        if version.missing() {
            let how = match (&version.install, &version.page) {
                _ if version.busy => "being installed".to_string(),
                // (`account add` installs on this computer only.)
                (Some(_), _) if there.is_empty() => {
                    format!("install it and sign in with: octet account add {}", version.provider)
                }
                (Some(_), _) => "install it in Octet's app (Settings, Accounts)".to_string(),
                (None, Some(page)) => format!("see {page}"),
                (None, None) => String::new(),
            };
            text.push_str(&format!("  {name:<13} not installed: {how}\n"));
            continue;
        }
        let installed = version.installed.as_deref().unwrap_or_default();
        let newer = match (&version.newest, &version.update) {
            (Some(newest), Some(way)) if version.behind() => {
                format!(
                    "   {newest} is out: update it in Octet's app (Settings, Accounts), which runs `{}`",
                    way.command
                )
            }
            (Some(newest), None) if version.behind() => format!("   {newest} is out"),
            (Some(_), _) => "   the newest".to_string(),
            (None, _) => String::new(),
        };
        let updating = if version.busy { "   being updated" } else { "" };
        text.push_str(&format!("  {name:<13} {installed}{newer}{updating}\n"));
    }
    text
}

/// Whether the account's conversations are in the Codex accounts' shared
/// store. On this computer its folder says so, also for a last Codex
/// account (the engine says nothing of sharing while there is only one);
/// on another computer only what the engine says.
fn shares(paths: &Paths, local: bool, account: &octet_core::model::Account) -> bool {
    account.sharing == Some(CodexSharing::Shared)
        || (local
            && account.provider == "codex"
            && account
                .profile_dir
                .as_deref()
                .is_some_and(|dir| octet_backend::codex_store::Store::of(paths).shares(dir)))
}

/// The subscriptions on the user's other computers that are not signed in
/// on this one (or, with `--on`, on that one; `there`: " on ‹name›"), each
/// with the command that signs it in. `names`: the computers' names by id.
fn elsewhere_text(
    elsewhere: &[AccountElsewhere],
    names: &std::collections::HashMap<String, String>,
    there: &str,
) -> String {
    let here = match there {
        "" => "this computer".to_string(),
        there => there.trim_start().trim_start_matches("on ").to_string(),
    };
    let mut text = format!("\nSubscriptions on your other computers that {here} is not signed in to:\n");
    for account in elsewhere {
        let on: Vec<&str> = account
            .devices
            .iter()
            .map(|device| names.get(device).map_or(device.as_str(), String::as_str))
            .collect();
        let who = if account.identity.is_empty() { "-" } else { account.identity.as_str() };
        text.push_str(&format!(
            "{:<13} {:<13} {:<24} {:<34} on {}\n",
            account.provider,
            "subscription",
            account.label,
            who,
            on.join(", ")
        ));
        text.push_str(&format!(
            "    Sign in to it{there} with: octet account add {} --account {}\n",
            account.provider, account.account
        ));
    }
    text.push_str(
        "(Logins are never copied between computers: signing in there does it again, under the same id, \
         so that Model Profiles naming it work there too.)\n",
    );
    text
}

/// Connect an API-key account: take the key, check it by asking the service
/// for its models, keep it in the system's key store and register the
/// account. The key itself never goes to the engine or into the database.
async fn add_api(
    paths: &Paths,
    spec: &'static ApiSpec,
    label: Option<String>,
    key_stdin: bool,
    base_url: Option<String>,
    no_check: bool,
) -> Result<()> {
    let name = spec.name;
    let base_url = base_url.map(|url| url.trim().to_string()).filter(|url| !url.is_empty());
    if spec.needs_base_url() && base_url.is_none() {
        bail!(
            "{name} needs the address of the service. Give it with --base-url, for example:\n  \
             octet account add {} --base-url http://localhost:11434/v1",
            spec.id
        );
    }
    let key = tokio::task::spawn_blocking(move || -> Result<String> {
        if key_stdin {
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            Ok(line)
        } else {
            Ok(rpassword::prompt_password(format!(
                "Paste your {name} key (it is not shown) and press Enter: "
            ))?)
        }
    })
    .await??;
    let key = key.trim().to_string();
    if key.is_empty() {
        bail!("No key was given, so no account was added.");
    }

    if !no_check {
        println!("Checking the key with {name}…");
        let access = ApiAccess { key: key.clone(), base_url: base_url.clone() };
        let models = octet_backend::api::models::list(spec, &access).await.map_err(|err| {
            anyhow!("{err:#}\nNo account was added. (To add it without this check, use --no-check.)")
        })?;
        println!("The key works: {} models are available.", models.len());
    }

    let (client, _) = octet_engine::connect(paths).await?;
    let accounts = client.accounts().await?;
    let label =
        label.map(|label| label.trim().to_string()).filter(|label| !label.is_empty()).unwrap_or_else(|| {
            let others = accounts.iter().filter(|account| account.provider == spec.id).count();
            if others == 0 {
                name.to_string()
            } else {
                format!("{name} {}", others + 1)
            }
        });

    // The key is stored first, under the id the account is about to get,
    // so the engine finds it the moment the account exists.
    let id = octet_core::new_id();
    let (store_paths, store_id, store_key) = (paths.clone(), id.clone(), key);
    tokio::task::spawn_blocking(move || secrets::set_api_key(&store_paths, &store_id, &store_key))
        .await?
        .map_err(|err| anyhow!("The key could not be stored on this computer: {err:#}"))?;
    let added = client
        .add_account(NewAccount {
            provider: spec.id.to_string(),
            kind: AccountKind::ApiKey,
            label,
            id: Some(id.clone()),
            profile_dir: None,
            identity: None,
            base_url,
        })
        .await;
    let account = match added {
        Ok(account) => account,
        Err(err) => {
            let _ = secrets::clear_api_key(paths, &id);
            return Err(err);
        }
    };
    println!("Connected {name} account \"{}\". See its models with: octet models", account.label);
    Ok(())
}

/// Where a problem with Octet is reported.
const ISSUES: &str = "https://github.com/AceRifle/octet/issues";

/// How a subscription account is to be connected.
#[derive(Clone, Copy)]
struct How {
    /// Use the login this computer already has.
    existing: bool,
    /// The person is not at this computer.
    device: bool,
    /// The provider's own program talks in this terminal.
    terminal: bool,
    /// Install a missing program without asking first.
    install: bool,
}

/// What is typed into this terminal, line by line, read by one thread of
/// its own that is started when a line is first wanted. A read from a
/// terminal cannot be taken back, so [`Typed::enter`] is how whoever comes
/// next (the terminal screen, which wants the keyboard to itself) makes
/// sure that nothing is still reading.
#[derive(Default)]
struct Typed {
    lines: Option<mpsc::UnboundedReceiver<String>>,
    last: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Typed {
    fn lines(&mut self) -> &mut mpsc::UnboundedReceiver<String> {
        let last = self.last.clone();
        self.lines.get_or_insert_with(|| {
            let (typed, lines) = mpsc::unbounded_channel();
            std::thread::spawn(move || {
                for line in std::io::stdin().lines() {
                    let Ok(line) = line else { break };
                    // The line after `enter` was asked for is the last one read.
                    let stop = last.load(std::sync::atomic::Ordering::SeqCst);
                    if typed.send(line).is_err() || stop {
                        break;
                    }
                }
            });
            lines
        })
    }

    /// Wait for Enter. Nothing reads from the terminal after that.
    async fn enter(&mut self) {
        self.last.store(true, std::sync::atomic::Ordering::SeqCst);
        match self.lines.as_mut() {
            Some(lines) => {
                lines.recv().await;
            }
            None => {
                let _ = tokio::task::spawn_blocking(|| std::io::stdin().read_line(&mut String::new())).await;
            }
        }
    }
}

/// What a person signing in is told, from what the provider's program said.
fn explain(step: &SignInStep, name: &str) -> String {
    let mut said = String::new();
    match (&step.address, &step.show_code) {
        // A page to open and a code to type in there.
        (Some(address), Some(code)) => {
            said.push_str(&format!(
                "Open this page on any device and sign in to {name}:\n\n  {address}\n\n\
                 Then enter this code there:\n\n  {code}\n"
            ));
        }
        // The page it opened ends with a code to paste here.
        (Some(address), None) if step.opened && step.ends_with_code => {
            said.push_str(&format!(
                "Your browser opens: sign in to {name} there. The page then shows a code: paste it here \
                 and press Enter.\n\nSigning in on another device? Open this page there instead:\n\n  \
                 {address}\n"
            ));
        }
        (address, _) if step.opened => {
            said.push_str("Your browser opens: approve the sign-in there.\n");
            match (address, &step.local_address) {
                (Some(address), _) if step.wants_code => said.push_str(&format!(
                    "\nNo browser, or signing in on another device? Open this page instead:\n\n  \
                     {address}\n\nIt shows a code when you have approved. Paste the code here and \
                     press Enter.\n"
                )),
                (_, Some(local)) => said.push_str(&format!(
                    "\nIf no browser opened, open this page on this computer:\n\n  {local}\n"
                )),
                _ => {}
            }
        }
        (Some(address), None) => {
            said.push_str(&format!(
                "Open this page on any device and approve the sign-in to {name}:\n\n  {address}\n"
            ));
            if step.wants_code {
                said.push_str(
                    "\nIt shows a code when you have approved. Paste the code here and press Enter.\n",
                );
            }
        }
        // It was over before there was anything to show.
        (None, _) => {}
    }
    said
}

/// Sign in through the engine: it follows the provider's own sign-in
/// program, this terminal shows where to go and passes a pasted code on.
#[allow(clippy::too_many_arguments)]
async fn add_guided(
    client: &Client,
    mut notifications: Notifications,
    spec: &ProviderSpec,
    label: Option<String>,
    device: bool,
    account: Option<String>,
    again: Option<String>,
    typed: &mut Typed,
) -> Result<()> {
    println!("Signing in to {} with its own sign-in.\n", spec.name);
    let is_again = again.is_some();
    let step = match (again, account) {
        (Some(again), _) => client.sign_in_again(spec.id, &again, device).await?,
        (None, None) => client.sign_in_start(spec.id, label, device).await?,
        // Under the id the subscription has on another computer.
        (None, Some(account)) => {
            let request = Request::SignInStart {
                provider: spec.id.to_string(),
                label,
                device,
                account: Some(account.trim().to_string()),
                // A terminal follows the code way only.
                code_free: false,
                again: None,
            };
            match client.request(request).await? {
                Response::SignIn(step) => step,
                _ => bail!("Octet's engine gave an answer Octet did not expect."),
            }
        }
    };
    let said = explain(&step, spec.name);
    if !said.is_empty() {
        println!("{said}\nWaiting for the sign-in to be finished… (Ctrl+C gives it up)");
    }
    crate::ctrl_c::heed();
    loop {
        tokio::select! {
            note = notifications.recv() => match note {
                Some(Notification::SignInDone { id, account, error, note, .. }) if id == step.id => {
                    let Some(account) = account else {
                        bail!("{}", error.unwrap_or_else(|| "The sign-in did not go through.".to_string()));
                    };
                    if is_again {
                        println!(
                            "Signed in again: {} account \"{}\" ({}).",
                            spec.name,
                            account.label,
                            account.identity.as_deref().unwrap_or("signed in")
                        );
                    } else {
                        println!(
                            "Connected {} account \"{}\" ({}).",
                            spec.name,
                            account.label,
                            account.identity.as_deref().unwrap_or("signed in")
                        );
                    }
                    if let Some(note) = note {
                        println!("{note}");
                    }
                    return Ok(());
                }
                // It did not take the code, and waits for another.
                Some(Notification::SignInSaid { id, text, .. }) if id == step.id => {
                    println!("{} says: {text}", spec.name);
                }
                Some(_) => {}
                None => bail!("Octet's engine stopped before the sign-in was finished. Try again."),
            },
            Some(code) = typed.lines().recv(), if step.wants_code => {
                if !code.trim().is_empty() {
                    client.sign_in_code(&step.id, code.trim()).await?;
                    println!("Passing the code on to {}…", spec.name);
                }
            }
            _ = tokio::signal::ctrl_c() => {
                let _ = client.sign_in_cancel(&step.id).await;
                if is_again {
                    bail!("The sign-in was given up.");
                }
                bail!("The sign-in was given up, so no account was added.");
            }
        }
    }
}

async fn sign_in_again(paths: &Paths, account: &str, device: bool, typed: &mut Typed) -> Result<()> {
    let (client, notifications) = octet_engine::connect(paths).await?;
    if !client.can("sign_in_again") {
        bail!("This Octet's engine is too old to sign an account in again. Restart Octet and try again.");
    }
    let found = find_account(&client.accounts().await?, account)?.clone();
    if found.kind == AccountKind::ApiKey {
        bail!("“{}” is an API key: there is no sign-in to do again.", found.label);
    }
    let Some(spec) = resolve_provider(&found.provider) else {
        bail!("Octet does not know a subscription called `{}`.", found.provider);
    };
    add_guided(&client, notifications, spec, None, device, None, Some(found.id), typed).await
}

/// How long `account add` waits for the engine to say how a program that
/// is not installed is installed.
const INSTALL_FACTS_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// What the engine says of `spec`'s program: how it is installed when it
/// is not installed and Octet can install it; None when it is installed
/// after all, or the engine says nothing of it in time.
async fn install_way(
    client: &Client,
    notifications: &mut Notifications,
    spec: &ProviderSpec,
) -> Option<octet_core::proto::InstallWay> {
    let found = client.provider_versions(false).await.ok()?;
    if let Some(version) = found.into_iter().find(|version| version.provider == spec.id) {
        return version.install;
    }
    // (Not looked for yet: the engine looks now and tells.)
    let deadline = tokio::time::Instant::now() + INSTALL_FACTS_WAIT;
    loop {
        match tokio::time::timeout_at(deadline, notifications.recv()).await {
            Ok(Some(Notification::ProviderVersion(version))) if version.provider == spec.id => {
                return version.install;
            }
            Ok(Some(_)) => {}
            _ => return None,
        }
    }
}

/// The question before an install, in the words the app uses too.
fn install_question(spec: &ProviderSpec, way: &octet_core::proto::InstallWay) -> String {
    let maker = spec.installer.as_ref().map_or("its maker", |installer| installer.maker);
    let mut text = format!(
        "{name} is not installed on this computer. Octet can install it with {maker}'s own installer:\n\n  \
         {command}\n\nIt is fetched from {from} and run on this computer, without administrator rights. \
         {name} lands in {lands}.",
        name = spec.name,
        command = way.command,
        from = way.from,
        lands = way.lands,
    );
    if let Some(changes) = &way.changes {
        text.push(' ');
        text.push_str(changes);
    }
    text.push('\n');
    text
}

/// `spec`'s program is not installed: install it with its maker's own
/// installer after a yes typed here (`yes`: `--install`, asked before), and
/// show what the installer prints. Err: it was not installed, and why (with
/// the hint as before, when nobody said yes).
async fn offer_install(
    client: &Client,
    notifications: &mut Notifications,
    spec: &ProviderSpec,
    yes: bool,
    typed: &mut Typed,
) -> Result<()> {
    use std::io::{IsTerminal, Write};
    let Some(way) = install_way(client, notifications, spec).await else {
        // Installed after all, or nothing known: as before.
        return Ok(());
    };
    let not_installed = match octet_backend::process::locate(spec) {
        Err(err) => err.to_string(),
        Ok(_) => return Ok(()),
    };
    if !yes {
        if !std::io::stdin().is_terminal() {
            bail!(
                "{not_installed}\nNobody is here to say yes. To let Octet install it without being asked: octet \
                 account add {} --install",
                spec.id
            );
        }
        println!("{}", install_question(spec, &way));
        print!("Install it now? [Y/n] ");
        let _ = std::io::stdout().flush();
        let answer = typed.lines().recv().await.unwrap_or_default();
        let answer = answer.trim().to_ascii_lowercase();
        if !(answer.is_empty() || answer == "y" || answer == "yes") {
            bail!("{} was not installed, so no account was added. {}", spec.name, spec.install_hint);
        }
    } else {
        println!("{}", install_question(spec, &way));
    }
    println!("Installing {}… (Ctrl+C stops it)", spec.name);
    client.provider_install(spec.id).await?;
    crate::ctrl_c::heed();
    let mut stopping = false;
    loop {
        tokio::select! {
            note = notifications.recv() => match note {
                Some(Notification::ProviderUpdate(progress)) if progress.provider == spec.id => {
                    for line in progress.lines {
                        println!("  {line}");
                    }
                    if let Some(end) = progress.end {
                        if !end.ok {
                            bail!("{}", end.text);
                        }
                        println!("{}\n", end.text);
                        return Ok(());
                    }
                }
                Some(_) => {}
                None => bail!("Octet's engine stopped before the install was finished."),
            },
            _ = tokio::signal::ctrl_c(), if !stopping => {
                stopping = true;
                println!("Stopping the install…");
                client.provider_install_cancel(spec.id).await?;
            }
        }
    }
}

async fn add(
    paths: &Paths,
    provider: &str,
    label: Option<String>,
    how: How,
    account: Option<String>,
    typed: &mut Typed,
) -> Result<()> {
    let How { existing, device, terminal, install } = how;
    let Some(spec) = resolve_provider(provider) else {
        let known: Vec<&str> =
            PROVIDERS.iter().map(|spec| spec.id).chain(API_PROVIDERS.iter().map(|spec| spec.id)).collect();
        bail!("Octet does not know a provider called `{provider}`. Available: {}", known.join(", "));
    };
    let (client, mut notifications) = octet_engine::connect(paths).await?;
    // A program that is not installed, and that Octet can install: after a yes.
    if spec.installer.is_some()
        && client.can("provider_install")
        && octet_backend::process::locate(spec).is_err()
    {
        offer_install(&client, &mut notifications, spec, install, typed).await?;
    }
    // Where the provider's sign-in can be followed without a terminal, the
    // engine does it: the same way as in the app, and the way it will be
    // done for another computer.
    if spec.guided_sign_in && !existing && !terminal && client.can("sign_in") {
        // A program with one sign-in for the computer that is signed in
        // already is connected as it is (below), not signed in again.
        let signed_in_already =
            !spec.has_profiles() && matches!(octet_accounts::identity(spec, None).await, Ok(Some(_)));
        if !signed_in_already {
            return add_guided(&client, notifications, spec, label, device, account, None, typed).await;
        }
    }
    if account.is_some() {
        bail!(
            "{} cannot be signed in under the id of another computer's account: that needs Octet's own \
             sign-in, which {} does not have here. Add it without --account.",
            spec.name,
            spec.name
        );
    }
    let accounts = client.accounts().await?;

    // A CLI with one login for the whole computer can only be connected
    // once. Connected already, this signs the computer in again (its
    // sign-in ran out, say), and the account stays as it is.
    let shared_login = !spec.has_profiles();
    let again = if shared_login {
        accounts.iter().find(|account| account.provider == spec.id).cloned()
    } else {
        None
    };
    if again.is_some() && existing {
        bail!("{}", octet_accounts::connected_already(spec));
    }
    if spec.untried {
        println!(
            "Octet has not been tried with the real {} program yet. If something does not work, \
             please report it at {ISSUES}\n",
            spec.name
        );
    }

    let id = octet_core::new_id();
    let profile_dir = if existing || shared_login {
        if again.is_none()
            && accounts.iter().any(|account| account.provider == spec.id && account.profile_dir.is_none())
        {
            bail!("The login this computer already has for {} is connected already.", spec.name);
        }
        None
    } else {
        Some(paths.profile_dir(&id))
    };

    if shared_login && !existing {
        let already = matches!(octet_accounts::identity(spec, None).await, Ok(Some(_)));
        // Signed in and connected: a second account is what was asked for.
        if already && again.is_some() {
            bail!("{}", octet_accounts::connected_already(spec));
        }
        if already {
            println!("{} is already signed in on this computer. Connecting that sign-in.", spec.name);
        } else if !spec.sign_in_args.is_empty() {
            println!("Signing in to {} with its own sign-in command. Follow what it says.\n", spec.name);
            let options = SignInOptions { device_code: device };
            tokio::task::spawn_blocking(move || octet_accounts::sign_in(spec, None, options)).await??;
        } else {
            println!("Starting {} so you can sign in.", spec.name);
            println!("  1. Sign in with your Google account in the browser window it opens");
            println!("     (on a computer without a browser it shows a link; open it elsewhere and paste the code).");
            println!("  2. When {} shows its own prompt, leave it with /quit or Ctrl+C.\n", spec.name);
            let options = SignInOptions { device_code: device };
            tokio::task::spawn_blocking(move || octet_accounts::sign_in(spec, None, options)).await??;
        }
    }

    if let Some(profile) = &profile_dir {
        if spec.is_acp() {
            println!("Signing in to {} with its own sign-in command. Follow what it says.\n", spec.name);
        } else {
            println!("Signing in to {}. Your browser will open; approve the sign-in there.", spec.name);
        }
        let options = SignInOptions { device_code: device };
        let profile_for_sign_in = profile.clone();
        let signed_in = tokio::task::spawn_blocking(move || {
            octet_accounts::sign_in(spec, Some(&profile_for_sign_in), options)
        })
        .await?;
        if let Err(err) = signed_in {
            let _ = octet_core::folder_link::remove_tree(profile);
            return Err(err);
        }
    }

    let identity = match octet_accounts::identity(spec, profile_dir.as_deref()).await {
        Ok(Some(identity)) => identity,
        outcome => {
            if let Some(profile) = &profile_dir {
                let _ = octet_core::folder_link::remove_tree(profile);
            }
            if let Err(err) = outcome {
                // Antigravity's own sentence already says what happened.
                if err.is::<octet_backend::antigravity::CouldNotTell>() {
                    return Err(err);
                }
                return Err(err.context(format!("could not check the {} sign-in", spec.name)));
            }
            if existing {
                bail!(
                    "This computer has no {} login yet. Leave out --existing to sign in through Octet.",
                    spec.name
                );
            }
            bail!("The sign-in was not completed, so no account was added.");
        }
    };
    if let Some(account) = again {
        println!("Signed in to {} again. The account \"{}\" uses this sign-in.", spec.name, account.label);
        return Ok(());
    }

    // Default name: the part of the identity before any plan, e.g. the email.
    let label = label
        .filter(|label| !label.trim().is_empty())
        .unwrap_or_else(|| octet_accounts::default_label(spec, &identity, &accounts));
    let account = client
        .add_account(NewAccount {
            provider: spec.id.to_string(),
            kind: AccountKind::Subscription,
            label,
            id: Some(id),
            profile_dir,
            identity: Some(identity),
            base_url: None,
        })
        .await?;
    println!(
        "Connected {} account \"{}\" ({}).",
        spec.name,
        account.label,
        account.identity.as_deref().unwrap_or("signed in")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use octet_backend::provider::{CLAUDE, CODEX};
    use octet_core::proto::InstallWay;

    use super::*;

    fn missing(provider: &str, install: Option<InstallWay>, page: Option<&str>) -> ProviderVersion {
        ProviderVersion {
            provider: provider.into(),
            install,
            page: page.map(str::to_string),
            ..Default::default()
        }
    }

    fn way(changes: Option<&str>) -> InstallWay {
        InstallWay {
            command: "curl -fsSL https://chatgpt.com/codex/install.sh | sh".into(),
            from: "https://chatgpt.com/codex/install.sh".into(),
            lands: "~/.local/bin".into(),
            changes: changes.map(str::to_string),
        }
    }

    #[test]
    fn the_list_names_the_programs_that_are_not_installed_with_how() {
        let versions = [
            ProviderVersion {
                provider: "claude".into(),
                installed: Some("2.1.400".into()),
                ..Default::default()
            },
            missing("codex", Some(way(None)), None),
            missing("cursor", None, Some("https://cursor.com/docs/cli/installation")),
            // A program that is there but whose version is not known: not listed.
            ProviderVersion { provider: "opencode".into(), ..Default::default() },
        ];
        let here = versions_text(&versions, "");
        let lines: Vec<&str> = here.lines().collect();
        assert_eq!(
            lines,
            [
                "",
                "The AI programs:",
                "  Claude Code   2.1.400",
                "  Codex         not installed: install it and sign in with: octet account add codex",
                "  Cursor        not installed: see https://cursor.com/docs/cli/installation",
            ]
        );
        // On another computer: installed from the app there, not with `account add`.
        let there = versions_text(&versions, " on Server");
        assert!(there.contains("The AI programs on Server:"), "{there}");
        assert!(
            there.contains("  Codex         not installed: install it in Octet's app (Settings, Accounts)"),
            "{there}"
        );
        // While it is being installed.
        let mut busy = missing("codex", Some(way(None)), None);
        busy.busy = true;
        assert!(versions_text(&[busy], "").contains("  Codex         not installed: being installed"));
    }

    #[test]
    fn the_question_says_the_command_the_address_where_it_lands_and_what_else_changes() {
        let asked =
            install_question(&CODEX, &way(Some("It adds ~/.local/bin to PATH in your shell's profile.")));
        assert_eq!(
            asked,
            "Codex is not installed on this computer. Octet can install it with OpenAI's own installer:\n\n  \
             curl -fsSL https://chatgpt.com/codex/install.sh | sh\n\nIt is fetched from \
             https://chatgpt.com/codex/install.sh and run on this computer, without administrator rights. \
             Codex lands in ~/.local/bin. It adds ~/.local/bin to PATH in your shell's profile.\n"
        );
        let asked = install_question(&CLAUDE, &way(None));
        assert!(
            asked.starts_with(
                "Claude Code is not installed on this computer. Octet can install it with Anthropic's own installer:"
            ),
            "{asked}"
        );
        assert!(asked.ends_with("Claude Code lands in ~/.local/bin.\n"), "{asked}");
    }
}
