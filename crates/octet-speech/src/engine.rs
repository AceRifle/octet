//! The speech engine, behind one small interface.
//!
//! Whatever turns sound into text is reached only through [`Engine`], so
//! another one can be added later without the rest noticing. The one there
//! is today (transcribe.cpp) is compiled in with the feature `engine`.

use std::borrow::Cow;
use std::ops::Range;
use std::path::Path;

#[cfg(feature = "engine")]
mod transcribe;

/// What is asked of the engine besides the sound.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ask {
    /// A short language code ("en", "sv", …); `None` = work it out from the sound.
    pub language: Option<String>,
    /// Names and terms the writer should know ("Octet", "Codex", project
    /// names). Handed to models that take such words; the others ignore them.
    pub words: Vec<String>,
}

pub trait Engine: Send {
    /// 16 kHz, one channel. Returns what was said; empty when nothing was.
    fn transcribe(&mut self, samples: &[f32], ask: &Ask) -> Result<String, String>;
}

/// Whether `open` can ever succeed in this build.
pub const BUILT_IN: bool = cfg!(feature = "engine");

/// Load a model file. Without the `engine` feature this is always
/// `Err("This build of Octet has no speech engine built in.")`.
pub fn open(file: &Path) -> Result<Box<dyn Engine>, String> {
    #[cfg(feature = "engine")]
    {
        transcribe::open(file)
    }
    #[cfg(not(feature = "engine"))]
    {
        let _ = file;
        Err("This build of Octet has no speech engine built in.".into())
    }
}

/// How many samples a second the engine is given.
pub const RATE: usize = 16_000;

/// The engine needs at least a second of sound: shorter input gets silence
/// after it, up to 1.1 seconds.
pub fn padded(samples: &[f32]) -> Cow<'_, [f32]> {
    const LEAST: usize = RATE + RATE / 10;
    if samples.len() >= LEAST {
        return Cow::Borrowed(samples);
    }
    let mut longer = samples.to_vec();
    longer.resize(LEAST, 0.0);
    Cow::Owned(longer)
}

/// The longest piece of a recording the engine is given at once (30 s).
const LONGEST: usize = 30 * RATE;
/// A long recording is not cut before this much of a piece has gone by (20 s).
const SHORTEST: usize = 20 * RATE;
/// A pause is looked for in windows this long (0.2 s), this far apart (0.05 s).
const WINDOW: usize = RATE / 5;
const STEP: usize = RATE / 20;
/// A piece the engine cannot take is cut in half while it is longer than this (2 s).
const SMALLEST: usize = 2 * RATE;

/// What is answered when the engine could not write a recording.
pub const FAILED: &str = "The speech engine failed on this recording. Try again.";

/// Where a recording is cut, so that no piece is longer than the engine
/// takes well. Up to 30 seconds it is one piece. A longer one is cut at
/// pauses: each piece ends in the middle of the quietest 0.2 seconds lying
/// between 20 and 30 seconds after its start (the first of them, where
/// several are as quiet), and the last piece is what is left. The pieces
/// cover the recording exactly, in order, without overlap.
pub fn pieces(samples: &[f32]) -> Vec<Range<usize>> {
    let mut pieces = Vec::new();
    let mut start = 0;
    while samples.len() - start > LONGEST {
        let mut quietest = (f64::INFINITY, start + SHORTEST);
        let mut at = start + SHORTEST;
        while at + WINDOW <= start + LONGEST {
            let loudness: f64 =
                samples[at..at + WINDOW].iter().map(|sample| f64::from(*sample) * f64::from(*sample)).sum();
            if loudness < quietest.0 {
                quietest = (loudness, at);
            }
            at += STEP;
        }
        let cut = quietest.1 + WINDOW / 2;
        pieces.push(start..cut);
        start = cut;
    }
    pieces.push(start..samples.len());
    pieces
}

/// Why an engine did not write a piece of a recording.
#[derive(Debug)]
pub enum Refused {
    /// The piece was more than the model takes at once: too long, cut
    /// short, or its output began repeating. Half of it may go through.
    TooMuch,
    /// Anything else, as the sentence to answer.
    Failed(String),
}

/// A whole recording as text, through an engine that takes one piece at a
/// time (`write`). The recording is cut at pauses ([`pieces`]), every piece
/// is given at least the least length ([`padded`]), and a piece the engine
/// cannot take is cut in half, down to two seconds. What the pieces gave is
/// joined with one blank between them.
pub fn written(
    samples: &[f32],
    write: &mut dyn FnMut(&[f32]) -> Result<String, Refused>,
) -> Result<String, String> {
    let mut texts = Vec::new();
    for piece in pieces(samples) {
        piece_written(&samples[piece], write, &mut texts)?;
    }
    Ok(tidy(texts.iter().map(String::as_str)))
}

fn piece_written(
    piece: &[f32],
    write: &mut dyn FnMut(&[f32]) -> Result<String, Refused>,
    texts: &mut Vec<String>,
) -> Result<(), String> {
    match write(&padded(piece)) {
        Ok(text) => {
            texts.push(text);
            Ok(())
        }
        Err(Refused::TooMuch) if piece.len() > SMALLEST => {
            let (first, second) = piece.split_at(piece.len() / 2);
            piece_written(first, write, texts)?;
            piece_written(second, write, texts)
        }
        Err(Refused::TooMuch) => Err(FAILED.into()),
        Err(Refused::Failed(sentence)) => Err(sentence),
    }
}

/// What the engine wrote, as the text to hand back: pieces that are only a
/// note about the sound (`[BLANK_AUDIO]`, `(music)`, `[Musik]`) are left
/// out, runs of blanks become one, and nothing is left at the ends.
pub fn tidy<'a>(segments: impl IntoIterator<Item = &'a str>) -> String {
    let mut text = String::new();
    for segment in segments {
        if only_a_note(segment) {
            continue;
        }
        for word in segment.split_whitespace() {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(word);
        }
    }
    text
}

/// Whether a piece is one bracketed note and nothing else.
fn only_a_note(segment: &str) -> bool {
    let segment = segment.trim();
    [('[', ']'), ('(', ')')].iter().any(|&(open, close)| {
        segment
            .strip_prefix(open)
            .and_then(|rest| rest.strip_suffix(close))
            .is_some_and(|inside| !inside.contains([open, close]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_sound_is_padded_with_silence() {
        assert_eq!(padded(&[]).len(), 17_600);
        let short = vec![0.5f32; 8_000];
        let longer = padded(&short);
        assert_eq!(longer.len(), 17_600, "1.1 seconds");
        assert!(longer[..8_000].iter().all(|sample| *sample == 0.5));
        assert!(longer[8_000..].iter().all(|sample| *sample == 0.0));
        // Just under the least is padded, the least and more are left alone.
        assert_eq!(padded(&vec![0.1f32; 17_599]).len(), 17_600);
        for enough in [17_600, 48_000] {
            let sound = vec![0.25f32; enough];
            assert!(matches!(padded(&sound), Cow::Borrowed(same) if same.len() == enough));
        }
    }

    #[test]
    fn notes_about_the_sound_are_left_out() {
        assert_eq!(tidy(["[BLANK_AUDIO]"]), "");
        assert_eq!(tidy([" (music)", " [Musik] ", "\n"]), "");
        assert_eq!(tidy([" Hello there.", " [BLANK_AUDIO]", " How are you?"]), "Hello there. How are you?");
        assert_eq!(tidy(["  Fix   the\tlogin \n page.  "]), "Fix the login page.");
        assert_eq!(tidy(Vec::<&str>::new()), "");
        // Brackets inside what was said stay.
        assert_eq!(tidy([" Call it (for now) the plan."]), "Call it (for now) the plan.");
        assert_eq!(tidy([" (first) and (second)"]), "(first) and (second)");
        assert_eq!(tidy([" [1] is a list"]), "[1] is a list");
        assert_eq!(tidy([" Hej på dig.", "(musik)"]), "Hej på dig.");
    }

    /// So many seconds of sound, all as loud as this.
    fn sound(seconds: usize, loudness: f32) -> Vec<f32> {
        vec![loudness; seconds * RATE]
    }

    #[test]
    fn a_recording_of_up_to_thirty_seconds_is_one_piece() {
        assert_eq!(pieces(&[]), vec![Range { start: 0, end: 0 }]);
        assert_eq!(pieces(&sound(1, 0.5)), vec![Range { start: 0, end: 16_000 }]);
        assert_eq!(pieces(&sound(30, 0.5)), vec![Range { start: 0, end: 480_000 }]);
        // One sample more, and it is cut.
        assert_eq!(pieces(&vec![0.5; 480_001]).len(), 2);
    }

    #[test]
    fn a_long_recording_is_cut_in_the_middle_of_its_pauses() {
        // 70 seconds of talk with a pause of 0.4 s at 24 s and one of 0.2 s
        // at 47.3 s. A pause at 10 s comes too early to be used.
        let mut samples = sound(70, 0.5);
        samples[10 * RATE..11 * RATE].fill(0.0);
        samples[24 * RATE..24 * RATE + 6_400].fill(0.0);
        samples[756_800..756_800 + 3_200].fill(0.0);
        // Of several windows as quiet, the first is taken: the cut is in
        // the middle of the first 0.2 s of the long pause.
        assert_eq!(pieces(&samples), [0..385_600, 385_600..758_400, 758_400..1_120_000]);

        // Without any silence it is cut where it is quietest.
        let mut samples = sound(40, 0.5);
        samples[25 * RATE..30 * RATE].fill(0.1);
        assert_eq!(pieces(&samples), [0..401_600, 401_600..640_000]);

        // The same loudness everywhere: cut as early as is allowed.
        assert_eq!(pieces(&sound(40, 0.5)), [0..321_600, 321_600..640_000]);
    }

    #[test]
    fn the_pieces_cover_a_recording_exactly_and_none_is_too_long() {
        // Ten minutes of made-up sound that is different everywhere.
        let samples: Vec<f32> = (0..600 * RATE as u32)
            .map(|i| {
                ((i.wrapping_mul(2_654_435_761) >> 16) as f32 / 65_536.0 - 0.5) * ((i / 7_000) % 5) as f32
            })
            .collect();
        for length in [0, 1, 17_599, 480_000, 480_001, 500_000, 960_001, 4_800_000, samples.len()] {
            let cut = pieces(&samples[..length]);
            assert_eq!(cut[0].start, 0);
            assert_eq!(cut.last().unwrap().end, length);
            assert!(cut.windows(2).all(|pair| pair[0].end == pair[1].start), "{length}: {cut:?}");
            assert!(cut.iter().all(|piece| piece.len() <= LONGEST), "{length}: {cut:?}");
            let (last, others) = cut.split_last().unwrap();
            assert!(others.iter().all(|piece| piece.len() >= SHORTEST + WINDOW / 2), "{length}: {cut:?}");
            assert!(others.is_empty() || !last.is_empty(), "{length}: {cut:?}");
        }
    }

    #[test]
    fn a_long_recording_is_written_piece_by_piece() {
        // An engine that says which piece it was given, with blanks around.
        let mut given = Vec::new();
        let mut write = |piece: &[f32]| {
            given.push(piece.len());
            Ok::<_, Refused>(format!("  piece {}  \n", given.len()))
        };
        assert_eq!(written(&sound(70, 0.5), &mut write).unwrap(), "piece 1 piece 2 piece 3");
        assert_eq!(given, [321_600, 321_600, 476_800]);

        // A short one is one piece, given the least length; nothing said is nothing.
        let mut given = Vec::new();
        let mut write = |piece: &[f32]| {
            given.push(piece.len());
            Ok::<_, Refused>(" [BLANK_AUDIO] ".to_string())
        };
        assert_eq!(written(&vec![0.0; 8_000], &mut write).unwrap(), "");
        assert_eq!(written(&[], &mut write).unwrap(), "");
        assert_eq!(given, [17_600, 17_600]);
    }

    #[test]
    fn a_piece_the_engine_cannot_take_is_cut_in_half() {
        // An engine that takes five seconds at most.
        let mut given = Vec::new();
        let mut write = |piece: &[f32]| {
            given.push(piece.len());
            if piece.len() > 5 * RATE {
                return Err(Refused::TooMuch);
            }
            Ok(format!("{}", piece.len()))
        };
        assert_eq!(written(&sound(12, 0.5), &mut write).unwrap(), "48000 48000 48000 48000");
        assert_eq!(given, [192_000, 96_000, 48_000, 48_000, 96_000, 48_000, 48_000], "in order");

        // An engine that takes nothing. Two seconds are not cut again.
        let mut asked = 0;
        let mut never = |_: &[f32]| {
            asked += 1;
            Err::<String, _>(Refused::TooMuch)
        };
        assert_eq!(written(&sound(2, 0.5), &mut never).unwrap_err(), FAILED);
        assert_eq!(asked, 1);
        // Seven seconds: 7, then 3.5, then 1.75, and there it ends.
        let mut asked = 0;
        let mut never = |_: &[f32]| {
            asked += 1;
            Err::<String, _>(Refused::TooMuch)
        };
        assert_eq!(written(&sound(7, 0.5), &mut never).unwrap_err(), FAILED);
        assert_eq!(asked, 3);

        // Any other refusal is answered as it is, without another try.
        let mut asked = 0;
        let mut broken = |_: &[f32]| {
            asked += 1;
            Err::<String, _>(Refused::Failed("a sentence".into()))
        };
        assert_eq!(written(&sound(40, 0.5), &mut broken).unwrap_err(), "a sentence");
        assert_eq!(asked, 1);
        assert_eq!(FAILED, "The speech engine failed on this recording. Try again.");
    }

    #[cfg(not(feature = "engine"))]
    #[test]
    fn a_build_without_the_engine_says_so() {
        const { assert!(!BUILT_IN) };
        let err = open(Path::new("anything.gguf")).err().unwrap();
        assert_eq!(err, "This build of Octet has no speech engine built in.");
    }

    /// (No test loads a real speech model: this file is not one.)
    #[cfg(feature = "engine")]
    #[test]
    fn a_file_that_is_no_speech_model_is_refused_in_a_sentence() {
        const { assert!(BUILT_IN) };
        let folder = std::env::temp_dir().join(format!("octet-speech-engine-{}", octet_core::new_id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("not-a-model.gguf");
        std::fs::write(&file, b"not really a speech model".repeat(100)).unwrap();
        let unreadable = "Octet could not read the speech model. Download it again in Settings → Voice.";
        assert_eq!(open(&file).err().unwrap(), unreadable);
        assert_eq!(open(&folder.join("missing.gguf")).err().unwrap(), unreadable);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
