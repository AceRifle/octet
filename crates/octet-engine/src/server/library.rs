//! Finding and keeping threads: searching what was said, pinning a thread
//! to the top of the list, and writing a conversation out as a document.
//!
//! Searching and writing out read whole logs, so both happen off the loop.

use octet_core::event::tool_summary;
use octet_core::search::{self, words_of, Shelf};
// (The matching itself is in `octet_core::search`; its tests stayed here.)
#[cfg(test)]
use octet_core::search::{hits_in, Flat, SNIPPET_CHARS};

use super::*;

/// A conversation as a Markdown document. `events` is the whole log: what
/// was undone is left out here, and each going back leaves one line.
fn markdown(meta: &ThreadMeta, events: Vec<Event>) -> String {
    // As `octet_core::event::live`, but the goings back stay as markers.
    let mut kept: Vec<Event> = Vec::with_capacity(events.len());
    for event in events {
        if let EventKind::Rewound { to_seq, .. } = event.kind {
            let undone = kept.iter().position(|earlier| earlier.seq.is_some_and(|seq| seq >= to_seq));
            if let Some(first) = undone {
                kept.truncate(first);
            }
        }
        kept.push(event);
    }

    let day = |ts: DateTime<Utc>| ts.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string();
    let mut out = format!("# {}\n\n", one_line(&meta.title));
    // (A thread without a project works in an empty folder of its own: not one to name.)
    let folder = if meta.no_project {
        "No project folder".to_string()
    } else {
        format!("Project folder: {}", meta.project_dir.display())
    };
    out.push_str(&format!(
        "{folder} · Model: {} · Started {} · Last active {}\n",
        meta.target.label(),
        day(meta.created_at),
        day(meta.updated_at),
    ));

    #[derive(PartialEq)]
    enum Last {
        Other,
        Quote,
    }
    let mut ai_speaking = false;
    let mut last = Last::Other;
    // Blocks are a blank line apart, except the lines of one quote.
    let mut block = |out: &mut String, text: &str, quote: bool| {
        if !(quote && last == Last::Quote) {
            out.push('\n');
        }
        out.push_str(text.trim_end());
        out.push('\n');
        last = if quote { Last::Quote } else { Last::Other };
    };
    for event in &kept {
        match &event.kind {
            EventKind::UserMessage { text, attachments, .. } => {
                block(&mut out, "## You", false);
                block(&mut out, text, false);
                if !attachments.is_empty() {
                    // The files that went with it, by where they are.
                    let files: Vec<String> =
                        attachments.iter().map(|file| format!("- `{}`", file.path.display())).collect();
                    block(&mut out, &format!("Attached files:\n\n{}", files.join("\n")), false);
                }
                ai_speaking = false;
            }
            EventKind::AssistantMessage { text } => {
                if !ai_speaking {
                    block(&mut out, "## AI", false);
                    ai_speaking = true;
                }
                block(&mut out, text, false);
            }
            EventKind::ToolCall { name, input, .. } => {
                if !ai_speaking {
                    block(&mut out, "## AI", false);
                    ai_speaking = true;
                }
                block(&mut out, &format!("> Tool: {}", one_line(&tool_summary(name, input))), true);
            }
            EventKind::ToolResult { output, is_error: true, .. } => {
                let first = output.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
                block(&mut out, &format!("> Failed: {first}"), true);
            }
            EventKind::Info { text } => block(&mut out, &format!("*{}*", one_line(text)), false),
            // How the thread runs here is not part of the conversation.
            EventKind::Note { .. } => {}
            EventKind::Rewound { .. } => {
                block(
                    &mut out,
                    "*Went back to an earlier message here; what came after it was undone.*",
                    false,
                );
                ai_speaking = false;
            }
            _ => {}
        }
    }
    out
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Engine {
    /// Look for the words of `query` in every top-level thread, newest
    /// thread first.
    pub(super) fn search(
        &mut self,
        reply: Reply,
        query: &str,
        include_archived: bool,
    ) -> Result<Option<Response>> {
        let words = words_of(query);
        if words.is_empty() {
            return Ok(Some(Response::SearchHits(Vec::new())));
        }
        let shelves: Vec<Shelf> = self
            .threads
            .values()
            .map(|thread| &thread.meta)
            .filter(|meta| meta.parent.is_none() && (include_archived || !meta.archived))
            .map(|meta| Shelf {
                thread: meta.id.clone(),
                title: meta.title.clone(),
                project_dir: meta.project_dir.clone(),
                updated_at: meta.updated_at,
                events: self.paths.events_file(&meta.id),
            })
            .collect();
        self.later(
            reply,
            move || Ok(search::look(shelves, &words)),
            |_, hits| hits.map(Response::SearchHits),
        );
        Ok(None)
    }

    pub(super) fn pin(&mut self, thread: &str, pinned: bool) -> Result<Response> {
        let meta = &mut self.thread_mut(thread)?.meta;
        if meta.parent.is_some() {
            bail!("A sub-agent's thread cannot be pinned. Pin the thread that started it.");
        }
        if meta.pinned != pinned {
            meta.pinned = pinned;
            self.saved(thread);
        }
        Ok(Response::Ok)
    }

    /// The thread's conversation as a Markdown document.
    pub(super) fn export(&mut self, reply: Reply, thread: &str) -> Result<Option<Response>> {
        let meta = self.thread(thread)?.meta.clone();
        let file = self.paths.events_file(thread);
        self.later(
            reply,
            move || Ok(markdown(&meta, eventlog::read(&file, 0)?)),
            |_, text| text.map(|text| Response::Text { text }),
        );
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn stored(seq: u64, kind: EventKind) -> Event {
        Event { seq: Some(seq), ts: Utc::now(), kind }
    }

    fn user(seq: u64, text: &str) -> Event {
        stored(
            seq,
            EventKind::UserMessage {
                text: text.into(),
                steer: false,
                attachments: Vec::new(),
                by_octet: false,
                from_thread: None,
                from_title: None,
            },
        )
    }

    fn ai(seq: u64, text: &str) -> Event {
        stored(seq, EventKind::AssistantMessage { text: text.into() })
    }

    fn meta(title: &str) -> ThreadMeta {
        serde_json::from_value(json!({
            "id": "t1", "title": title, "project_dir": "/work/app",
            "target": { "provider": "claude", "model": "opus", "effort": "high" },
            "created_at": "2026-03-10T12:00:00Z", "updated_at": "2026-03-11T12:00:00Z",
        }))
        .unwrap()
    }

    fn shelf(title: &str) -> Shelf {
        Shelf {
            thread: "t1".into(),
            title: title.into(),
            project_dir: "/work/app".into(),
            updated_at: Utc::now(),
            events: PathBuf::new(),
        }
    }

    #[test]
    fn a_snippet_is_one_line_around_the_word() {
        let short = Flat::new("  The  login\n\tpage is SLOW  ");
        assert_eq!(short.snippet(0), "The login page is SLOW", "blanks and line breaks become one space");
        assert_eq!(short.find(&words_of("slow")[0]), Some(18), "found whatever its case");
        assert_eq!(short.find(&words_of("fast")[0]), None);

        let long = format!("{} needle {}", "before ".repeat(60), "after ".repeat(60));
        let flat = Flat::new(&long);
        let at = flat.find(&words_of("NEEDLE")[0]).unwrap();
        let snippet = flat.snippet(at);
        assert!(snippet.contains("needle"), "{snippet}");
        assert!(snippet.starts_with("…before ") && snippet.ends_with(" after…"), "{snippet}");
        let length = snippet.chars().count();
        assert!((120..=SNIPPET_CHARS + 2).contains(&length), "{length}: {snippet}");
        assert!(!snippet.contains('\n'));

        // At the very start and the very end of a long text.
        let start = Flat::new(&format!("needle {}", "after ".repeat(60)));
        assert!(start.snippet(0).starts_with("needle after"), "{}", start.snippet(0));
        let end = Flat::new(&format!("{}needle", "before ".repeat(60)));
        let at = end.find(&words_of("needle")[0]).unwrap();
        assert!(end.snippet(at).ends_with("before needle"), "{}", end.snippet(at));
        // One long word with no blank to cut at, and letters beyond ASCII.
        let solid = Flat::new(&"ü".repeat(500));
        assert_eq!(solid.snippet(250).chars().count(), SNIPPET_CHARS + 2);
        assert_eq!(Flat::new("Grüße ÄRGER").find(&words_of("ärger")[0]), Some(6));
    }

    #[test]
    fn every_word_must_be_in_the_same_message_or_in_the_title() {
        let events = vec![
            user(1, "Fix the login page"),
            ai(2, "The page is fixed now"),
            user(3, "Now the login tests"),
        ];
        let seqs = |title: &str, query: &str| -> Vec<Option<u64>> {
            hits_in(&shelf(title), &events, &words_of(query)).iter().map(|hit| hit.seq).collect()
        };
        assert_eq!(seqs("Work", "login"), [Some(1), Some(3)]);
        assert_eq!(seqs("Work", "LOGIN Page"), [Some(1)]);
        assert_eq!(seqs("Work", "fixed"), [Some(2)], "answers are looked through too");
        assert!(seqs("Work", "login fixed").is_empty(), "the words are in different messages");
        assert_eq!(seqs("Login work", "login"), [None, Some(1), Some(3)], "the title is one hit, first");
        assert_eq!(seqs("Login page login", "page"), [None, Some(1), Some(2)], "three per thread at most");
        let hit = &hits_in(&shelf("Work"), &events, &words_of("tests"))[0];
        assert_eq!((hit.snippet.as_str(), hit.title.as_str()), ("Now the login tests", "Work"));
        // Tool calls, thinking and notes are not what was said.
        let other = vec![stored(1, EventKind::Info { text: "login".into() })];
        assert!(hits_in(&shelf("Work"), &other, &words_of("login")).is_empty());
    }

    #[test]
    fn a_conversation_is_written_out_as_markdown() {
        let events = vec![
            user(1, "Run the tests\nplease"),
            stored(2, EventKind::Reasoning { text: "thinking hard".into() }),
            ai(3, "Running them."),
            stored(
                4,
                EventKind::ToolCall {
                    id: "a".into(),
                    name: "Bash".into(),
                    input: json!({ "command": "cargo test" }),
                },
            ),
            stored(
                5,
                EventKind::ToolResult {
                    id: "a".into(),
                    output: "\nerror: it broke\nmore".into(),
                    is_error: true,
                },
            ),
            stored(
                6,
                EventKind::ToolCall {
                    id: "b".into(),
                    name: "Read".into(),
                    input: json!({ "file_path": "src/main.rs" }),
                },
            ),
            stored(7, EventKind::ToolResult { id: "b".into(), output: "fn main".into(), is_error: false }),
            ai(8, "One test fails."),
            stored(9, EventKind::Info { text: "The conversation was compacted.".into() }),
            stored(9, EventKind::Note { text: "Antigravity runs the old way here: because.".into() }),
            user(10, "This one is undone"),
            ai(11, "So is this"),
            stored(12, EventKind::Rewound { to_seq: 10, files: true }),
            user(13, "Fix it"),
            stored(
                14,
                EventKind::ToolCall {
                    id: "c".into(),
                    name: "Edit".into(),
                    input: json!({ "file_path": "src/lib.rs" }),
                },
            ),
            ai(15, "Fixed."),
        ];
        let text = markdown(&meta("Fix  the\ntests"), events);
        let (head, body) = text.split_once("\n\n## You").unwrap();
        let mut head = head.lines();
        assert_eq!(head.next(), Some("# Fix the tests"));
        assert_eq!(head.next(), Some(""));
        let line = head.next().unwrap();
        assert!(
            line.starts_with("Project folder: /work/app · Model: claude · opus · high · Started 2026-03-1")
        );
        assert!(line.contains(" · Last active 2026-03-1"), "{line}");
        assert_eq!(head.next(), None);
        assert_eq!(
            format!("## You{body}"),
            "## You\n\nRun the tests\nplease\n\n## AI\n\nRunning them.\n\n\
             > Tool: cargo test\n> Failed: error: it broke\n> Tool: src/main.rs\n\n\
             One test fails.\n\n*The conversation was compacted.*\n\n\
             *Went back to an earlier message here; what came after it was undone.*\n\n\
             ## You\n\nFix it\n\n## AI\n\n> Tool: src/lib.rs\n\nFixed.\n"
        );
        assert!(!text.contains("thinking hard") && !text.contains("undone\n"));
        assert!(!text.contains("Antigravity"), "a note is not part of the conversation");
        // A thread without a project folder does not name the empty folder it works in.
        let mut own = meta("Just talking");
        own.no_project = true;
        let alone = markdown(&own, Vec::new());
        assert!(alone.starts_with("# Just talking\n\nNo project folder · Model: "), "{alone}");

        // Nothing said yet: the heading and the line under it.
        let empty = markdown(&meta("New thread"), Vec::new());
        assert!(empty.starts_with("# New thread\n\nProject folder: ") && empty.lines().count() == 3);
        // A going back that was itself undone leaves no line.
        let twice = vec![
            user(1, "a"),
            user(2, "b"),
            stored(3, EventKind::Rewound { to_seq: 2, files: false }),
            user(4, "c"),
            stored(5, EventKind::Rewound { to_seq: 2, files: false }),
        ];
        assert_eq!(markdown(&meta("T"), twice).matches("*Went back").count(), 1);
    }
}
