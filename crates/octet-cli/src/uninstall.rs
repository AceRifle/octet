//! `octet uninstall`: take Octet off this computer.
//!
//! Everything that is running is stopped first (threads, terminals, the
//! engine, open windows). Then what installing put outside Octet's folder is
//! undone, and the program files are removed. Chats, accounts and settings
//! stay unless `--everything` is given.

use std::io::{BufRead, IsTerminal, Write};

use anyhow::{bail, Result};
use clap::Args;
use octet_accounts::secrets;
use octet_core::model::AccountKind;
use octet_core::paths::Paths;
use octet_update::uninstall;

#[derive(Args)]
pub struct UninstallArgs {
    /// Also delete your chats, accounts, keys, settings and the threads' own
    /// copies of your projects.
    #[arg(long)]
    everything: bool,
    /// Do not ask first.
    #[arg(long, short = 'y')]
    yes: bool,
    /// Started from the system's list of installed apps: wait for a key at
    /// the end, so that the window can be read before it closes.
    #[arg(long, hide = true)]
    from_system: bool,
}

/// What is said before anything is removed.
fn warning(paths: &Paths, everything: bool) -> String {
    let home = paths.root().display();
    let mut text = format!(
        "This removes Octet from this computer: the program in {home}, the `octet` command, its \
         shortcuts and its entry among the installed apps.\nThreads that are working are stopped.\n"
    );
    text.push_str(&crate::connect::uninstall_warning(paths, everything));
    if everything {
        text.push_str(
            "Your chats, accounts, stored keys, settings, and your own skills, agents and commands are \
             deleted too, and so are the threads' own copies of your projects (what was committed there \
             stays in the project, on its branch; what was not is lost), the sign-ins the browser kept for \
             projects, and the files pages downloaded.\n",
        );
    } else {
        text.push_str(&format!(
            "Your chats, accounts and settings, the sign-ins the browser kept for projects, and the files \
             pages downloaded are kept in {home}, for when you install Octet again. (To delete those as \
             well: octet uninstall --everything)\n"
        ));
    }
    text.push_str("The browser Octet downloaded is removed either way; browsers installed on this computer are not touched.\n");
    text
}

fn confirmed(args: &UninstallArgs) -> Result<bool> {
    if args.yes {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        bail!("Nobody is here to say yes. To remove Octet without being asked: octet uninstall --yes");
    }
    print!("Remove Octet? [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

pub async fn run(paths: &Paths, args: UninstallArgs) -> Result<()> {
    let outcome = remove(paths, &args).await;
    if args.from_system {
        if let Err(err) = &outcome {
            eprintln!("octet: {err:#}");
        }
        print!("Press Enter to close this window.");
        let _ = std::io::stdout().flush();
        let _ = std::io::stdin().lock().read_line(&mut String::new());
        return Ok(());
    }
    outcome
}

async fn remove(paths: &Paths, args: &UninstallArgs) -> Result<()> {
    if !paths.root().is_dir() {
        println!("Octet is not installed in {}.", paths.root().display());
        return Ok(());
    }
    print!("{}", warning(paths, args.everything));
    if !confirmed(args)? {
        println!("Nothing was removed.");
        return Ok(());
    }

    // Octet Connect, where this computer runs it: stopped, no longer
    // started with the computer, and what setup switched on in Tailscale
    // switched off.
    crate::connect::leave_the_system(paths).await;

    // Stop everything, and learn what there was to clean up after.
    let (accounts, threads) = match octet_engine::quit_all(paths).await {
        Ok(found) => found,
        Err(err) => {
            eprintln!("Octet's engine could not be reached ({err:#}); carrying on.");
            Default::default()
        }
    };
    // The browser's helper was told too: it closes its browsers before it
    // leaves, and their files can only go after.
    let for_helper = paths.clone();
    let helper_gone = tokio::task::spawn_blocking(move || {
        crate::browser::wait_until_gone(&for_helper, std::time::Duration::from_secs(30))
    })
    .await
    .unwrap_or(false);
    if !helper_gone {
        eprintln!("The browser's helper has not stopped yet; carrying on.");
    }

    // The entry that starts Octet with the computer.
    if let Err(err) = octet_engine::forget_start_with_computer(paths) {
        eprintln!("The start-with-the-computer entry could not be removed: {err:#}");
    }
    // The service that keeps Octet on (Linux).
    if let Err(err) = octet_engine::forget_stay_on(paths) {
        eprintln!("The service that keeps Octet on could not be removed: {err:#}");
    }

    if args.everything {
        // Secrets kept outside Octet's folder (the system's key store).
        for account in accounts.iter().filter(|account| account.kind == AccountKind::ApiKey) {
            let _ = secrets::clear_api_key(paths, &account.id);
        }
        let _ = secrets::clear_update_token(paths);
        for key in ["hub", "device", "network"] {
            let _ = secrets::clear_connect_key(paths, key);
        }
        // The threads' own copies are known to their projects' git: taken
        // out properly, the projects are left tidy. Their branches stay.
        let copies: Vec<_> = threads.iter().filter_map(|thread| thread.meta.workspace.clone()).collect();
        if !copies.is_empty() {
            let _ = tokio::task::spawn_blocking(move || {
                for copy in copies {
                    if copy.root.exists() {
                        let _ = octet_workspace::remove_worktree(&copy.repo, &copy.root, true);
                    }
                }
            })
            .await;
        }
    }

    // What installing put outside Octet's folder.
    let for_system = paths.clone();
    let _ = tokio::task::spawn_blocking(move || uninstall::remove_from_system(&for_system)).await;

    // The files. On Windows the programs that are running right now (this
    // one among them) cannot go yet: a helper removes them in a moment.
    let left = uninstall::remove_now(&uninstall::targets(paths, args.everything));
    let kept_data = uninstall::has_data(paths);
    if left.is_empty() {
        uninstall::remove_home_if_empty(paths);
    } else {
        uninstall::remove_empty_holders(paths);
        finish_later(paths, &left)?;
    }

    if kept_data {
        println!(
            "Octet has been removed. Your chats, accounts and settings are still in {}; delete that folder \
             to remove them too.",
            paths.root().display()
        );
    } else {
        println!("Octet has been removed.");
    }
    Ok(())
}

#[cfg(windows)]
fn finish_later(paths: &Paths, left: &[std::path::PathBuf]) -> Result<()> {
    uninstall::remove_later(left, Some(paths.root())).map_err(|err| {
        anyhow::anyhow!(
            "The last program files could not be removed ({err}). Delete {} by hand.",
            paths.root().display()
        )
    })
}

#[cfg(not(windows))]
fn finish_later(paths: &Paths, left: &[std::path::PathBuf]) -> Result<()> {
    let names: Vec<String> = left.iter().map(|path| path.display().to_string()).collect();
    bail!(
        "These could not be removed; delete them by hand: {} (in {})",
        names.join(", "),
        paths.root().display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_warning_says_what_goes_and_what_stays() {
        let paths = Paths::at("/home/ann/.octet");
        let keep = warning(&paths, false);
        assert!(keep.contains("Threads that are working are stopped."), "{keep}");
        assert!(keep.contains("are kept in /home/ann/.octet"), "{keep}");
        assert!(keep.contains("octet uninstall --everything"), "{keep}");
        assert!(keep.contains("the sign-ins the browser kept for projects"), "{keep}");
        let all = warning(&paths, true);
        assert!(all.contains("deleted too"), "{all}");
        assert!(all.contains("what was not is lost"), "{all}");
        assert!(all.contains("the sign-ins the browser kept for projects"), "{all}");
        assert!(!all.contains("are kept in"), "{all}");
        for text in [&keep, &all] {
            assert!(text.contains("The browser Octet downloaded is removed either way"), "{text}");
        }
        // (Nothing about Connect where there is none.)
        assert!(!keep.contains("Connect") && !all.contains("Connect"), "{keep}{all}");
    }
}
