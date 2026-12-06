//! Which browser this computer's threads use, and Google's browser for
//! testing downloaded into Octet's own folder when it has none: the
//! engine's part (the helper does the download, see `octet __browser`).
//!
//! The engine keeps how the download under way goes (the helper's last
//! word), says it to every window, and answers what is asked of it: the
//! status, read from the computer off the loop each time.

use anyhow::{anyhow, bail, Result};
use octet_browser as web;
use octet_core::paths::Paths;
use octet_core::proto::{
    BrowserAnswer, BrowserFound, BrowserInstall, BrowserInstallStep, BrowserLack, BrowserOffer, BrowserOp,
    BrowserStatus, Notification, Response,
};

use super::{Engine, Reply};

/// What the engine keeps of the download.
#[derive(Default)]
pub(super) struct Download {
    /// A download is under way (asked of the helper and not ended).
    pub(super) running: bool,
    /// The helper's last word on it (or its end), while the engine runs.
    last: Option<BrowserInstall>,
    /// The number of the command that asked the helper for it.
    command: Option<u64>,
}

pub(super) const HELPER_STOPPED: &str =
    "The browser's helper stopped, so the download stopped too. Nothing was installed.";
pub(super) const REMOVE_WHILE_DOWNLOADING: &str =
    "The browser is being downloaded. Stop the download first, or wait until it is done.";

/// What a person is told about the browser Octet downloads, wherever it is
/// offered or reported.
pub(crate) const TRUSTED_NOTE: &str = "Google makes this browser for testing websites, not for everyday browsing, \
     and it does not update itself: Octet offers a newer one when it has one. Use it for your own projects and \
     sites you trust. Where Google Chrome or Microsoft Edge can be installed, that is the better choice: Octet uses \
     an installed one first.";
/// On Linux, the better way first.
pub(crate) const LINUX_NOTE: &str = "On Linux, the first choice is to install Google Chrome itself (from \
     google.com/chrome, or your system's packages): Octet uses it before anything else. Downloading Google's \
     browser for testing is the second choice.";

fn found(kind: web::Kind, path: std::path::PathBuf, version: Option<String>) -> BrowserFound {
    let (kind, name) = match kind {
        web::Kind::Edge => ("edge", "Microsoft Edge"),
        web::Kind::Chrome => ("chrome", "Google Chrome"),
        web::Kind::Chromium => ("chromium", "Chromium"),
        web::Kind::Downloaded => ("downloaded", "Google Chrome for Testing"),
        web::Kind::Named => ("named", "the browser named by OCTET_BROWSER_BIN"),
    };
    BrowserFound { kind: kind.into(), name: name.into(), path, version }
}

/// The status as this computer has it now (everything but what only the
/// engine knows: the download under way, the machine's name). Reads the
/// disk and may run `ldd`: never on the engine's loop.
pub(crate) fn status_here(paths: &Paths) -> BrowserStatus {
    let home = paths.root();
    let root = web::system::as_root();
    let using = web::find(home).map(|browser| {
        let version = web::system::version_of(&browser, home);
        found(browser.kind, browser.path, version)
    });
    let installed = web::download::installed(home);
    let downloaded = installed.as_ref().map(|installed| {
        let version = (!installed.version.is_empty()).then(|| installed.version.clone());
        found(web::Kind::Downloaded, installed.program.clone(), version)
    });
    let offer = match (root, web::download::plan()) {
        (false, Ok(plan)) => Some(BrowserOffer {
            newer: installed
                .as_ref()
                .is_some_and(|installed| web::download::newer(&plan.version, &installed.version)),
            version: plan.version,
            bytes: plan.bytes,
            unpacked: plan.unpacked,
            from: plan.url,
        }),
        _ => None,
    };
    let lacks = match &installed {
        Some(installed) if !root => web::system::check(&installed.program)
            .into_iter()
            .map(|lack| BrowserLack { kind: lack.kind.name().into(), text: lack.text, run: lack.run })
            .collect(),
        _ => Vec::new(),
    };
    let mut notes = Vec::new();
    let downloads = using.as_ref().is_none_or(|using| using.kind == "downloaded");
    if offer.is_some() && downloads {
        if cfg!(target_os = "linux") && using.is_none() {
            notes.push(LINUX_NOTE.to_string());
        }
        notes.push(TRUSTED_NOTE.to_string());
    }
    if web::download::stood_in() {
        notes.push(
            "This test build of Octet downloads from an address of its own instead of Google's.".into(),
        );
    }
    if web::find::ignore_installed() {
        notes.push("This test build of Octet looks only at the browser it downloaded.".into());
    }
    BrowserStatus {
        using,
        downloaded,
        offer,
        cannot: root.then(|| web::system::AS_ROOT.to_string()),
        lacks,
        installing: None,
        notes,
        machine: computer_name(),
        system: std::env::consts::OS.to_string(),
    }
}

/// This computer's name as the system has it (may run `hostname`: never
/// on the engine's loop).
fn computer_name() -> String {
    let named = ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .chain(std::fs::read_to_string("/etc/hostname").ok())
        .map(|name| name.trim().to_string())
        .find(|name| !name.is_empty());
    named
        .or_else(|| {
            let mut command = std::process::Command::new("hostname");
            command.stdin(std::process::Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                command.creation_flags(CREATE_NO_WINDOW);
            }
            let output = command.output().ok()?;
            let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
            (!name.is_empty()).then_some(name)
        })
        .unwrap_or_else(|| "this computer".to_string())
}

impl Engine {
    /// The status, with what the engine knows added.
    fn browser_dress_status(&self, mut status: BrowserStatus) -> BrowserStatus {
        status.installing = self.browser.download.last.clone();
        // The name Octet Connect knows this machine by, when it has joined.
        if let Some(name) = self.machine_name() {
            status.machine = name.to_string();
        }
        status
    }

    /// Answer `reply` with the status, read off the loop.
    pub(super) fn browser_status(&mut self, reply: Reply) {
        let paths = self.paths.clone();
        self.later(
            reply,
            move || Ok(status_here(&paths)),
            |engine, status| Ok(Response::BrowserStatus(engine.browser_dress_status(status?))),
        );
    }

    /// `Request::BrowserInstall`: the helper downloads; answered at once
    /// with the status. A second ask while one runs is the same download.
    pub(super) fn browser_install(&mut self, reply: Reply) -> Result<Option<Response>> {
        if self.quitting.is_some() || self.stopping {
            bail!("Octet is being stopped.");
        }
        if !self.browser.download.running {
            if web::system::as_root() {
                bail!("{}", web::system::AS_ROOT);
            }
            let plan = web::download::plan().map_err(|err| anyhow!("{err}"))?;
            let first = BrowserInstall {
                step: BrowserInstallStep::Fetching,
                have: 0,
                total: plan.bytes,
                version: plan.version.clone(),
                error: None,
            };
            self.browser.download.running = true;
            self.browser.download.last = Some(first.clone());
            self.broadcast(&Notification::BrowserInstall(first));
            let then = move |engine: &mut Engine, result: Result<BrowserAnswer>| {
                engine.browser_install_ended(&plan.version, result);
            };
            let id = self.browser_send_numbered(BrowserOp::Install {}, Some(Box::new(then)), true);
            self.browser.download.command = Some(id);
        }
        self.browser_status(reply);
        Ok(None)
    }

    /// The helper's word on the download.
    pub(super) fn on_browser_install(&mut self, progress: BrowserInstall) {
        if !self.browser.download.running {
            return;
        }
        self.browser.download.last = Some(progress.clone());
        self.broadcast(&Notification::BrowserInstall(progress));
    }

    /// The helper answered the download (or went, or never came).
    fn browser_install_ended(&mut self, version: &str, result: Result<BrowserAnswer>) {
        self.browser.download.running = false;
        self.browser.download.command = None;
        // The helper said how it ended: its answer only repeats it.
        if self.browser.download.last.as_ref().is_some_and(|last| last.step.ended()) {
            return;
        }
        // Else (the helper went, did not start, or refused at once) it is
        // said here.
        let error = match &result {
            Ok(_) => None,
            Err(err) if err.to_string() == super::browser::HELPER_GONE => Some(HELPER_STOPPED.to_string()),
            Err(err) => Some(err.to_string()),
        };
        let end = BrowserInstall {
            step: if error.is_some() { BrowserInstallStep::Failed } else { BrowserInstallStep::Done },
            have: 0,
            total: 0,
            version: version.to_string(),
            error,
        };
        self.browser.download.last = Some(end.clone());
        self.broadcast(&Notification::BrowserInstall(end));
    }

    /// `Request::BrowserInstallCancel`.
    pub(super) fn browser_install_cancel(&mut self) -> Result<Option<Response>> {
        if !self.browser.download.running {
            return Ok(Some(Response::Ok));
        }
        // Still waiting for the helper to come: it is taken back here.
        if let Some(id) = self.browser.download.command {
            if self.browser_unsend(id) {
                self.browser.download.running = false;
                self.browser.download.command = None;
                let version =
                    self.browser.download.last.as_ref().map(|last| last.version.clone()).unwrap_or_default();
                let end = BrowserInstall {
                    step: BrowserInstallStep::Cancelled,
                    have: 0,
                    total: 0,
                    version,
                    error: None,
                };
                self.browser.download.last = Some(end.clone());
                self.broadcast(&Notification::BrowserInstall(end));
                return Ok(Some(Response::Ok));
            }
        }
        self.browser_send_numbered(BrowserOp::InstallCancel {}, None, false);
        Ok(Some(Response::Ok))
    }

    /// `Request::BrowserRemove`: the helper closes what runs from the
    /// download and deletes it; with no helper, it is deleted here.
    pub(super) fn browser_remove(&mut self, reply: Reply) -> Result<Option<Response>> {
        if self.browser.download.running {
            bail!("{REMOVE_WHILE_DOWNLOADING}");
        }
        let paths = self.paths.clone();
        let answer = move |engine: &mut Engine, removed: Result<()>| match removed {
            Ok(()) => {
                // A download that ended before is old news now.
                engine.browser.download.last = None;
                engine.browser_status(reply);
            }
            Err(err) => engine.answer(reply, Err(err)),
        };
        if self.has_browser_helper() {
            let then =
                move |engine: &mut Engine, result: Result<BrowserAnswer>| answer(engine, result.map(|_| ()));
            self.browser_send_numbered(BrowserOp::RemoveDownload {}, Some(Box::new(then)), false);
        } else {
            // No helper: no browser runs from it.
            self.off_loop(
                move || {
                    web::download::uninstall(paths.root()).map(|_| ()).map_err(|failed| anyhow!("{failed}"))
                },
                answer,
            );
        }
        Ok(None)
    }
}
