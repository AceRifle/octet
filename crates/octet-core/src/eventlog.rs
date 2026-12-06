//! Append-only event log for one thread (`threads/<id>/events.jsonl`).
//!
//! One JSON event per line. Exactly one process writes a given log at a time
//! (the thread's runner); anyone may read it.

use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

use chrono::Utc;

use crate::event::{Event, EventKind};

pub struct EventLog {
    file: File,
    next_seq: u64,
}

impl EventLog {
    pub fn open(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let last = read(path, 0)?.last().and_then(|e| e.seq).unwrap_or(0);
        let mut file = OpenOptions::new().create(true).append(true).read(true).open(path)?;
        // A crash can leave a half-written last line; start a fresh one so the
        // next event is not glued onto it.
        let len = file.metadata()?.len();
        if len > 0 {
            let mut tail = [0u8; 1];
            file.seek(SeekFrom::End(-1))?;
            file.read_exact(&mut tail)?;
            if tail[0] != b'\n' {
                file.write_all(b"\n")?;
            }
        }
        Ok(Self { file, next_seq: last + 1 })
    }

    /// Stamp, store and return an event.
    pub fn append(&mut self, kind: EventKind) -> io::Result<Event> {
        let event = Event { seq: Some(self.next_seq), ts: Utc::now(), kind };
        let mut line = serde_json::to_string(&event).map_err(io::Error::other)?;
        line.push('\n');
        self.file.write_all(line.as_bytes())?;
        self.file.flush()?;
        self.next_seq += 1;
        Ok(event)
    }

    pub fn last_seq(&self) -> u64 {
        self.next_seq - 1
    }
}

/// Read every stored event with `seq >= from_seq`. A missing log is empty.
/// Lines that cannot be parsed (a torn write) are skipped.
pub fn read(path: &Path, from_seq: u64) -> io::Result<Vec<Event>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut events = Vec::new();
    for line in BufReader::new(file).split(b'\n') {
        let line = line?;
        if line.is_empty() {
            continue;
        }
        if let Ok(event) = serde_json::from_slice::<Event>(&line) {
            if event.seq.unwrap_or(0) >= from_seq {
                events.push(event);
            }
        }
    }
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-test-{}", crate::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn appends_and_resumes_numbering() {
        let path = temp_file("events.jsonl");
        {
            let mut log = EventLog::open(&path).unwrap();
            assert_eq!(log.append(EventKind::Info { text: "a".into() }).unwrap().seq, Some(1));
            assert_eq!(log.append(EventKind::Info { text: "b".into() }).unwrap().seq, Some(2));
        }
        let mut log = EventLog::open(&path).unwrap();
        assert_eq!(log.append(EventKind::Info { text: "c".into() }).unwrap().seq, Some(3));
        assert_eq!(read(&path, 2).unwrap().len(), 2);
    }

    #[test]
    fn survives_a_torn_last_line() {
        let path = temp_file("events.jsonl");
        {
            let mut log = EventLog::open(&path).unwrap();
            log.append(EventKind::Info { text: "a".into() }).unwrap();
        }
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{\"seq\":2,\"ts\"")
            .unwrap();
        let mut log = EventLog::open(&path).unwrap();
        let event = log.append(EventKind::Info { text: "b".into() }).unwrap();
        assert_eq!(event.seq, Some(2));
        assert_eq!(read(&path, 0).unwrap().len(), 2);
    }
}
