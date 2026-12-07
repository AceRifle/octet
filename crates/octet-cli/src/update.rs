//! `octet update` and `octet install`.
//!
//! Versions are installed side by side and nothing that is running is ever
//! replaced, so updating is safe while threads are working: they finish
//! their current step on the old version and carry on with the new one.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::Args;
use octet_accounts::secrets;
use octet_core::paths::Paths;
use octet_update::install;
use octet_update::release::Source;

#[derive(Args)]
pub struct UpdateArgs {
    /// Only say whether a newer version exists.
    #[arg(long)]
    check: bool,
    /// Store an optional GitHub access token for update checks.
    #[arg(long, hide = true)]
    set_token: bool,
    /// Forget any stored GitHub access token.
    #[arg(long, hide = true)]
    clear_token: bool,
    /// Install from a downloaded file instead of from GitHub.
    #[arg(long, hide = true, requires_all = ["signature", "as_version"])]
    from_file: Option<PathBuf>,
    /// File holding the signature for `--from-file`.
    #[arg(long, hide = true)]
    signature: Option<PathBuf>,
    /// Version to install with `--from-file`.
    #[arg(long, hide = true)]
    as_version: Option<String>,
}

impl UpdateArgs {
    /// Options that read or write files/tokens on this computer itself cannot
    /// be sent to another computer through `--on`.
    pub fn is_local_only(&self) -> bool {
        self.set_token || self.clear_token || self.from_file.is_some()
    }
}

pub async fn run(paths: &Paths, args: UpdateArgs) -> Result<()> {
    if let Some(name) = crate::reach::machine() {
        return run_remote(paths, &name, args.check).await;
    }
    if args.clear_token {
        secrets::clear_update_token(paths)?;
        println!("Access token forgotten.");
        return Ok(());
    }
    if args.set_token {
        println!(
            "Octet releases are public and do not require a token. To avoid GitHub API rate limits\n\
             (or to check a custom private fork), paste a read-only token below."
        );
        let token = rpassword::prompt_password("Paste the token (it will not be shown): ")?;
        if token.trim().is_empty() {
            bail!("No token was entered.");
        }
        secrets::set_update_token(paths, &token)?;
        println!("Token stored. Checking for updates…");
    }

    let installed = match (&args.from_file, &args.signature, &args.as_version) {
        (Some(file), Some(signature), Some(version)) => {
            let signature = std::fs::read_to_string(signature).context("cannot read the signature file")?;
            install::install_verified(
                paths,
                version,
                file,
                signature.trim(),
                &public_key(),
                octet_update::TARGET,
            )?;
            version.trim_start_matches('v').to_string()
        }
        _ => {
            let paths_for_check = paths.clone();
            let check = args.check;
            let outcome = tokio::task::spawn_blocking(move || from_github(&paths_for_check, check)).await??;
            match outcome {
                Some(version) => version,
                None => return Ok(()),
            }
        }
    };

    finish(paths).await?;
    println!(
        "Octet {installed} is installed. Open windows switch over by themselves; working threads carry on."
    );
    Ok(())
}

/// Returns the version that was installed, or `None` when there was nothing
/// to do.
fn from_github(paths: &Paths, check_only: bool) -> Result<Option<String>> {
    let source = Source::new(secrets::update_token(paths));
    let release = source.latest()?;
    let current = octet_core::version();
    if !octet_update::is_newer(release.version(), current) {
        println!("Octet is up to date (version {current}).");
        return Ok(None);
    }
    if check_only {
        println!("Update available: {current} → {}. Install it with: octet update", release.version());
        return Ok(None);
    }
    println!("Updating Octet {current} → {} …", release.version());
    source.download_and_install(paths, &release)?;
    Ok(Some(release.version().to_string()))
}

/// The key release files are checked against. Fixed in a released Octet;
/// only a test build may be told to trust another key. (Also what the keeper
/// of the phone app checks with: `phone_app.rs`.)
pub(crate) fn public_key() -> String {
    octet_update::release::public_key()
}

/// Restart the coordinator (and Connect's hub, if running) on the new version.
/// Threads are not touched.
pub(crate) async fn finish(paths: &Paths) -> Result<()> {
    if octet_engine::stop_engine(paths, true).await? {
        octet_engine::client::start_engine(paths)?;
    }
    let _ = crate::connect::restart_if_running(paths).await;
    Ok(())
}

/// Check for or install an Octet update on another computer reached via `--on`.
async fn run_remote(paths: &Paths, name: &str, check_only: bool) -> Result<()> {
    let (client, _) = crate::reach::connect(paths).await?;
    if !client.can("self_update") {
        bail!(
            "Octet on {name} (version {}) is too old to update from here. \
             Run `octet update` on {name} once; after that it can update from here and on its own.",
            client.engine_version()
        );
    }
    if check_only {
        let status = client.octet_update_check(true).await?;
        match status.available {
            Some(newer) => println!(
                "Update available on {name}: {} → {newer}. Install it with: octet --on {name} update",
                status.current
            ),
            None => println!("Octet on {name} is up to date (version {}).", status.current),
        }
        return Ok(());
    }
    println!("Updating Octet on {name}…");
    let status = client.octet_update().await?;
    match status.installed {
        Some(ver) => println!("Octet {ver} is installed on {name} and restarting. Running threads carry on."),
        None => println!("Octet on {name} is already up to date (version {}).", status.current),
    }
    Ok(())
}

/// Check for an update in the background and remember the answer. Used by
/// the terminal UI for its "update available" notice. Never fails loudly.
pub fn check_quietly(paths: &Paths) -> Option<String> {
    let source = Source::new(secrets::update_token(paths));
    octet_update::release::check_if_due(paths, &source)
}

/// Download and install the newest release without printing anything.
/// Returns the new version.
pub fn install_latest(paths: &Paths) -> Result<String> {
    let source = Source::new(secrets::update_token(paths));
    let release = source.latest()?;
    if !octet_update::is_newer(release.version(), octet_core::version()) {
        bail!("Octet is already up to date.");
    }
    source.download_and_install(paths, &release)?;
    Ok(release.version().to_string())
}

#[derive(Args)]
pub struct InstallArgs {
    /// Also add Octet's folder to your PATH so `octet` works in any terminal.
    #[arg(long)]
    add_to_path: bool,
}

/// Put this very program in Octet's own folder so it can keep itself up to
/// date. Run once after downloading Octet.
pub fn install(paths: &Paths, args: InstallArgs) -> Result<()> {
    paths.ensure()?;
    let me = std::env::current_exe()?;
    install::install_unchecked(paths, octet_core::VERSION, &me)?;
    // So that Windows lists Octet among the installed apps, with a way to
    // remove it. (The desktop app does the same when it sets itself up.)
    octet_update::uninstall::register(paths, octet_core::VERSION);
    let bin = paths.bin_dir();
    println!("Octet {} installed in {}", octet_core::VERSION, paths.root().display());
    if install::on_path(&bin) {
        println!("`octet` is ready to use.");
    } else if args.add_to_path {
        install::add_to_path(&bin)?;
        println!("Added {} to your PATH. Open a new terminal and type: octet", bin.display());
    } else {
        println!("To use `octet` from any terminal, add this folder to your PATH:\n  {}", bin.display());
        println!("or let Octet do it: \"{}\" install --add-to-path", me.display());
    }
    Ok(())
}
