//! transcribe.cpp, through the crate `transcribe-cpp`.

use std::path::Path;
use std::sync::OnceLock;

use transcribe_cpp::{Error, Feature, Model, RunOptions, Session, SessionOptions};

use super::{tidy, written, Ask, Engine, Refused, FAILED};

const UNREADABLE: &str = "Octet could not read the speech model. Download it again in Settings → Voice.";
const NO_MEMORY: &str = "This computer does not have enough free memory for that speech model. \
                         Choose a smaller one in Settings → Voice.";
const NOT_STARTED: &str = "The speech engine could not be started on this computer. \
                           Choose a cloud service in Settings → Voice.";
/// (Octet is built for processors with AVX2; see `.cargo/config.toml`.)
#[cfg(target_arch = "x86_64")]
const TOO_OLD: &str = "This computer's processor is too old for dictation on this computer. \
                       Choose a cloud service in Settings → Voice.";

/// A loaded model. The session is kept for the engine's life (it holds the
/// model with it), so a second recording does not load anything again.
struct Transcribe {
    session: Session,
    /// The language codes the model says it takes; empty: it did not say.
    languages: Vec<String>,
    /// Whether the model takes the person's own words.
    vocabulary: bool,
}

pub(super) fn open(file: &Path) -> Result<Box<dyn Engine>, String> {
    // The engine is built for processors with these; on an older one it
    // would stop the helper in the middle of a recording.
    #[cfg(target_arch = "x86_64")]
    if !(std::arch::is_x86_feature_detected!("avx2")
        && std::arch::is_x86_feature_detected!("fma")
        && std::arch::is_x86_feature_detected!("f16c")
        && std::arch::is_x86_feature_detected!("bmi2"))
    {
        return Err(TOO_OLD.into());
    }
    // Once for the helper's life. transcribe.cpp writes about its work to
    // the terminal; the first line keeps it quiet, so that nothing but
    // answers leaves the helper.
    static STARTED: OnceLock<bool> = OnceLock::new();
    let started = *STARTED.get_or_init(|| {
        transcribe_cpp::disable_logging();
        transcribe_cpp::init_backends_default().is_ok()
    });
    if !started {
        return Err(NOT_STARTED.into());
    }

    let unusable = |err: Error| match err {
        Error::OutOfMemory(_) => NO_MEMORY.to_string(),
        _ => UNREADABLE.to_string(),
    };
    let model = Model::load(file).map_err(unusable)?;
    // Half of the processor's threads: the other half are the same cores.
    let all = std::thread::available_parallelism().map_or(2, |n| n.get());
    let n_threads = (all / 2).clamp(1, 8) as i32;
    let session =
        model.session_with(&SessionOptions { n_threads, ..Default::default() }).map_err(unusable)?;
    let languages = model.capabilities().map(|can| can.languages).unwrap_or_default();
    Ok(Box::new(Transcribe { session, languages, vocabulary: model.supports(Feature::Vocabulary) }))
}

impl Transcribe {
    /// Whether the model takes this language. (Checked here, so that a code
    /// it does not know is answered in a sentence instead of by the engine.)
    fn knows(&self, code: &str) -> bool {
        !code.contains('\0')
            && (self.languages.is_empty()
                || self.languages.iter().any(|language| language.eq_ignore_ascii_case(code)))
    }
}

impl Engine for Transcribe {
    fn transcribe(&mut self, samples: &[f32], ask: &Ask) -> Result<String, String> {
        let unknown = |code: &str| {
            format!(
                "The speech engine does not know the language \"{code}\". \
                 Choose another one in Settings → Voice."
            )
        };
        let language = match ask.language.as_deref() {
            Some(code) if !self.knows(code) => return Err(unknown(code)),
            code => code.map(str::to_string),
        };
        let vocabulary: Vec<String> = if self.vocabulary {
            ask.words
                .iter()
                .map(|word| word.replace('\0', " ").trim().to_string())
                .filter(|word| !word.is_empty())
                .collect()
        } else {
            Vec::new()
        };
        let options = RunOptions { language, vocabulary, ..Default::default() };

        let session = &mut self.session;
        written(samples, &mut |piece| match session.run(piece, &options) {
            Ok(transcript) => Ok(tidy([transcript.text.as_str()])),
            Err(Error::InputTooLong(_) | Error::OutputTruncated { .. } | Error::OutputRepetition { .. }) => {
                Err(Refused::TooMuch)
            }
            Err(Error::Unsupported(_)) => Err(Refused::Failed(match options.language.as_deref() {
                Some(code) => unknown(code),
                None => FAILED.into(),
            })),
            Err(_) => Err(Refused::Failed(FAILED.into())),
        })
    }
}
