//! How messages travel over the pipe.
//!
//! With `--remote-debugging-pipe` (and no `=cbor`), every message in either
//! direction is one JSON text followed by a single NUL byte
//! (`content/browser/devtools/devtools_pipe_handler.cc`: the reader looks for
//! the `0` byte, the writer appends one). The browser refuses to keep more
//! than 100 MB of one message; Octet stops earlier.

/// The most Octet keeps of one message from the browser before it gives the
/// connection up. A picture of a large page is a few megabytes.
pub const MAX_MESSAGE: usize = 64 * 1024 * 1024;

/// One message as it goes onto the pipe.
pub fn encode(json: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(json.len() + 1);
    bytes.extend_from_slice(json.as_bytes());
    bytes.push(0);
    bytes
}

/// Collects what is read from the pipe and hands out whole messages.
#[derive(Default)]
pub struct Framer {
    buffer: Vec<u8>,
}

/// What [`Framer::push`] found wrong.
#[derive(Debug, PartialEq, Eq)]
pub struct TooLong;

impl Framer {
    /// Add what was read; returns every message that is now complete, in
    /// order. A message that grows past [`MAX_MESSAGE`] is an error.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, TooLong> {
        let mut done = Vec::new();
        let mut rest = bytes;
        while let Some(end) = rest.iter().position(|&byte| byte == 0) {
            let mut message = std::mem::take(&mut self.buffer);
            message.extend_from_slice(&rest[..end]);
            if message.len() > MAX_MESSAGE {
                return Err(TooLong);
            }
            done.push(message);
            rest = &rest[end + 1..];
        }
        self.buffer.extend_from_slice(rest);
        if self.buffer.len() > MAX_MESSAGE {
            return Err(TooLong);
        }
        Ok(done)
    }

    /// Whether part of a message is still waiting for its end.
    #[cfg(test)]
    pub fn is_partway(&self) -> bool {
        !self.buffer.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_ends_with_one_nul() {
        assert_eq!(encode(r#"{"id":1}"#), b"{\"id\":1}\0");
    }

    #[test]
    fn messages_are_found_however_the_reads_cut_them() {
        let mut framer = Framer::default();
        assert!(framer.push(b"{\"a\"").unwrap().is_empty());
        assert!(framer.is_partway());
        assert_eq!(
            framer.push(b":1}\0{\"b\":2}\0{\"c").unwrap(),
            vec![b"{\"a\":1}".to_vec(), b"{\"b\":2}".to_vec()]
        );
        assert_eq!(framer.push(b"\":3}\0").unwrap(), vec![b"{\"c\":3}".to_vec()]);
        assert!(!framer.is_partway());
        // Byte by byte comes to the same.
        let mut framer = Framer::default();
        let mut all = Vec::new();
        for byte in encode("[1,2]").iter().chain(encode("{}").iter()) {
            all.extend(framer.push(&[*byte]).unwrap());
        }
        assert_eq!(all, vec![b"[1,2]".to_vec(), b"{}".to_vec()]);
    }

    #[test]
    fn an_empty_message_is_still_a_message() {
        let mut framer = Framer::default();
        assert_eq!(framer.push(b"\0").unwrap(), vec![Vec::<u8>::new()]);
    }

    #[test]
    fn a_message_without_end_is_not_kept_for_ever() {
        let mut framer = Framer::default();
        let piece = vec![b'x'; 1024 * 1024];
        let mut result = Ok(Vec::new());
        for _ in 0..=MAX_MESSAGE / piece.len() {
            result = framer.push(&piece);
            if result.is_err() {
                break;
            }
        }
        assert_eq!(result, Err(TooLong));
    }
}
