//! Who may greet the hub, how often, and what was refused.
//!
//! The hub listens on 127.0.0.1 only, so the far end of every connection
//! is a program on this computer: a tunnel, a proxy, or one of Octet's own.
//! Where a try comes from is read from the headers such a program puts in
//! front of the WebSocket request ([`Source`]). It is used for limits and
//! shown in the counts, never for letting anyone in.
//!
//! The limits ([`Limits`]): so many greetings at once (in the hub's
//! `accept`), so many per minute from one source, and a pause for a source
//! that failed too often. This computer's own programs (127.0.0.1 or ::1
//! with no forwarding header) are never paused or limited per source.
//!
//! The counts ([`Gate::tries`]) are kept in memory and, so that a restart
//! does not hide them, in `connect/tries.json`: how many by the hour for
//! the last day, and the last one's time and source. Never a code, a key
//! or a number of a greeting.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use chrono::{DateTime, DurationRound, Utc};
use octet_core::paths::Paths;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::http::HeaderMap;

use crate::files;
use crate::wire::Tries;

/// Said, plain and before any `challenge`, to a source that greets too often.
pub const TOO_MANY_TRIES: &str = "Too many tries from this address. Wait a minute.";
/// Said, plain and before any `challenge`, to a source that is paused.
pub const TOO_MANY_FAILED: &str = "Too many failed tries from this address. Wait ten minutes.";

/// How much the hub takes. The defaults are the ones to run with; tests set
/// small ones.
#[derive(Clone, Debug)]
pub struct Limits {
    /// Connections in the greeting at once (from the socket being taken
    /// until the device is in, or the greeting failed). One more is closed
    /// at once.
    pub greeting: usize,
    /// Greetings one source may begin within `minute`.
    pub per_minute: usize,
    pub minute: Duration,
    /// Failed tries from one source within `failed_within` that pause it.
    pub failed: usize,
    pub failed_within: Duration,
    /// How long a source is paused.
    pub pause: Duration,
    /// Devices that may wait to be let in at once.
    pub waiting: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            greeting: 64,
            per_minute: 30,
            minute: Duration::from_secs(60),
            failed: 5,
            failed_within: Duration::from_secs(10 * 60),
            pause: Duration::from_secs(10 * 60),
            waiting: 8,
        }
    }
}

/// Where a try comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    pub ip: IpAddr,
    /// A program in front of the hub said where the connection comes from
    /// (a header was there, whether it could be read or not).
    pub forwarded: bool,
}

impl Source {
    /// `CF-Connecting-IP` when there is one, else the first address of
    /// `X-Forwarded-For`, else the socket's own address. Only a well-formed
    /// IP address is taken; anything else is the socket's address.
    pub fn of(headers: Option<&HeaderMap>, peer: SocketAddr) -> Source {
        let header = |name: &str| headers.and_then(|headers| headers.get(name)).map(|value| value.to_str());
        let named = match (header("cf-connecting-ip"), header("x-forwarded-for")) {
            (Some(cf), _) => Some(cf.ok().and_then(|text| text.trim().parse::<IpAddr>().ok())),
            (None, Some(forwarded)) => Some(
                forwarded
                    .ok()
                    .and_then(|text| text.split(',').next())
                    .and_then(|first| first.trim().parse::<IpAddr>().ok()),
            ),
            (None, None) => None,
        };
        match named {
            Some(ip) => Source { ip: ip.unwrap_or(peer.ip()), forwarded: true },
            None => Source { ip: peer.ip(), forwarded: false },
        }
    }

    /// One of this computer's own programs: never paused or limited.
    pub fn own(&self) -> bool {
        !self.forwarded && self.ip.is_loopback()
    }
}

/// What the hub knows of one source lately.
#[derive(Default)]
struct Seen {
    greetings: VecDeque<Instant>,
    failed: VecDeque<Instant>,
    paused: Option<Instant>,
}

/// More sources than this are looked through, and the quiet ones forgotten.
const SOURCES: usize = 1024;

/// The limits, and the counts of what was refused.
pub(crate) struct Gate {
    limits: Limits,
    sources: HashMap<IpAddr, Seen>,
    kept: Kept,
    /// The counts changed since they were written.
    dirty: bool,
    file: PathBuf,
}

/// `connect/tries.json`.
#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
struct Kept {
    /// Refused tries by the hour (the hour's start), the last day's only.
    #[serde(default)]
    hours: Vec<Hour>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<Last>,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Hour {
    hour: DateTime<Utc>,
    count: u64,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Last {
    at: DateTime<Utc>,
    /// An IP address, as text.
    from: String,
}

pub(crate) fn tries_file(paths: &Paths) -> PathBuf {
    paths.connect_dir().join("tries.json")
}

impl Gate {
    /// The counts as they were written; none when the file cannot be read.
    pub fn new(paths: &Paths, limits: Limits) -> Gate {
        let file = tries_file(paths);
        let kept = files::read::<Kept>(&file).ok().flatten().unwrap_or_default();
        Gate { limits, sources: HashMap::new(), kept, dirty: false, file }
    }

    /// May this source begin a greeting? `Err` with the sentence to answer
    /// it with (plain, before any `challenge`): it is counted as refused.
    pub fn greet(&mut self, source: &Source) -> Result<(), &'static str> {
        if source.own() {
            return Ok(());
        }
        let now = Instant::now();
        self.forget_quiet(now);
        let limits = self.limits.clone();
        let seen = self.sources.entry(source.ip).or_default();
        if let Some(until) = seen.paused {
            if until > now {
                self.refused(source);
                return Err(TOO_MANY_FAILED);
            }
            seen.paused = None;
        }
        while seen.greetings.front().is_some_and(|at| now.duration_since(*at) >= limits.minute) {
            seen.greetings.pop_front();
        }
        if seen.greetings.len() >= limits.per_minute {
            self.refused(source);
            return Err(TOO_MANY_TRIES);
        }
        seen.greetings.push_back(now);
        Ok(())
    }

    /// A failed try from this source: a pairing code or a signature that
    /// did not fit, a device the hub does not know, a proof that did not
    /// fit. It is counted; too many pause the source (not one of this
    /// computer's own programs).
    pub fn failed(&mut self, source: &Source) {
        self.refused(source);
        if source.own() {
            return;
        }
        let now = Instant::now();
        let limits = self.limits.clone();
        let seen = self.sources.entry(source.ip).or_default();
        while seen.failed.front().is_some_and(|at| now.duration_since(*at) >= limits.failed_within) {
            seen.failed.pop_front();
        }
        seen.failed.push_back(now);
        if seen.failed.len() >= limits.failed {
            seen.failed.clear();
            seen.paused = Some(now + limits.pause);
            crate::log_line("connect", format_args!("{} is paused after too many failed tries", source.ip));
        }
    }

    /// Count one refused try.
    fn refused(&mut self, source: &Source) {
        let now = Utc::now();
        let hour = now.duration_trunc(chrono::Duration::hours(1)).unwrap_or(now);
        match self.kept.hours.iter_mut().find(|kept| kept.hour == hour) {
            Some(kept) => kept.count += 1,
            None => self.kept.hours.push(Hour { hour, count: 1 }),
        }
        let since = now - chrono::Duration::hours(24);
        self.kept.hours.retain(|kept| kept.hour > since - chrono::Duration::hours(1));
        self.kept.last = Some(Last { at: now, from: source.ip.to_string() });
        self.dirty = true;
    }

    /// The counts, as they stand now.
    pub fn tries(&self) -> Tries {
        let since = Utc::now() - chrono::Duration::hours(24);
        Tries {
            day: self.kept.hours.iter().filter(|kept| kept.hour > since).map(|kept| kept.count).sum(),
            last: self.kept.last.as_ref().map(|last| last.at),
            from: self.kept.last.as_ref().map(|last| last.from.clone()),
        }
    }

    /// Write the counts down when they changed. (A few hundred bytes.)
    pub fn write(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        if let Err(err) = files::write(&self.file, &self.kept) {
            crate::log_line(
                "connect",
                format_args!("the count of refused tries could not be written: {err:#}"),
            );
        }
    }

    pub fn dirty(&self) -> bool {
        self.dirty
    }

    /// Sources that said nothing for a while are forgotten, once there are
    /// many: a flood of made-up addresses must not fill the memory.
    fn forget_quiet(&mut self, now: Instant) {
        if self.sources.len() < SOURCES {
            return;
        }
        let limits = self.limits.clone();
        self.sources.retain(|_, seen| {
            seen.paused.is_some_and(|until| until > now)
                || seen.greetings.back().is_some_and(|at| now.duration_since(*at) < limits.minute)
                || seen.failed.back().is_some_and(|at| now.duration_since(*at) < limits.failed_within)
        });
        // Still too many: only the paused ones are kept.
        if self.sources.len() >= SOURCES * 8 {
            self.sources.retain(|_, seen| seen.paused.is_some_and(|until| until > now));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::tungstenite::http::HeaderValue;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(*name, HeaderValue::from_str(value).unwrap());
        }
        map
    }

    #[test]
    fn where_a_try_comes_from() {
        let peer: SocketAddr = "127.0.0.1:50000".parse().unwrap();
        let local: IpAddr = "127.0.0.1".parse().unwrap();
        let ip = |text: &str| text.parse::<IpAddr>().unwrap();
        // This computer's own programs.
        assert_eq!(Source::of(None, peer), Source { ip: local, forwarded: false });
        assert!(Source::of(None, peer).own());
        assert!(Source::of(Some(&headers(&[])), "[::1]:1".parse().unwrap()).own());
        // A tunnel's header first, then a proxy's first address.
        let cf = headers(&[("CF-Connecting-IP", "203.0.113.9"), ("X-Forwarded-For", "198.51.100.1")]);
        assert_eq!(Source::of(Some(&cf), peer), Source { ip: ip("203.0.113.9"), forwarded: true });
        let proxy = headers(&[("X-Forwarded-For", " 198.51.100.1 , 10.0.0.1")]);
        assert_eq!(Source::of(Some(&proxy), peer).ip, ip("198.51.100.1"));
        let six = headers(&[("CF-Connecting-IP", "2001:db8::7")]);
        assert_eq!(Source::of(Some(&six), peer).ip, ip("2001:db8::7"));
        // What is not an address is the socket's, and it is still not one
        // of this computer's own programs.
        for garbage in ["not an address", "203.0.113.9:443", "", "203.0.113.9, 1.2.3.4", "../../x"] {
            let odd = headers(&[("CF-Connecting-IP", garbage), ("X-Forwarded-For", "198.51.100.1")]);
            let source = Source::of(Some(&odd), peer);
            assert_eq!(source, Source { ip: local, forwarded: true }, "{garbage:?}");
            assert!(!source.own());
        }
        let odd = headers(&[("X-Forwarded-For", "unknown, 198.51.100.1")]);
        assert_eq!(Source::of(Some(&odd), peer), Source { ip: local, forwarded: true });
        // A forwarded 127.0.0.1 is limited like any other.
        let looped = headers(&[("X-Forwarded-For", "127.0.0.1")]);
        assert!(!Source::of(Some(&looped), peer).own());
    }
}
