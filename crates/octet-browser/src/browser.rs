//! A running browser, its compartments and its tabs.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::{mpsc, Notify};

use crate::address;
use crate::cdp::{Connection, Event};
use crate::console::{ConsoleEntry, ConsoleKind};
use crate::error::{Error, Result};
use crate::find::Found;
use crate::page::{Dialog, PageState, Told};
use crate::process::{self, Process};

/// How long a browser whose own compartment was used
/// ([`Browser::own_compartment`]: its cookies and storage are kept in its
/// folder) has, once asked to close, to end by itself ([`Browser::close`]).
/// It writes what it keeps on its way out; ended from outside before that,
/// what it had not written yet is lost (seen: a cookie set seconds before).
/// Measured on the computer this was made on: about 0.2 s, and 22 to 51 s
/// with every processor kept busy by other programs.
pub const KEPT_CLOSE_LIMIT: Duration = Duration::from_secs(120);
/// The same for a browser whose compartments keep nothing (they live in
/// memory only).
pub const CLOSE_LIMIT: Duration = Duration::from_secs(5);

/// How a browser is started.
#[derive(Debug, Clone)]
pub struct Options {
    pub browser: Found,
    /// The profile folder: the browser keeps everything of its own there.
    /// Made when it is not there.
    pub profile: PathBuf,
    /// More flags (tests: `--host-resolver-rules=…`). A flag that would
    /// switch the browser's sandbox off or open a control port is refused.
    /// [`Options::new`] starts it with `OCTET_BROWSER_ARGS` in debug builds.
    pub extra_args: Vec<String>,
    /// How long the browser has to answer its first command.
    pub start_limit: Duration,
    /// How long to keep starting it again while another browser still has
    /// its profile folder (it stops at once, saying so: exit code
    /// [`PROFILE_IN_USE`]). A browser of the same folder that is closing
    /// (and writing what it keeps) has it until it has ended. Zero: not again.
    pub in_use_wait: Duration,
}

/// The exit code a browser stops with at once when another browser has its
/// profile folder (Chromium's `RESULT_CODE_PROFILE_IN_USE`).
pub const PROFILE_IN_USE: u32 = 21;

impl Options {
    pub fn new(browser: Found, profile: impl Into<PathBuf>) -> Self {
        Options {
            browser,
            profile: profile.into(),
            extra_args: crate::find::extra_args_from_env(),
            start_limit: Duration::from_secs(30),
            in_use_wait: Duration::ZERO,
        }
    }
}

/// The size of a compartment's pages, light or dark, and their zoom.
///
/// `width` × `height` is the size the pages are shown at (their pictures'
/// size). Zoomed, a page is laid out in `width / zoom` × `height / zoom`
/// CSS pixels and drawn `zoom` times as large (`devicePixelRatio` is the
/// zoom), as a browser's own zoom does: at 200% a 1280-wide view is a
/// 640-wide page with everything twice as big, its text drawn sharp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct View {
    pub width: u32,
    pub height: u32,
    pub dark: bool,
    /// Laid out as on a phone: the page's viewport meta tag is honoured (a
    /// page without one is laid out 980 pixels wide and shown smaller), and
    /// scroll bars float over the page. No touch is pretended.
    pub mobile: bool,
    /// Percent, 100 unzoomed (see [`ZOOM_LEVELS`]).
    pub zoom: u32,
}

impl Default for View {
    fn default() -> Self {
        View { width: 1280, height: 800, dark: false, mobile: false, zoom: 100 }
    }
}

/// The zoom levels a view may have, in percent (a browser's own).
pub const ZOOM_LEVELS: [u32; 17] =
    [25, 33, 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400, 500];

impl View {
    /// The zoom as a factor (1.0 unzoomed).
    pub fn scale(&self) -> f64 {
        self.zoom.clamp(ZOOM_LEVELS[0], ZOOM_LEVELS[ZOOM_LEVELS.len() - 1]) as f64 / 100.0
    }

    /// The size the page is laid out in, in its own CSS pixels.
    pub fn page_size(&self) -> (u32, u32) {
        let scale = self.scale();
        let css = |shown: u32| ((shown as f64 / scale).round() as u32).max(1);
        (css(self.width), css(self.height))
    }

    /// A place in what is shown (the view's pixels, as the pictures are)
    /// as a place on the page (its CSS pixels).
    pub fn to_page(&self, x: f64, y: f64) -> (f64, f64) {
        let scale = self.scale();
        (x / scale, y / scale)
    }
}

/// Which sites the tabs of a compartment may go to. This machine's own
/// pages ([`address::is_local`]) always may. A site is
/// [`address::site`]'s: `www.other.test` is `other.test`, and
/// `sub.other.test` is another site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sites {
    Any,
    Only(BTreeSet<String>),
}

impl Default for Sites {
    /// This machine's own pages only.
    fn default() -> Self {
        Sites::none()
    }
}

impl Sites {
    /// This machine's own pages only.
    pub fn none() -> Sites {
        Sites::Only(BTreeSet::new())
    }

    /// These sites (names as a person writes them: `www.` and case do not
    /// matter) and this machine's own pages.
    pub fn only<S: AsRef<str>>(names: impl IntoIterator<Item = S>) -> Sites {
        Sites::Only(names.into_iter().map(|name| address::site_name(name.as_ref())).collect())
    }

    /// One more site (nothing changes for [`Sites::Any`]).
    pub fn allow(&mut self, name: &str) {
        if let Sites::Only(names) = self {
            names.insert(address::site_name(name));
        }
    }

    /// Whether a tab may go to `url`. Only web addresses of another
    /// machine are asked about here; what Octet does not open at all is
    /// [`address::check`]'s.
    pub fn allows(&self, url: &str) -> bool {
        if address::is_local(url) {
            return true;
        }
        let Some(site) = address::site(url) else { return true };
        match self {
            Sites::Any => true,
            Sites::Only(names) => names.contains(&site),
        }
    }
}

/// How far a download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadState {
    /// Still coming in.
    ComingIn,
    Finished,
    /// Given up: by the page, the browser, or when its compartment went.
    GivenUp,
    /// The compartment has no folder for downloads, so it was refused before
    /// anything was written.
    Refused,
}

/// A download a page started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    /// The browser's own id for it.
    pub id: String,
    pub compartment: Option<CompartmentId>,
    /// The owner of the tab that started it, in a shared compartment.
    pub owner: Option<String>,
    /// The tab whose page started it.
    pub tab: Option<TabId>,
    pub url: String,
    /// The name the page or the server suggested.
    pub suggested_name: String,
    /// Where the file is, once the browser has said so (when it finished).
    pub path: Option<PathBuf>,
    pub received: u64,
    /// The whole size, when the server said it.
    pub total: Option<u64>,
    pub state: DownloadState,
}

/// A compartment's name: the browser's context id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CompartmentId(pub String);

/// A tab's name: the browser's target id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TabId(pub String);

/// What is known about a tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabInfo {
    pub id: TabId,
    pub url: String,
    pub title: String,
    pub compartment: CompartmentId,
    /// The tab whose page opened this one, if a page did.
    pub opener: Option<TabId>,
    pub crashed: bool,
    /// Whose tab it is in a compartment several owners share (a tab a page
    /// opened is its opener's owner's).
    pub owner: Option<String>,
}

/// Something that happened to a tab of a compartment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabEvent {
    Opened(TabInfo),
    Changed(TabInfo),
    Closed(TabId),
    Crashed(TabId),
    /// A page tried to go to an address Octet does not open; it did not.
    Refused {
        tab: TabId,
        url: String,
    },
    /// The tab was to go to a site its compartment may not go to yet
    /// ([`Compartment::set_sites`]); the request was stopped before it
    /// left, and the tab stayed where it was.
    NotAllowed {
        tab: TabId,
        url: String,
        site: String,
    },
    /// The tab's page opened a dialog; it waits until it is answered.
    DialogOpened {
        tab: TabId,
        dialog: Dialog,
    },
    /// The tab's dialog was answered, or went with its page.
    DialogClosed(TabId),
    /// A download began or ended (finished, given up, or refused).
    Download(Download),
    /// The tab's page began or ended loading.
    Loading {
        tab: TabId,
        loading: bool,
    },
    /// Loading in the tab was stopped ([`Tab::stop`]): a navigation that
    /// waited for it ends as [`Navigated::Stopped`].
    LoadStopped(TabId),
    /// A tab opened in the browser's own compartment
    /// ([`Browser::own_compartment`]) that nobody owns: the browser did not
    /// say which tab opened it (a link opened with a key held, Ctrl or
    /// Shift; a page's `noopener` does say). It was closed at once, before
    /// any owner's page could see it.
    Unowned(TabId),
}

/// How the call that begins loading a page ended ([`Tab::begin_loading`]).
enum Began {
    Answer(Result<Value>),
    TimedOut,
    Stopped,
}

/// How a navigation ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Navigated {
    /// The page has loaded.
    Loaded,
    /// The time limit passed before it had; the page is still loading.
    TimedOut,
    /// The browser could not load it (its text, like `net::ERR_CONNECTION_REFUSED`).
    Failed(String),
    /// Loading was stopped ([`Tab::stop`]): the page shows what had come.
    Stopped,
}

/// The flags every browser is started with (besides the profile folder,
/// the log and the pipe). Each one is here for a reason given beside it.
fn standard_flags() -> Vec<&'static str> {
    let mut flags = vec![
        // No window: the current headless mode (the whole browser, not the
        // separate "headless shell").
        "--headless",
        // No first-run pages, no default-browser question.
        "--no-first-run",
        "--no-default-browser-check",
        // No sync, sign-in, extensions or built-in apps.
        "--disable-sync",
        "--disable-extensions",
        "--disable-component-extensions-with-background-pages",
        "--disable-default-apps",
        // No component downloads, field trials, or other traffic of the
        // browser's own that can be switched off.
        "--disable-component-update",
        "--disable-background-networking",
        "--disable-domain-reliability",
        "--metrics-recording-only",
        "--disable-client-side-phishing-detection",
        // (The browser features switched off are in `DISABLED_FEATURES`.)
        // No crash reporter process left behind or reports sent.
        "--disable-breakpad",
        "--disable-crash-reporter",
        // Nothing of the computer's: every permission prompt is answered
        // no, and notifications are off. (Each compartment also sets them
        // to denied.)
        "--deny-permission-prompts",
        "--disable-notifications",
        // Screen capture asks no permission but shows a picker, which a
        // browser without a window never answers: refuse it outright.
        "--auto-reject-capture",
        "--mute-audio",
        // A page in the background keeps running: the AI's tab is never
        // in front of anybody.
        "--disable-background-timer-throttling",
        "--disable-renderer-backgrounding",
        "--disable-backgrounding-occluded-windows",
        "--window-size=1280,800",
        "--force-color-profile=srgb",
        // Errors only, into the profile folder (see `log_file`).
        "--enable-logging",
        "--log-level=2",
    ];
    if cfg!(target_os = "linux") {
        // No system key ring: on a server there is none, and asking for one
        // can hang.
        flags.push("--password-store=basic");
        flags.push("--disable-dev-shm-usage");
    }
    if cfg!(target_os = "macos") {
        // Never prompt for macOS Keychain ("Chrome Safe Storage") on a
        // headless profile.
        flags.push("--use-mock-keychain");
    }
    flags
}

/// The browser features every browser is started without, as one
/// `--disable-features` switch. A caller's own `--disable-features` is added
/// to these, never put in their place: the browser keeps only the last of
/// several such switches, so a second one would switch these back on.
pub const DISABLED_FEATURES: &[&str] = &[
    // Traffic of the browser's own and things nobody uses headless.
    "Translate",
    "MediaRouter",
    "OptimizationHints",
    "AutofillServerCommunication",
    "DialMediaRouteProvider",
    // Edge signs a new profile in to the computer's Microsoft account by
    // itself (trial findings, question 2).
    "msImplicitSignin",
    // Edge keeps a check value for every profile folder it ever opened in
    // the computer's registry (`HKCU\Software\Microsoft\Edge\PrefsEnclave`,
    // named by the folder's path; with only the first of these off, in
    // `PrefsLightweight` instead). Octet's folders would add to it without
    // end, and removing Octet would not take them away. With both off,
    // nothing per folder is written (trial findings, question 2).
    "msEdgeEnclavePrefs",
    "msEdgeAesPrefs",
];

/// A flag as the browser reads it: its name without the leading `--` or
/// `-` (or `/` on Windows), in lower case on Windows (where the browser
/// ignores the case of a flag's name), and its value. `None` for something
/// that is not a flag (the browser would take it for an address to open).
fn switch(flag: &str) -> Option<(String, Option<&str>)> {
    let rest = flag.strip_prefix("--").or_else(|| flag.strip_prefix('-')).or_else(|| {
        if cfg!(windows) {
            flag.strip_prefix('/')
        } else {
            None
        }
    })?;
    let (name, value) = match rest.split_once('=') {
        Some((name, value)) => (name, Some(value)),
        None => (rest, None),
    };
    if name.is_empty() {
        return None;
    }
    Some((if cfg!(windows) { name.to_ascii_lowercase() } else { name.to_string() }, value))
}

/// Flags a caller may not add (`name` as [`switch`] gives it).
fn forbidden(name: &str) -> Option<&'static str> {
    match name {
        "no-sandbox" | "disable-setuid-sandbox" | "no-zygote-sandbox" | "disable-gpu-sandbox" => {
            Some("Octet does not start the browser without its sandbox.")
        }
        "remote-debugging-port" | "remote-debugging-address" | "remote-debugging-socket-name" => {
            Some("Octet controls the browser over a private pipe, never a port.")
        }
        "user-data-dir" | "profile-directory" | "remote-debugging-pipe" | "remote-debugging-io-pipes" => {
            Some("That flag is set by Octet itself.")
        }
        _ => None,
    }
}

/// The name of a feature in a `--…-features` list, without what may follow
/// it (`<Trial`, `:param/value`) or a leading `*`.
fn feature_name(entry: &str) -> &str {
    let entry = entry.trim().trim_start_matches('*');
    entry.split(['<', ':']).next().unwrap_or(entry)
}

/// The flags a browser starts with besides those for its profile, log and
/// pipe: the standard ones, then the caller's. The caller's
/// `--disable-features` and `--enable-features` are merged into one switch
/// each; a feature Octet switches off cannot be switched on; a flag in
/// [`forbidden`] and anything that is not a flag are refused.
fn command_line(extra: &[String]) -> std::result::Result<Vec<String>, String> {
    let mut disabled: Vec<String> = DISABLED_FEATURES.iter().map(|name| name.to_string()).collect();
    let mut enabled: Vec<String> = Vec::new();
    let mut others = Vec::new();
    for flag in extra {
        let Some((name, value)) = switch(flag) else {
            return Err(format!("Only flags can be added to the browser's command line ({flag})."));
        };
        if let Some(why) = forbidden(&name) {
            return Err(format!("{why} ({flag})"));
        }
        let list = match name.as_str() {
            "disable-features" => &mut disabled,
            "enable-features" => &mut enabled,
            _ => {
                others.push(flag.clone());
                continue;
            }
        };
        for entry in value.unwrap_or_default().split(',').map(str::trim).filter(|entry| !entry.is_empty()) {
            if !list.iter().any(|known| known == entry) {
                list.push(entry.to_string());
            }
        }
    }
    if let Some(entry) = enabled.iter().find(|entry| DISABLED_FEATURES.contains(&feature_name(entry))) {
        return Err(format!(
            "Octet keeps the browser feature {} switched off; it cannot be switched on.",
            feature_name(entry)
        ));
    }
    let mut flags: Vec<String> = standard_flags().into_iter().map(String::from).collect();
    flags.push(format!("--disable-features={}", disabled.join(",")));
    if !enabled.is_empty() {
        flags.push(format!("--enable-features={}", enabled.join(",")));
    }
    flags.extend(others);
    Ok(flags)
}

/// How long [`Compartment::dispose`] lets the compartment's downloads finish
/// by themselves before it gives them up.
pub const DOWNLOADS_FINISH: Duration = Duration::from_secs(2);
/// How long it then waits for the given-up ones to end.
pub const DOWNLOADS_END: Duration = Duration::from_secs(10);

/// What the browser answers for a tab by itself, without its page: all that
/// may be sent to a tab whose page has crashed.
const WITHOUT_A_PAGE: &[&str] = &[
    "Page.reload",
    "Page.navigate",
    "Page.stopLoading",
    "Page.getNavigationHistory",
    "Page.navigateToHistoryEntry",
];

/// The name of the profile inside the profile folder (`--profile-directory`).
pub const PROFILE_NAME: &str = "Octet";

/// Where the browser writes what it says, inside its profile folder.
pub fn log_file(profile: &Path) -> PathBuf {
    profile.join("octet-browser.log")
}

/// Whether a page is part of the browser's own window rather than a tab:
/// Chrome 158 (found with Google's browser for testing) draws its toolbar
/// and the address bar's suggestions with pages of its own, such as
/// `chrome://webui-toolbar.top-chrome/` and
/// `chrome://omnibox-popup.top-chrome/`, made in a compartment's window
/// when the compartment's first tab opens.
pub(crate) fn browser_ui(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    matches!(scheme.to_ascii_lowercase().as_str(), "chrome" | "edge")
        && host.to_ascii_lowercase().ends_with(".top-chrome")
}

/// Every permission a page may ask for that Octet answers no to, in every
/// compartment, under the names `Browser.setPermission` takes.
pub const DENIED: &[&str] = &[
    "camera",
    "microphone",
    "geolocation",
    "notifications",
    "clipboard-read",
    "display-capture",
    "midi",
    "background-sync",
    "screen-wake-lock",
    "idle-detection",
    "window-management",
    "local-fonts",
];

pub(crate) struct TabState {
    info: Option<TabInfo>,
    session: Option<String>,
    pub(crate) page: PageState,
    /// How many pages the tab's main frame has had (counted at
    /// `Page.frameNavigated`): whether a new one came since a moment ago.
    pages: u64,
    /// The last address of the main frame that Octet would open (noted at
    /// `Page.frameNavigated`): where [`undo`] takes the tab when its history
    /// has nothing earlier.
    allowed_at: Option<String>,
}

impl TabState {
    fn new(target: &str) -> Self {
        TabState { info: None, session: None, page: PageState::new(target), pages: 0, allowed_at: None }
    }

    pub(crate) fn info_url(&self) -> Option<String> {
        self.info.as_ref().map(|info| info.url.clone())
    }
}

/// What a rule is kept for: a compartment, or one owner's tabs in a
/// compartment several owners share (see [`Compartment::for_owner`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Scope {
    context: CompartmentId,
    owner: Option<String>,
}

impl Scope {
    fn of(context: &CompartmentId, owner: Option<&str>) -> Scope {
        Scope { context: context.clone(), owner: owner.map(str::to_string) }
    }
}

struct Compartments {
    /// The browser's contexts Octet uses: their tabs are its tabs.
    contexts: HashSet<CompartmentId>,
    /// The browser's own context, when it is used as a compartment (one
    /// whose cookies last, see [`Browser::own_compartment`]).
    own: Option<CompartmentId>,
    views: HashMap<Scope, View>,
    sites: HashMap<Scope, Sites>,
    /// The download folder of each compartment (`None`: downloads refused).
    folders: HashMap<CompartmentId, Option<PathBuf>>,
}

impl Compartments {
    fn forget(&mut self, id: &CompartmentId) {
        self.contexts.remove(id);
        self.views.retain(|scope, _| scope.context != *id);
        self.sites.retain(|scope, _| scope.context != *id);
        self.folders.remove(id);
        if self.own.as_ref() == Some(id) {
            self.own = None;
        }
    }

    /// The rule for a scope: its own, else its compartment's.
    fn sites_for(&self, scope: &Scope) -> Sites {
        self.sites
            .get(scope)
            .or_else(|| self.sites.get(&Scope::of(&scope.context, None)))
            .cloned()
            .unwrap_or_default()
    }

    fn view_for(&self, scope: &Scope) -> View {
        self.views
            .get(scope)
            .or_else(|| self.views.get(&Scope::of(&scope.context, None)))
            .copied()
            .unwrap_or_default()
    }
}

/// How many downloads are remembered (the oldest that ended go first).
const DOWNLOADS_KEPT: usize = 200;

/// Why a top-level request was stopped by the gate, as the browser is told.
/// `Aborted` (not `BlockedByClient`): the browser then shows no error page
/// and the tab stays on the page it was on (t2-notes.md).
const NOT_ALLOWED_REASON: &str = "Aborted";

pub(crate) struct State {
    /// By target id: every page target known, ours or not.
    pub(crate) tabs: HashMap<String, TabState>,
    /// Session id → target id.
    sessions: HashMap<String, String>,
    compartments: Compartments,
    /// The owner of each tab of a shared compartment, by target id.
    owners: HashMap<String, String>,
    /// The tabs of the browser's own compartment nobody owns yet.
    own_tabs: OwnTabs,
    /// Its own compartment was used: it keeps what is in it, and is given
    /// [`KEPT_CLOSE_LIMIT`] to close.
    keeps: bool,
    listeners: Vec<mpsc::UnboundedSender<TabEvent>>,
    /// Downloads, oldest first: those under way, and the last that ended.
    downloads: Vec<Download>,
    /// The last reference number given (shared by every tab, so that a
    /// number names one node of one tab only).
    pub(crate) last_reference: u64,
}

/// In the browser's own compartment every tab is an owner's: one Octet
/// opens for an owner is that owner's, one a page opens is its opener's
/// owner's. A tab the browser opens without saying who opened it is
/// nobody's and is closed at once ([`TabEvent::Unowned`]), never left open
/// unseen; only the browser's first, empty page stays (it keeps the
/// browser open, and nothing is ever shown in it).
#[derive(Default)]
struct OwnTabs {
    /// Tabs Octet is opening now: until the browser answers, a new tab may
    /// be one of them (its owner is known with the answer).
    making: usize,
    /// New tabs without an owner while some were being opened.
    waiting: Vec<String>,
    /// The pages it had before it was a compartment: its first page.
    first: HashSet<String>,
    /// Tabs Octet opened there for no owner (the compartment itself).
    for_nobody: HashSet<String>,
    /// Tabs being closed because nobody owns them.
    closing: HashSet<String>,
    /// New tabs an owner's page asked for without saying it opens them (a
    /// link with Ctrl or Shift held: the browser's
    /// `Page.frameRequestedNavigation` with a new tab or window): the owner,
    /// the address, and when. A new tab at that address soon after, which
    /// the browser says no opener of, is that owner's, unless two owners
    /// asked for it.
    asked: Vec<(String, String, Instant)>,
}

/// How long a page's ask for a new tab waits for the browser's new tab.
const ASKED_FOR: Duration = Duration::from_secs(5);

impl OwnTabs {
    /// The owner who asked for a new tab at `url` just now, if one did and
    /// no other did too.
    fn asker(&mut self, url: &str) -> Option<String> {
        self.asked.retain(|(_, _, when)| when.elapsed() < ASKED_FOR);
        if url.is_empty() {
            return None;
        }
        let mut askers = self.asked.iter().filter(|(_, asked, _)| asked == url).map(|(owner, _, _)| owner);
        let owner = askers.next()?.clone();
        if askers.any(|other| *other != owner) {
            return None;
        }
        let at = self.asked.iter().position(|(who, asked, _)| *who == owner && asked == url)?;
        self.asked.remove(at);
        Some(owner)
    }
}

impl State {
    fn new() -> Self {
        State {
            tabs: HashMap::new(),
            sessions: HashMap::new(),
            compartments: Compartments {
                contexts: HashSet::new(),
                own: None,
                views: HashMap::new(),
                sites: HashMap::new(),
                folders: HashMap::new(),
            },
            owners: HashMap::new(),
            own_tabs: OwnTabs::default(),
            keeps: false,
            listeners: Vec::new(),
            downloads: Vec::new(),
            last_reference: 0,
        }
    }

    /// Close a tab of the browser's own compartment that nobody owns.
    fn close_unowned(&mut self, connection: &Connection, id: &str) {
        if !self.own_tabs.closing.insert(id.to_string()) {
            return;
        }
        connection.send(None, "Target.closeTarget", json!({ "targetId": id }));
        self.tell(TabEvent::Unowned(TabId(id.to_string())));
    }

    fn tell(&mut self, event: TabEvent) {
        self.listeners.retain(|listener| listener.send(event.clone()).is_ok());
    }

    /// The scope a tab is in: its compartment, and its owner there.
    fn scope_of(state: &State, target: &str) -> Option<Scope> {
        let info = state.tabs.get(target)?.info.as_ref()?;
        Some(Scope::of(&info.compartment, info.owner.as_deref()))
    }
}

/// The browser's methods [`PageState::take`] follows.
const PAGE_EVENTS: &[&str] = &[
    "Runtime.consoleAPICalled",
    "Runtime.exceptionThrown",
    "Log.entryAdded",
    "Network.requestWillBeSent",
    "Network.responseReceived",
    "Network.loadingFinished",
    "Network.loadingFailed",
    "Page.javascriptDialogOpening",
    "Page.javascriptDialogClosed",
    "Page.frameStartedLoading",
    "Page.frameStoppedLoading",
    "Page.frameNavigated",
    "Page.frameStartedNavigating",
    "Page.lifecycleEvent",
    "Page.screencastFrame",
];

pub(crate) struct Shared {
    pub(crate) connection: Connection,
    /// Shared with what decides a moment later whether a tab whose page
    /// went was closed or crashed ([`State::detached`]).
    pub(crate) state: Arc<Mutex<State>>,
    attached: Notify,
    /// A download finished (or was given up).
    download_ended: Notify,
    process: Process,
    profile: PathBuf,
    found: Found,
}

/// A running browser. Dropping it kills the browser and everything it
/// started; [`Browser::stop`] asks it to close first.
pub struct Browser {
    shared: Arc<Shared>,
}

impl Browser {
    /// Start a browser and wait until it answers.
    pub async fn start(options: Options) -> Result<Browser> {
        let began = Instant::now();
        loop {
            match Browser::start_once(options.clone()).await {
                // Another browser still has the folder: once more in a moment.
                Err((_, Some(PROFILE_IN_USE))) if began.elapsed() < options.in_use_wait => {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                Err((err, _)) => return Err(err),
                Ok(browser) => return Ok(browser),
            }
        }
    }

    /// One start: when it stopped at once, also its exit code.
    async fn start_once(options: Options) -> std::result::Result<Browser, (Error, Option<u32>)> {
        let Options { browser, profile, extra_args, start_limit, in_use_wait: _ } = options;
        let flags = command_line(&extra_args).map_err(|err| (Error::Start(err), None))?;
        let browser = Browser::launch(browser, profile, flags, start_limit).await?;
        browser.set_up_start().await.map_err(|err| (err, None))?;
        Ok(browser)
    }

    /// Start the browser's process and wait for its first answer.
    async fn launch(
        browser: Found,
        profile: PathBuf,
        flags: Vec<String>,
        start_limit: Duration,
    ) -> std::result::Result<Browser, (Error, Option<u32>)> {
        std::fs::create_dir_all(&profile).map_err(|err| {
            (Error::Start(format!("its profile folder {} cannot be made ({err}).", profile.display())), None)
        })?;
        let profile = std::path::absolute(&profile).unwrap_or(profile);
        let log = log_file(&profile);
        let _ = std::fs::remove_file(&log);
        let mut args: Vec<OsString> = Vec::new();
        args.push(format!("--user-data-dir={}", profile.display()).into());
        // A profile name of its own: on Windows the browser keeps checksums
        // of a profile's protected settings in the registry under the
        // profile's name, and the user's own browser uses "Default".
        args.push(format!("--profile-directory={PROFILE_NAME}").into());
        args.push(format!("--log-file={}", log.display()).into());
        args.extend(flags.into_iter().map(OsString::from));
        // The first page: an empty one, in the browser's own context. It
        // keeps the browser open while no compartment has a tab.
        args.push("about:blank".into());

        // Its temporary files: on Windows here, on Linux in a short folder
        // of their own (`process::start` says why).
        let temp = profile.join("temp");
        let (process, ends) =
            process::start(&browser.path, args, &temp, &log).map_err(|err| (Error::Start(err), None))?;
        let connection = Connection::new(ends.from_browser, ends.to_browser);
        let shared = Arc::new(Shared {
            connection: connection.clone(),
            state: Arc::new(Mutex::new(State::new())),
            attached: Notify::new(),
            download_ended: Notify::new(),
            process,
            profile,
            found: browser,
        });
        let weak = Arc::downgrade(&shared);
        connection.set_hook(Box::new(move |event, connection| {
            if let Some(shared) = weak.upgrade() {
                shared.look_at(event, connection);
            }
        }));
        let browser = Browser { shared };

        let first =
            tokio::time::timeout(start_limit, connection.call(None, "Browser.getVersion", json!({}))).await;
        match first {
            Ok(Ok(_)) => Ok(browser),
            Ok(Err(Error::Browser(text))) => Err((Error::Start(format!("it answered: {text}")), None)),
            Ok(Err(_)) => {
                let (why, code) = browser.why_it_stopped();
                // What the browser wrote, when it says something Octet
                // knows a remedy for (no sandbox, root, a library missing).
                let log = std::fs::read(log_file(&browser.shared.profile)).unwrap_or_default();
                let known = crate::system::start_failure(
                    &String::from_utf8_lossy(&log),
                    crate::system::restricted_here(),
                );
                Err((known.map_or(Error::Start(why), Error::Cannot), code))
            }
            Err(_) => {
                browser.shared.process.kill();
                Err((
                    Error::Start(format!(
                        "it did not answer within {} seconds.{}",
                        start_limit.as_secs(),
                        said(&browser.shared.profile)
                    )),
                    None,
                ))
            }
        }
    }

    /// What a started browser is told first.
    async fn set_up_start(&self) -> Result<()> {
        let connection = &self.shared.connection;
        // Know about every tab, and hold each new one until it is set up.
        connection
            .call(
                None,
                "Target.setDiscoverTargets",
                json!({ "discover": true, "filter": [{ "type": "page" }] }),
            )
            .await?;
        connection
            .call(
                None,
                "Target.setAutoAttach",
                json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true }),
            )
            .await?;
        // The browser's own context: no downloads, nothing of the computer's.
        connection
            .call(None, "Browser.setDownloadBehavior", json!({ "behavior": "deny", "eventsEnabled": true }))
            .await?;
        self.deny_permissions(None).await?;
        Ok(())
    }

    fn why_it_stopped(&self) -> (String, Option<u32>) {
        let process = &self.shared.process;
        process.wait(Duration::from_secs(2));
        let exit = process.exit_code();
        let code = match exit {
            Some(code) => format!("it stopped at once (exit code {code})."),
            None => {
                process.kill();
                "it closed its control pipe.".to_string()
            }
        };
        (format!("{code}{}", said(&self.shared.profile)), exit)
    }

    /// The low-level connection, for what this crate does not offer itself.
    pub fn connection(&self) -> &Connection {
        &self.shared.connection
    }

    /// The browser that runs.
    pub fn found(&self) -> &Found {
        &self.shared.found
    }

    pub fn profile(&self) -> &Path {
        &self.shared.profile
    }

    /// The browser's own process id.
    pub fn pid(&self) -> u32 {
        self.shared.process.id()
    }

    /// Every process of the browser that is still running.
    pub fn process_ids(&self) -> Vec<u32> {
        self.shared.process.ids()
    }

    /// How the browser's own process ended, once it has.
    pub fn exit_code(&self) -> Option<u32> {
        self.shared.process.exit_code()
    }

    /// Whether the browser has gone away.
    pub fn has_stopped(&self) -> bool {
        self.shared.connection.is_closed() || self.shared.process.exit_code().is_some()
    }

    /// The browser's product and version (`Browser.getVersion`).
    pub async fn version(&self) -> Result<String> {
        let answer = self.shared.connection.call(None, "Browser.getVersion", json!({})).await?;
        Ok(answer["product"].as_str().unwrap_or_default().to_string())
    }

    /// A new compartment: its own cookies, storage and cache, nothing of the
    /// computer's, and downloads only into `downloads` when one is named.
    pub async fn compartment(&self, downloads: Option<&Path>) -> Result<Compartment> {
        let connection = &self.shared.connection;
        let answer =
            connection.call(None, "Target.createBrowserContext", json!({ "disposeOnDetach": true })).await?;
        let id = answer["browserContextId"]
            .as_str()
            .ok_or_else(|| Error::Browser("no compartment was made".into()))?
            .to_string();
        let compartment = Compartment { shared: self.shared.clone(), id: CompartmentId(id), owner: None };
        self.register(&compartment, downloads);
        if let Err(err) = self.set_up(&compartment, downloads).await {
            // A context the browser made but whose settings did not all take
            // must not be used or kept: one without its own download setting
            // saves files into the computer's Downloads folder (seen in the
            // trial), whatever was set for the browser's own context.
            let _ = connection
                .call(None, "Target.disposeBrowserContext", json!({ "browserContextId": compartment.id.0 }))
                .await;
            self.shared.state.lock().unwrap().compartments.forget(&compartment.id);
            return Err(err);
        }
        Ok(compartment)
    }

    fn register(&self, compartment: &Compartment, downloads: Option<&Path>) {
        let mut state = self.shared.state.lock().unwrap();
        let scope = Scope::of(&compartment.id, None);
        state.compartments.contexts.insert(compartment.id.clone());
        state.compartments.views.insert(scope.clone(), View::default());
        state.compartments.sites.insert(scope, Sites::default());
        let folder =
            downloads.map(|folder| std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf()));
        state.compartments.folders.insert(compartment.id.clone(), folder);
    }

    /// The browser's own context as a compartment: the one whose cookies
    /// and storage are kept in its profile folder and last from one start
    /// of the browser to the next (a compartment of [`Browser::compartment`]
    /// lives in memory only). Several owners may share it, each with rules
    /// and a size of their own ([`Compartment::for_owner`]). Downloads go
    /// only into `downloads` when one is named. Once per browser.
    pub async fn own_compartment(&self, downloads: Option<&Path>) -> Result<Compartment> {
        let connection = &self.shared.connection;
        if self.shared.state.lock().unwrap().compartments.own.is_some() {
            return Err(Error::Refused("The browser's own compartment is in use already.".into()));
        }
        // Its id: the browser says it, or the first page (which is in it) has it.
        let contexts = connection.call(None, "Target.getBrowserContexts", json!({})).await?;
        let mut id = contexts["defaultBrowserContextId"].as_str().unwrap_or_default().to_string();
        let targets = connection.call(None, "Target.getTargets", json!({})).await?;
        let pages: Vec<&Value> = targets["targetInfos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|info| info["type"] == "page")
            .collect();
        if id.is_empty() {
            id = pages
                .iter()
                .find_map(|info| info["browserContextId"].as_str())
                .unwrap_or_default()
                .to_string();
        }
        if id.is_empty() {
            return Err(Error::Browser("the browser did not say which context is its own".into()));
        }
        // Its pages so far: the first, empty one the browser started with.
        // It stays, shown to nobody (it keeps the browser open).
        let first: HashSet<String> = pages
            .iter()
            .filter(|info| info["browserContextId"].as_str() == Some(id.as_str()))
            .filter_map(|info| info["targetId"].as_str().map(str::to_string))
            .collect();
        {
            let mut state = self.shared.state.lock().unwrap();
            state.own_tabs.first = first;
            state.keeps = true;
        }
        let compartment = Compartment { shared: self.shared.clone(), id: CompartmentId(id), owner: None };
        self.register(&compartment, downloads);
        self.shared.state.lock().unwrap().compartments.own = Some(compartment.id.clone());
        // Its permissions were answered no when the browser started; the
        // downloads now go to the folder named (or stay refused).
        let behaviour = |with_id: bool| -> Result<Value> {
            let mut behaviour = match downloads {
                Some(folder) => {
                    std::fs::create_dir_all(folder).map_err(|err| {
                        Error::Start(format!(
                            "the download folder {} cannot be made ({err}).",
                            folder.display()
                        ))
                    })?;
                    let folder = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
                    json!({ "behavior": "allow", "downloadPath": folder.display().to_string(), "eventsEnabled": true })
                }
                None => json!({ "behavior": "deny", "eventsEnabled": true }),
            };
            if with_id {
                behaviour["browserContextId"] = json!(compartment.id.0);
            }
            Ok(behaviour)
        };
        let set = match connection.call(None, "Browser.setDownloadBehavior", behaviour(true)?).await {
            Ok(_) => Ok(()),
            // Without a context named, the call is for the browser's own.
            Err(Error::Browser(_)) => {
                connection.call(None, "Browser.setDownloadBehavior", behaviour(false)?).await.map(|_| ())
            }
            Err(err) => Err(err),
        };
        if let Err(err) = set {
            self.shared.state.lock().unwrap().compartments.forget(&compartment.id);
            return Err(err);
        }
        Ok(compartment)
    }

    async fn set_up(&self, compartment: &Compartment, downloads: Option<&Path>) -> Result<()> {
        let connection = &self.shared.connection;
        self.deny_permissions(Some(&compartment.id.0)).await?;
        let behaviour = match downloads {
            Some(folder) => {
                std::fs::create_dir_all(folder).map_err(|err| {
                    Error::Start(format!("the download folder {} cannot be made ({err}).", folder.display()))
                })?;
                let folder = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
                json!({
                    "behavior": "allow",
                    "downloadPath": folder.display().to_string(),
                    "browserContextId": compartment.id.0,
                    "eventsEnabled": true,
                })
            }
            // Download events stay on in every call: the browser keeps one
            // switch for them per connection, not per compartment, so a
            // call without them would silence every other compartment's
            // (seen in the trial: `dispose` then never heard a download end).
            None => {
                json!({ "behavior": "deny", "browserContextId": compartment.id.0, "eventsEnabled": true })
            }
        };
        connection.call(None, "Browser.setDownloadBehavior", behaviour).await?;
        Ok(())
    }

    async fn deny_permissions(&self, context: Option<&str>) -> Result<()> {
        for name in DENIED {
            let mut params = json!({ "permission": { "name": name }, "setting": "denied" });
            if let Some(context) = context {
                params["browserContextId"] = json!(context);
            }
            match self.shared.connection.call(None, "Browser.setPermission", params).await {
                Ok(_) => {}
                // A permission this browser does not know is one it cannot give.
                Err(Error::Browser(text))
                    if text.contains("Unknown permission") || text.contains("unknown") => {}
                Err(err) => return Err(err),
            }
        }
        Ok(())
    }

    /// Every tab of every compartment.
    pub fn tabs(&self) -> Vec<TabInfo> {
        self.shared.tabs(None, None)
    }

    /// A handle on a tab (one a page opened, say), once the browser has
    /// attached it.
    pub async fn tab(&self, id: &TabId) -> Result<Tab> {
        self.shared.tab(id).await
    }

    /// What happens to tabs from now on.
    pub fn tab_events(&self) -> mpsc::UnboundedReceiver<TabEvent> {
        self.shared.tab_events()
    }

    /// Ask the browser to close, then make sure it and everything it
    /// started has gone ([`Browser::close`]).
    pub async fn stop(self) {
        self.close().await;
    }

    /// Ask the browser to close, and wait until every process of it has
    /// ended by itself: on its way out the browser writes what it keeps
    /// (the cookies and storage of its own compartment) to its folder, and
    /// a process ended from outside before that loses what it had not
    /// written yet. Whatever is still running after
    /// [`KEPT_CLOSE_LIMIT`] (a browser whose own compartment was used) or
    /// [`CLOSE_LIMIT`] (one whose compartments keep nothing) is ended then.
    /// `true` when it ended by itself; `false` when it had to be ended.
    pub async fn close(&self) -> bool {
        let limit = if self.shared.state.lock().unwrap().keeps { KEPT_CLOSE_LIMIT } else { CLOSE_LIMIT };
        let began = Instant::now();
        // Every process of it that runs now is waited for, also one that
        // will not be found by its group once the browser's own has gone
        // (Linux: [`Process::ids`] keeps what it sees).
        self.shared.process.ids();
        // (Its answer may not come: the browser may be gone before it.)
        let asked = self.shared.connection.call(None, "Browser.close", json!({}));
        let _ = tokio::time::timeout(limit.min(Duration::from_secs(3)), asked).await;
        let shared = self.shared.clone();
        tokio::task::spawn_blocking(move || {
            let deadline = began + limit;
            while !shared.process.all_gone() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(25));
            }
            let by_itself = shared.process.all_gone();
            shared.process.kill();
            by_itself
        })
        .await
        .unwrap_or(false)
    }

    /// Kill the browser at once (what dropping it does too).
    pub fn kill(&self) {
        self.shared.process.kill();
    }

    /// The handle values the browser was given for its pipe (for checks).
    pub fn pipe_values(&self) -> (usize, usize) {
        self.shared.process.pipe_values
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.shared.process.kill();
        self.shared.connection.close();
    }
}

/// The last lines the browser wrote into its log, as part of a sentence.
fn said(profile: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(log_file(profile)) else { return String::new() };
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    if lines.is_empty() {
        return String::new();
    }
    let tail = lines[lines.len().saturating_sub(3)..].join(" / ");
    let tail: String = tail.chars().take(600).collect();
    format!(" It said: {tail}")
}

/// The reason `Inspector.detached` gives when a tab's page process has
/// ended in a manner the browser does not count as a crash.
const RENDER_PROCESS_GONE: &str = "Render process gone.";

/// How long after that a tab still there (not closed, no new page) counts
/// as crashed: a tab being closed is gone well before.
const GONE_OR_CLOSED: Duration = Duration::from_millis(1500);

impl State {
    /// The page of tab `target` has gone (crashed, killed or ended): the
    /// tab counts as crashed, said once however many of the browser's
    /// signals for it come, and every call still waiting on its session
    /// (`session`, else the tab's) ends at once.
    fn page_gone(state: &Mutex<State>, connection: &Connection, target: &str, session: Option<&str>) {
        let mut state = state.lock().unwrap();
        let known = state.tabs.get(target).and_then(|tab| tab.session.clone());
        if let Some(info) = state.tabs.get_mut(target).and_then(|tab| tab.info.as_mut()) {
            if !std::mem::replace(&mut info.crashed, true) {
                state.tell(TabEvent::Crashed(TabId(target.to_string())));
            }
        }
        drop(state);
        for session in session.into_iter().map(str::to_string).chain(known).collect::<HashSet<_>>() {
            connection.end_session(&session, Error::TabGone);
        }
    }

    /// Tab `id` is gone (closed): it is forgotten, said, and every call
    /// still waiting on its session ends.
    fn tab_destroyed(state: &Mutex<State>, connection: &Connection, id: &str) {
        let mut state = state.lock().unwrap();
        let mut ended = None;
        state.owners.remove(id);
        let own = &mut state.own_tabs;
        own.closing.remove(id);
        own.for_nobody.remove(id);
        own.first.remove(id);
        own.waiting.retain(|waiting| waiting != id);
        if let Some(tab) = state.tabs.remove(id) {
            if let Some(session) = tab.session {
                state.sessions.remove(&session);
                ended = Some(session);
            }
            if tab.info.is_some() {
                state.tell(TabEvent::Closed(TabId(id.to_string())));
            }
        }
        drop(state);
        if let Some(session) = ended {
            connection.end_session(&session, Error::TabGone);
        }
    }

    /// A tab's session `session` was told `Inspector.detached` (`reason`).
    ///
    /// "Render process gone." is also what a tab being closed says, just
    /// before its `Target.targetDestroyed` (which may be heard much later on
    /// a slow machine). So nothing is concluded then, and what waits on the
    /// tab is not ended yet: when the tab is closed, its destroy ends it as
    /// for a closed tab; when the tab is still there a moment later with no
    /// new page, it counts as crashed, and what waits ends then.
    fn detached(state: &Arc<Mutex<State>>, connection: &Connection, session: &str, reason: Option<&str>) {
        let (target, pages) = {
            let state = state.lock().unwrap();
            let target = state.sessions.get(session).cloned();
            let pages = target.as_ref().and_then(|target| state.tabs.get(target)).map(|tab| tab.pages);
            (target, pages.unwrap_or_default())
        };
        let Some(target) = target.filter(|_| reason == Some(RENDER_PROCESS_GONE)) else {
            // Its answers will not come, whatever the reason.
            connection.end_session(session, Error::TabGone);
            return;
        };
        let state = Arc::downgrade(state);
        let connection = connection.clone();
        let session = session.to_string();
        std::thread::spawn(move || {
            std::thread::sleep(GONE_OR_CLOSED);
            let Some(state) = state.upgrade() else { return };
            let still =
                state.lock().unwrap().tabs.get(&target).is_some_and(|tab| {
                    tab.session.as_deref() == Some(session.as_str()) && tab.pages == pages
                });
            if still {
                State::page_gone(&state, &connection, &target, Some(&session));
            }
        });
    }
}

impl Shared {
    pub(crate) fn tab_events(&self) -> mpsc::UnboundedReceiver<TabEvent> {
        let (sender, receiver) = mpsc::unbounded_channel();
        self.state.lock().unwrap().listeners.push(sender);
        receiver
    }

    fn sites_of(&self, scope: &Scope) -> Sites {
        self.state.lock().unwrap().compartments.sites_for(scope)
    }

    /// The rule a tab goes by now: its owner's, else its compartment's.
    fn sites_of_tab(&self, tab: &TabId, compartment: &CompartmentId) -> Sites {
        let state = self.state.lock().unwrap();
        let scope = State::scope_of(&state, &tab.0).unwrap_or_else(|| Scope::of(compartment, None));
        state.compartments.sites_for(&scope)
    }

    /// An event of a tab's session that tells about its page.
    fn page_event(&self, event: &Event, connection: &Connection) {
        let Some(session) = event.session.as_deref() else { return };
        if event.method == "Page.javascriptDialogOpening" && event.params["type"] == "beforeunload" {
            // "Leave this page?" is answered yes at once: nobody sees it.
            connection.send(Some(session), "Page.handleJavaScriptDialog", json!({ "accept": true }));
        }
        let mut state = self.state.lock().unwrap();
        let Some(target) = state.sessions.get(session).cloned() else { return };
        let Some(tab) = state.tabs.get_mut(&target) else { return };
        let was_loading = tab.page.loading;
        let told = tab.page.take(&event.method, &event.params);
        let loading = (tab.page.loading != was_loading).then_some(tab.page.loading);
        // A page that floods its console is no longer listened to until its
        // next document (see `console::CONSOLE_FLOOD`). Sent without
        // waiting: this is the reading thread.
        match tab.page.console_switch() {
            Some(false) => {
                connection.set_deaf(session, true);
                connection.send(Some(session), "Runtime.disable", json!({}));
                connection.send(Some(session), "Log.disable", json!({}));
            }
            Some(true) => {
                connection.set_deaf(session, false);
                connection.send(Some(session), "Runtime.enable", json!({}));
                connection.send(Some(session), "Log.enable", json!({}));
            }
            None => {}
        }
        let id = TabId(target);
        if let Some(loading) = loading {
            state.tell(TabEvent::Loading { tab: id.clone(), loading });
        }
        match told {
            Some(Told::DialogOpened(dialog)) => state.tell(TabEvent::DialogOpened { tab: id, dialog }),
            Some(Told::DialogClosed) => state.tell(TabEvent::DialogClosed(id)),
            None => {}
        }
    }

    /// `Browser.downloadWillBegin` and `Browser.downloadProgress`.
    fn download_event(&self, event: &Event) {
        let params = &event.params;
        let guid = params["guid"].as_str().unwrap_or_default().to_string();
        let mut state = self.state.lock().unwrap();
        if event.method == "Browser.downloadWillBegin" {
            let frame = params["frameId"].as_str().unwrap_or_default();
            let tab = state.tabs.get(frame).and_then(|tab| tab.info.as_ref()).map(|info| info.id.clone());
            let compartment =
                state.tabs.get(frame).and_then(|tab| tab.info.as_ref()).map(|info| info.compartment.clone());
            let owner =
                state.tabs.get(frame).and_then(|tab| tab.info.as_ref()).and_then(|info| info.owner.clone());
            let refused = compartment
                .as_ref()
                .is_some_and(|id| matches!(state.compartments.folders.get(id), Some(None)));
            let download = Download {
                id: guid,
                compartment,
                owner,
                tab: tab.clone(),
                url: params["url"].as_str().unwrap_or_default().to_string(),
                suggested_name: params["suggestedFilename"].as_str().unwrap_or_default().to_string(),
                path: None,
                received: 0,
                total: None,
                state: if refused { DownloadState::Refused } else { DownloadState::ComingIn },
            };
            if refused {
                if let Some(page) =
                    tab.as_ref().and_then(|tab| state.tabs.get_mut(&tab.0)).map(|tab| &mut tab.page)
                {
                    page.gate_stopped(
                        None,
                        &format!(
                            "Octet refused the download of \"{}\": this tab's compartment takes no downloads.",
                            download.suggested_name
                        ),
                    );
                }
            }
            if state.downloads.len() >= DOWNLOADS_KEPT {
                if let Some(at) = state.downloads.iter().position(|old| old.state != DownloadState::ComingIn)
                {
                    state.downloads.remove(at);
                }
            }
            state.downloads.push(download.clone());
            state.tell(TabEvent::Download(download));
            return;
        }
        let folders = state.compartments.folders.clone();
        let Some(download) = state.downloads.iter_mut().find(|download| download.id == guid) else { return };
        if download.state != DownloadState::ComingIn {
            return;
        }
        download.received = params["receivedBytes"].as_f64().unwrap_or(0.0).max(0.0) as u64;
        download.total = params["totalBytes"].as_f64().filter(|total| *total > 0.0).map(|total| total as u64);
        let ended = match params["state"].as_str() {
            Some("completed") => {
                download.state = DownloadState::Finished;
                download.path =
                    params["filePath"].as_str().filter(|path| !path.is_empty()).map(PathBuf::from).or_else(
                        || {
                            let folder = download
                                .compartment
                                .as_ref()
                                .and_then(|id| folders.get(id).cloned().flatten())?;
                            Some(folder.join(&download.suggested_name))
                        },
                    );
                true
            }
            Some("canceled") => {
                download.state = DownloadState::GivenUp;
                true
            }
            _ => false,
        };
        if ended {
            let download = download.clone();
            state.tell(TabEvent::Download(download));
        }
    }

    /// The tabs of a compartment (of one owner's, when one is named), or
    /// every tab.
    fn tabs(&self, compartment: Option<&CompartmentId>, owner: Option<&str>) -> Vec<TabInfo> {
        let state = self.state.lock().unwrap();
        let mut tabs: Vec<TabInfo> = state
            .tabs
            .values()
            .filter_map(|tab| tab.info.clone())
            .filter(|info| compartment.is_none_or(|wanted| info.compartment == *wanted))
            .filter(|info| owner.is_none_or(|wanted| info.owner.as_deref() == Some(wanted)))
            .collect();
        tabs.sort_by(|a, b| a.id.0.cmp(&b.id.0));
        tabs
    }

    async fn tab(self: &Arc<Self>, id: &TabId) -> Result<Tab> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let notified = self.attached.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let state = self.state.lock().unwrap();
                match state.tabs.get(&id.0) {
                    Some(TabState { info: Some(info), session: Some(session), .. }) => {
                        return Ok(Tab {
                            shared: self.clone(),
                            id: id.clone(),
                            compartment: info.compartment.clone(),
                            session: session.clone(),
                        });
                    }
                    Some(_) => {}
                    None if self.connection.is_closed() => return Err(Error::Stopped),
                    None => {}
                }
            }
            if self.connection.is_closed() {
                return Err(Error::Stopped);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || tokio::time::timeout(left, notified).await.is_err() {
                return Err(Error::TabGone);
            }
        }
    }

    fn view_of(&self, scope: &Scope) -> View {
        self.state.lock().unwrap().compartments.view_for(scope)
    }

    /// The size and colours a tab's pages have: its owner's, else its
    /// compartment's.
    fn view_of_tab(&self, tab: &TabId, compartment: &CompartmentId) -> View {
        let state = self.state.lock().unwrap();
        let scope = State::scope_of(&state, &tab.0).unwrap_or_else(|| Scope::of(compartment, None));
        state.compartments.view_for(&scope)
    }

    /// Runs on the reading thread for every event, before anyone else sees
    /// it. Never waits.
    fn look_at(&self, event: &Event, connection: &Connection) {
        let params = &event.params;
        if event.session.is_some() && PAGE_EVENTS.contains(&event.method.as_str()) {
            self.page_event(event, connection);
        }
        match event.method.as_str() {
            "Target.targetCreated" | "Target.targetInfoChanged" => {
                let info = &params["targetInfo"];
                if info["type"] != "page" {
                    return;
                }
                let id = info["targetId"].as_str().unwrap_or_default().to_string();
                if browser_ui(info["url"].as_str().unwrap_or_default()) {
                    // Part of the browser's own window, not a tab: one that
                    // was taken for a tab before its address said so is not
                    // one any more.
                    let mut state = self.state.lock().unwrap();
                    if state.tabs.get(&id).is_some_and(|tab| tab.info.is_some()) {
                        state.tabs.remove(&id);
                        state.owners.remove(&id);
                        state.tell(TabEvent::Closed(TabId(id)));
                    }
                    return;
                }
                let context =
                    CompartmentId(info["browserContextId"].as_str().unwrap_or_default().to_string());
                let mut state = self.state.lock().unwrap();
                if !state.compartments.contexts.contains(&context) {
                    return;
                }
                let opener = info["openerId"].as_str().map(|opener| TabId(opener.to_string()));
                // A tab a page opened is its opener's owner's.
                if !state.owners.contains_key(&id) {
                    if let Some(owner) =
                        opener.as_ref().and_then(|opener| state.owners.get(&opener.0)).cloned()
                    {
                        state.owners.insert(id.clone(), owner);
                    }
                }
                let mut owner = state.owners.get(&id).cloned();
                if owner.is_none() && state.compartments.own.as_ref() == Some(&context) {
                    let own = &mut state.own_tabs;
                    if own.first.contains(&id) || own.closing.contains(&id) {
                        return;
                    }
                    // A link an owner's page opened with a key held.
                    if opener.is_none() && !own.for_nobody.contains(&id) {
                        owner = own.asker(info["url"].as_str().unwrap_or_default());
                    }
                    if let Some(found) = &owner {
                        state.owners.insert(id.clone(), found.clone());
                        state.own_tabs.waiting.retain(|waiting| *waiting != id);
                    } else if !state.own_tabs.for_nobody.contains(&id) {
                        let own = &mut state.own_tabs;
                        if own.making == 0 {
                            state.close_unowned(connection, &id);
                            return;
                        }
                        // Perhaps one Octet is opening: known with its answer.
                        if !own.waiting.contains(&id) {
                            own.waiting.push(id.clone());
                        }
                    }
                }
                let tab = state.tabs.entry(id.clone()).or_insert_with(|| TabState::new(&id));
                let crashed = tab.info.as_ref().is_some_and(|old| old.crashed);
                let new = TabInfo {
                    id: TabId(id),
                    url: info["url"].as_str().unwrap_or_default().to_string(),
                    title: info["title"].as_str().unwrap_or_default().to_string(),
                    compartment: context,
                    opener: opener.or_else(|| tab.info.as_ref().and_then(|old| old.opener.clone())),
                    crashed,
                    owner,
                };
                let fresh = tab.info.is_none();
                if tab.info.as_ref() == Some(&new) {
                    return;
                }
                tab.info = Some(new.clone());
                state.tell(if fresh { TabEvent::Opened(new) } else { TabEvent::Changed(new) });
                drop(state);
                self.attached.notify_waiters();
            }
            // A page of a tab asks for a new tab or window without opening it
            // itself (a link with Ctrl or Shift held); the browser's new tab
            // will not say it was opened by this one.
            "Page.frameRequestedNavigation" => {
                if !matches!(params["disposition"].as_str(), Some("newTab" | "newWindow")) {
                    return;
                }
                let Some(session) = event.session.as_deref() else { return };
                let mut state = self.state.lock().unwrap();
                let Some(target) = state.sessions.get(session).cloned() else { return };
                let in_own = state
                    .tabs
                    .get(&target)
                    .and_then(|tab| tab.info.as_ref())
                    .is_some_and(|info| state.compartments.own.as_ref() == Some(&info.compartment));
                let Some(owner) = state.owners.get(&target).cloned().filter(|_| in_own) else { return };
                let url = params["url"].as_str().unwrap_or_default().to_string();
                state.own_tabs.asked.retain(|(_, _, when)| when.elapsed() < ASKED_FOR);
                state.own_tabs.asked.push((owner, url, Instant::now()));
            }
            "Target.targetDestroyed" => {
                State::tab_destroyed(
                    &self.state,
                    connection,
                    params["targetId"].as_str().unwrap_or_default(),
                );
                self.attached.notify_waiters();
            }
            // A tab's page process has gone. The browser says so in up to
            // three ways (chromium's `RenderFrameDevToolsAgentHost::
            // RenderProcessExited`): for a crash or a kill, `Target.
            // targetCrashed` and the tab's `Inspector.targetCrashed`; for a
            // process that ended in any other manner (a status the browser
            // does not count as a crash, also a tab being closed), only the
            // tab's `Inspector.detached` "Render process gone." A crash
            // signal ends what waits on the tab at once; the detach alone
            // only once it is known not to be a closing ([`State::detached`]).
            "Target.targetCrashed" => {
                State::page_gone(
                    &self.state,
                    connection,
                    params["targetId"].as_str().unwrap_or_default(),
                    None,
                );
            }
            "Inspector.targetCrashed" => {
                if let Some(session) = event.session.as_deref() {
                    let target = self.state.lock().unwrap().sessions.get(session).cloned();
                    State::page_gone(
                        &self.state,
                        connection,
                        target.as_deref().unwrap_or_default(),
                        Some(session),
                    );
                }
            }
            "Inspector.detached" => {
                if let Some(session) = event.session.as_deref() {
                    State::detached(&self.state, connection, session, params["reason"].as_str());
                }
            }
            "Target.attachedToTarget" => {
                let session = params["sessionId"].as_str().unwrap_or_default().to_string();
                let info = &params["targetInfo"];
                let target = info["targetId"].as_str().unwrap_or_default().to_string();
                let context =
                    CompartmentId(info["browserContextId"].as_str().unwrap_or_default().to_string());
                let ours =
                    info["type"] == "page" && !browser_ui(info["url"].as_str().unwrap_or_default()) && {
                        let state = self.state.lock().unwrap();
                        state.compartments.contexts.contains(&context)
                    };
                if ours {
                    let scope = {
                        let state = self.state.lock().unwrap();
                        let opener = info["openerId"].as_str();
                        let owner = state
                            .owners
                            .get(&target)
                            .or_else(|| opener.and_then(|opener| state.owners.get(opener)))
                            .cloned();
                        Scope { context: context.clone(), owner }
                    };
                    self.set_up(connection, &session, &scope);
                    let mut state = self.state.lock().unwrap();
                    state.sessions.insert(session.clone(), target.clone());
                    state.tabs.entry(target.clone()).or_insert_with(|| TabState::new(&target)).session =
                        Some(session.clone());
                }
                if params["waitingForDebugger"].as_bool().unwrap_or(false) {
                    connection.send(Some(&session), "Runtime.runIfWaitingForDebugger", json!({}));
                }
                self.attached.notify_waiters();
            }
            "Target.detachedFromTarget" => {
                let session = params["sessionId"].as_str().unwrap_or_default();
                let mut state = self.state.lock().unwrap();
                if let Some(target) = state.sessions.remove(session) {
                    if let Some(tab) = state.tabs.get_mut(&target) {
                        tab.session = None;
                    }
                }
                drop(state);
                connection.end_session(session, Error::TabGone);
            }
            "Fetch.requestPaused" => self.gate(event, connection),
            // What the network layer never sees (a `blob:` address, which
            // the browser lets a page go to): stopped as it starts, and
            // undone should it still arrive.
            "Page.frameStartedNavigating" => {
                let url = params["url"].as_str().unwrap_or_default();
                if let Some(target) = self.main_frame(event, params["frameId"].as_str()) {
                    if !address::allowed(url) {
                        connection.send(event.session.as_deref(), "Page.stopLoading", json!({}));
                        self.state
                            .lock()
                            .unwrap()
                            .tell(TabEvent::Refused { tab: TabId(target), url: url.to_string() });
                    }
                }
            }
            "Page.frameNavigated" => {
                let frame = &params["frame"];
                // The address comes without its `#` part. The browser turns
                // a page away from an address it refuses by itself to
                // `about:blank#blocked`, which takes the page from the tab.
                let url = format!(
                    "{}{}",
                    frame["url"].as_str().unwrap_or_default(),
                    frame["urlFragment"].as_str().unwrap_or_default()
                );
                let url = url.as_str();
                let bfcache = params["type"] == "BackForwardCacheRestore";
                // A new page in a crashed tab: it is whole again.
                if frame.get("parentId").is_none() {
                    if let Some(target) = self.main_frame(event, frame["id"].as_str()) {
                        let mut state = self.state.lock().unwrap();
                        let sites = State::scope_of(&state, &target)
                            .map(|scope| state.compartments.sites_for(&scope))
                            .unwrap_or_default();
                        let address_ok = address::allowed(url);
                        // A page restored from the back-forward cache skips
                        // `Fetch.requestPaused`, so a site disallowed since
                        // it was first visited is caught and undone here.
                        let site_blocked = bfcache && address_ok && !sites.allows(url);
                        if let Some(tab) = state.tabs.get_mut(&target) {
                            tab.pages += 1;
                            if address_ok && !site_blocked {
                                tab.allowed_at = Some(url.to_string());
                            }
                        }
                        let revived = state
                            .tabs
                            .get_mut(&target)
                            .and_then(|tab| tab.info.as_mut())
                            .and_then(|info| std::mem::take(&mut info.crashed).then(|| info.clone()));
                        if let Some(info) = revived {
                            state.tell(TabEvent::Changed(info));
                        }
                        if !address_ok {
                            let was_at = state.tabs.get(&target).and_then(|tab| tab.allowed_at.clone());
                            state.tell(TabEvent::Refused { tab: TabId(target), url: url.to_string() });
                            drop(state);
                            if let Some(session) = event.session.clone() {
                                undo(connection.clone(), session, was_at, None);
                            }
                        } else if site_blocked {
                            let site = address::site(url).unwrap_or_default();
                            let shown = crate::page::one_line(url, 300);
                            let was_at = state.tabs.get(&target).and_then(|tab| tab.allowed_at.clone());
                            if let Some(tab) = state.tabs.get_mut(&target) {
                                tab.page.gate_stopped(
                                    None,
                                    &format!(
                                        "Octet stopped the tab going to {shown}: the site {site} is not allowed yet."
                                    ),
                                );
                            }
                            state.tell(TabEvent::NotAllowed {
                                tab: TabId(target),
                                url: url.to_string(),
                                site,
                            });
                            drop(state);
                            if let Some(session) = event.session.clone() {
                                undo(connection.clone(), session, was_at, Some(sites));
                            }
                        }
                    }
                }
            }
            // A move within the page (its `#` part, or the page's own
            // history): still where the tab is, for `undo`.
            "Page.navigatedWithinDocument" => {
                let url = params["url"].as_str().unwrap_or_default();
                if let Some(target) = self.main_frame(event, params["frameId"].as_str()) {
                    if address::allowed(url) {
                        if let Some(tab) = self.state.lock().unwrap().tabs.get_mut(&target) {
                            tab.allowed_at = Some(url.to_string());
                        }
                    }
                }
            }
            // Downloads (only of compartments that have a folder: the others
            // refuse them before they begin).
            "Browser.downloadWillBegin" => self.download_event(event),
            "Browser.downloadProgress" => {
                self.download_event(event);
                if matches!(params["state"].as_str(), Some("completed" | "canceled")) {
                    self.download_ended.notify_waiters();
                }
            }
            _ => {}
        }
    }

    /// The tab's id when `frame` is the main frame of the event's session's tab.
    fn main_frame(&self, event: &Event, frame: Option<&str>) -> Option<String> {
        let session = event.session.as_deref()?;
        let target = self.state.lock().unwrap().sessions.get(session).cloned()?;
        (frame == Some(target.as_str())).then_some(target)
    }

    /// A new tab of a compartment, before its page runs: hold its top-level
    /// navigations, give it the compartment's size and light or dark.
    fn set_up(&self, connection: &Connection, session: &str, scope: &Scope) {
        let view = self.view_of(scope);
        let session = Some(session);
        connection.send(session, "Page.enable", json!({}));
        connection.send(session, "Page.setLifecycleEventsEnabled", json!({ "enabled": true }));
        // The console, uncaught errors, what the browser says, and requests,
        // from before the first page loads (the tab still waits). The
        // browser keeps at most a little of what pages answered for this.
        connection.send(session, "Runtime.enable", json!({}));
        connection.send(session, "Log.enable", json!({}));
        // Octet's helper, in its own isolated world of every new document,
        // before the page's own scripts (see `script::HELPER`).
        connection.send(
            session,
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": crate::script::HELPER, "worldName": crate::script::WORLD }),
        );
        connection.send(
            session,
            "Network.enable",
            json!({ "maxTotalBufferSize": 2_000_000, "maxResourceBufferSize": 1_000_000, "maxPostDataSize": 0 }),
        );
        connection.send(
            session,
            "Fetch.enable",
            json!({ "patterns": [{ "urlPattern": "*", "resourceType": "Document", "requestStage": "Request" }] }),
        );
        for (method, params) in view_commands(view) {
            connection.send(session, method, params);
        }
    }

    /// A top-level document request of a tab (each hop of a redirect, a
    /// form sent, the first page of a tab a page opened, a step back that
    /// fetches): through when its address is one Octet opens and its site
    /// one the tab's compartment may go to, failed before it leaves
    /// otherwise. Frames, pictures, scripts and a page's own requests are
    /// not held here at all (only `Document` requests are paused, and those
    /// of frames go on).
    fn gate(&self, event: &Event, connection: &Connection) {
        let params = &event.params;
        let request = params["requestId"].as_str().unwrap_or_default();
        let url = params["request"]["url"].as_str().unwrap_or_default();
        let network_id = params["networkId"].as_str();
        let session = event.session.as_deref();
        let mut state = self.state.lock().unwrap();
        let target = session.and_then(|session| state.sessions.get(session).cloned());
        let main_frame = target.as_deref().is_some_and(|target| params["frameId"].as_str() == Some(target));
        let Some(target) = target.filter(|_| main_frame) else {
            drop(state);
            connection.send(session, "Fetch.continueRequest", json!({ "requestId": request }));
            return;
        };
        // Its owner's rule in a shared compartment, else its compartment's.
        let sites = State::scope_of(&state, &target)
            .map(|scope| state.compartments.sites_for(&scope))
            .unwrap_or_default();
        let shown = crate::page::one_line(url, 300);
        if !address::allowed(url) {
            connection.send(
                session,
                "Fetch.failRequest",
                json!({ "requestId": request, "errorReason": "BlockedByClient" }),
            );
            if let Some(tab) = state.tabs.get_mut(&target) {
                tab.page.gate_stopped(
                    network_id,
                    &format!("Octet stopped the tab going to {shown}: an address Octet does not open."),
                );
            }
            state.tell(TabEvent::Refused { tab: TabId(target), url: url.to_string() });
        } else if !sites.allows(url) {
            let site = address::site(url).unwrap_or_default();
            connection.send(
                session,
                "Fetch.failRequest",
                json!({ "requestId": request, "errorReason": NOT_ALLOWED_REASON }),
            );
            if let Some(tab) = state.tabs.get_mut(&target) {
                tab.page.gate_stopped(
                    network_id,
                    &format!("Octet stopped the tab going to {shown}: the site {site} is not allowed yet."),
                );
            }
            state.tell(TabEvent::NotAllowed { tab: TabId(target), url: url.to_string(), site });
        } else {
            drop(state);
            connection.send(session, "Fetch.continueRequest", json!({ "requestId": request }));
        }
    }
}

/// Take a tab away from a page it should never have reached: back to
/// `was_at`, the last address Octet would open that the tab was at, by its
/// history when that page is the one before (a page brought back keeps
/// what was done on it), else by going there again: the page turned away
/// may have taken that page's place in the history (a page that leaves
/// while it still loads does, which a busy computer makes likelier; seen
/// on two processors: a tab sent to the empty page, its first page having
/// been replaced so; with a page before, it would go back one too far).
/// With no such address, to the last page of its history Octet would open,
/// or to the empty page. On a thread of its own: the reading thread must
/// not wait.
fn undo(connection: Connection, session: String, was_at: Option<String>, sites: Option<Sites>) {
    let ok = move |url: &str| address::allowed(url) && sites.as_ref().is_none_or(|sites| sites.allows(url));
    std::thread::spawn(move || {
        let session = Some(session.as_str());
        if let Ok(history) = connection.call_blocking(session, "Page.getNavigationHistory", json!({})) {
            let current = history["currentIndex"].as_u64().unwrap_or(0) as usize;
            let entries = history["entries"].as_array().cloned().unwrap_or_default();
            // Taken back already: the browser may tell of one page it turns
            // away more than once, and an undo that finds the tab back where
            // it was would take it one page further.
            if entries.get(current).and_then(|entry| entry["url"].as_str()).is_some_and(&ok) {
                return;
            }
            // A back-forward cache restore stepped backward from `was_at`:
            // the page we left is then the next entry in history, not an
            // earlier one.
            if let Some(was) = was_at.as_deref().filter(|was| ok(was)) {
                if let Some(next) =
                    entries.get(current.saturating_add(1)).filter(|entry| entry["url"].as_str() == Some(was))
                {
                    let _ = connection.call_blocking(
                        session,
                        "Page.navigateToHistoryEntry",
                        json!({ "entryId": next["id"] }),
                    );
                    return;
                }
            }
            let earlier = entries[..current.min(entries.len())]
                .iter()
                .rev()
                .find(|entry| entry["url"].as_str().is_some_and(&ok));
            // The page turned away took the place of the one it left: that
            // one is not in the history, and the earlier page is not where
            // the tab was.
            let replaced = |entry: &&Value| was_at.as_deref().is_some_and(|was| entry["url"] != was);
            if let Some(entry) = earlier.filter(|entry| !replaced(entry)) {
                let _ = connection.call_blocking(
                    session,
                    "Page.navigateToHistoryEntry",
                    json!({ "entryId": entry["id"] }),
                );
                return;
            }
        }
        let to = was_at.filter(|was| ok(was)).unwrap_or_else(|| "about:blank".to_string());
        let _ = connection.call_blocking(session, "Page.navigate", json!({ "url": to }));
    });
}

/// The page's metrics for a view: its size in CSS pixels (`height` in place
/// of the view's when given) and the zoom as the device's pixel ratio.
pub(crate) fn metrics(view: View, height: Option<u32>) -> Value {
    let (width, page_height) = view.page_size();
    json!({
        "width": width,
        "height": height.unwrap_or(page_height),
        "deviceScaleFactor": view.scale(),
        "mobile": view.mobile,
    })
}

/// The commands that give a tab a size, light or dark, and a zoom.
pub(crate) fn view_commands(view: View) -> Vec<(&'static str, Value)> {
    vec![
        ("Emulation.setDeviceMetricsOverride", metrics(view, None)),
        (
            "Emulation.setEmulatedMedia",
            json!({ "features": [{ "name": "prefers-color-scheme", "value": if view.dark { "dark" } else { "light" } }] }),
        ),
    ]
}

/// One compartment: what a thread's tabs share, and nothing else does. In
/// the browser's own compartment ([`Browser::own_compartment`]) several
/// owners may have tabs: each owner's part of it ([`Compartment::for_owner`])
/// has its own rule of sites, its own size and its own tabs, and shares
/// only cookies and storage with the others.
pub struct Compartment {
    shared: Arc<Shared>,
    id: CompartmentId,
    /// The owner whose part of the compartment this is.
    owner: Option<String>,
}

impl Compartment {
    pub fn id(&self) -> &CompartmentId {
        &self.id
    }

    /// The owner whose part of a shared compartment this is.
    pub fn owner(&self) -> Option<&str> {
        self.owner.as_deref()
    }

    fn scope(&self) -> Scope {
        Scope::of(&self.id, self.owner.as_deref())
    }

    /// One owner's part of this compartment: the tabs it opens are that
    /// owner's (and so are those their pages open); its rule of sites and
    /// its size are its own, starting as [`Sites::none`] and the usual size.
    /// What the browser keeps for the compartment (cookies, storage) is
    /// shared by every owner.
    pub fn for_owner(&self, owner: &str) -> Compartment {
        let part =
            Compartment { shared: self.shared.clone(), id: self.id.clone(), owner: Some(owner.to_string()) };
        let mut state = self.shared.state.lock().unwrap();
        let scope = part.scope();
        state.compartments.views.entry(scope.clone()).or_default();
        state.compartments.sites.entry(scope).or_insert_with(Sites::none);
        drop(state);
        part
    }

    /// Open a tab at `address` and wait up to `limit` for it to load. An
    /// address of a site the compartment may not go to yet is
    /// [`Error::NotAllowed`], and no tab is opened.
    pub async fn open(&self, address: &str, limit: Duration) -> Result<(Tab, Navigated)> {
        let address = address::normalize(address).map_err(Error::Refused)?;
        not_allowed(&self.shared.sites_of(&self.scope()), &address)?;
        let own = self.shared.state.lock().unwrap().compartments.own.as_ref() == Some(&self.id);
        // The browser's own context is the one a tab is made in when none
        // is named.
        let params = if own {
            json!({ "url": "about:blank" })
        } else {
            json!({ "url": "about:blank", "browserContextId": self.id.0 })
        };
        if own {
            self.shared.state.lock().unwrap().own_tabs.making += 1;
        }
        let answer = self.shared.connection.call(None, "Target.createTarget", params).await;
        let made =
            answer.as_ref().ok().map(|answer| answer["targetId"].as_str().unwrap_or_default().to_string());
        if own {
            let mut state = self.shared.state.lock().unwrap();
            if let Some(id) = &made {
                if let Some(owner) = &self.owner {
                    state.owners.insert(id.clone(), owner.clone());
                } else {
                    state.own_tabs.for_nobody.insert(id.clone());
                }
                state.own_tabs.waiting.retain(|waiting| waiting != id);
            }
            state.own_tabs.making -= 1;
            if state.own_tabs.making == 0 {
                // What came meanwhile and is none of Octet's is nobody's.
                for id in std::mem::take(&mut state.own_tabs.waiting) {
                    if !state.owners.contains_key(&id) && !state.own_tabs.for_nobody.contains(&id) {
                        state.close_unowned(&self.shared.connection, &id);
                    }
                }
            }
        }
        let id = TabId(made.unwrap_or_default());
        answer?;
        if let Some(owner) = &self.owner {
            // Its owner, before its first page: the gate goes by its rule.
            let mut state = self.shared.state.lock().unwrap();
            state.owners.insert(id.0.clone(), owner.clone());
            let changed = state.tabs.get_mut(&id.0).and_then(|tab| tab.info.as_mut()).and_then(|info| {
                (info.owner.as_deref() != Some(owner.as_str())).then(|| {
                    info.owner = Some(owner.clone());
                    info.clone()
                })
            });
            if let Some(info) = changed {
                state.tell(TabEvent::Changed(info));
            }
        }
        let tab = self.shared.tab(&id).await?;
        if self.owner.is_some() {
            // It was set up before its owner was known: its owner's size.
            for (method, params) in view_commands(self.view()) {
                self.shared.connection.call(Some(&tab.session), method, params).await?;
            }
        }
        if address == "about:blank" {
            return Ok((tab, Navigated::Loaded));
        }
        let navigated = tab.navigate(&address, limit).await?;
        Ok((tab, navigated))
    }

    /// Which sites the compartment's tabs (its owner's, in a shared one)
    /// may go to, from the next request on (a page already there stays).
    /// Every compartment starts with [`Sites::none`]: this machine's own
    /// pages only.
    pub fn set_sites(&self, sites: Sites) {
        self.shared.state.lock().unwrap().compartments.sites.insert(self.scope(), sites);
    }

    pub fn sites(&self) -> Sites {
        self.shared.sites_of(&self.scope())
    }

    /// The compartment's downloads (its owner's, in a shared one), oldest
    /// first: those under way and the last that ended (or were refused).
    pub fn downloads(&self) -> Vec<Download> {
        let state = self.shared.state.lock().unwrap();
        state
            .downloads
            .iter()
            .filter(|download| download.compartment.as_ref() == Some(&self.id))
            .filter(|download| self.owner.is_none() || download.owner == self.owner)
            .cloned()
            .collect()
    }

    /// The compartment's tabs (its owner's, in a shared one), those its
    /// pages opened included.
    pub fn tabs(&self) -> Vec<TabInfo> {
        self.shared.tabs(Some(&self.id), self.owner.as_deref())
    }

    pub fn view(&self) -> View {
        self.shared.view_of(&self.scope())
    }

    /// Give every page of the compartment (its owner's, in a shared one)
    /// this size and light or dark, now and for tabs opened later.
    pub async fn set_view(&self, view: View) -> Result<()> {
        if view.width == 0 || view.height == 0 || view.width > 10_000 || view.height > 10_000 {
            return Err(Error::Refused("A page is between 1 and 10000 pixels wide and high.".into()));
        }
        let sessions: Vec<String> = {
            let mut state = self.shared.state.lock().unwrap();
            state.compartments.views.insert(self.scope(), view);
            state
                .tabs
                .values()
                .filter(|tab| {
                    tab.info.as_ref().is_some_and(|info| {
                        info.compartment == self.id && (self.owner.is_none() || info.owner == self.owner)
                    })
                })
                .filter_map(|tab| tab.session.clone())
                .collect()
        };
        for session in sessions {
            for (method, params) in view_commands(view) {
                self.shared.connection.call(Some(&session), method, params).await?;
            }
        }
        Ok(())
    }

    /// Throw the compartment away with everything in it: its tabs, cookies,
    /// storage and cache. Its downloads end first: each gets
    /// [`DOWNLOADS_FINISH`] to finish by itself (its file may be whole on
    /// disk before the browser is done with it), what is still coming in is
    /// given up, and the browser gets up to [`DOWNLOADS_END`] to end that.
    /// (Trial: this Edge's browser process crashed now and then when a
    /// compartment went right after a download; findings, question 12.)
    ///
    /// One owner's part of a shared compartment: only its tabs close, and
    /// only its downloads end; what the browser keeps for the compartment
    /// stays. The browser's own compartment itself is never thrown away
    /// (its tabs close; what it keeps goes with its profile folder).
    pub async fn dispose(self) -> Result<()> {
        let unfinished = |shared: &Shared| -> Vec<String> {
            let state = shared.state.lock().unwrap();
            state
                .downloads
                .iter()
                .filter(|download| download.state == DownloadState::ComingIn)
                .filter(|download| download.compartment.as_ref().is_none_or(|of| *of == self.id))
                .filter(|download| self.owner.is_none() || download.owner == self.owner)
                .map(|download| download.id.clone())
                .collect()
        };
        let until_ended = |limit: Duration| {
            let deadline = tokio::time::Instant::now() + limit;
            let shared = &self.shared;
            let unfinished = &unfinished;
            async move {
                loop {
                    let ended = shared.download_ended.notified();
                    if unfinished(shared).is_empty() || shared.connection.is_closed() {
                        return;
                    }
                    if tokio::time::timeout_at(deadline, ended).await.is_err() {
                        return;
                    }
                }
            }
        };
        // A download whose file is whole ends by itself in a moment; one
        // still coming in is given up.
        until_ended(DOWNLOADS_FINISH).await;
        for guid in unfinished(&self.shared) {
            self.shared.connection.send(
                None,
                "Browser.cancelDownload",
                json!({ "guid": guid, "browserContextId": self.id.0 }),
            );
        }
        until_ended(DOWNLOADS_END).await;
        let own = self.shared.state.lock().unwrap().compartments.own.as_ref() == Some(&self.id);
        let part = self.owner.is_some() || own;
        let result = if part {
            // Its tabs close, one by one.
            let tabs: Vec<TabId> = self.tabs().into_iter().map(|info| info.id).collect();
            let mut result = Ok(());
            for tab in tabs {
                let closed = self
                    .shared
                    .connection
                    .call(None, "Target.closeTarget", json!({ "targetId": tab.0 }))
                    .await;
                if let Err(err) = closed {
                    if !matches!(err, Error::Browser(_)) {
                        result = Err(err);
                    }
                }
            }
            result
        } else {
            self.shared
                .connection
                .call(None, "Target.disposeBrowserContext", json!({ "browserContextId": self.id.0 }))
                .await
                .map(|_| ())
        };
        let mut state = self.shared.state.lock().unwrap();
        match &self.owner {
            Some(_) => {
                let scope = self.scope();
                state.compartments.views.remove(&scope);
                state.compartments.sites.remove(&scope);
            }
            None => state.compartments.forget(&self.id),
        }
        let gone: Vec<String> = state
            .tabs
            .iter()
            .filter(|(_, tab)| {
                tab.info.as_ref().is_some_and(|info| {
                    info.compartment == self.id && (self.owner.is_none() || info.owner == self.owner)
                })
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in gone {
            state.owners.remove(&id);
            if let Some(tab) = state.tabs.remove(&id) {
                if let Some(session) = tab.session {
                    state.sessions.remove(&session);
                }
                state.tell(TabEvent::Closed(TabId(id)));
            }
        }
        result
    }
}

/// One tab.
#[derive(Clone)]
pub struct Tab {
    pub(crate) shared: Arc<Shared>,
    id: TabId,
    compartment: CompartmentId,
    pub(crate) session: String,
}

impl Tab {
    pub fn id(&self) -> &TabId {
        &self.id
    }

    pub fn compartment(&self) -> &CompartmentId {
        &self.compartment
    }

    /// The session the tab is spoken to through.
    pub fn session(&self) -> &str {
        &self.session
    }

    /// What is known about the tab now.
    pub fn info(&self) -> Option<TabInfo> {
        self.shared.state.lock().unwrap().tabs.get(&self.id.0).and_then(|tab| tab.info.clone())
    }

    /// The size and light or dark of the tab's page.
    pub fn view(&self) -> View {
        self.shared.view_of_tab(&self.id, &self.compartment)
    }

    /// Send the tab any command and wait for the answer.
    ///
    /// Once the tab's page has crashed, only what the browser itself does
    /// for a tab is sent (loading it again, another address, going back or
    /// forward); anything the page would have to answer is refused at once,
    /// since the browser would keep it waiting until a new page is there.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        if self.info().is_some_and(|info| info.crashed) && !WITHOUT_A_PAGE.contains(&method) {
            return Err(Error::Refused(
                "The page in this tab has crashed: it can be loaded again, sent to another address or closed."
                    .into(),
            ));
        }
        self.shared
            .connection
            .call(Some(&self.session), method, params)
            .await
            .map_err(|err| self.gone_or(err))
    }

    /// [`Tab::call`] without waiting: where the answer will come (to be
    /// kept by whoever must have it also after the asker stopped waiting).
    /// The answer's error goes through [`Tab::gone_or`].
    pub(crate) fn ask(&self, method: &str, params: Value) -> Result<crate::cdp::Asked> {
        if self.info().is_some_and(|info| info.crashed) && !WITHOUT_A_PAGE.contains(&method) {
            return Err(Error::Refused(
                "The page in this tab has crashed: it can be loaded again, sent to another address or closed."
                    .into(),
            ));
        }
        self.shared.connection.ask(Some(&self.session), method, params)
    }

    pub(crate) fn gone_or(&self, err: Error) -> Error {
        match err {
            Error::Browser(text) if text.contains("Session with given id not found") => Error::TabGone,
            other => other,
        }
    }

    /// The tab's events from now on.
    pub fn events(&self) -> mpsc::UnboundedReceiver<Event> {
        self.shared.connection.events(Some(Some(&self.session)))
    }

    /// Go to `address` and wait up to `limit` for the page to load.
    ///
    /// The limit holds also while the server has not answered at all. Going
    /// there goes on after the limit, as it does for a page still loading;
    /// until the server answers, the browser keeps what is asked of the page
    /// (a script, a picture) waiting.
    ///
    /// The address is sent as [`address::normalize`] writes it out. A site
    /// the compartment may not go to yet is [`Error::NotAllowed`], whether
    /// it is the address itself (nothing is sent then) or a hop of a
    /// redirect on the way (the tab stays where it was).
    pub async fn navigate(&self, address: &str, limit: Duration) -> Result<Navigated> {
        let address = address::normalize(address).map_err(Error::Refused)?;
        not_allowed(&self.shared.sites_of_tab(&self.id, &self.compartment), &address)?;
        let mut events = self.events();
        let mut stops = self.shared.tab_events();
        let mut halts = self.shared.tab_events();
        let began = tokio::time::Instant::now();
        // The browser answers once the new page has begun (its server's
        // answer has come), which counts within the limit: a server that
        // never answers, or a busy computer, would hold the call past it.
        let asked = self.call("Page.navigate", json!({ "url": address }));
        let answer = match self.begin_loading(asked, &mut halts, limit).await {
            Began::Answer(answer) => answer?,
            Began::TimedOut => return Ok(Navigated::TimedOut),
            Began::Stopped => return Ok(Navigated::Stopped),
        };
        if let Some(text) = answer["errorText"].as_str().filter(|text| !text.is_empty()) {
            if let Some(err) = self.stopped_in(&mut stops) {
                return Err(err);
            }
            return Ok(Navigated::Failed(text.to_string()));
        }
        let Some(loader) = answer["loaderId"].as_str().map(str::to_string) else {
            // Within the same page (a `#` part): nothing to load.
            return Ok(Navigated::Loaded);
        };
        self.until_loaded(&mut events, &mut stops, Some(&loader), limit.saturating_sub(began.elapsed())).await
    }

    /// The gate's stop of this tab among `stops`, if there is one.
    fn stopped_in(&self, stops: &mut mpsc::UnboundedReceiver<TabEvent>) -> Option<Error> {
        while let Ok(event) = stops.try_recv() {
            if let Some(err) = self.stopped_by(&event) {
                return Some(err);
            }
        }
        None
    }

    /// Wait up to `limit` for the answer to `call`, which begins loading a
    /// page, unless the tab's loading is stopped first ([`Tab::stop`], told
    /// among `halts`).
    async fn begin_loading(
        &self,
        call: impl std::future::Future<Output = Result<Value>>,
        halts: &mut mpsc::UnboundedReceiver<TabEvent>,
        limit: Duration,
    ) -> Began {
        tokio::pin!(call);
        let deadline = tokio::time::sleep(limit);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                answer = &mut call => return Began::Answer(answer),
                _ = &mut deadline => return Began::TimedOut,
                Some(event) = halts.recv() => {
                    if self.halted_by(&event) {
                        return Began::Stopped;
                    }
                }
            }
        }
    }

    fn halted_by(&self, event: &TabEvent) -> bool {
        matches!(event, TabEvent::LoadStopped(tab) if *tab == self.id)
    }

    fn stopped_by(&self, event: &TabEvent) -> Option<Error> {
        match event {
            TabEvent::NotAllowed { tab, url, site } if *tab == self.id => {
                Some(Error::NotAllowed { url: url.clone(), site: site.clone() })
            }
            _ => None,
        }
    }

    /// Go back one page in the tab's history.
    pub async fn back(&self, limit: Duration) -> Result<Navigated> {
        self.history(-1, limit).await
    }

    /// Go forward one page in the tab's history.
    pub async fn forward(&self, limit: Duration) -> Result<Navigated> {
        self.history(1, limit).await
    }

    async fn history(&self, step: i64, limit: Duration) -> Result<Navigated> {
        let history = self.call("Page.getNavigationHistory", json!({})).await?;
        let current = history["currentIndex"].as_i64().unwrap_or(0);
        let entries = history["entries"].as_array().cloned().unwrap_or_default();
        let Some(entry) = usize::try_from(current + step).ok().and_then(|index| entries.get(index)) else {
            return Err(Error::Refused(
                if step < 0 {
                    "There is no earlier page in this tab."
                } else {
                    "There is no later page in this tab."
                }
                .into(),
            ));
        };
        // Check the target entry before navigating: a page restored from the
        // back-forward cache (including `Cache-Control: no-store` pages under
        // newer Chrome BFCache rules) skips `Fetch.requestPaused`.
        if let Some(url) = entry["url"].as_str().filter(|url| !url.is_empty()) {
            address::check(url).map_err(Error::Refused)?;
            not_allowed(&self.shared.sites_of_tab(&self.id, &self.compartment), url)?;
        }
        let mut events = self.events();
        let mut stops = self.shared.tab_events();
        let mut halts = self.shared.tab_events();
        let began = tokio::time::Instant::now();
        let asked = self.call("Page.navigateToHistoryEntry", json!({ "entryId": entry["id"] }));
        // (Its answer counts within the limit, as `navigate`'s does.)
        match self.begin_loading(asked, &mut halts, limit).await {
            Began::Answer(answer) => answer?,
            Began::TimedOut => return Ok(Navigated::TimedOut),
            Began::Stopped => return Ok(Navigated::Stopped),
        };
        self.until_loaded(&mut events, &mut stops, None, limit.saturating_sub(began.elapsed())).await
    }

    /// Load the page again.
    pub async fn reload(&self, limit: Duration) -> Result<Navigated> {
        self.load_again(false, limit).await
    }

    /// Load the page again, ignoring what the browser kept of it (its
    /// cache): everything is fetched anew. Waits as [`Tab::reload`] does.
    pub async fn hard_reload(&self, limit: Duration) -> Result<Navigated> {
        self.load_again(true, limit).await
    }

    async fn load_again(&self, ignore_cache: bool, limit: Duration) -> Result<Navigated> {
        let mut events = self.events();
        let mut stops = self.shared.tab_events();
        let mut halts = self.shared.tab_events();
        let began = tokio::time::Instant::now();
        // (Its answer counts within the limit, as `navigate`'s does.)
        let asked = self.call("Page.reload", json!({ "ignoreCache": ignore_cache }));
        match self.begin_loading(asked, &mut halts, limit).await {
            Began::Answer(answer) => answer?,
            Began::TimedOut => return Ok(Navigated::TimedOut),
            Began::Stopped => return Ok(Navigated::Stopped),
        };
        self.until_loaded(&mut events, &mut stops, None, limit.saturating_sub(began.elapsed())).await
    }

    /// Stop loading the tab's page (the browser's Stop): what has come
    /// stays, and the tab is not loading after. A navigation of this tab
    /// that waits for its page meanwhile ends as [`Navigated::Stopped`].
    pub async fn stop(&self) -> Result<()> {
        self.shared.state.lock().unwrap().tell(TabEvent::LoadStopped(self.id.clone()));
        self.call("Page.stopLoading", json!({})).await?;
        // Not loading any more, whether or not the browser says so (it does
        // not for a page whose server had not answered yet).
        let mut state = self.shared.state.lock().unwrap();
        let was_loading =
            state.tabs.get_mut(&self.id.0).is_some_and(|tab| std::mem::take(&mut tab.page.loading));
        if was_loading {
            state.tell(TabEvent::Loading { tab: self.id.clone(), loading: false });
        }
        Ok(())
    }

    /// Whether the tab's page is loading now.
    pub fn is_loading(&self) -> bool {
        self.with_page(|page| page.loading).unwrap_or(false)
    }

    /// Wait for the main frame's `load` (of `loader` when given), a page
    /// brought back whole from the back-forward cache, or a move within the
    /// same page.
    async fn until_loaded(
        &self,
        events: &mut mpsc::UnboundedReceiver<Event>,
        stops: &mut mpsc::UnboundedReceiver<TabEvent>,
        loader: Option<&str>,
        limit: Duration,
    ) -> Result<Navigated> {
        let main = self.id.0.as_str();
        let waiting = async {
            loop {
                let event = tokio::select! {
                    biased;
                    Some(stop) = stops.recv() => {
                        if let Some(err) = self.stopped_by(&stop) {
                            return Err(err);
                        }
                        if self.halted_by(&stop) {
                            return Ok(Navigated::Stopped);
                        }
                        continue;
                    }
                    event = events.recv() => event,
                };
                let Some(event) = event else { break };
                let params = &event.params;
                let done = match event.method.as_str() {
                    "Page.lifecycleEvent" => {
                        params["name"] == "load"
                            && params["frameId"] == main
                            && loader.is_none_or(|loader| params["loaderId"] == loader)
                    }
                    "Page.frameNavigated" => {
                        params["frame"]["id"] == main
                            && params["type"] == "BackForwardCacheRestore"
                            && loader.is_none()
                    }
                    "Page.navigatedWithinDocument" => params["frameId"] == main && loader.is_none(),
                    "Inspector.targetCrashed" => return Err(Error::TabGone),
                    "Inspector.detached" => return Err(Error::TabGone),
                    _ => false,
                };
                if done {
                    return Ok(Navigated::Loaded);
                }
            }
            Err(if self.shared.connection.is_closed() { Error::Stopped } else { Error::TabGone })
        };
        match tokio::time::timeout(limit, waiting).await {
            Ok(result) => result,
            Err(_) => Ok(Navigated::TimedOut),
        }
    }

    /// Close the tab.
    pub async fn close(&self) -> Result<()> {
        self.shared
            .connection
            .call(None, "Target.closeTarget", json!({ "targetId": self.id.0 }))
            .await
            .map(|_| ())
    }

    /// Something of the tab's page state, or `None` once the tab is gone.
    pub(crate) fn with_page<T>(&self, what: impl FnOnce(&mut PageState) -> T) -> Option<T> {
        let mut state = self.shared.state.lock().unwrap();
        state.tabs.get_mut(&self.id.0).map(|tab| what(&mut tab.page))
    }

    /// The dialog the tab's page shows now, if it shows one.
    pub fn dialog(&self) -> Option<Dialog> {
        self.with_page(|page| page.dialog.clone()).flatten()
    }

    /// The tab's console, from its first page on: the entries after number
    /// `since` (all with `0`) of these kinds (all with an empty list),
    /// oldest first. Only the last [`crate::CONSOLE_KEPT`] entries are
    /// kept. Reading never waits for the page.
    pub fn console(&self, since: u64, kinds: &[ConsoleKind]) -> Vec<ConsoleEntry> {
        self.with_page(|page| page.console.read(Some(since), kinds)).unwrap_or_default()
    }

    /// Empty the tab's console (numbers go on from where they were).
    pub fn clear_console(&self) {
        self.with_page(|page| page.console.clear());
    }

    /// Whether the tab is still open (not whether its page is whole).
    pub fn is_open(&self) -> bool {
        self.with_page(|_| ()).is_some()
    }

    /// Whether the tab's page has crashed.
    pub fn has_crashed(&self) -> bool {
        self.info().is_some_and(|info| info.crashed)
    }
}

/// [`Error::NotAllowed`] when `sites` keeps a tab from `url`.
fn not_allowed(sites: &Sites, url: &str) -> Result<()> {
    if sites.allows(url) {
        return Ok(());
    }
    Err(Error::NotAllowed { url: url.to_string(), site: address::site(url).unwrap_or_default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(extra: &[&str]) -> std::result::Result<Vec<String>, String> {
        command_line(&extra.iter().map(|flag| flag.to_string()).collect::<Vec<_>>())
    }

    fn with_prefix<'a>(flags: &'a [String], prefix: &str) -> Vec<&'a String> {
        flags.iter().filter(|flag| flag.starts_with(prefix)).collect()
    }

    #[test]
    fn a_new_tab_without_an_opener_is_the_owner_who_alone_asked_for_it() {
        let mut own = OwnTabs::default();
        let now = Instant::now();
        own.asked.push(("A".into(), "http://127.0.0.1:1/x".into(), now));
        assert_eq!(own.asker(""), None);
        assert_eq!(own.asker("http://127.0.0.1:1/y"), None);
        assert_eq!(own.asker("http://127.0.0.1:1/x").as_deref(), Some("A"));
        // Each ask is one tab's.
        assert_eq!(own.asker("http://127.0.0.1:1/x"), None);
        // Two owners asked for the same address: it is nobody's.
        own.asked.push(("A".into(), "http://127.0.0.1:1/x".into(), now));
        own.asked.push(("B".into(), "http://127.0.0.1:1/x".into(), now));
        assert_eq!(own.asker("http://127.0.0.1:1/x"), None);
        // The same owner twice is still that owner's.
        own.asked.clear();
        own.asked.push(("A".into(), "http://127.0.0.1:1/x".into(), now));
        own.asked.push(("A".into(), "http://127.0.0.1:1/x".into(), now));
        assert_eq!(own.asker("http://127.0.0.1:1/x").as_deref(), Some("A"));
        assert_eq!(own.asker("http://127.0.0.1:1/x").as_deref(), Some("A"));
        // An ask too long ago is over.
        if let Some(then) = now.checked_sub(ASKED_FOR + Duration::from_secs(1)) {
            own.asked.push(("A".into(), "http://127.0.0.1:1/x".into(), then));
            assert_eq!(own.asker("http://127.0.0.1:1/x"), None);
        }
    }

    #[test]
    fn the_browsers_own_window_pages_are_no_tabs() {
        assert!(browser_ui("chrome://webui-toolbar.top-chrome/"));
        assert!(browser_ui("chrome://omnibox-popup.top-chrome/"));
        assert!(browser_ui("CHROME://Tab-Search.Top-Chrome/x?y"));
        assert!(browser_ui("edge://webui-toolbar.top-chrome/"));
        assert!(!browser_ui("chrome://settings/"));
        assert!(!browser_ui("http://webui-toolbar.top-chrome/"));
        assert!(!browser_ui("about:blank"));
        assert!(!browser_ui("chrome://top-chrome.example/"));
    }

    #[test]
    fn the_sandbox_and_ports_cannot_be_asked_for() {
        assert!(line(&["--no-sandbox"]).unwrap_err().contains("sandbox"));
        assert!(line(&["--remote-debugging-port=9222"]).unwrap_err().contains("port"));
        assert!(line(&["--user-data-dir=C:\\x"]).is_err());
        // However the flag is written: the browser also reads one dash.
        assert!(line(&["-remote-debugging-port=9222"]).unwrap_err().contains("port"));
        assert!(line(&["-no-sandbox"]).unwrap_err().contains("sandbox"));
        if cfg!(windows) {
            // On Windows also `/`, and names in any case.
            assert!(line(&["/remote-debugging-port=9222"]).is_err());
            assert!(line(&["--No-Sandbox"]).is_err());
        }
        // Something that is not a flag would be opened as a page.
        assert!(line(&["file:///C:/Windows/win.ini"]).unwrap_err().contains("Only flags"));
        assert!(line(&["--"]).is_err());
        let fine = line(&["--host-resolver-rules=MAP other.test 127.0.0.1"]).unwrap();
        assert_eq!(fine.last().unwrap(), "--host-resolver-rules=MAP other.test 127.0.0.1");
        assert!(!standard_flags()
            .iter()
            .any(|flag| switch(flag).is_some_and(|(name, _)| forbidden(&name).is_some())));
    }

    #[test]
    fn a_callers_features_are_merged_into_octets_own_switch() {
        // Nothing added: one switch with Octet's own list, no enable switch.
        let plain = line(&[]).unwrap();
        let disabled = with_prefix(&plain, "--disable-features=");
        assert_eq!(disabled.len(), 1);
        assert_eq!(*disabled[0], format!("--disable-features={}", DISABLED_FEATURES.join(",")));
        assert!(with_prefix(&plain, "--enable-features").is_empty());
        // A caller's own, in any spelling, joins it; nothing is lost.
        let merged = line(&[
            "--disable-features=A,B",
            "-disable-features=B,C",
            "--enable-features=D",
            "--enable-features=E<Trial,D",
            "--lang=en",
        ])
        .unwrap();
        let disabled = with_prefix(&merged, "--disable-features=");
        assert_eq!(disabled.len(), 1, "{merged:?}");
        let names: Vec<&str> = disabled[0]["--disable-features=".len()..].split(',').collect();
        for own in DISABLED_FEATURES {
            assert!(names.contains(own), "{own} was lost: {names:?}");
        }
        assert_eq!(&names[DISABLED_FEATURES.len()..], ["A", "B", "C"]);
        assert_eq!(with_prefix(&merged, "--enable-features="), ["--enable-features=D,E<Trial"]);
        assert!(!merged.iter().any(|flag| flag.starts_with("-disable-features")));
        assert_eq!(merged.last().unwrap(), "--lang=en");
        if cfg!(windows) {
            let merged = line(&["--DISABLE-FEATURES=Z"]).unwrap();
            assert_eq!(with_prefix(&merged, "--disable-features=").len(), 1);
            assert!(merged.iter().all(|flag| !flag.starts_with("--DISABLE")));
        }
    }

    #[test]
    fn a_feature_octet_switches_off_cannot_be_switched_on() {
        for asked in [
            "--enable-features=msImplicitSignin",
            "--enable-features=Other,msImplicitSignin<Study",
            "--enable-features=msImplicitSignin:param/1",
            "-enable-features=*Translate",
        ] {
            let why = line(&[asked]).unwrap_err();
            assert!(
                why.starts_with("Octet keeps the browser feature ") && why.ends_with('.'),
                "{asked}: {why}"
            );
        }
        // A name that only begins like one of them is another feature.
        assert!(line(&["--enable-features=msImplicitSigninX"]).is_ok());
    }

    /// A tab `T` with session `S`, and a pretend browser on two in-memory
    /// pipes that never answers: what the test has it say goes through the
    /// same handling a real browser's events do.
    struct Pretend {
        state: Arc<Mutex<State>>,
        connection: Connection,
        says: std::io::PipeWriter,
        told: mpsc::UnboundedReceiver<TabEvent>,
    }

    impl Pretend {
        fn start() -> Pretend {
            use std::io::Read;
            let (ours_read, says) = std::io::pipe().unwrap();
            let (mut theirs_read, ours_write) = std::io::pipe().unwrap();
            std::thread::spawn(move || {
                let mut buffer = [0u8; 4096];
                while theirs_read.read(&mut buffer).is_ok_and(|read| read > 0) {}
            });
            let connection = Connection::new(ours_read, ours_write);
            let mut state = State::new();
            let (sender, told) = mpsc::unbounded_channel();
            state.listeners.push(sender);
            let mut tab = TabState::new("T");
            tab.session = Some("S".into());
            tab.info = Some(TabInfo {
                id: TabId("T".into()),
                url: "http://127.0.0.1:1/".into(),
                title: String::new(),
                compartment: CompartmentId("C".into()),
                opener: None,
                crashed: false,
                owner: None,
            });
            state.tabs.insert("T".into(), tab);
            state.sessions.insert("S".into(), "T".into());
            let state = Arc::new(Mutex::new(state));
            let hooked = state.clone();
            connection.set_hook(Box::new(move |event, connection| match event.method.as_str() {
                "Target.targetDestroyed" => State::tab_destroyed(
                    &hooked,
                    connection,
                    event.params["targetId"].as_str().unwrap_or_default(),
                ),
                "Inspector.detached" => State::detached(
                    &hooked,
                    connection,
                    event.session.as_deref().unwrap_or_default(),
                    event.params["reason"].as_str(),
                ),
                _ => {}
            }));
            Pretend { state, connection, says, told }
        }

        fn say(&mut self, event: Value) {
            use std::io::Write;
            self.says.write_all(&crate::frame::encode(&event.to_string())).unwrap();
        }

        /// A call to the tab that the browser never answers: when it ended,
        /// how, and whether the tab was then still open and crashed (what a
        /// wait concludes from).
        fn call(&self) -> tokio::task::JoinHandle<(Instant, Result<Value>, bool, bool)> {
            let connection = self.connection.clone();
            let state = self.state.clone();
            tokio::spawn(async move {
                let answer =
                    connection.call(Some("S"), "Runtime.evaluate", json!({ "expression": "1" })).await;
                let state = state.lock().unwrap();
                let tab = state.tabs.get("T");
                let crashed = tab.and_then(|tab| tab.info.as_ref()).is_some_and(|info| info.crashed);
                (Instant::now(), answer, tab.is_some(), crashed)
            })
        }

        fn told(&mut self) -> Vec<TabEvent> {
            std::iter::from_fn(|| self.told.try_recv().ok()).collect()
        }
    }

    fn render_process_gone() -> Value {
        json!({ "method": "Inspector.detached", "params": { "reason": RENDER_PROCESS_GONE }, "sessionId": "S" })
    }

    #[tokio::test]
    async fn a_tab_being_closed_is_never_crashed_even_when_its_end_is_heard_late() {
        let mut pretend = Pretend::start();
        let call = pretend.call();
        tokio::time::sleep(Duration::from_millis(50)).await;
        // The browser says the page's process is gone, and only 300 ms
        // later (a slow machine) that the tab is gone: nothing is concluded
        // in between.
        let gone = Instant::now();
        pretend.say(render_process_gone());
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!call.is_finished(), "the call ended before the browser said the tab was closed");
        pretend.say(json!({ "method": "Target.targetDestroyed", "params": { "targetId": "T" } }));
        let (ended, answer, open, crashed) =
            tokio::time::timeout(Duration::from_secs(5), call).await.unwrap().unwrap();
        assert_eq!(answer, Err(Error::TabGone));
        assert!(ended.duration_since(gone) >= Duration::from_millis(300));
        assert!(!open && !crashed, "the call ended as for a crashed tab (open {open}, crashed {crashed})");
        // Nor later.
        tokio::time::sleep(GONE_OR_CLOSED + Duration::from_millis(500)).await;
        assert_eq!(pretend.told(), [TabEvent::Closed(TabId("T".into()))]);
    }

    #[tokio::test]
    async fn a_tab_whose_page_process_ended_and_stays_is_crashed_after_a_moment() {
        let mut pretend = Pretend::start();
        let call = pretend.call();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let gone = Instant::now();
        pretend.say(render_process_gone());
        let (ended, answer, open, crashed) =
            tokio::time::timeout(Duration::from_secs(5), call).await.unwrap().unwrap();
        assert_eq!(answer, Err(Error::TabGone));
        assert!(ended.duration_since(gone) >= GONE_OR_CLOSED, "after {:?}", ended.duration_since(gone));
        assert!(open && crashed, "the call ended as for a closed tab (open {open}, crashed {crashed})");
        // Said once, also when the browser says it once more.
        pretend.say(render_process_gone());
        tokio::time::sleep(GONE_OR_CLOSED + Duration::from_millis(500)).await;
        assert_eq!(pretend.told(), [TabEvent::Crashed(TabId("T".into()))]);
    }

    #[test]
    fn a_view_becomes_a_size_and_a_colour_scheme() {
        let commands = view_commands(View { width: 390, height: 844, dark: true, mobile: true, zoom: 100 });
        assert_eq!(commands[0].1["width"], 390);
        assert_eq!(commands[0].1["height"], 844);
        assert_eq!(commands[0].1["mobile"], true);
        assert_eq!(commands[0].1["deviceScaleFactor"], 1.0);
        assert_eq!(view_commands(View::default())[0].1["mobile"], false);
        assert_eq!(commands[1].1["features"][0]["value"], "dark");
        assert_eq!(view_commands(View::default())[1].1["features"][0]["value"], "light");
    }

    #[test]
    fn a_zoomed_view_is_a_smaller_page_drawn_larger() {
        let twice = View { zoom: 200, ..View::default() };
        let commands = view_commands(twice);
        assert_eq!(
            (commands[0].1["width"].clone(), commands[0].1["height"].clone()),
            (json!(640), json!(400))
        );
        assert_eq!(commands[0].1["deviceScaleFactor"], 2.0);
        assert_eq!(twice.to_page(640.0, 300.0), (320.0, 150.0));
        let small = View { zoom: 33, ..View::default() };
        assert_eq!(small.page_size(), (3879, 2424));
        assert_eq!(metrics(small, Some(5000))["height"], 5000);
        // Out of the levels' range: held to them.
        assert_eq!(View { zoom: 0, ..View::default() }.scale(), 0.25);
        assert_eq!(View { zoom: 900, ..View::default() }.scale(), 5.0);
    }
}
