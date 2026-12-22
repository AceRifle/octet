//! Dictation through a service on the internet: OpenAI, Grok (xAI) or
//! OpenRouter, for a person who chose one of them over this computer.
//!
//! A recording goes to the one service the person chose, with the API key
//! of one of their own API-key accounts, and the text comes back. The
//! rules:
//!
//! - **The recording travels as a WAV file made in memory.** Nothing is
//!   written to the disk.
//! - **A redirect is never followed**: a key and a recording must not
//!   travel on to another host.
//! - **The key, the sound and the text are never logged and never put into
//!   a sentence**, and neither is anything a service answered.
//! - The person's own words are written their way afterwards
//!   ([`crate::words::spell`]), whichever service wrote the text.
//!
//! The requests are the ones the services document (read 2026-11-17).

use std::hash::{BuildHasher, Hasher};
use std::io::Read;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use octet_core::model::{Account, AccountKind};
use serde_json::{json, Value};

use crate::words;

/// How long connecting to a service may take.
const CONNECT: Duration = Duration::from_secs(10);
/// How long sending a recording and getting its text may take, all in all.
const WHOLE: Duration = Duration::from_secs(120);
/// How long fetching the list of speech models may take, all in all.
const LISTING: Duration = Duration::from_secs(10);
/// More than this is not read of an answer (a megabyte of text is hours of speech).
const MOST_ANSWER: u64 = 8 * 1024 * 1024;

const CHOOSE_MODEL: &str = "Choose an OpenRouter speech model in Settings → Voice.";
const NO_LIST: &str = "OpenRouter's list of speech models could not be fetched. Try again.";

/// The samples of a recording in a second, and what a WAV file says of them.
const RATE: u32 = 16_000;

/// A service that turns a recording into text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    OpenAi,
    Xai,
    OpenRouter,
}

impl Provider {
    /// From what the page calls it: `openai`, `xai` or `openrouter`.
    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "openai" => Some(Self::OpenAi),
            "xai" => Some(Self::Xai),
            "openrouter" => Some(Self::OpenRouter),
            _ => None,
        }
    }

    /// What a person calls it.
    pub fn name(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Xai => "Grok",
            Self::OpenRouter => "OpenRouter",
        }
    }

    /// The provider of the API-key accounts whose key this service takes
    /// (`octet-backend/src/provider.rs`).
    pub fn account_provider(self) -> &'static str {
        match self {
            Self::OpenAi => "openai-api",
            Self::Xai => "xai-api",
            Self::OpenRouter => "openrouter",
        }
    }

    /// Where the service is, when nobody says otherwise.
    fn home(self) -> &'static str {
        match self {
            Self::OpenAi => "https://api.openai.com",
            Self::Xai => "https://api.x.ai",
            Self::OpenRouter => OPENROUTER,
        }
    }

    /// Where on the service a recording is sent.
    fn path(self) -> &'static str {
        match self {
            Self::OpenAi => "/v1/audio/transcriptions",
            Self::Xai => "/v1/stt",
            Self::OpenRouter => "/api/v1/audio/transcriptions",
        }
    }
}

impl std::str::FromStr for Provider {
    type Err = ();

    fn from_str(id: &str) -> Result<Self, ()> {
        Self::parse(id).ok_or(())
    }
}

const OPENROUTER: &str = "https://openrouter.ai";

/// One recording to be written down.
pub struct Ask<'a> {
    /// The API key of the person's account with the service.
    pub key: &'a str,
    /// OpenRouter only: the model the person chose.
    pub model: Option<&'a str>,
    /// `None`: let the service work it out.
    pub language: Option<&'a str>,
    /// The person's own words (names, terms), written their way.
    pub words: &'a [String],
    /// 16 kHz, one channel.
    pub samples: &'a [i16],
}

/// Have `provider` turn a recording into text.
///
/// `base`: `None` for the real service; tests hand in the address of a
/// stand-in. An empty recording is the caller's business: it is sent like
/// any other.
pub fn transcribe(provider: Provider, base: Option<&str>, ask: &Ask) -> Result<String, String> {
    let language = ask.language.map(str::trim).filter(|language| !language.is_empty());
    let (kind, body) = match provider {
        Provider::OpenAi => {
            let mut form = Form::new();
            form.text("model", "gpt-transcribe");
            if let Some(language) = language {
                form.text("languages[]", language);
            }
            for word in own_words(ask.words) {
                if !word.contains(['<', '>', '\r', '\n']) {
                    form.text("keywords[]", word);
                }
            }
            form.finish(&wav(ask.samples))
        }
        Provider::Xai => {
            let mut form = Form::new();
            form.text("model", "grok-voice-transcribe-2.0");
            if let Some(language) = language {
                form.text("language", language);
                form.text("format", "true");
            }
            for word in own_words(ask.words).filter(|word| word.chars().count() <= 50).take(100) {
                form.text("keyterm", word);
            }
            // The file goes last: the service ignores what comes after it.
            form.finish(&wav(ask.samples))
        }
        Provider::OpenRouter => {
            let Some(model) = ask.model.map(str::trim).filter(|model| !model.is_empty()) else {
                return Err(CHOOSE_MODEL.into());
            };
            // (The person's words are not sent to OpenRouter.)
            let mut body = json!({
                "model": model,
                "input_audio": { "data": base64(&wav(ask.samples)), "format": "wav" },
                "provider": { "zdr": true },
            });
            if let Some(language) = language {
                body["language"] = json!(language);
            }
            ("application/json".to_string(), body.to_string().into_bytes())
        }
    };

    let url = format!("{}{}", root(base, provider.home()), provider.path());
    let sent = agent(WHOLE)
        .post(&url)
        .set("Authorization", &format!("Bearer {}", ask.key))
        .set("Content-Type", &kind)
        .send_bytes(&body);
    drop(body);
    let unexpected =
        || format!("{} could not be reached or did not answer as expected. Try again.", provider.name());
    let response = match sent {
        // (A redirect arrives here as it is, not followed.)
        Ok(response) if response.status() == 200 => response,
        Ok(_) => return Err(unexpected()),
        Err(ureq::Error::Status(code, _)) => return Err(refused(provider, code).unwrap_or_else(unexpected)),
        Err(ureq::Error::Transport(_)) => return Err(unexpected()),
    };
    let text = answered(response).and_then(|answer| Some(answer.get("text")?.as_str()?.trim().to_string()));
    match text {
        Some(text) => Ok(words::spell(&text, ask.words)),
        None => Err(unexpected()),
    }
}

/// The sentence for an answer that says no in a way worth telling apart.
fn refused(provider: Provider, code: u16) -> Option<String> {
    let name = provider.name();
    match code {
        401..=403 => {
            Some(format!("{name} did not accept the API key. Check the account in Settings → Accounts."))
        }
        429 => Some(format!("{name} is busy, or the account has reached its limit. Try again in a moment.")),
        404 if provider == Provider::OpenRouter => Some(CHOOSE_MODEL.into()),
        413 => Some(format!("That recording is too large for {name}. Try a shorter one.")),
        _ => None,
    }
}

/// A speech model OpenRouter offers.
pub use octet_core::proto::CloudSpeechModel as CloudModel;

/// The sentence when the key of a chosen account is not in the key store.
pub const NO_KEY: &str = "Octet has no API key for that account. Add it again in Settings → Accounts.";

/// The service a window named (`openai`, `xai` or `openrouter`), or the
/// sentence for one Octet does not know.
pub fn service(provider: &str) -> Result<Provider, String> {
    Provider::parse(provider)
        .ok_or_else(|| format!("Octet does not know a speech service called \"{provider}\"."))
}

/// Whether `account` is one of the engine's accounts whose key `service`
/// takes: an API-key account of that service's own provider. (Never a
/// subscription: those sign in with the vendor's program, and Octet does not
/// touch their logins.) An account with an address of its own is refused
/// too: its key is meant for that address, and must not be handed to the
/// service's usual one.
///
/// This is asked **before** any key is read, on the machine that holds the
/// account; a key never leaves that machine.
pub fn usable(accounts: &[Account], account: &str, service: Provider) -> Result<(), String> {
    let found = accounts.iter().find(|known| {
        known.id == account
            && known.kind == AccountKind::ApiKey
            && known.provider == service.account_provider()
    });
    match found {
        Some(known) if known.base_url.as_deref().is_some_and(|address| !address.trim().is_empty()) => {
            Err(format!(
                "That account has an address of its own, so its key is not sent to {}. \
                 Choose another in Settings → Voice.",
                service.name()
            ))
        }
        Some(_) => Ok(()),
        None => Err(format!(
            "That account cannot be used for dictation with {}. Choose another in Settings → Voice.",
            service.name()
        )),
    }
}

/// Where the services on the internet are asked: `None` is the real ones.
///
/// For trying Octet without them, a build for development takes the address
/// of a stand-in from `OCTET_CLOUD_SPEECH_URL`. **A release build never reads
/// that variable**: this function is not compiled into one (the one below
/// is), so nothing in the environment can send a key or a recording anywhere
/// but to the service the person chose.
#[cfg(debug_assertions)]
pub fn stand_in() -> Option<String> {
    std::env::var("OCTET_CLOUD_SPEECH_URL").ok().filter(|base| !base.trim().is_empty())
}

#[cfg(not(debug_assertions))]
pub fn stand_in() -> Option<String> {
    None
}

/// OpenRouter's public list of speech models that keep nothing of what
/// they are sent. No key is needed, and none is sent.
///
/// `base`: `None` for the real service; tests hand in the address of a
/// stand-in.
pub fn models(base: Option<&str>) -> Result<Vec<CloudModel>, String> {
    let url = format!("{}/api/v1/models?output_modalities=transcription&zdr=true", root(base, OPENROUTER));
    let listed = || {
        let response = agent(LISTING).get(&url).call().ok().filter(|response| response.status() == 200)?;
        let answer = answered(response)?;
        let models = answer.get("data")?.as_array()?.iter().filter_map(|entry| {
            let id = entry.get("id")?.as_str()?;
            let name = entry.get("name").and_then(Value::as_str).map(str::trim).unwrap_or_default();
            model_id(id).then(|| CloudModel {
                id: id.to_string(),
                name: if name.is_empty() { id } else { name }.to_string(),
            })
        });
        Some(models.collect())
    };
    listed().ok_or_else(|| NO_LIST.to_string())
}

/// Whether this is the name of a model as OpenRouter writes them
/// (`maker/model`), and nothing else.
fn model_id(id: &str) -> bool {
    let part = |part: &str, more: &[u8]| {
        let bytes = part.as_bytes();
        bytes.first().is_some_and(u8::is_ascii_alphanumeric)
            && bytes.iter().all(|byte| byte.is_ascii_alphanumeric() || more.contains(byte))
    };
    id.len() <= 200
        && id.split_once('/').is_some_and(|(maker, model)| part(maker, b"._-") && part(model, b"._:-"))
}

/// The address requests go to: the stand-in's when there is one.
fn root<'a>(base: Option<&'a str>, home: &'a str) -> &'a str {
    base.unwrap_or(home).trim_end_matches('/')
}

/// What requests are made with: no redirect is followed, and nothing waits
/// for ever.
fn agent(whole: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new().redirects(0).timeout_connect(CONNECT).timeout(whole).build()
}

/// An answer, as the JSON it should be.
fn answered(response: ureq::Response) -> Option<Value> {
    let mut answer = Vec::new();
    response.into_reader().take(MOST_ANSWER).read_to_end(&mut answer).ok()?;
    serde_json::from_slice(&answer).ok()
}

/// The person's words, without the blanks around them and without empty ones.
fn own_words(words: &[String]) -> impl Iterator<Item = &str> {
    words.iter().map(|word| word.trim()).filter(|word| !word.is_empty())
}

/// The recording as a WAV file: 16-bit samples, 16 kHz, one channel.
fn wav(samples: &[i16]) -> Vec<u8> {
    let sound = (samples.len() * 2) as u32;
    let mut file = Vec::with_capacity(44 + samples.len() * 2);
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(36 + sound).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16u32.to_le_bytes()); // the length of what follows about the format
    file.extend_from_slice(&1u16.to_le_bytes()); // plain samples (PCM)
    file.extend_from_slice(&1u16.to_le_bytes()); // one channel
    file.extend_from_slice(&RATE.to_le_bytes());
    file.extend_from_slice(&(RATE * 2).to_le_bytes()); // bytes in a second
    file.extend_from_slice(&2u16.to_le_bytes()); // bytes in a sample
    file.extend_from_slice(&16u16.to_le_bytes()); // bits in a sample
    file.extend_from_slice(b"data");
    file.extend_from_slice(&sound.to_le_bytes());
    for sample in samples {
        file.extend_from_slice(&sample.to_le_bytes());
    }
    file
}

/// Bytes as base64 (the usual alphabet, padded).
fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut packed = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let bits = (u32::from(three[0]) << 16)
            | (u32::from(*three.get(1).unwrap_or(&0)) << 8)
            | u32::from(*three.get(2).unwrap_or(&0));
        for place in 0..4 {
            if place <= three.len() {
                packed.push(LETTERS[(bits >> (18 - 6 * place)) as usize & 63] as char);
            } else {
                packed.push('=');
            }
        }
    }
    packed
}

/// A form with a file, the way a web page would send it
/// (`multipart/form-data`), put together by hand.
struct Form {
    fields: Vec<(&'static str, String)>,
}

impl Form {
    fn new() -> Self {
        Self { fields: Vec::new() }
    }

    /// One field of plain text. Fields are sent in the order they were added.
    fn text(&mut self, name: &'static str, value: &str) {
        self.fields.push((name, value.to_string()));
    }

    /// The form with the recording as its last field: the content type to
    /// send it under, and its body.
    fn finish(self, file: &[u8]) -> (String, Vec<u8>) {
        // The line between the fields must not stand in any of them.
        let boundary = loop {
            let boundary = boundary();
            let inside =
                |content: &[u8]| content.windows(boundary.len()).any(|window| window == boundary.as_bytes());
            if !inside(file) && !self.fields.iter().any(|(_, value)| inside(value.as_bytes())) {
                break boundary;
            }
        };
        let mut body = Vec::with_capacity(file.len() + 1024);
        for (name, value) in &self.fields {
            body.extend_from_slice(
                format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
            );
            body.extend_from_slice(value.as_bytes());
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; \
                 filename=\"dictation.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(file);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        (format!("multipart/form-data; boundary={boundary}"), body)
    }
}

/// A line nobody can guess, to stand between the fields of a form.
fn boundary() -> String {
    // (The standard library's own randomness: each `RandomState` is keyed
    // differently, from what the system gave the program.)
    let random = || {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|since| since.as_nanos()).unwrap_or(0);
        hasher.write_u128(now);
        hasher.finish()
    };
    format!("octet-{:016x}{:016x}", random(), random())
}

#[cfg(test)]
mod tests {
    use std::io::{self, BufRead, BufReader, Write};
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    use super::*;

    /// A request, as the stand-in got it.
    #[derive(Clone, Debug)]
    struct Arrived {
        method: String,
        path: String,
        /// Names in small letters.
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl Arrived {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers.iter().find(|(found, _)| found == name).map(|(_, value)| value.as_str())
        }

        /// The fields of the form that was sent, in order: name, file
        /// name, content type, content.
        fn fields(&self) -> Vec<Field> {
            let kind = self.header("content-type").expect("a content type");
            let boundary = kind.strip_prefix("multipart/form-data; boundary=").expect(kind);
            let line = format!("--{boundary}");
            let mut rest = self.body.as_slice();
            let mut fields = Vec::new();
            rest = rest.strip_prefix(line.as_bytes()).expect("the form starts with its line");
            loop {
                if rest == b"--\r\n" {
                    return fields;
                }
                rest = rest.strip_prefix(b"\r\n").expect("a new line after the line between fields");
                let head_ends = find(rest, b"\r\n\r\n").expect("a field has a head");
                let head = String::from_utf8(rest[..head_ends].to_vec()).unwrap();
                rest = &rest[head_ends + 4..];
                let ends = find(rest, format!("\r\n{line}").as_bytes()).expect("a field ends with the line");
                let content = rest[..ends].to_vec();
                rest = &rest[ends + 2 + line.len()..];

                let mut lines = head.split("\r\n");
                let disposition =
                    lines.next().unwrap().strip_prefix("Content-Disposition: form-data; ").expect(&head);
                let quoted = |key: &str| {
                    disposition
                        .split("; ")
                        .find_map(|piece| piece.strip_prefix(key)?.strip_prefix("=\"")?.strip_suffix('"'))
                        .map(str::to_string)
                };
                fields.push(Field {
                    name: quoted("name").expect(&head),
                    file: quoted("filename"),
                    kind: lines
                        .next()
                        .map(|line| line.strip_prefix("Content-Type: ").expect(line).to_string()),
                    content,
                });
            }
        }

        /// The plain fields of the form, as text.
        fn texts(&self) -> Vec<(String, String)> {
            self.fields()
                .into_iter()
                .filter(|field| field.file.is_none())
                .map(|field| (field.name, String::from_utf8(field.content).unwrap()))
                .collect()
        }
    }

    struct Field {
        name: String,
        file: Option<String>,
        kind: Option<String>,
        content: Vec<u8>,
    }

    fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
        hay.windows(needle.len()).position(|window| window == needle)
    }

    /// What the stand-in answers to every request.
    #[derive(Clone)]
    struct Says {
        status: &'static str,
        /// Further header lines, each ending in `\r\n`.
        headers: String,
        body: String,
    }

    fn says(status: &'static str, body: &str) -> Says {
        Says { status, headers: String::new(), body: body.to_string() }
    }

    fn text(text: &str) -> Says {
        says("200 OK", &json!({ "text": text }).to_string())
    }

    /// A service on this computer only. Returns its address and what
    /// arrived there.
    fn stand_in(says: Says) -> (String, Arc<Mutex<Vec<Arrived>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let arrived = Arc::new(Mutex::new(Vec::new()));
        let record = arrived.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                // A client that hangs up half-way is nothing to stop for.
                let _ = answer(stream, &says, &record);
            }
        });
        (base, arrived)
    }

    fn answer(stream: TcpStream, says: &Says, record: &Mutex<Vec<Arrived>>) -> io::Result<()> {
        // Read through the stream itself, never a `try_clone` of it: on
        // Windows that copy is a handle every program started meanwhile
        // inherits, and the end of such a program resets the connection.
        let mut reader = BufReader::new(&stream);
        let mut first = String::new();
        reader.read_line(&mut first)?;
        let mut pieces = first.split_whitespace();
        let (method, path) = (pieces.next().unwrap_or_default(), pieces.next().unwrap_or_default());
        let mut headers = Vec::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
            }
        }
        let length = headers
            .iter()
            .find(|(name, _)| name == "content-length")
            .and_then(|(_, value)| value.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body)?;
        record.lock().unwrap().push(Arrived { method: method.into(), path: path.into(), headers, body });
        (&stream).write_all(
            format!(
                "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n{}\r\n{}",
                says.status,
                says.body.len(),
                says.headers,
                says.body
            )
            .as_bytes(),
        )?;
        finish(&stream)
    }

    /// The end of an answer: all of it sent, the sending side shut, and the
    /// client's own close waited for (10 s at most), so that nothing it has
    /// not read yet is thrown away with the connection.
    fn finish(stream: &TcpStream) -> io::Result<()> {
        let mut stream = stream;
        stream.flush()?;
        stream.shutdown(Shutdown::Write)?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let mut rest = [0u8; 1024];
        while matches!(stream.read(&mut rest), Ok(read) if read > 0) {}
        Ok(())
    }

    const KEY: &str = "sk-made-up-for-the-test";
    const SAMPLES: [i16; 5] = [1, -1, i16::MIN, i16::MAX, 0x1234];
    const ALL: [Provider; 3] = [Provider::OpenAi, Provider::Xai, Provider::OpenRouter];

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    /// Send `SAMPLES` to a stand-in that answers `says`; what came back,
    /// and the requests that arrived.
    fn sent(
        provider: Provider,
        says: Says,
        language: Option<&str>,
        words: &[&str],
    ) -> (Result<String, String>, Vec<Arrived>) {
        let (base, arrived) = stand_in(says);
        let words = strings(words);
        let ask = Ask { key: KEY, model: Some("maker/speech-1"), language, words: &words, samples: &SAMPLES };
        let result = transcribe(provider, Some(&base), &ask);
        let arrived = arrived.lock().unwrap().clone();
        (result, arrived)
    }

    /// The one request that arrived.
    fn only(arrived: Vec<Arrived>) -> Arrived {
        assert_eq!(arrived.len(), 1, "one request");
        arrived.into_iter().next().unwrap()
    }

    /// That this is `SAMPLES` as a WAV file.
    fn assert_wav(file: &[u8]) {
        let u16_at = |at: usize| u16::from_le_bytes([file[at], file[at + 1]]);
        let u32_at = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        assert_eq!(file.len(), 44 + 10);
        assert_eq!(&file[0..4], b"RIFF");
        assert_eq!(u32_at(4), 36 + 10, "the length of the rest of the file");
        assert_eq!(&file[8..16], b"WAVEfmt ");
        assert_eq!(u32_at(16), 16);
        assert_eq!(u16_at(20), 1, "plain samples");
        assert_eq!(u16_at(22), 1, "one channel");
        assert_eq!(u32_at(24), 16_000);
        assert_eq!(u32_at(28), 32_000, "bytes in a second");
        assert_eq!(u16_at(32), 2, "bytes in a sample");
        assert_eq!(u16_at(34), 16, "bits in a sample");
        assert_eq!(&file[36..40], b"data");
        assert_eq!(u32_at(40), 10);
        // Low byte first; signed.
        assert_eq!(&file[44..], [0x01, 0x00, 0xFF, 0xFF, 0x00, 0x80, 0xFF, 0x7F, 0x34, 0x12]);
    }

    fn unpacked(packed: &str) -> Vec<u8> {
        let value = |letter: u8| match letter {
            b'A'..=b'Z' => letter - b'A',
            b'a'..=b'z' => letter - b'a' + 26,
            b'0'..=b'9' => letter - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            other => panic!("not base64: {other}"),
        };
        let mut bytes = Vec::new();
        for four in packed.as_bytes().chunks(4) {
            assert_eq!(four.len(), 4, "base64 comes in fours");
            let letters: Vec<u8> = four.iter().copied().filter(|letter| *letter != b'=').collect();
            let bits = letters.iter().fold(0u32, |bits, letter| (bits << 6) | u32::from(value(*letter)))
                << (6 * (4 - letters.len()));
            bytes.extend_from_slice(&bits.to_be_bytes()[1..letters.len()]);
        }
        bytes
    }

    #[test]
    fn the_services_are_known_by_their_names() {
        assert_eq!(Provider::parse("openai"), Some(Provider::OpenAi));
        assert_eq!(Provider::parse("xai"), Some(Provider::Xai));
        assert_eq!("openrouter".parse(), Ok(Provider::OpenRouter));
        for unknown in ["", "OpenAI", "grok", "openai-api", " openai"] {
            assert_eq!(Provider::parse(unknown), None, "{unknown}");
        }
        let said: Vec<_> =
            ALL.iter().map(|provider| (provider.name(), provider.account_provider())).collect();
        assert_eq!(said, [("OpenAI", "openai-api"), ("Grok", "xai-api"), ("OpenRouter", "openrouter")]);
        // Without a stand-in, the real services (never asked by a test).
        assert_eq!(root(None, Provider::OpenAi.home()), "https://api.openai.com");
        assert_eq!(root(None, Provider::Xai.home()), "https://api.x.ai");
        assert_eq!(root(None, Provider::OpenRouter.home()), "https://openrouter.ai");
        assert_eq!(root(Some("http://127.0.0.1:9/"), "https://openrouter.ai"), "http://127.0.0.1:9");
    }

    #[test]
    fn openai_gets_a_form_with_the_recording() {
        let words = ["Octet", "  Codex ", "a<b", "x>y", "two\nlines", "back\rwards", "", "Octet Connect"];
        let (result, arrived) = sent(Provider::OpenAi, text("  ask octet connect \n"), Some("sv"), &words);
        // Trimmed, and written the person's way.
        assert_eq!(result.unwrap(), "ask Octet Connect");
        let request = only(arrived);
        assert_eq!((request.method.as_str(), request.path.as_str()), ("POST", "/v1/audio/transcriptions"));
        assert_eq!(request.header("authorization"), Some("Bearer sk-made-up-for-the-test"));
        let expected = [
            ("model", "gpt-transcribe"),
            ("languages[]", "sv"),
            ("keywords[]", "Octet"),
            ("keywords[]", "Codex"),
            ("keywords[]", "Octet Connect"),
        ];
        let texts = request.texts();
        let texts: Vec<_> = texts.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
        assert_eq!(texts, expected);
        let fields = request.fields();
        let file = fields.last().unwrap();
        assert_eq!(fields.len(), expected.len() + 1);
        assert_eq!((file.name.as_str(), file.file.as_deref()), ("file", Some("dictation.wav")));
        assert_eq!(file.kind.as_deref(), Some("audio/wav"));
        assert_wav(&file.content);
        assert!(fields[..expected.len()].iter().all(|field| field.kind.is_none()), "plain text");

        // No language, no words: neither is sent.
        for language in [None, Some(""), Some("  ")] {
            let (result, arrived) = sent(Provider::OpenAi, text("hello"), language, &[]);
            assert_eq!(result.unwrap(), "hello");
            let request = only(arrived);
            assert_eq!(request.texts(), [("model".to_string(), "gpt-transcribe".to_string())]);
            assert_eq!(request.fields().len(), 2);
        }
    }

    #[test]
    fn grok_gets_a_form_with_the_recording_last() {
        let long = "x".repeat(51);
        let fifty = "å".repeat(50);
        let words = ["Octet", long.as_str(), fifty.as_str(), " ", "a<b"];
        let (result, arrived) = sent(Provider::Xai, text("\tOCTET says a<B\n"), Some("en"), &words);
        assert_eq!(result.unwrap(), "Octet says a<b");
        let request = only(arrived);
        assert_eq!((request.method.as_str(), request.path.as_str()), ("POST", "/v1/stt"));
        assert_eq!(request.header("authorization"), Some("Bearer sk-made-up-for-the-test"));
        let expected = [
            ("model", "grok-voice-transcribe-2.0"),
            ("language", "en"),
            ("format", "true"),
            ("keyterm", "Octet"),
            ("keyterm", fifty.as_str()),
            ("keyterm", "a<b"),
        ];
        let texts = request.texts();
        let texts: Vec<_> = texts.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
        assert_eq!(texts, expected);
        let fields = request.fields();
        assert_eq!(fields.len(), expected.len() + 1);
        let file = fields.last().unwrap();
        assert_eq!((file.name.as_str(), file.file.as_deref()), ("file", Some("dictation.wav")), "file last");
        assert_eq!(file.kind.as_deref(), Some("audio/wav"));
        assert_wav(&file.content);

        // No language: neither it nor `format`. At most a hundred words.
        let many: Vec<String> = (0..130).map(|number| format!("word{number}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let (result, arrived) = sent(Provider::Xai, text("hello"), None, &many);
        assert_eq!(result.unwrap(), "hello");
        let request = only(arrived);
        let texts = request.texts();
        assert_eq!(texts[0], ("model".to_string(), "grok-voice-transcribe-2.0".to_string()));
        assert_eq!(texts.len(), 101);
        assert!(texts[1..].iter().all(|(name, _)| name == "keyterm"));
        assert_eq!((texts[1].1.as_str(), texts[100].1.as_str()), ("word0", "word99"));
        assert_eq!(request.fields().last().unwrap().name, "file");
    }

    #[test]
    fn openrouter_gets_the_recording_as_json_and_not_the_words() {
        let (result, arrived) = sent(Provider::OpenRouter, text(" octet is here "), Some("sv"), &["Octet"]);
        // The words are not sent, and the spelling is still put right.
        assert_eq!(result.unwrap(), "Octet is here");
        let request = only(arrived);
        assert_eq!(
            (request.method.as_str(), request.path.as_str()),
            ("POST", "/api/v1/audio/transcriptions")
        );
        assert_eq!(request.header("authorization"), Some("Bearer sk-made-up-for-the-test"));
        assert_eq!(request.header("content-type"), Some("application/json"));
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["model"], "maker/speech-1");
        assert_eq!(body["input_audio"]["format"], "wav");
        assert_eq!(body["provider"], json!({ "zdr": true }));
        assert_eq!(body["language"], "sv");
        assert_wav(&unpacked(body["input_audio"]["data"].as_str().unwrap()));
        assert_eq!(body.as_object().unwrap().len(), 4);
        assert!(!String::from_utf8_lossy(&request.body).contains("Octet"), "the words stay here");

        let (result, arrived) = sent(Provider::OpenRouter, text("hello"), None, &[]);
        assert_eq!(result.unwrap(), "hello");
        let body: Value = serde_json::from_slice(&only(arrived).body).unwrap();
        assert_eq!(body.as_object().unwrap().len(), 3, "no language");
    }

    #[test]
    fn openrouter_without_a_model_is_not_asked() {
        for model in [None, Some(""), Some("  ")] {
            let (base, arrived) = stand_in(text("never"));
            let ask = Ask { key: KEY, model, language: None, words: &[], samples: &SAMPLES };
            assert_eq!(transcribe(Provider::OpenRouter, Some(&base), &ask).unwrap_err(), CHOOSE_MODEL);
            assert!(arrived.lock().unwrap().is_empty(), "nothing was sent");
        }
        // The others need none.
        for provider in [Provider::OpenAi, Provider::Xai] {
            let (base, _) = stand_in(text("fine"));
            let ask = Ask { key: KEY, model: None, language: None, words: &[], samples: &SAMPLES };
            assert_eq!(transcribe(provider, Some(&base), &ask).unwrap(), "fine");
        }
    }

    #[test]
    fn a_service_that_says_no_is_told_in_a_sentence() {
        // (The body of an answer never gets into a sentence.)
        let secret = r#"{"error":"the key sk-made-up-for-the-test is wrong","text":"leaked"}"#;
        for provider in ALL {
            let name = provider.name();
            let key = format!("{name} did not accept the API key. Check the account in Settings → Accounts.");
            let busy =
                format!("{name} is busy, or the account has reached its limit. Try again in a moment.");
            let large = format!("That recording is too large for {name}. Try a shorter one.");
            let unexpected = format!("{name} could not be reached or did not answer as expected. Try again.");
            let missing = if provider == Provider::OpenRouter { CHOOSE_MODEL } else { unexpected.as_str() };
            let rows = [
                ("401 Unauthorized", key.as_str()),
                ("402 Payment Required", key.as_str()),
                ("403 Forbidden", key.as_str()),
                ("429 Too Many Requests", busy.as_str()),
                ("404 Not Found", missing),
                ("413 Payload Too Large", large.as_str()),
                ("400 Bad Request", unexpected.as_str()),
                ("500 Internal Server Error", unexpected.as_str()),
                ("503 Service Unavailable", unexpected.as_str()),
                // Fine, but not the answer that is expected.
                ("201 Created", unexpected.as_str()),
                ("204 No Content", unexpected.as_str()),
            ];
            for (status, sentence) in rows {
                let (result, arrived) = sent(provider, says(status, secret), None, &[]);
                assert_eq!(result.unwrap_err(), sentence, "{name} {status}");
                assert_eq!(arrived.len(), 1, "{name} {status}: asked once, not again");
            }
            // An answer that is not the expected JSON.
            for body in ["", "not json", "[]", "{}", r#"{"text":5}"#, r#"{"text":null}"#, r#"{"words":"x"}"#]
            {
                let (result, _) = sent(provider, says("200 OK", body), None, &[]);
                assert_eq!(result.unwrap_err(), unexpected, "{name} {body}");
            }
            // Nobody there at port 1:
            // the system never hands it out, and nothing listens
            // there. (A port bound and let go again may be another test's
            // by the time it is asked.)
            let gone = "http://127.0.0.1:1".to_string();
            let ask = Ask { key: KEY, model: Some("maker/m"), language: None, words: &[], samples: &SAMPLES };
            assert_eq!(transcribe(provider, Some(&gone), &ask).unwrap_err(), unexpected, "{name}");
            // An address that is none.
            assert_eq!(transcribe(provider, Some("not an address"), &ask).unwrap_err(), unexpected, "{name}");
        }
    }

    #[test]
    fn no_sentence_carries_the_key_the_text_or_the_answer() {
        for provider in ALL {
            for status in ["401 Unauthorized", "404 Not Found", "500 Internal Server Error", "200 OK"] {
                let body = format!(r#"{{"error":"{KEY} refused","oops":"heard words"}}"#);
                let (result, _) = sent(provider, says(status, &body), Some("sv"), &["Octet"]);
                let sentence = result.unwrap_err();
                for hidden in [KEY, "refused", "heard words", "Octet", "127.0.0.1"] {
                    assert!(!sentence.contains(hidden), "{sentence}");
                }
            }
        }
    }

    #[test]
    fn a_redirect_is_not_followed() {
        for provider in ALL {
            for status in
                ["301 Moved Permanently", "302 Found", "307 Temporary Redirect", "308 Permanent Redirect"]
            {
                let (elsewhere, received) = stand_in(text("from elsewhere"));
                let to = format!("Location: {elsewhere}{}\r\n", provider.path());
                let (base, arrived) = stand_in(Says { status, headers: to, body: String::new() });
                let ask =
                    Ask { key: KEY, model: Some("maker/m"), language: None, words: &[], samples: &SAMPLES };
                assert_eq!(
                    transcribe(provider, Some(&base), &ask).unwrap_err(),
                    format!(
                        "{} could not be reached or did not answer as expected. Try again.",
                        provider.name()
                    ),
                    "{status}"
                );
                assert_eq!(arrived.lock().unwrap().len(), 1, "{status}");
                assert!(received.lock().unwrap().is_empty(), "{status}: nothing travels on");
            }
        }
        // The list of models neither.
        let (elsewhere, received) = stand_in(says("200 OK", r#"{"data":[{"id":"a/b","name":"B"}]}"#));
        let to = format!("Location: {elsewhere}/api/v1/models\r\n");
        let (base, arrived) =
            stand_in(Says { status: "307 Temporary Redirect", headers: to, body: String::new() });
        assert_eq!(models(Some(&base)).unwrap_err(), NO_LIST);
        assert_eq!(arrived.lock().unwrap().len(), 1);
        assert!(received.lock().unwrap().is_empty());
    }

    #[test]
    fn the_list_of_models_is_fetched_without_a_key_and_sifted() {
        let long = format!("maker/{}", "m".repeat(194));
        let too_long = format!("maker/{}", "m".repeat(195));
        let list = json!({ "data": [
            { "id": "openai/whisper-1", "name": "Whisper" },
            { "id": "maker/no-name" },
            { "id": "maker/blank:free", "name": "   " },
            { "id": "Maker_x.y-z/m.1_2:3-4", "name": "  Odd but fine \n", "more": 5 },
            { "id": long, "name": "Long" },
            { "id": too_long, "name": "Too long" },
            { "id": "no-slash", "name": "x" },
            { "id": "a/b/c", "name": "x" },
            { "id": "/model", "name": "x" },
            { "id": "maker/", "name": "x" },
            { "id": "-maker/model", "name": "x" },
            { "id": "maker/.model", "name": "x" },
            { "id": "ma:ker/model", "name": "x" },
            { "id": "maker/mo del", "name": "x" },
            { "id": "maker/modél", "name": "x" },
            { "id": "maker/<script>", "name": "x" },
            { "id": 5, "name": "x" },
            { "name": "no id" },
            "not an entry",
        ] });
        let (base, arrived) = stand_in(says("200 OK", &list.to_string()));
        let found = models(Some(&format!("{base}/"))).unwrap();
        let found: Vec<(&str, &str)> =
            found.iter().map(|model| (model.id.as_str(), model.name.as_str())).collect();
        assert_eq!(
            found,
            [
                ("openai/whisper-1", "Whisper"),
                ("maker/no-name", "maker/no-name"),
                ("maker/blank:free", "maker/blank:free"),
                ("Maker_x.y-z/m.1_2:3-4", "Odd but fine"),
                (long.as_str(), "Long"),
            ]
        );
        let request = only(arrived.lock().unwrap().clone());
        assert_eq!(request.method, "GET");
        assert_eq!(request.path, "/api/v1/models?output_modalities=transcription&zdr=true");
        assert_eq!(request.header("authorization"), None, "no key");
        // As the page gets one.
        let written = serde_json::to_value(CloudModel { id: "a/b".into(), name: "B".into() }).unwrap();
        assert_eq!(written, json!({ "id": "a/b", "name": "B" }));

        // An empty list is a list.
        let (base, _) = stand_in(says("200 OK", r#"{"data":[]}"#));
        assert_eq!(models(Some(&base)).unwrap(), []);
    }

    #[test]
    fn a_list_that_cannot_be_fetched_is_told_in_one_sentence() {
        let answers = [
            says("404 Not Found", ""),
            says("401 Unauthorized", ""),
            says("429 Too Many Requests", ""),
            says("500 Internal Server Error", ""),
            says("204 No Content", ""),
            says("200 OK", ""),
            says("200 OK", "not json"),
            says("200 OK", "[]"),
            says("200 OK", "{}"),
            says("200 OK", r#"{"data":{"id":"a/b"}}"#),
        ];
        for answer in answers {
            let (status, body) = (answer.status, answer.body.clone());
            let (base, _) = stand_in(answer);
            assert_eq!(models(Some(&base)).unwrap_err(), NO_LIST, "{status} {body}");
        }
        // Nobody there at port 1:
        // the system never hands it out, and nothing listens
        // there. (A port bound and let go again may be another test's
        // by the time it is asked.)
        let gone = "http://127.0.0.1:1".to_string();
        assert_eq!(models(Some(&gone)).unwrap_err(), NO_LIST);
    }

    #[test]
    fn a_recording_becomes_a_wav_file_and_base64() {
        assert_wav(&wav(&SAMPLES));
        // An empty recording is a file with nothing after its head.
        let empty = wav(&[]);
        assert_eq!(empty.len(), 44);
        assert_eq!(&empty[4..8], 36u32.to_le_bytes());
        assert_eq!(&empty[40..44], 0u32.to_le_bytes());

        let cases = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("foobar", "Zm9vYmFy"),
        ];
        for (plain, packed) in cases {
            assert_eq!(base64(plain.as_bytes()), packed);
            assert_eq!(unpacked(packed), plain.as_bytes());
        }
        assert_eq!(base64(&[0xFB, 0xFF, 0xBF]), "+/+/");
        let every: Vec<u8> = (0..=255).collect();
        assert_eq!(unpacked(&base64(&every)), every);
    }

    #[test]
    fn the_line_between_fields_is_new_every_time() {
        let (first, second) = (boundary(), boundary());
        assert_ne!(first, second);
        for boundary in [&first, &second] {
            assert_eq!(boundary.len(), 6 + 32);
            assert!(boundary.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'));
        }
        // The content type names the line the body is cut with.
        let mut form = Form::new();
        form.text("a", "1");
        let (kind, body) = form.finish(b"sound");
        let line = kind.strip_prefix("multipart/form-data; boundary=").unwrap();
        let body = String::from_utf8(body).unwrap();
        assert_eq!(
            body,
            format!(
                "--{line}\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\n1\r\n\
                 --{line}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"dictation.wav\"\r\n\
                 Content-Type: audio/wav\r\n\r\nsound\r\n--{line}--\r\n"
            )
        );
    }

    fn account(id: &str, provider: &str, kind: AccountKind) -> Account {
        Account {
            id: id.into(),
            provider: provider.into(),
            kind,
            label: id.into(),
            profile_dir: None,
            identity: None,
            usage: Vec::new(),
            exhausted_until: None,
            paused: false,
            base_url: None,
            created_at: chrono::Utc::now(),
            limit_resets_at: None,
            sharing: None,
            usage_checked_at: None,
            usage_check: false,
            plan: None,
            spend: None,
            signed_out: false,
            usage_check_failed: false,
        }
    }

    #[test]
    fn only_an_api_key_account_of_the_service_is_used_for_dictation() {
        let accounts = [
            account("openai-key", "openai-api", AccountKind::ApiKey),
            account("xai-key", "xai-api", AccountKind::ApiKey),
            account("router-key", "openrouter", AccountKind::ApiKey),
            account("codex-login", "codex", AccountKind::Subscription),
            // (Not something Octet makes; a subscription is never used all the same.)
            account("odd-login", "openai-api", AccountKind::Subscription),
            account("claude-key", "anthropic-api", AccountKind::ApiKey),
        ];
        let services = [
            (Provider::OpenAi, "openai-key"),
            (Provider::Xai, "xai-key"),
            (Provider::OpenRouter, "router-key"),
        ];
        for (service, own) in services {
            let refusal = format!(
                "That account cannot be used for dictation with {}. Choose another in Settings → Voice.",
                service.name()
            );
            for known in &accounts {
                let asked = usable(&accounts, &known.id, service);
                if known.id == own {
                    assert_eq!(asked, Ok(()), "{own}");
                } else {
                    assert_eq!(asked, Err(refusal.clone()), "{} for {own}", known.id);
                }
            }
            // An account the engine does not know, whatever it is called.
            for unknown in ["", "nobody", "OPENAI-KEY", "openai-key "] {
                assert_eq!(usable(&accounts, unknown, service), Err(refusal.clone()), "{unknown}");
            }
            assert_eq!(usable(&[], own, service), Err(refusal.clone()));

            // An account with an address of its own: its key stays away from
            // the service. A blank address is none.
            let with = |id: &str, address: &str| Account {
                base_url: Some(address.to_string()),
                ..account(id, service.account_provider(), AccountKind::ApiKey)
            };
            let more = [
                with("proxy", "https://proxy.example/v1"),
                with("blank", "   "),
                with("empty", ""),
                // Of another service, with an address: the usual sentence.
                Account {
                    base_url: Some("https://proxy.example/v1".into()),
                    ..account("other", "anthropic-api", AccountKind::ApiKey)
                },
                Account {
                    base_url: Some("https://proxy.example/v1".into()),
                    ..account("login", service.account_provider(), AccountKind::Subscription)
                },
            ];
            assert_eq!(
                usable(&more, "proxy", service),
                Err(format!(
                    "That account has an address of its own, so its key is not sent to {}. \
                     Choose another in Settings → Voice.",
                    service.name()
                ))
            );
            assert_eq!(usable(&more, "blank", service), Ok(()));
            assert_eq!(usable(&more, "empty", service), Ok(()));
            assert_eq!(usable(&more, "other", service), Err(refusal.clone()));
            assert_eq!(usable(&more, "login", service), Err(refusal));
        }
    }

    #[test]
    fn a_speech_service_is_known_by_its_name_or_refused_in_a_sentence() {
        assert_eq!(service("openai"), Ok(Provider::OpenAi));
        assert_eq!(service("xai"), Ok(Provider::Xai));
        assert_eq!(service("openrouter"), Ok(Provider::OpenRouter));
        assert_eq!(service("azure").unwrap_err(), "Octet does not know a speech service called \"azure\".");
        assert_eq!(service("").unwrap_err(), "Octet does not know a speech service called \"\".");
    }
}
