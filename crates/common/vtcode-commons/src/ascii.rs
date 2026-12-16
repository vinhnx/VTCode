//! Branchless ASCII validation for byte slices.
//!
//! `str::from_utf8` validates with a word-at-a-time ASCII fast path (16 bytes
//! per iteration on 64-bit). For buffers that are usually pure ASCII — PTY and
//! pipe chunks are the hot cases here — OR-folding every byte and testing the
//! accumulated high bit is branchless, so LLVM auto-vectorizes it (measured
//! 2-3x `from_utf8` at 512 bytes and up on aarch64; parity below that). The
//! fold always scans the whole input, so it only pays off when the ASCII case
//! dominates; callers keep `from_utf8` as the fallback for non-ASCII input,
//! where the extra vectorized pass costs only a few percent because full
//! UTF-8 validation is the slower scan either way.
//!
//! Plain `&str` ASCII tests should still use [`str::is_ascii`]: on the
//! SSE2/NEON targets it is already a chunked SIMD early-exit test, so a fold
//! would gain nothing there.

/// Returns `Some(text)` when every byte of `bytes` is ASCII, else `None`.
///
/// `None` covers both valid non-ASCII UTF-8 and invalid UTF-8; callers that
/// need full validation fall back to `str::from_utf8`. This is the single
/// home for the unchecked conversion the fold enables — call sites must not
/// repeat it.
#[must_use]
#[expect(
    unsafe_code,
    reason = "single unchecked conversion home; the fold above proves every byte is ASCII"
)]
pub fn from_ascii_bytes(bytes: &[u8]) -> Option<&str> {
    if bytes.iter().fold(0u8, |acc, &b| acc | b) & 0x80 == 0 {
        // SAFETY: the fold ORs every byte, so a clear high bit in the result
        // proves each input byte is < 0x80. ASCII is valid UTF-8, hence the
        // unchecked conversion cannot produce an invalid `str`.
        Some(unsafe { std::str::from_utf8_unchecked(bytes) })
    } else {
        None
    }
}

/// Detect if text contains unicode characters that need special handling.
///
/// Delegates to `str::is_ascii`, a chunked SIMD test on SSE2/NEON targets;
/// a scalar byte loop would re-scan ASCII text one byte at a time.
#[must_use]
pub fn contains_unicode(text: &str) -> bool {
    !text.is_ascii()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_unicode_flags_non_ascii_at_any_position() {
        assert!(!contains_unicode(""));
        assert!(!contains_unicode("plain ascii\x00\x7f"));
        assert!(contains_unicode("é leading"));
        assert!(contains_unicode("trailing 世"));
        assert!(contains_unicode("mid é dle"));
    }

    fn naive_oracle(bytes: &[u8]) -> bool {
        bytes.iter().all(|b| b.is_ascii())
    }

    #[test]
    fn empty_and_ascii_boundaries_pass() {
        assert_eq!(from_ascii_bytes(b""), Some(""));
        assert_eq!(from_ascii_bytes(b"\x00\x7f"), Some("\x00\x7f"));
        assert_eq!(from_ascii_bytes(b"plain ascii text\n"), Some("plain ascii text\n"));
    }

    #[test]
    fn high_bit_anywhere_fails() {
        // Asymmetric placement: first, middle, and last byte.
        assert_eq!(from_ascii_bytes(b"\x80abc"), None);
        assert_eq!(from_ascii_bytes(b"ab\x80c"), None);
        assert_eq!(from_ascii_bytes(b"abc\x80"), None);
        assert_eq!(from_ascii_bytes(b"abc\xff"), None);
    }

    #[test]
    fn valid_non_ascii_utf8_is_none_so_callers_fall_back() {
        let text = "ascii prefix é and 世界 suffix";
        assert_eq!(from_ascii_bytes(text.as_bytes()), None);
        assert!(std::str::from_utf8(text.as_bytes()).is_ok(), "fixture must be valid UTF-8");
    }

    #[test]
    fn matches_naive_oracle_on_every_single_byte() {
        for byte in 0..=255u8 {
            let input = [byte];
            let expected = naive_oracle(&input);
            assert_eq!(
                from_ascii_bytes(&input).is_some(),
                expected,
                "byte {byte:#04x}: fold verdict must match the naive oracle"
            );
        }
    }

    #[test]
    fn matches_naive_oracle_with_high_bit_at_every_position() {
        for len in [1usize, 2, 7, 64, 129] {
            for pos in 0..len {
                let mut input = vec![b'a'; len];
                input[pos] = 0xC3;
                assert_eq!(from_ascii_bytes(&input), None, "len={len} pos={pos} must fail");
                input[pos] = b'a';
                assert_eq!(
                    from_ascii_bytes(&input).map(str::len),
                    Some(len),
                    "len={len} pos={pos} pure ASCII must pass"
                );
            }
        }
    }
}
