//! The helper's end: what `octet __transcribe` runs.
//!
//! The helper is a process of its own, so that a speech engine that hangs
//! or falls over can be stopped without taking anything else with it. It
//! is talked to over its standard input and output and nothing else:
//!
//! - **A request** is one line of JSON,
//!   `{"id":7,"model":"parakeet-ultra","language":"sv","words":["Octet"],"samples":48000}`
//!   (`language` may be `null` or left out: the model works the language
//!   out when it can, see `models::spoken`; `words` may be left out: they
//!   are names and terms, written the person's way in the answer),
//!   followed by exactly `samples` × 2
//!   bytes of sound: signed 16-bit little-endian, 16 kHz, one channel.
//! - **An answer** is one line of JSON: `{"id":7,"text":"…"}`, or
//!   `{"id":7,"error":"a sentence"}`.
//! - One request at a time, answered in order. When the input ends, the
//!   helper leaves. It also leaves by itself after a while with nothing to
//!   do, so that a speech model does not sit in memory.
//!
//! The sound and the text are never written to disk or to a log.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use octet_core::paths::Paths;
use serde::{Deserialize, Serialize};

use crate::engine::{Ask, Engine};
use crate::models::{self, Model};
use crate::words;

/// How long the helper waits for a request before it leaves.
pub const IDLE: Duration = Duration::from_secs(600);
/// A recording is at most this long (10 minutes); a longer one is refused, not read into memory forever.
pub const MOST_SAMPLES: u64 = 16_000 * 600;

/// The longest first line of a request (a long list of words fits easily).
const LONGEST_HEADER: u64 = 1024 * 1024;

const NOT_DOWNLOADED: &str = "That speech model is not downloaded yet. Download it in Settings → Voice.";
const DAMAGED: &str = "The speech model on this computer is damaged. Download it again in Settings → Voice.";
use crate::recording::TOO_LONG;

/// What loads a model file: `engine::open`, or a stand-in for it.
pub type Open<'a> = dyn Fn(&Path) -> Result<Box<dyn Engine>, String> + 'a;

/// What turns one request into its text, or into a sentence saying why not.
type Answering<'a> = dyn FnMut(Header, &[f32]) -> Result<String, String> + 'a;

/// The first line of a request.
#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct Header {
    pub id: u64,
    pub model: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub words: Vec<String>,
    pub samples: u64,
}

/// One line of answer.
#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct Answer {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Answer requests until the input ends or nothing was asked for `idle`.
///
/// `open` loads a model file (`engine::open`). A model is loaded on its
/// first use and kept for the next request; it is checked against the list
/// before it is loaded, every time (`models::checked`: read whole only when
/// it was not read before, or has changed since).
pub fn serve(
    paths: &Paths,
    input: impl Read + Send + 'static,
    output: impl Write,
    open: &Open,
    idle: Duration,
) -> io::Result<()> {
    serve_listed(paths, input, output, open, idle, &models::model)
}

/// `serve`, with the list of models handed in (the tests have small
/// made-up ones).
fn serve_listed(
    paths: &Paths,
    input: impl Read + Send + 'static,
    output: impl Write,
    open: &Open,
    idle: Duration,
    listed: &dyn Fn(&str) -> Option<&'static Model>,
) -> io::Result<()> {
    // The model in memory, and the engine that holds it.
    let mut loaded: Option<(&'static str, Box<dyn Engine>)> = None;
    run(input, output, idle, &mut |header, samples| {
        let model = listed(&header.model)
            .ok_or_else(|| format!("Octet does not know a speech model called \"{}\".", header.model))?;
        if !models::downloaded(paths, model) {
            return Err(NOT_DOWNLOADED.into());
        }
        if loaded.as_ref().is_none_or(|(id, _)| *id != model.id) {
            // The one before goes first: two models do not fit in every memory.
            loaded = None;
            let file = models::file(paths, model);
            models::checked(paths, model).map_err(|_| DAMAGED.to_string())?;
            loaded = Some((model.id.as_str(), open(&file)?));
        }
        let Some((_, engine)) = loaded.as_mut() else { return Err(DAMAGED.into()) };
        // A model made for one language writes that language, whatever was
        // asked; a language a model does not know is not passed on to it.
        let language = models::spoken(model, header.language.as_deref());
        let ask = Ask { language, words: header.words };
        engine.transcribe(samples, &ask).map(|text| words::spell(&text, &ask.words))
    })
}

/// The same loop and wire format as [`serve`], without the list of models
/// and without the check of the file: `engine` answers every request,
/// whatever model it names. **Only the stand-ins of the tests use this**;
/// Octet itself always goes through `serve`.
pub fn serve_any(
    input: impl Read + Send + 'static,
    output: impl Write,
    mut engine: Box<dyn Engine>,
    idle: Duration,
) -> io::Result<()> {
    run(input, output, idle, &mut |header, samples| {
        let ask = Ask { language: header.language, words: header.words };
        engine.transcribe(samples, &ask).map(|text| words::spell(&text, &ask.words))
    })
}

/// What the reading thread hands over.
enum Incoming {
    Request(Header, Vec<f32>),
    /// A recording longer than is taken: its sound was not read.
    TooLong(u64),
    /// The input ended between two requests.
    End,
    /// The input makes no sense any more.
    Broken(io::Error),
}

/// The loop both kinds of helper share: read a request, have it answered,
/// write the answer.
fn run(
    input: impl Read + Send + 'static,
    mut output: impl Write,
    idle: Duration,
    answer: &mut Answering,
) -> io::Result<()> {
    // Reading happens on a thread of its own, so that waiting for a request
    // can end. It reads at most one request ahead.
    let (send, receive) = mpsc::sync_channel(0);
    std::thread::spawn(move || {
        let mut input = BufReader::new(input);
        loop {
            let incoming = read_request(&mut input);
            let last = !matches!(incoming, Incoming::Request(..));
            if send.send(incoming).is_err() || last {
                return;
            }
        }
    });
    loop {
        let (id, result) = match receive.recv_timeout(idle) {
            Ok(Incoming::Request(header, samples)) => (header.id, answer(header, &samples)),
            Ok(Incoming::TooLong(id)) => {
                // The sound that follows cannot be skipped safely, so this
                // is the last answer.
                write_answer(&mut output, id, Err(TOO_LONG.into()))?;
                return Ok(());
            }
            Ok(Incoming::End) | Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                return Ok(())
            }
            Ok(Incoming::Broken(err)) => return Err(err),
        };
        write_answer(&mut output, id, result)?;
    }
}

fn read_request(input: &mut impl BufRead) -> Incoming {
    let broken = |what: &str| Incoming::Broken(io::Error::new(io::ErrorKind::InvalidData, what.to_string()));
    let mut line = Vec::new();
    loop {
        line.clear();
        match input.by_ref().take(LONGEST_HEADER).read_until(b'\n', &mut line) {
            Ok(0) => return Incoming::End,
            Ok(_) if line.iter().all(u8::is_ascii_whitespace) => {
                // An empty line between two requests means nothing.
                if line.last() != Some(&b'\n') {
                    return Incoming::End;
                }
            }
            Ok(_) => break,
            Err(err) => return Incoming::Broken(err),
        }
    }
    let Ok(header) = serde_json::from_slice::<Header>(&line) else {
        return broken("the speech helper was sent something that is not a request");
    };
    if header.samples > MOST_SAMPLES {
        return Incoming::TooLong(header.id);
    }
    let mut sound = vec![0u8; header.samples as usize * 2];
    if let Err(err) = input.read_exact(&mut sound) {
        return match err.kind() {
            io::ErrorKind::UnexpectedEof => {
                broken("the speech helper's input ended in the middle of a recording")
            }
            _ => Incoming::Broken(err),
        };
    }
    let samples =
        sound.as_chunks::<2>().0.iter().map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32768.0).collect();
    Incoming::Request(header, samples)
}

fn write_answer(output: &mut impl Write, id: u64, result: Result<String, String>) -> io::Result<()> {
    let answer = match result {
        Ok(text) => Answer { id, text: Some(text), error: None },
        Err(error) => Answer { id, text: None, error: Some(error) },
    };
    let mut line = serde_json::to_vec(&answer)?;
    line.push(b'\n');
    output.write_all(&line)?;
    output.flush()
}

/// A request as the bytes that go to the helper.
pub(crate) fn request_bytes(header: &Header, samples: &[i16]) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(header).unwrap_or_default();
    bytes.push(b'\n');
    bytes.reserve(samples.len() * 2);
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{Receiver, Sender};
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::models::testing::*;

    /// The reading end of a pipe in memory: it waits for more, like a
    /// real one, and ends when the writing end is dropped.
    struct Pipe {
        from: Receiver<Vec<u8>>,
        waiting: Vec<u8>,
    }

    fn pipe() -> (Sender<Vec<u8>>, Pipe) {
        let (to, from) = mpsc::channel();
        (to, Pipe { from, waiting: Vec::new() })
    }

    impl Read for Pipe {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.waiting.is_empty() {
                match self.from.recv() {
                    Ok(bytes) => self.waiting = bytes,
                    Err(_) => return Ok(0),
                }
            }
            let n = buffer.len().min(self.waiting.len());
            buffer[..n].copy_from_slice(&self.waiting[..n]);
            self.waiting.drain(..n);
            Ok(n)
        }
    }

    /// Input that holds these bytes and then ends.
    fn all_of(bytes: Vec<u8>) -> Pipe {
        let (to, from) = pipe();
        to.send(bytes).unwrap();
        from
    }

    fn request(id: u64, model: &str, language: Option<&str>, words: &[&str], samples: &[i16]) -> Vec<u8> {
        let header = Header {
            id,
            model: model.into(),
            language: language.map(str::to_string),
            words: words.iter().map(|word| word.to_string()).collect(),
            samples: samples.len() as u64,
        };
        request_bytes(&header, samples)
    }

    fn answers(output: &[u8]) -> Vec<Answer> {
        String::from_utf8_lossy(output).lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    fn text(answer: &Answer) -> &str {
        assert!(answer.error.is_none(), "{answer:?}");
        answer.text.as_deref().expect("a text")
    }

    fn error(answer: &Answer) -> &str {
        assert!(answer.text.is_none(), "{answer:?}");
        answer.error.as_deref().expect("an error")
    }

    /// An engine that says what it was given.
    struct Echo;

    impl Engine for Echo {
        fn transcribe(&mut self, samples: &[f32], ask: &Ask) -> Result<String, String> {
            if samples.len() == 13 {
                return Err("The speech engine failed on this recording. Try again.".into());
            }
            if samples.len() == 7 {
                return Ok("tell octet connect that CODEX and octets differ".into());
            }
            let loudest = samples.iter().fold(0f32, |most, sample| most.max(sample.abs()));
            Ok(format!(
                "{} samples, loudest {loudest:.2}, in {}, words {:?}",
                samples.len(),
                ask.language.as_deref().unwrap_or("any language"),
                ask.words
            ))
        }
    }

    /// A stand-in for `engine::open` that counts and notes what it loads.
    type Opened = Arc<Mutex<Vec<String>>>;

    fn opener(opened: &Opened) -> impl Fn(&Path) -> Result<Box<dyn Engine>, String> {
        let opened = opened.clone();
        move |file: &Path| {
            opened.lock().unwrap().push(file.file_name().unwrap().to_string_lossy().into_owned());
            Ok(Box::new(Echo) as Box<dyn Engine>)
        }
    }

    /// A home with these made-up models downloaded, and the list of them.
    fn home_with(name: &str, models: &[&'static Model]) -> Paths {
        let paths = home(name);
        std::fs::create_dir_all(paths.speech_dir()).unwrap();
        for model in models {
            std::fs::write(models::file(&paths, model), content_of(&model.id)).unwrap();
        }
        paths
    }

    fn content_of(id: &str) -> Vec<u8> {
        format!("the made-up model {id} ").repeat(100).into_bytes()
    }

    /// A made-up model for these languages; one for several works the
    /// language out.
    fn made(id: &str, languages: &[&str]) -> &'static Model {
        made_up(id, &content_of(id), languages, languages.len() > 1)
    }

    const MANY: &[&str] = &["en", "sv", "de"];

    fn serve_these(
        paths: &Paths,
        input: Vec<u8>,
        opened: &Opened,
        models: &[&'static Model],
    ) -> (io::Result<()>, Vec<Answer>) {
        let mut output = Vec::new();
        let listed = |id: &str| models.iter().copied().find(|model| model.id == id);
        let result = serve_listed(
            paths,
            all_of(input),
            &mut output,
            &opener(opened),
            Duration::from_secs(30),
            &listed,
        );
        (result, answers(&output))
    }

    #[test]
    fn a_request_is_answered_with_what_was_said() {
        let general = made("general", MANY);
        let paths = home_with("answered", &[general]);
        let opened = Opened::default();
        let sound = [0i16, 16384, -32768, 8192];
        let input = request(7, "general", Some("en"), &["Octet", "Codex"], &sound);
        // The request is what the module comment says it is.
        let line = String::from_utf8_lossy(&input[..input.len() - 8]).into_owned();
        assert_eq!(
            line,
            "{\"id\":7,\"model\":\"general\",\"language\":\"en\",\"words\":[\"Octet\",\"Codex\"],\"samples\":4}\n"
        );
        assert_eq!(input[input.len() - 8..], [0, 0, 0, 0x40, 0, 0x80, 0, 0x20]);

        let (result, answers) = serve_these(&paths, input, &opened, &[general]);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].id, 7);
        assert_eq!(text(&answers[0]), "4 samples, loudest 1.00, in en, words [\"Octet\", \"Codex\"]");
        assert_eq!(*opened.lock().unwrap(), ["general.gguf"]);
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn language_and_words_may_be_left_out() {
        let general = made("general", MANY);
        let paths = home_with("left-out", &[general]);
        let mut input = b"{\"id\":1,\"model\":\"general\",\"samples\":2}\n".to_vec();
        input.extend_from_slice(&[0, 0, 0, 0]);
        input.extend_from_slice(b"\n{\"id\":2,\"model\":\"general\",\"language\":null,\"samples\":0}\n");
        let (result, answers) = serve_these(&paths, input, &Opened::default(), &[general]);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(text(&answers[0]), "2 samples, loudest 0.00, in any language, words []");
        assert_eq!(text(&answers[1]), "0 samples, loudest 0.00, in any language, words []");
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn a_model_stays_loaded_between_requests_and_gives_way_to_another() {
        let (general, swedish) = (made("general", MANY), made("swedish", &["sv"]));
        let paths = home_with("kept", &[general, swedish]);
        let opened = Opened::default();
        let mut input = request(1, "general", None, &[], &[1, 2, 3]);
        input.extend(request(2, "general", Some("de"), &[], &[1, 2]));
        // A model made for one language writes it, whatever was asked.
        input.extend(request(3, "swedish", Some("en"), &[], &[1]));
        input.extend(request(4, "swedish", None, &[], &[1]));
        input.extend(request(5, "general", None, &[], &[1]));
        // A language the model does not know is not passed on: it works it out.
        input.extend(request(6, "general", Some("fi"), &[], &[1]));
        let (result, answers) = serve_these(&paths, input, &opened, &[general, swedish]);
        assert!(result.is_ok(), "{result:?}");
        let ids: Vec<u64> = answers.iter().map(|answer| answer.id).collect();
        assert_eq!(ids, [1, 2, 3, 4, 5, 6], "in order");
        assert!(text(&answers[5]).contains("in any language"), "{}", text(&answers[5]));
        assert!(text(&answers[0]).contains("in any language"));
        assert!(text(&answers[1]).contains("in de"));
        assert!(text(&answers[2]).contains("in sv"), "{}", text(&answers[2]));
        assert!(text(&answers[3]).contains("in sv"));
        assert_eq!(*opened.lock().unwrap(), ["general.gguf", "swedish.gguf", "general.gguf"]);
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn what_cannot_be_done_is_said_and_the_helper_carries_on() {
        let (general, missing) = (made("general", MANY), made("missing", MANY));
        let paths = home_with("refused", &[general]);
        let opened = Opened::default();
        let mut input = request(1, "huge", None, &[], &[1, 2]);
        input.extend(request(2, "missing", None, &[], &[1, 2]));
        // The engine failing on one recording is an answer like any other.
        input.extend(request(3, "general", None, &[], &[0; 13]));
        input.extend(request(4, "general", None, &[], &[1, 2]));
        let (result, answers) = serve_these(&paths, input, &opened, &[general, missing]);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(error(&answers[0]), "Octet does not know a speech model called \"huge\".");
        assert_eq!(
            error(&answers[1]),
            "That speech model is not downloaded yet. Download it in Settings → Voice."
        );
        assert_eq!(error(&answers[2]), "The speech engine failed on this recording. Try again.");
        assert!(text(&answers[3]).starts_with("2 samples"));
        assert_eq!(opened.lock().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn a_damaged_model_is_never_loaded() {
        let general = made("general", MANY);
        let paths = home_with("damaged", &[general]);
        // The right size, the wrong content.
        let mut content = content_of("general");
        content[10] ^= 1;
        std::fs::write(models::file(&paths, general), &content).unwrap();
        let opened = Opened::default();
        let mut input = request(1, "general", None, &[], &[1, 2]);
        input.extend(request(2, "general", None, &[], &[1, 2]));
        let (result, answers) = serve_these(&paths, input, &opened, &[general]);
        assert!(result.is_ok(), "{result:?}");
        for answer in &answers {
            assert_eq!(
                error(answer),
                "The speech model on this computer is damaged. Download it again in Settings → Voice."
            );
        }
        assert_eq!(answers.len(), 2);
        assert!(opened.lock().unwrap().is_empty(), "it was handed to the engine");

        // An engine that cannot load the file says so itself.
        std::fs::write(models::file(&paths, general), content_of("general")).unwrap();
        let mut output = Vec::new();
        let listed = |id: &str| (id == "general").then_some(general);
        let tried = AtomicUsize::new(0);
        let failing = |_: &Path| -> Result<Box<dyn Engine>, String> {
            tried.fetch_add(1, Ordering::Relaxed);
            Err("This build of Octet has no speech engine built in.".into())
        };
        let input = all_of(request(9, "general", None, &[], &[1]));
        serve_listed(&paths, input, &mut output, &failing, Duration::from_secs(30), &listed).unwrap();
        assert_eq!(error(&answers_of(&output)[0]), "This build of Octet has no speech engine built in.");
        assert_eq!(tried.load(Ordering::Relaxed), 1);
        let _ = std::fs::remove_dir_all(paths.root());
    }

    fn answers_of(output: &[u8]) -> Vec<Answer> {
        answers(output)
    }

    #[test]
    fn a_model_is_read_whole_once_and_not_again_while_it_is_unchanged() {
        let general = made("general", MANY);
        let paths = home_with("checked-once", &[general]);
        let (file, note) = (models::file(&paths, general), models::marker(&paths, general));
        assert!(!note.exists());
        let opened = Opened::default();
        let (result, answers) =
            serve_these(&paths, request(1, "general", None, &[], &[1, 2]), &opened, &[general]);
        assert!(result.is_ok() && answers[0].error.is_none(), "{answers:?}");
        assert!(note.exists(), "the first load leaves a note that the file was checked");

        // The proof that the next helper does not read it again is the
        // accepted limit: other content with the size and the time of
        // change put back is loaded.
        let changed = std::fs::metadata(&file).unwrap().modified().unwrap();
        let mut content = content_of("general");
        content[10] ^= 1;
        std::fs::write(&file, &content).unwrap();
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(changed).unwrap();
        let (_, answers) =
            serve_these(&paths, request(2, "general", None, &[], &[1, 2]), &opened, &[general]);
        assert!(answers[0].error.is_none(), "{answers:?}");
        assert_eq!(opened.lock().unwrap().len(), 2);

        // Written again without the time put back: read again, and refused.
        std::fs::write(&file, &content).unwrap();
        let later = changed + Duration::from_secs(3);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(later).unwrap();
        let (_, answers) =
            serve_these(&paths, request(3, "general", None, &[], &[1, 2]), &opened, &[general]);
        assert_eq!(error(&answers[0]), DAMAGED);
        assert_eq!(opened.lock().unwrap().len(), 2, "it was handed to the engine");
        assert!(!note.exists());
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn the_persons_words_are_written_their_way_in_the_answer() {
        let general = made("general", MANY);
        let paths = home_with("spelled", &[general]);
        let words = ["Octet Connect", "Codex", "Octet"];
        let mut input = request(1, "general", None, &words, &[0; 7]);
        // Without words, what the engine wrote is the answer.
        input.extend(request(2, "general", None, &[], &[0; 7]));
        let (result, answers) = serve_these(&paths, input.clone(), &Opened::default(), &[general]);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(text(&answers[0]), "tell Octet Connect that Codex and octets differ");
        assert_eq!(text(&answers[1]), "tell octet connect that CODEX and octets differ");

        // The stand-in of the tests does the same.
        let mut output = Vec::new();
        serve_any(all_of(input), &mut output, Box::new(Echo), Duration::from_secs(30)).unwrap();
        let answers = answers_of(&output);
        assert_eq!(text(&answers[0]), "tell Octet Connect that Codex and octets differ");
        assert_eq!(text(&answers[1]), "tell octet connect that CODEX and octets differ");
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn a_recording_that_is_too_long_is_refused_and_the_helper_leaves() {
        let general = made("general", MANY);
        let paths = home_with("too-long", &[general]);
        let opened = Opened::default();
        let mut input = request(1, "general", None, &[], &[1]);
        input.extend_from_slice(
            format!("{{\"id\":2,\"model\":\"general\",\"samples\":{}}}\n", MOST_SAMPLES + 1).as_bytes(),
        );
        // Whatever follows is not read as a request.
        input.extend(request(3, "general", None, &[], &[1]));
        let (result, answers) = serve_these(&paths, input, &opened, &[general]);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[1].id, 2);
        assert!(error(&answers[1]).starts_with("That recording is too long for Octet"));
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn input_that_is_not_a_request_ends_the_helper_with_an_error() {
        let paths = home("broken");
        let (result, answers) = serve_these(&paths, b"hello there\n".to_vec(), &Opened::default(), &[]);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(answers.is_empty());

        // The sound ending early is the same.
        let mut input = request(1, "general", None, &[], &[1, 2, 3, 4]);
        input.truncate(input.len() - 3);
        let (result, answers) = serve_these(&paths, input, &Opened::default(), &[]);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(answers.is_empty());

        // No input at all is simply the end.
        let (result, answers) = serve_these(&paths, Vec::new(), &Opened::default(), &[]);
        assert!(result.is_ok() && answers.is_empty());
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn the_helper_leaves_when_nothing_is_asked_for_a_while() {
        let general = made("general", MANY);
        let paths = home_with("idle", &[general]);
        let opened = Opened::default();
        // The writing end stays open: only the waiting ends the helper.
        let (to, from) = pipe();
        to.send(request(1, "general", None, &[], &[1, 2])).unwrap();
        let mut output = Vec::new();
        let listed = |id: &str| (id == "general").then_some(general);
        let started = std::time::Instant::now();
        let result =
            serve_listed(&paths, from, &mut output, &opener(&opened), Duration::from_millis(300), &listed);
        assert!(result.is_ok(), "{result:?}");
        assert!(started.elapsed() >= Duration::from_millis(300));
        assert!(started.elapsed() < Duration::from_secs(20));
        assert_eq!(answers(&output).len(), 1, "the request before the quiet was answered");
        drop(to);
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn a_stand_in_engine_answers_without_any_model() {
        let mut input = request(1, "whatever", Some("sv"), &["Octet"], &[1, 2, 3]);
        input.extend(request(2, "parakeet-ultra", None, &[], &[]));
        let mut output = Vec::new();
        serve_any(all_of(input), &mut output, Box::new(Echo), Duration::from_secs(30)).unwrap();
        let answers = answers(&output);
        assert_eq!(text(&answers[0]), "3 samples, loudest 0.00, in sv, words [\"Octet\"]");
        assert_eq!(text(&answers[1]), "0 samples, loudest 0.00, in any language, words []");
    }

    #[test]
    fn an_answer_is_one_line_with_a_text_or_an_error() {
        let mut output = Vec::new();
        write_answer(&mut output, 7, Ok("Hej \"du\"\nrad två".into())).unwrap();
        write_answer(&mut output, 8, Err("a sentence".into())).unwrap();
        let written = String::from_utf8(output).unwrap();
        assert_eq!(
            written,
            "{\"id\":7,\"text\":\"Hej \\\"du\\\"\\nrad två\"}\n{\"id\":8,\"error\":\"a sentence\"}\n"
        );
    }
}
