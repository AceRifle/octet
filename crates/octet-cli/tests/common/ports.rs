//! Ports for a test to hand to a program that listens on them later (a
//! Connect's `--port`, the stand-in's edge).
//!
//! Not a port the system picks (`bind` to port 0, then let go): the system
//! hands the same one out again at once, also to the next test of the same
//! binary a few milliseconds later (two tests were seen getting one), and
//! every connection out of this computer takes its ports from that same
//! range. These come from a range the system never picks from by itself
//! (20000–32767: below Windows' 49152–65535 and Linux's 32768–60999), each
//! once per test binary, and each held for the binary's life by a lock in
//! the temporary folder, so that tests of another binary running meanwhile
//! skip it too. A port something listens on already is skipped.

use std::fs::{File, OpenOptions};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

const FIRST: u32 = 20000;
const LAST: u32 = 32767;

/// The locks this binary holds (one a port it handed out).
static HELD: Mutex<Vec<File>> = Mutex::new(Vec::new());
/// Where the next search starts: spread by the process id, so that two
/// binaries running at once rarely look at the same ports first.
static NEXT: AtomicU32 = AtomicU32::new(0);

fn locks() -> PathBuf {
    std::env::temp_dir().join("octet-test-ports")
}

/// A port of 127.0.0.1 nothing listens on, that no other test (of this
/// binary or another) is given while this binary runs.
pub fn free_port() -> u16 {
    let span = LAST - FIRST + 1;
    let _ =
        NEXT.compare_exchange(0, 1 + (std::process::id() * 61) % span, Ordering::SeqCst, Ordering::SeqCst);
    let folder = locks();
    let _ = std::fs::create_dir_all(&folder);
    for _ in 0..span {
        let port = FIRST + (NEXT.fetch_add(1, Ordering::SeqCst) % span);
        let Ok(lock) =
            OpenOptions::new().create(true).truncate(false).write(true).open(folder.join(port.to_string()))
        else {
            continue;
        };
        if lock.try_lock().is_err() {
            continue;
        }
        if TcpListener::bind(("127.0.0.1", port as u16)).is_err() {
            continue;
        }
        HELD.lock().unwrap().push(lock);
        return port as u16;
    }
    panic!("no port of {FIRST}–{LAST} is free for a test");
}
