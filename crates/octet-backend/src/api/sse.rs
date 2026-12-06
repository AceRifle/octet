//! Server-sent events: the framing both wire formats stream their answers in.

/// One event: its name (empty when the stream gives none) and its data.
#[derive(Debug, PartialEq, Eq)]
pub struct SseEvent {
    pub event: String,
    pub data: String,
}

/// Turns the bytes of a stream, in whatever pieces they arrive, into events.
#[derive(Default)]
pub struct SseParser {
    /// Bytes of a line that has not ended yet. (Kept as bytes: a piece may
    /// end in the middle of a character.)
    line: Vec<u8>,
    event: String,
    data: Vec<String>,
}

impl SseParser {
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        let mut events = Vec::new();
        for &byte in chunk {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            let mut line = std::mem::take(&mut self.line);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if let Some(event) = self.line_done(&String::from_utf8_lossy(&line)) {
                events.push(event);
            }
        }
        events
    }

    /// The stream ended: an event that was not closed by a blank line.
    pub fn finish(&mut self) -> Option<SseEvent> {
        if !self.line.is_empty() {
            let line = std::mem::take(&mut self.line);
            self.line_done(&String::from_utf8_lossy(&line));
        }
        self.dispatch()
    }

    fn line_done(&mut self, line: &str) -> Option<SseEvent> {
        if line.is_empty() {
            return self.dispatch();
        }
        if line.starts_with(':') {
            // A comment; services send them to keep the connection open.
            return None;
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "event" => self.event = value.to_string(),
            "data" => self.data.push(value.to_string()),
            _ => {}
        }
        None
    }

    fn dispatch(&mut self) -> Option<SseEvent> {
        let event = std::mem::take(&mut self.event);
        if self.data.is_empty() {
            return None;
        }
        Some(SseEvent { event, data: std::mem::take(&mut self.data).join("\n") })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(event: &str, data: &str) -> SseEvent {
        SseEvent { event: event.into(), data: data.into() }
    }

    #[test]
    fn events_arrive_whole_however_the_bytes_are_cut() {
        let text = "event: a\ndata: {\"x\":\"h\u{e9}llo\"}\n\n: keep-alive\n\ndata: one\ndata: two\n\nevent: b\r\ndata:tight\r\n\r\n";
        let whole = SseParser::default().push(text.as_bytes());
        assert_eq!(
            whole,
            vec![event("a", "{\"x\":\"h\u{e9}llo\"}"), event("", "one\ntwo"), event("b", "tight")]
        );
        // Byte by byte, which also cuts the two-byte character in half.
        let mut parser = SseParser::default();
        let mut pieces = Vec::new();
        for byte in text.as_bytes() {
            pieces.extend(parser.push(std::slice::from_ref(byte)));
        }
        assert_eq!(pieces, whole);
        assert_eq!(parser.finish(), None);
    }

    #[test]
    fn comments_unknown_fields_and_an_unfinished_event() {
        let mut parser = SseParser::default();
        assert!(parser.push(b": ping\nid: 7\nretry: 100\n\n").is_empty(), "nothing with data yet");
        assert!(parser.push(b"event: last\ndata: [DONE]").is_empty());
        assert_eq!(parser.finish(), Some(event("last", "[DONE]")));
        // An event name without data is not an event.
        assert!(SseParser::default().push(b"event: lonely\n\n").is_empty());
    }
}
