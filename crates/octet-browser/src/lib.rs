//! A browser the AI can use: the bottom layer.
//!
//! Finding a browser on the computer ([`find`]), starting it without a
//! window on a profile folder of the caller's, controlled over a private
//! pipe and never a network port ([`Browser::start`]); a small client for
//! its remote-control language ([`Connection`]); compartments with their own
//! cookies and storage ([`Compartment`]); tabs, the addresses they may go to
//! ([`address`]), navigating; pictures for somebody watching ([`Stream`]);
//! and input from them ([`Mouse`], [`Key`], [`Tab::insert_text`]).
//!
//! And what the AI uses a tab with: which sites a compartment may go to
//! ([`Sites`], [`Compartment::set_sites`]); the page as text
//! ([`Tab::snapshot`], see [`snapshot`] for the format) and acting on it
//! through its references ([`Tab::act`]); its dialogs ([`Dialog`]); waiting
//! for something on it ([`Tab::wait_for`]); a script of the caller's in it
//! ([`Tab::evaluate`]); its console and failed requests ([`Tab::console`]); a
//! picture of it ([`Tab::screenshot`]); a compartment's downloads
//! ([`Compartment::downloads`]); and a phone's layout ([`View::mobile`]).
//!
//! And for a person: a zoom ([`View::zoom`], [`Tab::pointer`]), stopping
//! and loading afresh ([`Tab::stop`], [`Tab::hard_reload`]), finding text
//! ([`Tab::find_text`]) and a picture of what is shown ([`Tab::picture`]).
//!
//! This crate knows nothing of Octet's engine, threads or protocol.
//!
//! What it holds to:
//! - **A private pipe, never a port**: `--remote-debugging-pipe`; on
//!   Windows `--remote-debugging-io-pipes` with exactly those two handles
//!   passed on. Flags that would open a port are refused.
//! - **The browser's own sandbox stays on**: `--no-sandbox` is refused.
//! - **It dies with its owner**: a job object on Windows, the death signal
//!   of the parent and the end of the pipe on Linux.
//! - **Nothing of the computer's**: no camera, microphone, location,
//!   notifications, clipboard reading or screen capture for any page; no
//!   downloads unless a folder is named for a compartment.
//!
//! A compartment is, for now, always a context of a shared browser. Later a
//! compartment can also be a browser process of its own on a lasting profile
//! folder, whose own context is the compartment (*Keep me signed in here*):
//! [`CompartmentId`] is the browser's context id and every call that names
//! a compartment goes through it, so that kind only needs another way to be
//! made.

mod act;
pub mod address;
mod browser;
mod cdp;
mod console;
pub mod download;
mod error;
pub mod find;
mod finding;
mod frame;
mod input;
mod page;
mod picture;
mod process;
mod script;
pub mod snapshot;
mod stream;
pub mod system;
pub mod zip;

pub use act::{Acted, Action, Scroll, Went, ACT_QUIET, ACT_REQUESTS_MOST};
pub use picture::{png_size, Pictured, WHOLE_PAGE_MOST};
pub use script::{
    Evaluated, WaitFor, WaitOutcome, Waited, BUSY_PROBE, EVALUATE_CHARS, EVALUATE_DEFAULT, SETTLED_QUIET,
    WAIT_DEFAULT, WAIT_MOST,
};
pub use snapshot::{Snapshot, SnapshotOptions, SNAPSHOT_CHARS};

pub use browser::{
    log_file, Browser, Compartment, CompartmentId, Download, DownloadState, Navigated, Options, Sites, Tab,
    TabEvent, TabId, TabInfo, View, CLOSE_LIMIT, DENIED, DISABLED_FEATURES, DOWNLOADS_END, DOWNLOADS_FINISH,
    KEPT_CLOSE_LIMIT, PROFILE_IN_USE, PROFILE_NAME, ZOOM_LEVELS,
};
pub use cdp::{Connection, Event};
pub use console::{ConsoleEntry, ConsoleKind, CONSOLE_ENTRY_CHARS, CONSOLE_FLOOD, CONSOLE_KEPT};
pub use error::{Error, Result};
pub use find::{find, Found, Kind};
pub use finding::{TextFound, FIND_MOST};
pub use input::{Button, Key, Modifiers, Mouse, MouseAction};
pub use page::{Dialog, DialogKind};
pub use stream::{
    fit, half, jpeg_size, moving, Frame, Size, Stream, ECHO, FRUITLESS_LOOKS_MOST, LOOK_EVERY, MOVING_EVERY,
    MOVING_QUALITY, MOVING_WIDEST, PICTURE_ECHO_MOST, SETTLE, STILL_QUALITY,
};
