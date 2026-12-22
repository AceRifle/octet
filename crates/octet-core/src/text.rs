//! UTF-8 boundary helpers for byte-capped buffers and streamed reads.

/// Trim up to 3 trailing bytes if they form an incomplete multi-byte UTF-8
/// sequence at the end of a byte-capped buffer.
///
/// Genuine invalid UTF-8 sequences inside or at the end (e.g. `0xFF`, a lone
/// continuation byte `0x80`, or an overlong lead) are left untouched; only a
/// valid prefix of a multi-byte character cut short at the end is trimmed.
pub fn trim_trailing_incomplete_utf8(bytes: &[u8]) -> &[u8] {
    let max_back = bytes.len().min(3);
    for back in 1..=max_back {
        let start = bytes.len() - back;
        if let Err(err) = std::str::from_utf8(&bytes[start..]) {
            if err.valid_up_to() == 0 && err.error_len().is_none() {
                return &bytes[..start];
            }
        }
    }
    bytes
}

/// Skip up to 3 leading UTF-8 continuation bytes (`(b & 0xC0) == 0x80`) at
/// the start of a tail-sliced byte buffer.
pub fn trim_leading_incomplete_utf8(bytes: &[u8]) -> &[u8] {
    let skip = bytes.iter().take(3).take_while(|&&b| (b & 0xC0) == 0x80).count();
    &bytes[skip..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_trims_only_incomplete_multibyte_sequences() {
        assert_eq!(trim_trailing_incomplete_utf8(b""), b"");
        assert_eq!(trim_trailing_incomplete_utf8(b"hello"), b"hello");

        // 2-byte char: "é" = [0xC3, 0xA9]
        let e_acute = "aé".as_bytes();
        assert_eq!(trim_trailing_incomplete_utf8(e_acute), e_acute);
        assert_eq!(trim_trailing_incomplete_utf8(&e_acute[..2]), b"a");

        // 3-byte char: "你" = [0xE4, 0xBD, 0xA0]
        let ni = "a你".as_bytes();
        assert_eq!(trim_trailing_incomplete_utf8(ni), ni);
        assert_eq!(trim_trailing_incomplete_utf8(&ni[..2]), b"a");
        assert_eq!(trim_trailing_incomplete_utf8(&ni[..3]), b"a");

        // 4-byte char: "🚀" = [0xF0, 0x9F, 0x9A, 0x80]
        let rocket = "a🚀".as_bytes();
        assert_eq!(trim_trailing_incomplete_utf8(rocket), rocket);
        assert_eq!(trim_trailing_incomplete_utf8(&rocket[..2]), b"a");
        assert_eq!(trim_trailing_incomplete_utf8(&rocket[..3]), b"a");
        assert_eq!(trim_trailing_incomplete_utf8(&rocket[..4]), b"a");

        // Genuine invalid UTF-8 at end is left untouched.
        assert_eq!(trim_trailing_incomplete_utf8(b"a\xFF"), b"a\xFF");
        assert_eq!(trim_trailing_incomplete_utf8(b"a\x80"), b"a\x80");
        assert_eq!(trim_trailing_incomplete_utf8(b"a\xE0\x80"), b"a\xE0\x80");
        // Invalid byte followed by an incomplete sequence trims only the incomplete sequence.
        assert_eq!(trim_trailing_incomplete_utf8(b"\xFF\xE4\xBD"), b"\xFF");
    }

    #[test]
    fn leading_skips_continuation_bytes() {
        assert_eq!(trim_leading_incomplete_utf8(b""), b"");
        assert_eq!(trim_leading_incomplete_utf8(b"hello"), b"hello");
        for sample in ["é", "你", "🚀"] {
            let full = format!("{sample}ok");
            let bytes = full.as_bytes();
            for cut in 1..sample.len() {
                assert_eq!(trim_leading_incomplete_utf8(&bytes[cut..]), b"ok", "sample={sample:?} cut={cut}");
            }
        }
        // Complete multi-byte char at start is untouched.
        assert_eq!(trim_leading_incomplete_utf8("🚀ok".as_bytes()), "🚀ok".as_bytes());
    }
}
