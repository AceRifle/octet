//! What can go wrong, each said in a sentence a person can read.

use std::fmt;

/// An error of this crate. `Display` is one plain sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// No browser was found on this computer.
    NotFound,
    /// The browser could not be started, or stopped before it answered.
    /// The text says what happened and, where it said anything, what the
    /// browser said.
    Start(String),
    /// The browser has gone away (it was stopped, it fell over, or it was
    /// killed). Every call that was waiting ends with this.
    Stopped,
    /// The browser answered with an error; its own text.
    Browser(String),
    /// An address Octet does not open (see [`crate::address`]).
    Refused(String),
    /// A site the tab's compartment may not go to yet
    /// ([`crate::Compartment::set_sites`]); nothing was sent there.
    NotAllowed { url: String, site: String },
    /// The tab is not there any more.
    TabGone,
    /// The browser did not answer within the time given.
    NoAnswer(&'static str),
    /// The browser cannot run on this computer as it is (its sandbox is not
    /// allowed, Octet runs as root, a library is missing): the sentence
    /// says why and what to do ([`crate::system::start_failure`]).
    Cannot(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound => {
                write!(
                    f,
                    "No browser was found on this computer (Microsoft Edge, Google Chrome or Chromium)."
                )
            }
            Error::Start(why) => write!(f, "The browser could not be started: {why}"),
            Error::Stopped => write!(f, "The browser has stopped."),
            Error::Browser(text) => write!(f, "The browser answered: {text}"),
            Error::Refused(why) => write!(f, "{why}"),
            Error::NotAllowed { site, .. } => {
                write!(f, "The site {site} is not allowed yet, so the tab did not go there.")
            }
            Error::TabGone => write!(f, "That tab is closed."),
            Error::NoAnswer(what) => write!(f, "The browser did not answer in time ({what})."),
            Error::Cannot(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
