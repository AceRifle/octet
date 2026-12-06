//! A virtual terminal with the real `octet` program running in it: keys are
//! typed into it and what it draws is read back.

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

use super::{octet_binary, Harness, PATIENCE};

pub const ENTER: &str = "\r";
pub const ESC: &str = "\x1b";
pub const TAB: &str = "\t";
pub const F2: &str = "\x1bOQ";
pub const F3: &str = "\x1bOR";
pub const F4: &str = "\x1bOS";
pub const DOWN: &str = "\x1b[B";
pub const CTRL_N: &str = "\x0e";
pub const CTRL_S: &str = "\x13";
pub const ALT_Y: &str = "\x1by";

pub struct Terminal {
    screen: Arc<Mutex<vt100::Parser>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Box<dyn Child + Send + Sync>,
    _master: Box<dyn MasterPty + Send>,
    /// When a wait last found what it waited for on the screen.
    looked: Mutex<Instant>,
}

impl Terminal {
    /// Start `octet` in the harness's project, as if typed in a terminal.
    pub fn open(h: &Harness) -> Self {
        Self::open_with(h, |_| {})
    }

    /// As [`Self::open`], with a say in how `octet` is started.
    pub fn open_with(h: &Harness, adjust: impl FnOnce(&mut CommandBuilder)) -> Self {
        Self::open_sized(h, 40, 120, adjust)
    }

    /// As [`Self::open_with`], in a terminal of `rows` lines and `cols` columns.
    pub fn open_sized(h: &Harness, rows: u16, cols: u16, adjust: impl FnOnce(&mut CommandBuilder)) -> Self {
        let size = PtySize { rows, cols, pixel_width: 0, pixel_height: 0 };
        let pty = native_pty_system().openpty(size).expect("cannot open a virtual terminal");
        let mut command = CommandBuilder::new(octet_binary());
        command.cwd(&h.project);
        command.env("OCTET_HOME", h.paths.root());
        command.env("TERM", "xterm-256color");
        adjust(&mut command);
        let child = pty.slave.spawn_command(command).expect("cannot start octet");
        drop(pty.slave);

        let screen = Arc::new(Mutex::new(vt100::Parser::new(size.rows, size.cols, 0)));
        let mut reader = pty.master.try_clone_reader().unwrap();
        let writer = Arc::new(Mutex::new(pty.master.take_writer().unwrap()));
        let (shared, answers) = (screen.clone(), writer.clone());
        std::thread::spawn(move || {
            let mut buffer = [0u8; 8192];
            while let Ok(read) = reader.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                let bytes = &buffer[..read];
                // Windows asks the terminal where its cursor is before it
                // lets the program start; a real terminal answers.
                if bytes.windows(4).any(|window| window == b"\x1b[6n") {
                    let mut writer = answers.lock().unwrap();
                    let _ = writer.write_all(b"\x1b[1;1R");
                    let _ = writer.flush();
                }
                shared.lock().unwrap().process(bytes);
            }
        });
        Self { screen, writer, child, _master: pty.master, looked: Mutex::new(Instant::now()) }
    }

    pub fn contents(&self) -> String {
        self.screen.lock().unwrap().screen().contents()
    }

    /// Every character cell of the screen, row by row: what it shows, and
    /// its colour and background.
    pub fn cells(&self) -> Vec<Vec<(String, vt100::Color, vt100::Color)>> {
        let parser = self.screen.lock().unwrap();
        let screen = parser.screen();
        let (rows, cols) = screen.size();
        (0..rows)
            .map(|row| {
                (0..cols)
                    .map(|col| match screen.cell(row, col) {
                        Some(cell) => (cell.contents(), cell.fgcolor(), cell.bgcolor()),
                        None => (String::new(), vt100::Color::Default, vt100::Color::Default),
                    })
                    .collect()
            })
            .collect()
    }

    pub fn press(&mut self, keys: &str) {
        // Octet takes an Enter right behind another key for pasted text (a
        // line break, not "send"). What a wait saw was drawn after Octet had
        // taken the keys before, however late a busy computer let it: a
        // moment after that, no key is "right behind" them any more.
        let since = self.looked.lock().unwrap().elapsed();
        if since < AFTER_LOOKING {
            std::thread::sleep(AFTER_LOOKING - since);
        }
        {
            let mut writer = self.writer.lock().unwrap();
            writer.write_all(keys.as_bytes()).unwrap();
            writer.flush().unwrap();
        }
        // Keys that follow each other faster than a person types count as
        // pasted text.
        std::thread::sleep(Duration::from_millis(120));
    }

    /// Wait until the screen shows `text`.
    ///
    /// The screen it gives back may be one the program is still drawing:
    /// what it draws comes through the virtual terminal in pieces, and `text`
    /// can be there before the rest of the same picture is. To look at more
    /// of the screen than `text`, take it with [`Self::see_all`] or
    /// [`Self::settled`] instead.
    pub fn see(&self, text: &str) -> String {
        self.wait(&format!("the screen to show `{text}`"), |screen| screen.contains(text))
    }

    /// Wait until the screen shows every one of `texts` and has stopped
    /// changing: a whole picture, not one half drawn, so what else it shows
    /// or does not show can be looked at.
    pub fn see_all(&self, texts: &[&str]) -> String {
        self.settled(&format!("the screen to show all of {texts:?}"), |screen| {
            texts.iter().all(|text| screen.contains(text))
        })
    }

    /// As [`Self::wait`], on a screen that has stopped changing: a whole
    /// picture, not one half drawn, for what the screen must not show.
    pub fn settled(&self, what: &str, ready: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + PATIENCE;
        let mut still: Option<(String, Instant)> = None;
        loop {
            let screen = self.contents();
            if ready(&screen) {
                if stopped(&screen, &mut still) {
                    *self.looked.lock().unwrap() = Instant::now();
                    return screen;
                }
            } else {
                still = None;
            }
            assert!(
                Instant::now() < deadline,
                "waited in vain for {what}, on a screen that stopped changing. The screen:\n{screen}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn wait(&self, what: &str, ready: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let screen = self.contents();
            if ready(&screen) {
                *self.looked.lock().unwrap() = Instant::now();
                return screen;
            }
            assert!(Instant::now() < deadline, "waited in vain for {what}. The screen:\n{screen}");
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    /// Type a line into the box and send it.
    pub fn say(&mut self, text: &str) {
        self.press(text);
        self.typed(text);
        self.press(ENTER);
    }

    /// Wait until Octet has taken all of `text` into the typing box: the
    /// cursor stands right behind it. (The same words elsewhere on the
    /// screen, in a hint or a notice, do not count: an Enter sent before
    /// Octet took the letters would be part of them, a paste, not "send".)
    pub fn typed(&self, text: &str) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let before = {
                let parser = self.screen.lock().unwrap();
                let screen = parser.screen();
                let (row, col) = screen.cursor_position();
                screen.contents_between(row, 0, row, col)
            };
            if before.ends_with(text) {
                *self.looked.lock().unwrap() = Instant::now();
                return;
            }
            assert!(
                Instant::now() < deadline,
                "waited in vain for `{text}` to be typed; before the cursor: `{before}`. The screen:\n{}",
                self.contents()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn closed(&mut self) -> u32 {
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.exit_code();
            }
            assert!(Instant::now() < deadline, "octet did not close. The screen:\n{}", self.contents());
            std::thread::sleep(Duration::from_millis(40));
        }
    }
}

/// How long a screen must look the same to count as drawn: the pieces of one
/// picture come within moments of each other, even on a busy computer.
const STILL: Duration = Duration::from_millis(300);

/// How long after a wait saw the screen a key is pressed at the earliest:
/// well over the 30 milliseconds within which Octet takes a key for part
/// of a paste.
const AFTER_LOOKING: Duration = Duration::from_millis(100);

/// Whether `screen` has looked the same for [`STILL`], counting from when it
/// was first seen so (kept in `still`). The spinner of a running thread turns
/// all the time; which way it points does not count.
fn stopped(screen: &str, still: &mut Option<(String, Instant)>) -> bool {
    let unspun: String =
        screen.chars().map(|c| if ('\u{2800}'..='\u{28ff}').contains(&c) { '\u{2800}' } else { c }).collect();
    match still {
        Some((seen, since)) if *seen == unspun => since.elapsed() >= STILL,
        _ => {
            *still = Some((unspun, Instant::now()));
            false
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}
