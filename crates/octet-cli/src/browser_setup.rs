//! `octet browser status | install | remove`: which browser the threads'
//! AI uses on a computer, and Google's browser for testing downloaded into
//! Octet's own folder there when it has none. Everything goes through the
//! engine (so `--on <machine>` works too); the browser's helper does the
//! download.

use std::io::{BufRead, IsTerminal, Write};

use anyhow::{bail, Result};
use clap::Subcommand;
use octet_core::paths::Paths;
use octet_core::proto::{BrowserInstall, BrowserInstallStep, BrowserStatus, Notification, Request, Response};

use crate::reach;

#[derive(Subcommand)]
pub enum BrowserAction {
    /// Which browser the threads' AI uses on this computer and why, the one
    /// Octet downloaded, and what the computer lacks for it.
    Status {
        /// Print it as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Download Google's browser for testing into Octet's own folder, for a
    /// computer that has no browser of its own. It comes from Google, and
    /// the size is shown before anything is downloaded.
    Install {
        /// Do not ask first.
        #[arg(long)]
        yes: bool,
    },
    /// Delete the browser Octet downloaded (never a browser installed on
    /// the computer, never what a browser kept).
    Remove {
        /// Do not ask first.
        #[arg(long)]
        yes: bool,
    },
}

pub async fn run(paths: &Paths, action: BrowserAction) -> Result<()> {
    let (client, notifications) = reach::connect(paths).await?;
    let status = status(&client).await?;
    match action {
        BrowserAction::Status { json } => {
            if json {
                println!("{}", serde_json::to_string_pretty(&status)?);
            } else {
                print!("{}", described(&status));
            }
            Ok(())
        }
        BrowserAction::Install { yes } => install(&client, notifications, status, yes).await,
        BrowserAction::Remove { yes } => remove(&client, status, yes).await,
    }
}

async fn status(client: &octet_engine::Client) -> Result<BrowserStatus> {
    answered(client.request(Request::BrowserStatus {}).await?)
}

fn answered(response: Response) -> Result<BrowserStatus> {
    match response {
        Response::BrowserStatus(status) => Ok(status),
        _ => bail!("Octet's engine gave an answer Octet did not expect. Is it older than this command? Update Octet."),
    }
}

/// Bytes as a person reads them ("215 MB").
fn megabytes(bytes: u64) -> String {
    format!("{} MB", (bytes + 500_000) / 1_000_000)
}

/// Which browsers are looked for, in order, on this kind of system.
fn order(system: &str) -> &'static str {
    if system == "windows" {
        "Octet looks for Microsoft Edge first, then Google Chrome, then the browser it downloaded."
    } else {
        "Octet looks for Google Chrome first, then Chromium (not the Snap package), then the browser it downloaded."
    }
}

fn step_name(step: BrowserInstallStep) -> &'static str {
    match step {
        BrowserInstallStep::Fetching => "downloading",
        BrowserInstallStep::Checking => "checking",
        BrowserInstallStep::Unpacking => "unpacking",
        BrowserInstallStep::Done => "done",
        BrowserInstallStep::Failed => "failed",
        BrowserInstallStep::Cancelled => "stopped",
    }
}

/// How far a download is, in one line.
fn progress_line(install: &BrowserInstall) -> String {
    let step = step_name(install.step);
    if install.total > 0 && !install.step.ended() {
        let percent = install.have.saturating_mul(100) / install.total.max(1);
        format!("{step}: {} of {} ({percent}%)", megabytes(install.have), megabytes(install.total))
    } else {
        step.to_string()
    }
}

/// The status as text.
pub(crate) fn described(status: &BrowserStatus) -> String {
    let mut text = String::new();
    let line = |text: &mut String, line: &str| {
        text.push_str(line);
        text.push('\n');
    };
    if let Some(cannot) = &status.cannot {
        line(&mut text, cannot);
    }
    match &status.using {
        Some(using) => {
            let version = using.version.as_deref().map(|version| format!(" {version}")).unwrap_or_default();
            let whose = if using.kind == "downloaded" { ", downloaded by Octet" } else { "" };
            line(&mut text, &format!("Octet's threads use {}{version}{whose}:", using.name));
            line(&mut text, &format!("  {}", using.path.display()));
            line(&mut text, order(&status.system));
        }
        None => {
            line(&mut text, "No browser was found on this computer.");
            line(&mut text, order(&status.system));
        }
    }
    if let Some(downloaded) = &status.downloaded {
        if status.using.as_ref().is_none_or(|using| using.kind != "downloaded") {
            let version = downloaded.version.as_deref().unwrap_or("of an unknown version");
            line(&mut text, &format!("Octet's own downloaded browser is here too ({version}):"));
            line(&mut text, &format!("  {}", downloaded.path.display()));
        }
    }
    if let Some(offer) = &status.offer {
        let from = format!(
            "Google Chrome for Testing {} ({}, about {} once unpacked)",
            offer.version,
            megabytes(offer.bytes),
            megabytes(offer.unpacked)
        );
        match &status.downloaded {
            Some(downloaded) if offer.newer => line(
                &mut text,
                &format!(
                    "A newer version can be downloaded: {from}, in place of {}. Run: octet browser install",
                    downloaded.version.as_deref().unwrap_or("the one here")
                ),
            ),
            Some(_) => line(&mut text, "The browser Octet downloaded is the newest it offers."),
            None if status.using.is_none() => line(
                &mut text,
                &format!(
                    "Octet can download {from} from Google into its own folder. Run: octet browser install"
                ),
            ),
            None => {}
        }
    }
    if let Some(installing) = &status.installing {
        match installing.step {
            BrowserInstallStep::Failed => line(
                &mut text,
                &format!(
                    "The last download failed: {}",
                    installing.error.as_deref().unwrap_or("for a reason not said.")
                ),
            ),
            BrowserInstallStep::Done | BrowserInstallStep::Cancelled => {}
            _ => line(&mut text, &format!("A download is under way, {}.", progress_line(installing))),
        }
    }
    if !status.lacks.is_empty() {
        line(&mut text, "");
        line(&mut text, "What this computer lacks for the downloaded browser:");
        for lack in &status.lacks {
            line(&mut text, &format!("  {}", lack.text));
            if let Some(run) = &lack.run {
                for command in run.lines() {
                    line(&mut text, &format!("    {command}"));
                }
            }
        }
        line(&mut text, "Then check again: octet browser status");
    }
    for note in &status.notes {
        line(&mut text, "");
        line(&mut text, note);
    }
    text
}

/// Ask a yes-or-no question at the terminal.
fn confirmed(question: &str, yes: bool, how: &str) -> Result<bool> {
    if yes {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        bail!("Nobody is here to say yes. To do it without being asked: {how}");
    }
    print!("{question} [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

async fn install(
    client: &octet_engine::Client,
    mut notifications: octet_engine::Notifications,
    status: BrowserStatus,
    yes: bool,
) -> Result<()> {
    if let Some(cannot) = &status.cannot {
        bail!("{cannot}");
    }
    let Some(offer) = &status.offer else {
        bail!("Octet has no browser to download for this kind of computer.");
    };
    let running = status.installing.as_ref().is_some_and(|installing| !installing.step.ended());
    if !running {
        if let Some(downloaded) = &status.downloaded {
            if !offer.newer {
                println!(
                    "The browser Octet downloaded is here already, and it is the newest Octet offers ({}).",
                    downloaded.version.as_deref().unwrap_or("its version is not known")
                );
                return Ok(());
            }
        }
        if let Some(using) = status.using.as_ref().filter(|using| using.kind != "downloaded") {
            println!(
                "Octet uses {} on this computer already: a downloaded browser is used only when it is not there.",
                using.name
            );
        }
        let machine = if status.machine.is_empty() { "this computer" } else { &status.machine };
        println!(
            "Octet will download Google Chrome for Testing {} from Google ({}), {}, into its own folder on {machine}. \
             It takes about {} once unpacked, and it is used only by Octet.",
            offer.version,
            offer.from,
            megabytes(offer.bytes),
            megabytes(offer.unpacked)
        );
        for note in &status.notes {
            println!("\n{note}");
        }
        println!();
        if !confirmed("Download it?", yes, "octet browser install --yes")? {
            println!("Nothing was downloaded.");
            return Ok(());
        }
        answered(client.request(Request::BrowserInstall {}).await?)?;
    } else {
        println!("A download is under way already; following it.");
    }
    let terminal = std::io::stdout().is_terminal();
    let mut cancelled = false;
    let mut last_shown = String::new();
    crate::ctrl_c::heed();
    loop {
        tokio::select! {
            note = notifications.recv() => match note {
                Some(Notification::BrowserInstall(install)) => {
                    match install.step {
                        BrowserInstallStep::Done => {
                            if terminal { println!(); }
                            println!("The browser is in place. The next page a thread opens uses it.");
                            // What a Linux server lacks for it is said now.
                            let after = status_after(client).await;
                            if let Some(after) = after.filter(|after| !after.lacks.is_empty()) {
                                print!("\n{}", described(&BrowserStatus { notes: Vec::new(), ..after }));
                            }
                            return Ok(());
                        }
                        BrowserInstallStep::Cancelled => {
                            if terminal { println!(); }
                            bail!("{}", octet_browser::download::CANCELLED);
                        }
                        BrowserInstallStep::Failed => {
                            if terminal { println!(); }
                            bail!("{}", install.error.unwrap_or_else(|| "The download failed. Nothing was installed.".into()));
                        }
                        _ => {
                            let shown = progress_line(&install);
                            if terminal {
                                print!("\r{shown}          ");
                                let _ = std::io::stdout().flush();
                            } else {
                                // One line per tenth, not a flood.
                                let tenth = format!("{}{}", step_name(install.step), install.have * 10 / install.total.max(1));
                                if tenth != last_shown {
                                    println!("{shown}");
                                    last_shown = tenth;
                                }
                            }
                        }
                    }
                }
                Some(_) => {}
                None => bail!("Octet's engine stopped before the download was finished. Nothing was installed."),
            },
            _ = tokio::signal::ctrl_c() => {
                if cancelled {
                    bail!("Left without waiting: the download is being stopped.");
                }
                cancelled = true;
                if terminal { println!(); }
                println!("Stopping the download…");
                let _ = client.request(Request::BrowserInstallCancel {}).await;
            }
        }
    }
}

async fn status_after(client: &octet_engine::Client) -> Option<BrowserStatus> {
    status(client).await.ok()
}

async fn remove(client: &octet_engine::Client, status: BrowserStatus, yes: bool) -> Result<()> {
    let Some(downloaded) = &status.downloaded else {
        println!("Octet has not downloaded a browser on this computer, so there is nothing to remove.");
        return Ok(());
    };
    println!(
        "This deletes the browser Octet downloaded ({}), at:\n  {}\nTabs open in it close first. Browsers \
         installed on this computer, and the sign-ins a browser kept, are not touched.",
        downloaded.version.as_deref().unwrap_or("of an unknown version"),
        downloaded.path.display()
    );
    if !confirmed("Remove it?", yes, "octet browser remove --yes")? {
        println!("Nothing was removed.");
        return Ok(());
    }
    let after = answered(client.request(Request::BrowserRemove {}).await?)?;
    println!("The browser Octet downloaded was removed.");
    if after.using.is_none() {
        println!("No browser is left on this computer for the threads' AI. To download it again: octet browser install");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use octet_core::proto::{BrowserFound, BrowserLack, BrowserOffer};

    use super::*;

    fn offer(newer: bool) -> BrowserOffer {
        BrowserOffer {
            version: "158.0.8127.36".into(),
            bytes: 214_927_656,
            unpacked: 470_514_394,
            from: "https://storage.googleapis.com/x.zip".into(),
            newer,
        }
    }

    #[test]
    fn the_status_says_which_browser_and_why() {
        let edge = BrowserStatus {
            using: Some(BrowserFound {
                kind: "edge".into(),
                name: "Microsoft Edge".into(),
                path: PathBuf::from(r"C:\PF\Microsoft\Edge\Application\msedge.exe"),
                version: Some("142.0.3595.53".into()),
            }),
            offer: Some(offer(false)),
            system: "windows".into(),
            ..BrowserStatus::default()
        };
        let text = described(&edge);
        assert!(text.starts_with("Octet's threads use Microsoft Edge 142.0.3595.53:\n"), "{text}");
        assert!(text.contains("Octet looks for Microsoft Edge first"), "{text}");
        assert!(!text.contains("octet browser install"), "nothing is offered while Edge is there: {text}");

        let none = BrowserStatus {
            offer: Some(offer(false)),
            notes: vec!["A note.".into()],
            system: "linux".into(),
            ..BrowserStatus::default()
        };
        let text = described(&none);
        assert!(text.starts_with("No browser was found on this computer.\n"), "{text}");
        assert!(
            text.contains("Google Chrome for Testing 158.0.8127.36 (215 MB, about 471 MB once unpacked)"),
            "{text}"
        );
        assert!(text.contains("Run: octet browser install"));
        assert!(text.ends_with("\nA note.\n"));

        let downloaded = BrowserFound {
            kind: "downloaded".into(),
            name: "Google Chrome for Testing".into(),
            path: PathBuf::from("/home/sam/.octet/browser/chrome-linux64/chrome"),
            version: Some("157.0.1.2".into()),
        };
        let older = BrowserStatus {
            using: Some(downloaded.clone()),
            downloaded: Some(downloaded),
            offer: Some(offer(true)),
            lacks: vec![BrowserLack {
                kind: "sandbox".into(),
                text: "AppArmor keeps it from its sandbox.".into(),
                run: Some("sudo tee /etc/apparmor.d/octet-browser\nsudo apparmor_parser -r x".into()),
            }],
            system: "linux".into(),
            ..BrowserStatus::default()
        };
        let text = described(&older);
        assert!(
            text.starts_with(
                "Octet's threads use Google Chrome for Testing 157.0.1.2, downloaded by Octet:\n"
            ),
            "{text}"
        );
        assert!(text.contains("A newer version can be downloaded"), "{text}");
        assert!(text.contains("in place of 157.0.1.2"), "{text}");
        assert!(
            text.contains("    sudo tee /etc/apparmor.d/octet-browser\n    sudo apparmor_parser -r x\n"),
            "{text}"
        );
        assert!(!text.contains("Octet's own downloaded browser is here too"), "it is the one used: {text}");

        let root = BrowserStatus {
            cannot: Some(
                "The browser cannot run as the root user. Run Octet as an ordinary user to use it.".into(),
            ),
            system: "linux".into(),
            ..BrowserStatus::default()
        };
        let text = described(&root);
        assert!(text.starts_with("The browser cannot run as the root user."), "{text}");
        assert!(!text.contains("octet browser install"), "no download is offered to root: {text}");
    }

    #[test]
    fn progress_is_said_in_megabytes() {
        let install = BrowserInstall {
            step: BrowserInstallStep::Fetching,
            have: 107_000_000,
            total: 214_927_656,
            version: "1".into(),
            error: None,
        };
        assert_eq!(progress_line(&install), "downloading: 107 MB of 215 MB (49%)");
        assert_eq!(progress_line(&BrowserInstall { step: BrowserInstallStep::Done, ..install }), "done");
    }
}
