//! The tests' own way to tell whether a process known by its number still
//! runs (`common::process`): by the number together with a moment it ran.

mod common;

use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use common::process::Seen;

#[test]
fn a_process_is_known_by_its_number_and_a_moment_it_ran() {
    let before = SystemTime::now() - Duration::from_secs(5);
    #[cfg(windows)]
    let mut child =
        Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
    #[cfg(not(windows))]
    let mut child = Command::new("sleep").arg("60").stdout(Stdio::null()).spawn().unwrap();
    let seen = Seen::now(child.id());
    assert!(seen.runs(), "a process that runs");
    // Seen before it started: that was another one under the same number.
    assert!(!Seen::new(child.id(), before).runs(), "a process that started after it was seen");
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(!seen.runs(), "a process that has ended");
    assert!(Seen::now(std::process::id()).runs(), "the test itself");
}
