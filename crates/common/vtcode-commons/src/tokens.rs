#![expect(
    clippy::indexing_slicing,
    clippy::string_slice,
    reason = "Token and UTF-8 boundaries come from tokenizer output and the byte truncation helper."
)]

//! Token counting via tiktoken BPE tokenizer.
//!
//! All token estimation goes through [`tiktoken`]'s `cl100k_base` encoding
//! (GPT-4, GPT-3.5-turbo). BPE tokenizers are similar enough across providers
//! that this gives reasonable accuracy for Anthropic, Gemini, and others.
//!
//! Provider-reported exact token counts (from API responses) should always be
//! preferred when available. This module is for pre-call budget estimation and
//! offline token sizing where no provider response exists yet.
//!
//! Counting and truncation share one ordinary encoding (special-token literals
//! are ordinary text in both), so `estimate_tokens(truncate_to_tokens(t, n))`
//! never exceeds `n`. Repeated counts of the same text (history messages,
//! system prompts) are answered from a per-thread memo: the hot paths sum
//! token counts over whole histories many times per turn, and re-encoding
//! identical text each time dominates when histories grow.

use std::cell::RefCell;
use std::sync::OnceLock;
use tiktoken::{CoreBpe, TextMemo};

/// Return the process-global `cl100k_base` BPE instance, if it could be loaded.
///
/// Loaded once on first call; all subsequent calls return the same reference.
/// Returns `None` only if the builtin encoding fails to load, in which case
/// callers fall back to a character-based heuristic rather than panicking.
fn bpe() -> Option<&'static CoreBpe> {
    static BPE: OnceLock<Option<&'static CoreBpe>> = OnceLock::new();
    *BPE.get_or_init(|| tiktoken::get_encoding("cl100k_base"))
}

/// Approximate bytes per token used by the byte-length heuristic.
///
/// Single source of truth for the `~4 chars/token` convention shared by
/// preview budgets, schema estimates, and message metadata. BPE-backed
/// [`estimate_tokens`] stays the default; the heuristic exists for hot paths
/// and serialized payloads where running the tokenizer costs more than the
/// accuracy is worth.
pub const CHARS_PER_TOKEN: usize = 4;

/// Approximate token count from a byte length without running the tokenizer.
///
/// Rounds UP (`div_ceil`) so any non-empty payload costs at least one token.
/// This is only a rough convention: it tracks English prose at ~4 bytes per
/// token and can undercount dense scripts (roughly one token per CJK
/// character at 3 bytes each). Prefer [`estimate_tokens`] when accuracy
/// matters more than speed.
#[must_use]
pub fn heuristic_tokens_from_byte_len(byte_len: usize) -> usize {
    byte_len.div_ceil(CHARS_PER_TOKEN)
}

/// `u64` twin of [`heuristic_tokens_from_byte_len`] for lifetime byte
/// counters that never narrow to `usize`.
#[must_use]
pub fn heuristic_tokens_from_byte_len_u64(byte_len: u64) -> u64 {
    byte_len.div_ceil(CHARS_PER_TOKEN as u64)
}

/// Approximate token count from text length without running the tokenizer,
/// via the byte-length heuristic (see [`heuristic_tokens_from_byte_len`]).
fn heuristic_token_count(text: &str) -> usize {
    heuristic_tokens_from_byte_len(text.len())
}

/// Largest text served by the count memo. Above this, plain `count` wins:
/// it runs the parallel no-vector sink, while the memo materializes ids on a
/// miss and only pays off when the same text is counted again.
const MEMO_MAX_TEXT_BYTES: usize = 32 * 1024;

/// Byte budget (texts + ids) of one thread's count memo. Allocated lazily:
/// threads that never count keep nothing.
const MEMO_MAX_BYTES: usize = 4 * 1024 * 1024;

thread_local! {
    static COUNT_MEMO: RefCell<Option<TextMemo<'static>>> = const { RefCell::new(None) };
}

/// Count `text` through this thread's memo, falling back to a plain count
/// when the thread-local is already being destroyed.
fn count_memoized(bpe: &'static CoreBpe, text: &str) -> usize {
    COUNT_MEMO
        .try_with(|memo| memo.borrow_mut().get_or_insert_with(|| bpe.memo(MEMO_MAX_BYTES)).count(text))
        .unwrap_or_else(|_| bpe.count(text))
}

/// Count the number of tokens in `text` using tiktoken BPE.
///
/// Returns 0 for empty strings. Falls back to a character-based heuristic if
/// the BPE tokenizer is unavailable.
pub fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    match bpe() {
        Some(bpe) if text.len() <= MEMO_MAX_TEXT_BYTES => count_memoized(bpe, text),
        Some(bpe) => bpe.count(text),
        None => heuristic_token_count(text),
    }
}

/// Format a token count with a compact decimal suffix for transcript labels.
///
/// Counts below one thousand stay exact. Larger counts are rounded to one
/// decimal place using `k`, `M`, or `B` suffixes.
pub fn format_token_count(tokens: usize) -> String {
    let (divisor, suffix) = match tokens {
        999_500_000.. => (1_000_000_000, "B"),
        999_500.. => (1_000_000, "M"),
        1_000.. => (1_000, "k"),
        _ => return tokens.to_string(),
    };

    let whole = tokens / divisor;
    let decimal_step = divisor / 10;
    // Divide into tenths before rounding; multiplying a billion-scale
    // remainder by ten would overflow on 32-bit targets.
    let tenths = (tokens % divisor + decimal_step / 2) / decimal_step;
    let (whole, tenths) = if tenths >= 10 {
        (whole.saturating_add(1), 0)
    } else {
        (whole, tenths)
    };
    if tenths == 0 {
        format!("{whole}{suffix}")
    } else {
        format!("{whole}.{tenths}{suffix}")
    }
}

/// Share of a context window in use, as a whole percentage capped at 100.
/// `None` when the window size is unknown.
#[must_use]
pub fn context_used_percent(used_tokens: u64, limit_tokens: u64) -> Option<u8> {
    let percent = (u128::from(used_tokens) * 100).checked_div(u128::from(limit_tokens))?;
    Some(u8::try_from(percent).unwrap_or(100).min(100))
}

/// Truncate `text` to at most `max_tokens` tokens.
///
/// Uses the same ordinary encoding as [`estimate_tokens`] (special-token
/// literals are ordinary text), so the result always re-estimates within
/// budget. The token ends from the encode pass let the cut slice `text`
/// directly: the largest end within budget that lands on a char boundary
/// wins, so the result is always valid UTF-8 with no mid-character cut. If
/// every in-budget end splits a character, the result is empty. Without BPE,
/// uses the byte heuristic.
pub fn truncate_to_tokens(text: &str, max_tokens: usize) -> String {
    if max_tokens == 0 || text.is_empty() {
        return String::new();
    }
    let Some(bpe) = bpe() else {
        let end = text.floor_char_boundary(max_tokens.saturating_mul(CHARS_PER_TOKEN));
        return text[..end].to_string();
    };
    let (ids, ends) = bpe.encode_with_ends(text);
    if ids.len() <= max_tokens {
        return text.to_string();
    }
    for end in ends[..max_tokens].iter().rev() {
        if text.is_char_boundary(*end) {
            return text[..*end].to_string();
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_share_is_unknown_without_a_window_and_capped_when_over() {
        assert_eq!(context_used_percent(50_000, 0), None);
        assert_eq!(context_used_percent(0, 200_000), Some(0));
        assert_eq!(context_used_percent(50_000, 200_000), Some(25));
        assert_eq!(context_used_percent(u64::MAX, 100), Some(100));
    }

    #[test]
    fn empty_string_returns_zero() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(truncate_to_tokens("", 10), "");
    }

    #[test]
    fn count_is_reasonable() {
        let count = estimate_tokens("Hello, how are you today?");
        assert!((4..=12).contains(&count), "count={count}");
    }

    #[test]
    fn heuristic_byte_len_rounds_up_at_boundaries() {
        assert_eq!(heuristic_tokens_from_byte_len(0), 0);
        assert_eq!(heuristic_tokens_from_byte_len(1), 1);
        assert_eq!(heuristic_tokens_from_byte_len(3), 1);
        assert_eq!(heuristic_tokens_from_byte_len(4), 1);
        assert_eq!(heuristic_tokens_from_byte_len(5), 2);
        assert_eq!(heuristic_tokens_from_byte_len(8), 2);
        assert_eq!(heuristic_tokens_from_byte_len(9), 3);
    }

    #[test]
    fn heuristic_u64_twin_matches_usize_flavor() {
        for len in [0usize, 1, 3, 4, 5, 1_000, 1_000_003] {
            assert_eq!(
                heuristic_tokens_from_byte_len_u64(len as u64),
                heuristic_tokens_from_byte_len(len) as u64,
                "len={len}"
            );
        }
        // `div_ceil` cannot overflow: even the largest input converts exactly.
        assert_eq!(heuristic_tokens_from_byte_len_u64(u64::MAX), u64::MAX.div_ceil(4));
    }

    #[test]
    fn bpe_fallback_heuristic_delegates_to_byte_len_helper() {
        for text in ["", "a", "abcd", "abcde", "Hello, world!", "\u{1f44b}\u{1f30d}"] {
            assert_eq!(heuristic_token_count(text), heuristic_tokens_from_byte_len(text.len()), "text={text:?}");
        }
    }

    #[test]
    fn truncate_respects_limit() {
        let text = "the quick brown fox jumps over the lazy dog";
        let truncated = truncate_to_tokens(text, 5);
        let count = estimate_tokens(&truncated);
        assert!(count <= 5, "count={count} should be <= 5");
    }

    #[test]
    fn truncate_zero_returns_empty() {
        assert_eq!(truncate_to_tokens("hello", 0), "");
    }

    #[test]
    fn truncate_split_unicode_token_stays_within_budget() {
        let text = "🙂🙂 more text";
        let bpe = bpe().expect("builtin encoding is available");
        let (_ids, ends) = bpe.encode_with_ends(text);
        assert!(!text.is_char_boundary(ends[0]), "premise: first token ends mid-character");
        for limit in 1..=4 {
            let truncated = truncate_to_tokens(text, limit);
            assert!(text.starts_with(&truncated), "limit={limit} output={truncated:?}");
            assert!(estimate_tokens(&truncated) <= limit, "limit={limit} output={truncated:?}");
        }
        assert_eq!(truncate_to_tokens("short", 20), "short");
    }

    #[test]
    fn truncate_special_token_literal_stays_within_estimate_budget() {
        // Counting treats special-token literals as ordinary text, so
        // truncation must too: the old special-aware encode produced output
        // that re-estimated above the limit (7 tokens at a limit of 3).
        let text = "hello <|endoftext|> world this is a longer text that should be truncated here";
        for limit in 1..=10 {
            let truncated = truncate_to_tokens(text, limit);
            assert!(text.starts_with(&truncated), "limit={limit} output={truncated:?}");
            assert!(
                estimate_tokens(&truncated) <= limit,
                "limit={limit} estimate={} output={truncated:?}",
                estimate_tokens(&truncated)
            );
        }
    }

    #[test]
    fn repeated_estimates_are_stable_and_text_sensitive() {
        // Memoized counts must be transparent: identical texts agree on every
        // call, and different texts keep their own counts (asymmetric pair).
        let short = "token budgeting";
        let long = "token budgeting across many steadily growing histories in one long session";
        let (short_first, long_first) = (estimate_tokens(short), estimate_tokens(long));
        assert!(long_first > short_first, "short={short_first} long={long_first}");
        for _ in 0..3 {
            assert_eq!(estimate_tokens(short), short_first);
            assert_eq!(estimate_tokens(long), long_first);
        }
        // Above the memo threshold the plain parallel count path stays exact.
        let big = "a".repeat(40_000);
        assert_eq!(estimate_tokens(&big), estimate_tokens(&big));
        assert!(estimate_tokens(&big) > long_first);
    }

    #[test]
    fn code_and_prose_tokenize() {
        let code = "fn main() { println!(\"hello\"); }";
        let prose = "the main function prints hello to console";
        assert!(estimate_tokens(code) > 0);
        assert!(estimate_tokens(prose) > 0);
    }

    #[test]
    fn json_tokenizes() {
        let json = r#"{"name":"test","value":123,"nested":{"key":"value"}}"#;
        let count = estimate_tokens(json);
        assert!((10..=40).contains(&count), "json count={count}");
    }

    #[test]
    fn token_count_format_is_compact_and_rounds_across_suffix_boundaries() {
        assert_eq!(format_token_count(999), "999");
        assert_eq!(format_token_count(1_000), "1k");
        assert_eq!(format_token_count(1_050), "1.1k");
        assert_eq!(format_token_count(6_100), "6.1k");
        assert_eq!(format_token_count(999_500), "1M");
        assert_eq!(format_token_count(15_600_000), "15.6M");
        assert_eq!(format_token_count(999_500_000), "1B");
        assert_eq!(format_token_count(1_550_000_000), "1.6B");
        assert_eq!(format_token_count(1_549_999_999), "1.5B");
    }
}
