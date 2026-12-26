#![expect(
    clippy::indexing_slicing,
    reason = "The boundary parser validates byte positions while walking escape sequences; anstream handles plain-text stripping."
)]

//! Shared ANSI escape parser and stripping utilities for VT Code.
//!
//! Plain-text stripping is delegated to `anstream`'s ANSI state machine, which
//! is already a workspace dependency. The hand-rolled parser below remains for
//! the one thing `anstream` does not expose: the byte boundaries and payloads
//! of individual escape sequences (OSC 8 link ranges, echo suppression).
//!
//! See `docs/reference/ansi-in-vtcode.md` for the workspace usage map.

use crate::ansi_codes::{BEL_BYTE, ESC_BYTE};
use anstream::adapter::strip_str;
use anstyle_parse::state::{State, state_change};

const ESC: u8 = ESC_BYTE;
const BEL: u8 = BEL_BYTE;
const DEL: u8 = 0x7f;
const C1_ST: u8 = 0x9c;
const C1_DCS: u8 = 0x90;
const C1_SOS: u8 = 0x98;
const C1_CSI: u8 = 0x9b;
const C1_OSC: u8 = 0x9d;
const C1_PM: u8 = 0x9e;
const C1_APC: u8 = 0x9f;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;
const MAX_STRING_SEQUENCE_BYTES: usize = 4096;
const MAX_CSI_SEQUENCE_BYTES: usize = 64;

#[derive(Clone, Copy)]
enum StringSequenceTerminator {
    StOnly,
    BelOrSt,
}

impl StringSequenceTerminator {
    #[inline]
    const fn allows_bel(self) -> bool {
        matches!(self, Self::BelOrSt)
    }
}

#[inline]
fn parse_c1_at(bytes: &[u8], start: usize) -> Option<(u8, usize)> {
    let first = *bytes.get(start)?;
    if (0x80..=0x9f).contains(&first) {
        return Some((first, 1));
    }
    None
}

#[inline]
fn parse_csi(bytes: &[u8], start: usize) -> Option<usize> {
    // ECMA-48 / ISO 6429 CSI grammar:
    // - parameter bytes: 0x30..0x3F
    // - intermediate bytes: 0x20..0x2F
    // - final byte: 0x40..0x7E
    // (See ANSI escape code article on Wikipedia, CSI section.)
    let mut index = start;
    let mut phase = 0u8; // 0=parameter, 1=intermediate
    let mut consumed = 0usize;

    while index < bytes.len() {
        let byte = bytes[index];
        if byte == ESC {
            // VT100: ESC aborts current control sequence and starts a new one.
            return Some(index);
        }
        if byte == CAN || byte == SUB {
            // VT100: CAN/SUB abort current control sequence.
            return Some(index + 1);
        }

        consumed += 1;
        if consumed > MAX_CSI_SEQUENCE_BYTES {
            // Bound malformed or hostile input.
            return Some(index + 1);
        }

        if phase == 0 && (0x30..=0x3f).contains(&byte) {
            index += 1;
            continue;
        }
        if (0x20..=0x2f).contains(&byte) {
            phase = 1;
            index += 1;
            continue;
        }
        if (0x40..=0x7e).contains(&byte) {
            return Some(index + 1);
        }

        // Invalid CSI byte: abort sequence without consuming this byte.
        return Some(index);
    }

    None
}

#[inline]
fn parse_string_sequence(bytes: &[u8], start: usize, terminator: StringSequenceTerminator) -> Option<usize> {
    let mut consumed = 0usize;
    for index in start..bytes.len() {
        if bytes[index] == ESC && !(index + 1 < bytes.len() && bytes[index + 1] == b'\\') {
            // VT100: ESC aborts current sequence and begins a new one.
            return Some(index);
        }
        if bytes[index] == CAN || bytes[index] == SUB {
            return Some(index + 1);
        }

        if let Some((c1, len)) = parse_c1_at(bytes, index)
            && c1 == C1_ST
        {
            return Some(index + len);
        }

        match bytes[index] {
            BEL if terminator.allows_bel() => return Some(index + 1),
            ESC if index + 1 < bytes.len() && bytes[index + 1] == b'\\' => return Some(index + 2),
            _ => {}
        }

        consumed += 1;
        if consumed > MAX_STRING_SEQUENCE_BYTES {
            // Cap unbounded strings when terminator is missing.
            return Some(index + 1);
        }
    }
    None
}

#[inline]
fn push_visible_byte(output: &mut Vec<u8>, byte: u8) {
    if matches!(byte, b'\n' | b'\r' | b'\t') || !(byte < 32 || byte == DEL) {
        output.push(byte);
    }
}

#[inline]
fn parse_ansi_sequence_bytes(bytes: &[u8]) -> Option<usize> {
    if bytes.is_empty() {
        return None;
    }

    if let Some((c1, c1_len)) = parse_c1_at(bytes, 0) {
        return match c1 {
            C1_CSI => parse_csi(bytes, c1_len),
            C1_OSC => parse_string_sequence(bytes, c1_len, StringSequenceTerminator::BelOrSt),
            C1_DCS | C1_SOS | C1_PM | C1_APC => parse_string_sequence(bytes, c1_len, StringSequenceTerminator::StOnly),
            _ => Some(c1_len),
        };
    }

    match bytes[0] {
        ESC => {
            if bytes.len() < 2 {
                return None;
            }

            match bytes[1] {
                b'[' => parse_csi(bytes, 2),
                b']' => parse_string_sequence(bytes, 2, StringSequenceTerminator::BelOrSt),
                b'P' | b'^' | b'_' | b'X' => parse_string_sequence(bytes, 2, StringSequenceTerminator::StOnly),
                // Three-byte sequences: ESC + intermediate + final
                // ESC SP {F,G,L,M,N} — 7/8-bit controls, ANSI conformance
                // ESC # {3,4,5,6,8} — DEC line attributes / screen alignment
                // ESC % {@ ,G} — character set selection (ISO 2022)
                // ESC ( C / ESC ) C / ESC * C / ESC + C — G0-G3 designation
                b' ' | b'#' | b'%' | b'(' | b')' | b'*' | b'+' => {
                    if bytes.len() > 2 {
                        Some(3)
                    } else {
                        None
                    }
                }
                next if next < 128 => Some(2),
                _ => Some(1),
            }
        }
        _ => None,
    }
}

/// Strip ANSI escape codes from text, returning a borrowed `Cow` when the
/// input contains no ESC byte.  This is the preferred API for call-sites that
/// want to avoid allocation on the common "no ANSI codes" path.
pub fn strip_ansi_codes(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('\x1b') {
        return std::borrow::Cow::Borrowed(text);
    }
    std::borrow::Cow::Owned(strip_ansi(text))
}

/// Remove the C0 controls that must never reach a transcript.
///
/// `anstream` keeps FF (`0x0C`) because it is ASCII whitespace in its state
/// machine, and the old in-tree stripper removed every control byte except
/// `\n`, `\r`, and `\t` (plus DEL). Keep that contract: the escape-sequence
/// parsing is delegated, but control-byte filtering is owned here.
#[inline]
fn is_transcript_control(byte: u8) -> bool {
    (byte < b' ' && !matches!(byte, b'\n' | b'\r' | b'\t')) || byte == DEL
}

/// Strip escape sequences and residual control bytes from already-valid UTF-8.
fn strip_plain(text: &str) -> String {
    let mut output = strip_str(text).to_string().into_bytes();
    // Only ASCII control bytes are removed, so no multi-byte UTF-8 sequence
    // can be broken and `from_utf8` reuses the existing allocation.
    output.retain(|byte| !is_transcript_control(*byte));
    // Removing ASCII control bytes never splits a multi-byte UTF-8 sequence
    // (their continuation bytes are all non-ASCII), so the decode below
    // always succeeds; the lossy fallback only guards against a future
    // filter change, in exchange for never panicking on stream input.
    String::from_utf8(output).unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
}

/// Strip ANSI escape codes from text, keeping only plain text.
///
/// Delegates to `anstream`'s ANSI state machine. An incomplete sequence at the
/// end of the input is dropped rather than emitted as raw control bytes; for
/// chunked input use [`AnsiStripStream`] so a split sequence is not lost.
pub fn strip_ansi(text: &str) -> String {
    strip_plain(text)
}

/// Stateful ANSI stripper for chunked input such as a PTY byte stream.
///
/// `anstream`'s incremental adapter resets its parser to the ground state at
/// each call, so it cannot recover a sequence split across two chunks. This
/// wrapper holds back only the trailing, unterminated escape sequence and
/// re-strips it together with the next chunk. Both the boundary detector and
/// `anstream` use `anstyle_parse`'s state machine, so they cannot disagree on
/// where a sequence ends. The retained suffix is bounded.
#[derive(Default)]
pub struct AnsiStripStream {
    /// Trailing, unterminated escape sequence held back for the next chunk.
    /// Bounded by [`MAX_STRING_SEQUENCE_BYTES`].
    pending: String,
    /// Parser state while discarding an overlong, unterminated sequence.
    ///
    /// The bound on `pending` means a hostile or buggy child could emit an
    /// arbitrarily long OSC string. Once the cap is hit, the rest of that
    /// sequence is dropped until the state machine returns to `Ground`, so
    /// output stays independent of where the PTY read landed without letting
    /// the retained buffer grow without limit.
    discarding: Option<State>,
}

impl AnsiStripStream {
    /// Create a stripper with no retained bytes.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Strip the next chunk, returning its visible text.
    ///
    /// A trailing escape sequence that is incomplete in `chunk` is retained
    /// and prepended to the next call instead of leaking raw control bytes.
    pub fn strip_chunk(&mut self, chunk: &str) -> String {
        let chunk = self.discard_overlong(chunk);
        if chunk.is_empty() {
            return String::new();
        }
        // The common case has no held-back suffix. Avoid copying the whole
        // chunk into `pending`'s buffer only to split it again; PTY output is
        // chunked at high frequency and this path is allocation-sensitive.
        if self.pending.is_empty() {
            return self.strip_ready(chunk);
        }
        let mut combined = std::mem::take(&mut self.pending);
        combined.push_str(chunk);
        self.strip_ready(&combined)
    }

    /// End the stream and return what is still held back, stripped the way
    /// [`strip_ansi`] strips it: nothing for a dangling escape, but the line
    /// break it executed stays. Without this call that text is dropped.
    pub fn finish(&mut self) -> String {
        strip_plain(&std::mem::take(&mut self.pending))
    }

    /// Drop the continuation of an overlong sequence up to its terminator,
    /// returning the first byte after the sequence (if the chunk contains it).
    fn discard_overlong<'a>(&mut self, chunk: &'a str) -> &'a str {
        let Some(mut state) = self.discarding else {
            return chunk;
        };
        for (index, ch) in chunk.char_indices() {
            if !ch.is_ascii() {
                continue;
            }
            let (next, _) = state_change(state, ch as u8);
            if next != State::Anywhere {
                state = next;
            }
            if next == State::Ground {
                self.discarding = None;
                return chunk.split_at(index + ch.len_utf8()).1;
            }
        }
        self.discarding = Some(state);
        ""
    }

    /// Strip `text`, holding back its trailing incomplete sequence for the next call.
    fn strip_ready(&mut self, text: &str) -> String {
        let mut overlong = false;
        let split_at = if text.as_bytes().contains(&ESC) {
            let tail = sequence_tail(text);
            overlong = tail.overlong;
            if overlong {
                self.discarding = Some(tail.state);
            }
            tail.start
        } else {
            text.len()
        };
        let (ready, pending) = text.split_at(split_at);
        if !overlong {
            self.pending.push_str(pending);
        }
        strip_plain(ready)
    }
}

/// Where an unterminated escape sequence starts, and the parser state at EOF.
struct SequenceTail {
    /// Byte offset where the trailing incomplete sequence begins; `text.len()`
    /// when the input ends in a complete sequence or was too long to retain.
    start: usize,
    /// Parser state after the whole input, used to resume in discard mode.
    state: State,
    /// Whether the trailing sequence exceeded the retention cap.
    overlong: bool,
}

/// Locate the trailing, unterminated escape sequence.
///
/// Uses the same `anstyle_parse` state machine as `anstream`. A second,
/// hand-rolled grammar here would classify sequences differently (notably a
/// C0 control inside CSI) and make output depend on where a PTY read landed.
fn sequence_tail(text: &str) -> SequenceTail {
    let mut state = State::Ground;
    let mut candidate = None;
    for (index, ch) in text.char_indices() {
        if !ch.is_ascii() {
            // Validated UTF-8 bytes are printable and do not affect ANSI state.
            continue;
        }
        if state == State::Ground && ch == '\x1b' {
            candidate = Some(index);
        }
        let (next, _) = state_change(state, ch as u8);
        if next != State::Anywhere {
            state = next;
        }
    }

    if state == State::Ground {
        return SequenceTail { start: text.len(), state, overlong: false };
    }
    // A non-Ground state without an ASCII ESC start can only come from 8-bit
    // C1 bytes, which `anstream` treats as printable UTF-8 rather than controls.
    let Some(start) = candidate else {
        return SequenceTail { start: text.len(), state, overlong: false };
    };
    if text.len() - start > MAX_STRING_SEQUENCE_BYTES {
        return SequenceTail { start: text.len(), state, overlong: true };
    }
    SequenceTail { start, state, overlong: false }
}

/// Strip ANSI escape codes from arbitrary bytes, preserving non-control bytes.
///
/// This is the preferred API when input may contain raw C1 (8-bit) controls.
pub fn strip_ansi_bytes(input: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(input.len());
    let bytes = input;
    let mut i = 0;

    while i < bytes.len() {
        // Pre-slice to the remaining portion so all indexing below shares one bounds edge.
        let rest = &bytes[i..];

        if (rest[0] == ESC || parse_c1_at(bytes, i).is_some())
            && let Some(len) = parse_ansi_sequence_bytes(rest)
        {
            i += len;
            continue;
        }
        if rest[0] == ESC || parse_c1_at(bytes, i).is_some() {
            // Incomplete/unterminated control sequence at end of available text.
            break;
        }

        push_visible_byte(&mut output, rest[0]);
        i += 1;
    }
    output
}

/// Parse and determine the length of the ANSI escape sequence at the start of text.
///
/// This boundary parser is deliberately conservative: an invalid byte inside a
/// CSI (including a C0 control other than ESC/CAN/SUB) aborts the sequence
/// without consuming that byte. PTY echo suppression uses it to skip escape
/// sequences without swallowing following command text on malformed input.
/// [`strip_ansi`] follows `anstream`'s ECMA-48 state machine instead, where a
/// C0 control inside CSI is executed and the sequence continues; the two
/// parsers therefore disagree on that malformed input by design.
pub fn parse_ansi_sequence(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    parse_ansi_sequence_bytes(bytes)
}

/// ANSI stripping for ASCII-only text.
///
/// Retained for API compatibility; this now shares [`strip_ansi`]'s parser.
/// Two deliberate contract changes from the old copy-raw-spans implementation:
/// C0 controls and DEL are filtered (as in [`strip_ansi`]), and an unterminated
/// escape sequence at the end of the input is dropped instead of kept — the
/// latter would leak raw control bytes when a PTY chunk splits a sequence.
pub fn strip_ansi_ascii_only(text: &str) -> String {
    strip_ansi(text)
}

/// Detect if text contains unicode characters that need special handling
pub use crate::ascii::contains_unicode;

#[cfg(test)]
mod tests;
