//! Octet's speech helper with a pretend engine.
//!
//! Started as `octet-fake-agent __transcribe [--home <dir>]`, the way the
//! real `octet __transcribe` is, it runs the real helper's loop and wire
//! format (`octet_speech::helper::serve_any`). No speech model is involved:
//! the answer to a recording is `heard <n> samples in <language>` (`any
//! language` when none was asked for), with `; words: a, b` after it when
//! words were given, so that a test sees what arrived.
//!
//! Two files in Octet's home folder (`--home`, or `OCTET_HOME`) change
//! that, and are looked for at every request:
//!
//! | File               | Behaviour                                         |
//! |--------------------|---------------------------------------------------|
//! | `fake-speech-hang` | never answers                                     |
//! | `fake-speech-die`  | ends with exit code 3 once it has a request,      |
//! |                    | before answering                                  |

use std::path::PathBuf;
use std::time::Duration;

use octet_speech::engine::{Ask, Engine};

struct Pretend {
    home: Option<PathBuf>,
}

impl Pretend {
    fn told_to(&self, file: &str) -> bool {
        self.home.as_ref().is_some_and(|home| home.join(file).is_file())
    }
}

impl Engine for Pretend {
    fn transcribe(&mut self, samples: &[f32], ask: &Ask) -> Result<String, String> {
        if self.told_to("fake-speech-die") {
            std::process::exit(3);
        }
        if self.told_to("fake-speech-hang") {
            loop {
                std::thread::sleep(Duration::from_secs(60));
            }
        }
        let language = ask.language.as_deref().unwrap_or("any language");
        let mut text = format!("heard {} samples in {language}", samples.len());
        if !ask.words.is_empty() {
            text.push_str("; words: ");
            text.push_str(&ask.words.join(", "));
        }
        Ok(text)
    }
}

pub fn serve(args: &[String]) -> i32 {
    let home = crate::arg_value(args, "--home")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("OCTET_HOME").map(PathBuf::from));
    let engine = Box::new(Pretend { home });
    match octet_speech::helper::serve_any(
        std::io::stdin(),
        std::io::stdout(),
        engine,
        octet_speech::helper::IDLE,
    ) {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("octet-fake-agent: {err}");
            1
        }
    }
}
