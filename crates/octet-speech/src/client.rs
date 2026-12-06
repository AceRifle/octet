//! The caller's end: starting the helper, handing it a recording, and
//! getting the text back.
//!
//! The helper is started on first use and kept. One that does not answer
//! in time is stopped; one that stopped is started again by the next call.
//! A [`Stopper`] stops it from another thread, for a dictation that was
//! thrown away while it was being written down.
//! The sound goes to the helper's input and the text comes from its
//! output; neither is written anywhere.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::helper::{request_bytes, Answer, Header};

const LATE: &str = "The speech helper did not answer in time and was stopped. Try again.";
const GONE: &str = "The speech helper stopped unexpectedly. Try again.";
/// What `transcribe` returns when it was stopped on purpose.
pub const STOPPED: &str = "Stopped.";

/// One recording to turn into text.
pub struct Request<'a> {
    /// The id of a model on the list (`models::MODELS`).
    pub model: &'a str,
    /// A language code, or `None` to have it worked out from the sound.
    pub language: Option<&'a str>,
    /// Names and terms the writer should know.
    pub words: &'a [String],
    /// The sound: 16 kHz, one channel.
    pub samples: &'a [i16],
}

/// The speech helper, as seen by whoever wants text.
pub struct Helper {
    program: PathBuf,
    home: Option<PathBuf>,
    running: Option<Running>,
    /// The helper's process, where a [`Stopper`] can reach it too.
    shared: Arc<Mutex<Slot>>,
    next_id: u64,
}

/// What the helper and its stoppers share.
#[derive(Default)]
struct Slot {
    /// The helper's process, while one was started and not collected.
    child: Option<Child>,
    /// A stopper asked for the request that is being waited for (or the
    /// one just starting) to be given up.
    stopped: bool,
}

/// A handle that can stop the helper while `transcribe` is waiting for it on another thread.
#[derive(Clone)]
pub struct Stopper {
    shared: Arc<Mutex<Slot>>,
}

impl Stopper {
    /// Stop the helper. A `transcribe` that is waiting returns [`STOPPED`];
    /// the next one starts a fresh helper. Does nothing when nothing runs.
    pub fn stop(&self) {
        let mut slot = lock(&self.shared);
        slot.stopped = true;
        if let Some(child) = slot.child.as_mut() {
            // Its output ends with it, which is what wakes whoever waits.
            // (Waited for here, so that it is gone for certain by the time
            // the next request looks.)
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn lock(shared: &Mutex<Slot>) -> MutexGuard<'_, Slot> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A helper that was started. (Its process is in the [`Slot`].)
struct Running {
    /// What goes to its input. Written by a thread of its own, so that a
    /// helper that stopped reading cannot hold the caller up.
    requests: Sender<Vec<u8>>,
    /// The lines it writes. Ends when its output does.
    answers: Receiver<String>,
}

/// How a try at the helper ended without an answer.
enum Failed {
    /// With a sentence for the person.
    Saying(String),
    /// The helper had left by itself (it does after a while with nothing
    /// to do), before it saw the request.
    LeftQuietly,
}

impl Helper {
    /// `program` is the `octet` program; it is started as `<program> __transcribe` on first use.
    /// `home`: Octet's home folder when it is not the default one.
    pub fn new(program: PathBuf, home: Option<PathBuf>) -> Self {
        Self { program, home, running: None, shared: Arc::default(), next_id: 1 }
    }

    /// A way to stop the helper from another thread.
    pub fn stopper(&self) -> Stopper {
        Stopper { shared: self.shared.clone() }
    }

    /// How long a recording of this many samples may take: 60 s + 5 × its length.
    pub fn limit_for(samples: usize) -> Duration {
        Duration::from_secs(60) + Duration::from_secs_f64(samples as f64 / 16_000.0 * 5.0)
    }

    /// The process number of the helper, while one is running.
    pub fn pid(&mut self) -> Option<u32> {
        self.forget_if_gone();
        lock(&self.shared).child.as_ref().map(Child::id)
    }

    /// Blocks until the text is there. Starts the helper when it is not running.
    pub fn transcribe(&mut self, request: &Request, limit: Duration) -> Result<String, String> {
        // A stop from before this request was not meant for it.
        lock(&self.shared).stopped = false;
        let deadline = Instant::now() + limit;
        match self.attempt(request, deadline) {
            Ok(text) => Ok(text),
            Err(Failed::Saying(sentence)) => Err(sentence),
            // It left just as it was asked: a fresh one, once, and nobody
            // needs to know.
            Err(Failed::LeftQuietly) => match self.attempt(request, deadline) {
                Ok(text) => Ok(text),
                Err(Failed::Saying(sentence)) => Err(sentence),
                Err(Failed::LeftQuietly) => Err(GONE.into()),
            },
        }
    }

    /// Stop the helper if it runs (also on Drop).
    pub fn stop(&mut self) {
        self.running = None;
        let child = lock(&self.shared).child.take();
        if let Some(mut child) = child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Whether a stopper asked for the request at hand to be given up.
    fn stopped(&self) -> bool {
        lock(&self.shared).stopped
    }

    fn attempt(&mut self, request: &Request, deadline: Instant) -> Result<String, Failed> {
        self.forget_if_gone();
        if self.running.is_none() {
            let (child, running) = self.start().map_err(Failed::Saying)?;
            self.running = Some(running);
            lock(&self.shared).child = Some(child);
        }
        // (Asked to stop before there was anything to stop.)
        if self.stopped() {
            self.stop();
            return Err(Failed::Saying(STOPPED.into()));
        }
        let id = self.next_id;
        self.next_id += 1;
        let header = Header {
            id,
            model: request.model.to_string(),
            language: request.language.map(str::to_string),
            words: request.words.to_vec(),
            samples: request.samples.len() as u64,
        };
        let Some(running) = self.running.as_mut() else { return Err(Failed::Saying(GONE.into())) };
        // (Should the helper be gone already, its output has ended too,
        // which is noticed just below.)
        let _ = running.requests.send(request_bytes(&header, request.samples));

        let wait = deadline.saturating_duration_since(Instant::now());
        let answer = running.answers.recv_timeout(wait);
        if self.stopped() {
            // Whatever came of it, it is not wanted any more.
            self.stop();
            return Err(Failed::Saying(STOPPED.into()));
        }
        match answer {
            Ok(line) => match serde_json::from_str::<Answer>(&line) {
                Ok(Answer { id: answered, error: Some(error), .. }) if answered == id => {
                    Err(Failed::Saying(error))
                }
                Ok(Answer { id: answered, text: Some(text), .. }) if answered == id => Ok(text),
                // Not an answer to this request: nothing it says later can
                // be trusted to be one either.
                _ => {
                    self.stop();
                    Err(Failed::Saying(GONE.into()))
                }
            },
            Err(RecvTimeoutError::Timeout) => {
                self.stop();
                Err(Failed::Saying(LATE.into()))
            }
            Err(RecvTimeoutError::Disconnected) => {
                // Its output ended. A helper that left by itself ends well.
                self.running = None;
                let child = lock(&self.shared).child.take();
                let left_well = child.is_some_and(|mut child| {
                    let ended = Instant::now() + Duration::from_secs(2);
                    loop {
                        match child.try_wait() {
                            Ok(Some(status)) => break status.success(),
                            Ok(None) if Instant::now() < ended => {
                                std::thread::sleep(Duration::from_millis(10));
                            }
                            _ => {
                                let _ = child.kill();
                                let _ = child.wait();
                                break false;
                            }
                        }
                    }
                });
                Err(if left_well { Failed::LeftQuietly } else { Failed::Saying(GONE.into()) })
            }
        }
    }

    /// A helper that has ended (it leaves by itself after a while) is
    /// collected, so that the next call starts a new one.
    fn forget_if_gone(&mut self) {
        let gone = match lock(&self.shared).child.as_mut() {
            Some(child) => !matches!(child.try_wait(), Ok(None)),
            // Channels to a helper whose process was taken away.
            None => self.running.is_some(),
        };
        if gone {
            self.stop();
        }
    }

    fn start(&self) -> Result<(Child, Running), String> {
        let mut command = Command::new(&self.program);
        command.arg("__transcribe");
        if let Some(home) = &self.home {
            // Said both ways, so that the helper never as much as looks
            // for the default home folder.
            command.arg("--home").arg(home).env("OCTET_HOME", home);
        }
        // What the helper says about itself is not for anyone's eyes.
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // The app has no console; without this one would flash up.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child =
            command.spawn().map_err(|err| format!("Octet could not start its speech helper: {err}"))?;
        let (Some(mut input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(GONE.into());
        };

        let (requests, to_write) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            for bytes in to_write {
                if input.write_all(&bytes).and_then(|()| input.flush()).is_err() {
                    break;
                }
            }
        });
        let (lines, answers) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                if lines.send(line).is_err() {
                    break;
                }
            }
        });
        Ok((child, Running { requests, answers }))
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_longer_recording_may_take_longer() {
        assert_eq!(Helper::limit_for(0), Duration::from_secs(60));
        assert_eq!(Helper::limit_for(16_000), Duration::from_secs(65));
        assert_eq!(Helper::limit_for(16_000 * 30), Duration::from_secs(210));
    }

    #[test]
    fn a_program_that_is_not_there_is_said_in_a_sentence() {
        let mut helper = Helper::new(PathBuf::from("no-such-octet-program-anywhere"), None);
        let request = Request { model: "parakeet-ultra", language: None, words: &[], samples: &[0; 16] };
        let err = helper.transcribe(&request, Duration::from_secs(5)).unwrap_err();
        assert!(err.starts_with("Octet could not start its speech helper"), "{err}");
        assert_eq!(helper.pid(), None);
    }

    #[test]
    fn stopping_when_nothing_runs_does_nothing() {
        let mut helper = Helper::new(PathBuf::from("no-such-octet-program-anywhere"), None);
        let stopper = helper.stopper();
        stopper.stop();
        stopper.clone().stop();
        assert_eq!(helper.pid(), None);
        // The next request is its own: it fails for its own reason, not as "stopped".
        let request = Request { model: "parakeet-ultra", language: None, words: &[], samples: &[0; 16] };
        let err = helper.transcribe(&request, Duration::from_secs(5)).unwrap_err();
        assert!(err.starts_with("Octet could not start its speech helper"), "{err}");
    }
}
