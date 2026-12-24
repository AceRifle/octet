//! Installing a program that is not installed (capability
//! `provider_install`): Claude Code, Codex and Antigravity, with their
//! maker's own installer (`octet_backend::upkeep::prepare_install`).
//!
//! The window sends only the program's name; the address and the command
//! are the engine's own. The script is fetched beside the loop (the request
//! is answered once it is fetched and started, or refused with why not),
//! then run as an update is: the program is held the same way while it
//! runs (nothing of it starts, it cannot be signed in to or updated), what
//! the script prints goes to the window that asked
//! (`Notification::ProviderUpdate`), and it can be stopped, with everything
//! it started. Afterwards the program is looked for again, its version
//! read (`upkeep::installed_version`: for Antigravity, which has no
//! `Upkeep`, its own `--version`, once), and every window told.

use octet_backend::upkeep::Prepared;

use super::*;

/// What came of making an install ready.
enum Ready {
    /// The script is fetched and written: run it.
    Script(Prepared),
    /// The program is there after all (installed meanwhile, or found where
    /// the last look did not see it).
    Found(Found),
    /// It cannot be installed now: why, in one sentence.
    Refused(String),
}

impl Engine {
    /// `Request::ProviderInstall`: install `provider`'s program with its
    /// maker's own installer, answered once the script is fetched and
    /// started (`reply`); how it goes is told to that window.
    pub(in crate::server) fn provider_install(
        &mut self,
        reply: Reply,
        provider: &str,
    ) -> Result<Option<Response>> {
        let Some(spec) = octet_backend::provider::resolve_provider(provider) else {
            bail!("Octet does not know a subscription called `{provider}`.");
        };
        let name = spec.name;
        if self.quitting.is_some() || self.stopping {
            bail!("Octet is being stopped.");
        }
        if spec.installer.is_none() {
            bail!("Octet does not install {name} itself. Install it from {}", spec.page);
        }
        if self.updates.installing.contains(spec.id) {
            bail!("{name} is being installed already.");
        }
        if self.held_by_update(spec.id) {
            bail!("{name} is being updated. Try again when that has finished.");
        }
        if self.updates.installed.contains_key(spec.id) {
            bail!("{name} is installed already.");
        }
        // From here it is held as an update holds it.
        self.updates.updating.insert(spec.id, Some(reply.conn));
        self.updates.installing.insert(spec.id);
        let (stop, stopped) = tokio::sync::watch::channel(false);
        self.updates.stops.insert(spec.id, stop);
        self.tell_provider_versions();
        let dir = self.paths.root().join("installers");
        let limit = self.updates.times.fetch;
        self.aside(
            async move {
                let found = tokio::task::spawn_blocking(move || upkeep::find(spec)).await.ok().flatten();
                if let Some(found) = found {
                    return Ready::Found(found);
                }
                match upkeep::prepare_install(spec, &dir, limit, stopped).await {
                    Ok(prepared) => Ready::Script(prepared),
                    Err(why) => Ready::Refused(why),
                }
            },
            move |engine, ready| engine.install_ready(reply, spec, ready),
        );
        Ok(None)
    }

    fn install_ready(&mut self, reply: Reply, spec: &'static ProviderSpec, ready: Ready) {
        let stopped = self.updates.stops.get(spec.id).is_some_and(|stop| *stop.borrow());
        let why = match ready {
            Ready::Script(prepared) if self.quitting.is_none() && !self.stopping && !stopped => {
                self.answer(reply, Ok(Response::Ok));
                self.run_install(spec, prepared);
                return;
            }
            Ready::Script(_) if stopped => "The install was stopped.".to_string(),
            Ready::Script(_) => "Octet is being stopped.".to_string(),
            Ready::Found(found) => {
                self.keep_install(spec, found, None);
                format!("{} is installed already.", spec.name)
            }
            Ready::Refused(why) => why,
        };
        eprintln!("[{}] {} was not installed: {why}", Utc::now(), spec.name);
        self.install_over(spec);
        // (A program found after all has its version read now.)
        self.read_installs(false);
        self.tell_provider_versions();
        self.answer(reply, Err(anyhow!(why)));
    }

    /// The install is over, one way or another: the program is no longer held.
    fn install_over(&mut self, spec: &'static ProviderSpec) {
        self.updates.updating.remove(spec.id);
        self.updates.installing.remove(spec.id);
        self.updates.stops.remove(spec.id);
    }

    /// Run the installer now; the script's file goes when it has ended.
    fn run_install(&mut self, spec: &'static ProviderSpec, prepared: Prepared) {
        eprintln!(
            "[{}] installing {} with its maker's installer (`{}`), from {}",
            Utc::now(),
            spec.name,
            prepared.way.shown,
            prepared.script.display()
        );
        let (limit, version_limit) = (self.updates.times.update, self.updates.times.version);
        let stop = self.upkeep_stop(spec.id);
        let inbox = self.inbox.clone();
        self.aside(
            async move {
                let ended = upkeep::run(&prepared.way, limit, stop, move |line| {
                    let _ = inbox.send(Msg::Then(Box::new(move |engine| engine.update_said(spec, line))));
                })
                .await;
                drop(prepared);
                // The program as it is now, and its version.
                let found = tokio::task::spawn_blocking(move || upkeep::find(spec)).await.ok().flatten();
                let version = match &found {
                    Some(found) => upkeep::installed_version(spec, &found.program, version_limit).await,
                    None => None,
                };
                (ended, found, version)
            },
            move |engine, (ended, found, version)| engine.install_ended(spec, ended, found, version),
        );
    }

    fn install_ended(
        &mut self,
        spec: &'static ProviderSpec,
        ended: Ended,
        found: Option<Found>,
        version: Option<String>,
    ) {
        let text =
            install_end_text(spec, &ended, found.is_some(), version.as_deref(), self.updates.times.update);
        let ok = ended == Ended::Exited(Some(0)) && found.is_some();
        eprintln!("[{}] the install of {} ended: {text}", Utc::now(), spec.name);
        self.tell_update(spec.id, Vec::new(), Some(ProviderUpdateEnd { ok, version: version.clone(), text }));
        self.install_over(spec);
        // (The version of a program Octet does not keep up to date, read
        // for the sentence above only, is not kept: it is never read again.)
        let version = version.filter(|_| spec.upkeep.is_some());
        match found {
            Some(found) => self.keep_install(spec, found, version),
            None => self.lost_install(spec),
        }
        self.tell_provider_versions();
        self.start_next_runners();
        if ok {
            self.refresh_catalog(spec.id, true);
        }
    }
}

/// How an install ended, in one sentence.
fn install_end_text(
    spec: &ProviderSpec,
    ended: &Ended,
    found: bool,
    version: Option<&str>,
    limit: Duration,
) -> String {
    let name = spec.name;
    match ended {
        Ended::Exited(Some(0)) => match (found, version) {
            (true, Some(version)) => format!("Installed {name} {version}."),
            (true, None) => format!("{name} is installed, but Octet could not read its version."),
            (false, _) => {
                format!("The installer ended, but Octet did not find {name} afterwards. What it printed is above.")
            }
        },
        // Linux's out-of-memory killer (Claude Code's own installer says so too).
        Ended::Exited(Some(137)) if cfg!(unix) => {
            let note = spec.installer.as_ref().map(|installer| installer.low_memory).unwrap_or_default();
            let note = if note.is_empty() { String::new() } else { format!(" {note}") };
            format!(
                "The install was ended by the system (code 137), most likely because this computer ran out of \
                 memory.{note}"
            )
        }
        Ended::Exited(code) => format!(
            "The install did not work{}. What it printed is above.",
            code.map(|code| format!(" (it ended with code {code})")).unwrap_or_default()
        ),
        Ended::TimedOut => format!(
            "The install took longer than {} and was stopped, with everything it started.",
            in_words(limit)
        ),
        Ended::Stopped => "The install was stopped, with everything it started.".to_string(),
        Ended::NotStarted(why) => format!("The install could not be started. {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use octet_backend::provider::{CLAUDE, CODEX};

    #[test]
    fn how_an_install_ended_is_said_in_one_sentence() {
        let limit = Duration::from_secs(600);
        let said = |spec, ended: Ended, found, version: Option<&str>| {
            install_end_text(spec, &ended, found, version, limit)
        };
        assert_eq!(
            said(&CLAUDE, Ended::Exited(Some(0)), true, Some("2.1.400")),
            "Installed Claude Code 2.1.400."
        );
        assert_eq!(
            said(&CODEX, Ended::Exited(Some(0)), true, None),
            "Codex is installed, but Octet could not read its version."
        );
        assert_eq!(
            said(&CODEX, Ended::Exited(Some(0)), false, None),
            "The installer ended, but Octet did not find Codex afterwards. What it printed is above."
        );
        assert_eq!(
            said(&CODEX, Ended::Exited(Some(2)), false, None),
            "The install did not work (it ended with code 2). What it printed is above."
        );
        let memory = said(&CLAUDE, Ended::Exited(Some(137)), false, None);
        if cfg!(unix) {
            assert_eq!(
                memory,
                "The install was ended by the system (code 137), most likely because this computer ran out of \
                 memory. Claude Code needs about 512 MB of free memory to install."
            );
            assert!(said(&CODEX, Ended::Exited(Some(137)), false, None).ends_with("ran out of memory."));
        } else {
            assert_eq!(
                memory,
                "The install did not work (it ended with code 137). What it printed is above."
            );
        }
        assert_eq!(
            said(&CLAUDE, Ended::TimedOut, false, None),
            "The install took longer than 10 minutes and was stopped, with everything it started."
        );
        assert_eq!(
            said(&CLAUDE, Ended::Stopped, false, None),
            "The install was stopped, with everything it started."
        );
        assert_eq!(
            said(&CLAUDE, Ended::NotStarted("`bash` was not found on this computer.".into()), false, None),
            "The install could not be started. `bash` was not found on this computer."
        );
    }
}
