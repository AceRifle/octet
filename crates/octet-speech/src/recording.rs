//! A recording as a window hands it over: signed 16-bit samples, low byte
//! first, 16 kHz, one channel, packed as base64 (the Windows app's page in
//! one piece, a phone's page in pieces through Connect).
//!
//! What is unpacked here is held in memory only, for as long as it takes to
//! hand it to the speech helper or to a service, and is never written to the
//! disk or to a log.

use base64::Engine;

use crate::helper::MOST_SAMPLES;

/// A recording that is not a whole number of samples, or no base64.
pub const NOT_WHOLE: &str = "The recording did not arrive whole. Try again.";
/// A recording longer than the helper takes ([`MOST_SAMPLES`]).
pub const TOO_LONG: &str =
    "That recording is too long for Octet: it takes ten minutes at most. Try a shorter one.";

/// The most bytes of sound a recording may have.
pub const MOST_BYTES: u64 = MOST_SAMPLES * 2;

/// Unpack base64 into the bytes it carries, refusing what would be longer
/// than a recording may be before it is unpacked.
pub fn unpacked(audio: &str) -> Result<Vec<u8>, String> {
    let audio = audio.trim();
    // Four characters carry three bytes: no need to unpack what is too long.
    if audio.len() as u64 > MOST_BYTES.div_ceil(3) * 4 {
        return Err(TOO_LONG.into());
    }
    base64::engine::general_purpose::STANDARD.decode(audio).map_err(|_| NOT_WHOLE.to_string())
}

/// The samples the bytes of a recording are.
pub fn samples(bytes: &[u8]) -> Result<Vec<i16>, String> {
    if !bytes.len().is_multiple_of(2) {
        return Err(NOT_WHOLE.into());
    }
    if (bytes.len() / 2) as u64 > MOST_SAMPLES {
        return Err(TOO_LONG.into());
    }
    Ok(bytes.as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair)).collect())
}

/// A recording packed as base64, as the samples it is.
pub fn from_base64(audio: &str) -> Result<Vec<i16>, String> {
    samples(&unpacked(audio)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packed(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    #[test]
    fn a_recording_is_unpacked_into_its_samples() {
        assert_eq!(from_base64("").unwrap(), Vec::<i16>::new());
        assert_eq!(from_base64("  \n").unwrap(), Vec::<i16>::new());
        // Low byte first; signed.
        let bytes = [0x01, 0x00, 0xFF, 0xFF, 0x00, 0x80, 0xFF, 0x7F, 0x34, 0x12];
        assert_eq!(from_base64(&packed(&bytes)).unwrap(), [1, -1, i16::MIN, i16::MAX, 0x1234]);
        assert_eq!(from_base64(&format!(" {}\n", packed(&bytes))).unwrap().len(), 5);
        let second = vec![0u8; 32_000];
        assert_eq!(from_base64(&packed(&second)).unwrap().len(), 16_000);
        assert_eq!(samples(&bytes).unwrap(), [1, -1, i16::MIN, i16::MAX, 0x1234]);
    }

    #[test]
    fn a_recording_that_is_not_one_is_refused_in_a_sentence() {
        // Half a sample.
        assert_eq!(from_base64(&packed(&[1, 2, 3])).unwrap_err(), NOT_WHOLE);
        assert_eq!(from_base64(&packed(&[1])).unwrap_err(), NOT_WHOLE);
        assert_eq!(samples(&[1, 2, 3]).unwrap_err(), NOT_WHOLE);
        // Not base64 at all.
        for broken in ["not base64 !", "AAA", "AAAA===="] {
            assert_eq!(from_base64(broken).unwrap_err(), NOT_WHOLE, "{broken}");
        }
    }

    #[test]
    fn a_recording_of_more_than_ten_minutes_is_refused() {
        let most = MOST_SAMPLES as usize;
        assert_eq!(from_base64(&packed(&vec![0u8; most * 2])).unwrap().len(), most);
        assert_eq!(from_base64(&packed(&vec![0u8; most * 2 + 2])).unwrap_err(), TOO_LONG);
        assert_eq!(samples(&vec![0u8; most * 2 + 2]).unwrap_err(), TOO_LONG);
        // Far too long is not even unpacked (this is no base64, and is not looked at).
        assert_eq!(from_base64(&"!".repeat(most * 3)).unwrap_err(), TOO_LONG);
    }
}
