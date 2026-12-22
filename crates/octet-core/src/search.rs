//! Searching what was said in threads: the matching, the same for everyone
//! who holds histories.
//!
//! The engine looks through its own threads with this, and Octet Connect
//! through its copy of a machine that is off, so that the same histories
//! give the same hits. Whoever calls decides which threads are looked
//! through (top-level ones; archived ones only when asked) and hands them
//! over as [`Shelf`]s; [`look`] reads each one's log, leaves out what a
//! going back undid ([`crate::event::live`]) and applies the limits.

use std::path::PathBuf;

use chrono::{DateTime, Utc};

use crate::event::{live, Event, EventKind};
use crate::eventlog;
use crate::proto::SearchHit;

/// The most places shown per thread, and in all.
pub const HITS_PER_THREAD: usize = 3;
pub const HITS_IN_ALL: usize = 50;
/// About how long the text shown around a found word is.
pub const SNIPPET_CHARS: usize = 160;

/// Text made ready for looking through: on one line, every run of blanks one
/// space, and each character beside its lower-case form.
pub struct Flat {
    shown: Vec<char>,
    lower: Vec<char>,
}

impl Flat {
    pub fn new(text: &str) -> Self {
        let shown: Vec<char> = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().collect();
        let lower = shown.iter().map(|c| lower(*c)).collect();
        Self { shown, lower }
    }

    /// Where `word` (in lower case) first occurs.
    pub fn find(&self, word: &[char]) -> Option<usize> {
        if word.is_empty() || word.len() > self.lower.len() {
            return None;
        }
        self.lower.windows(word.len()).position(|window| window == word)
    }

    /// Where the first of the words occurs, when every one of them does.
    pub fn first_of_all(&self, words: &[Vec<char>]) -> Option<usize> {
        let mut first = None;
        for word in words {
            let at = self.find(word)?;
            first = Some(first.map_or(at, |first: usize| first.min(at)));
        }
        first
    }

    /// The text around the character at `at`, cut at words where it can be.
    pub fn snippet(&self, at: usize) -> String {
        let total = self.shown.len();
        if total <= SNIPPET_CHARS {
            return self.shown.iter().collect();
        }
        // A third of the room before the word, the rest from it on.
        let mut start = at.saturating_sub(SNIPPET_CHARS / 3);
        let mut end = (start + SNIPPET_CHARS).min(total);
        start = end.saturating_sub(SNIPPET_CHARS);
        // Do not begin or end in the middle of a word, if a blank is near.
        if start > 0 {
            if let Some(blank) = self.shown[start..at].iter().take(20).position(|c| *c == ' ') {
                start += blank + 1;
            }
        }
        if end < total {
            if let Some(blank) = self.shown[at..end].iter().rev().take(20).position(|c| *c == ' ') {
                end -= blank + 1;
            }
        }
        let mut out = String::new();
        if start > 0 {
            out.push('…');
        }
        out.extend(&self.shown[start..end]);
        if end < total {
            out.push('…');
        }
        out
    }
}

/// One character in lower case. (Where the lower-case form is several
/// characters, the first: both sides of a comparison go through here.)
fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// The words (and quoted exact phrases) of a query, in lower case.
pub fn words_of(query: &str) -> Vec<Vec<char>> {
    let mut out = Vec::new();
    let mut buf: Vec<char> = Vec::new();
    let mut in_quote = false;
    let mut pending_space = false;

    for ch in query.chars() {
        if ch == '"' {
            if !buf.is_empty() {
                out.push(std::mem::take(&mut buf));
            }
            in_quote = !in_quote;
            pending_space = false;
        } else if ch.is_whitespace() {
            if in_quote {
                if !buf.is_empty() {
                    pending_space = true;
                }
            } else if !buf.is_empty() {
                out.push(std::mem::take(&mut buf));
            }
        } else {
            if in_quote && pending_space {
                buf.push(' ');
                pending_space = false;
            }
            buf.push(lower(ch));
        }
    }
    if !buf.is_empty() {
        out.push(buf);
    }
    out
}

/// A thread to look through.
pub struct Shelf {
    pub thread: String,
    pub title: String,
    pub project_dir: PathBuf,
    pub updated_at: DateTime<Utc>,
    /// Its log: stored events, one per line (`events.jsonl`).
    pub events: PathBuf,
}

/// The places in one thread where every word occurs: its title, and the
/// messages of its conversation as it stands (`events` are the live ones).
pub fn hits_in(shelf: &Shelf, events: &[Event], words: &[Vec<char>]) -> Vec<SearchHit> {
    let hit = |seq, snippet, ts| SearchHit {
        thread: shelf.thread.clone(),
        title: shelf.title.clone(),
        project_dir: shelf.project_dir.clone(),
        seq,
        snippet,
        ts,
    };
    let mut hits = Vec::new();
    let title = Flat::new(&shelf.title);
    if let Some(at) = title.first_of_all(words) {
        hits.push(hit(None, title.snippet(at), shelf.updated_at));
    }
    for event in events {
        if hits.len() >= HITS_PER_THREAD {
            break;
        }
        let (EventKind::UserMessage { text, .. } | EventKind::AssistantMessage { text }) = &event.kind else {
            continue;
        };
        let text = Flat::new(text);
        if let Some(at) = text.first_of_all(words) {
            hits.push(hit(event.seq, text.snippet(at), event.ts));
        }
    }
    hits
}

/// Look for the words in these threads, the most recently used thread
/// first (threads used at the same moment stay in the order they were
/// handed over). Reads every log until there are enough hits, so it is
/// never to be called where waiting is not allowed.
pub fn look(mut shelves: Vec<Shelf>, words: &[Vec<char>]) -> Vec<SearchHit> {
    let mut hits = Vec::new();
    if words.is_empty() {
        return hits;
    }
    shelves.sort_by_key(|shelf| std::cmp::Reverse(shelf.updated_at));
    for shelf in &shelves {
        if hits.len() >= HITS_IN_ALL {
            break;
        }
        // A log that cannot be read has nothing to find in it.
        let events = live(eventlog::read(&shelf.events, 0).unwrap_or_default());
        hits.extend(hits_in(shelf, &events, words));
    }
    hits.truncate(HITS_IN_ALL);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn words_of_splits_unquoted_and_keeps_quoted_phrases() {
        assert_eq!(words_of("hello   world"), vec![token("hello"), token("world")]);
        assert_eq!(words_of("\"foo   bar\""), vec![token("foo bar")]);
        assert_eq!(words_of("\"Exact Phrase\" extra"), vec![token("exact phrase"), token("extra")]);
        assert_eq!(
            words_of("before \"two words\" after"),
            vec![token("before"), token("two words"), token("after")]
        );
    }

    #[test]
    fn words_of_ignores_empty_quotes_and_handles_unclosed_quote() {
        assert_eq!(words_of("\"\"   \"   \"  word"), vec![token("word")]);
        assert_eq!(words_of("lead \"trailing   phrase"), vec![token("lead"), token("trailing phrase")]);
        assert_eq!(words_of("\"\""), Vec::<Vec<char>>::new());
    }

    #[test]
    fn exact_phrase_matches_contiguous_words_only() {
        let words = words_of("\"foo bar\"");
        assert!(Flat::new("say foo bar now").first_of_all(&words).is_some());
        assert!(Flat::new("say foo   bar\nnow").first_of_all(&words).is_some());
        assert!(Flat::new("say FOO Bar now").first_of_all(&words).is_some());
        assert!(Flat::new("say bar foo now").first_of_all(&words).is_none());
        assert!(Flat::new("say foo baz bar now").first_of_all(&words).is_none());
    }

    #[test]
    fn mixed_exact_phrase_and_unquoted_words_require_both() {
        let words = words_of("\"exact phrase\" extra");
        assert!(Flat::new("an extra note with an exact phrase here").first_of_all(&words).is_some());
        assert!(Flat::new("only an exact phrase here").first_of_all(&words).is_none());
        assert!(Flat::new("extra phrase exact").first_of_all(&words).is_none());
    }
}
