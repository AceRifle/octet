//! Systems Octet does not start a browser on: nothing is ever started.

use std::fs::File;
use std::time::Duration;

pub struct Process {
    pub(crate) pipe_values: (usize, usize),
}

pub struct Ends {
    pub from_browser: File,
    pub to_browser: File,
}

impl Process {
    pub fn id(&self) -> u32 {
        0
    }
    pub fn exit_code(&self) -> Option<u32> {
        Some(0)
    }
    pub fn kill(&self) {}
    pub fn wait(&self, _limit: Duration) -> bool {
        true
    }
    pub fn ids(&self) -> Vec<u32> {
        Vec::new()
    }
    pub fn all_gone(&self) -> bool {
        true
    }
}
