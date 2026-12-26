//! Generative (swarm) tests for the parsers of streamed untrusted bytes.
//!
//! Each parser is fed its input in pieces and must return what it returns for
//! the whole input in one call, so the result never depends on where a read
//! landed. The alphabets hold the pieces each parser tells apart: split
//! multi-byte characters, escape-sequence fragments, and secret shapes with
//! the whitespace that separates a key from its value. The same oracles run
//! under `cargo +nightly fuzz` as `untrusted_byte_streams`.

use crate::ansi::{AnsiStripStream, strip_ansi};
use crate::formatting::generative_tests::SwarmRng;
use crate::sanitizer::{StreamingSecretRedactor, redact_secrets};
use crate::utf8_stream::Utf8StreamDecoder;

// Long runs are pieces of their own, so a key or whitespace too long for any
// fixed-size head is a few picks away.
const TEXT_PIECES: [&str; 39] = [
    "a",
    "B",
    "7",
    "-",
    ".",
    "_",
    "=",
    ":",
    " ",
    "\n",
    "\"",
    "'",
    "é",
    "世",
    "👋",
    "sk-",
    "AKIA",
    "AIza",
    "ghp_",
    "Bearer ",
    "password",
    "token",
    "api_key",
    "xxxxxxxxxxxxxxxx",
    "                                ",
    "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
    "<",
    ">",
    "Option<",
    "HashMap<String,",
    ", ",
    "u8>",
    "\x1b",
    "[",
    "]",
    "31m",
    "?5522$p",
    "\x07",
    "8;;https://x",
];

const BYTE_PIECES: [&[u8]; 18] = [
    b"a", b"\xC3", b"\xA9", b"\xE4", b"\xB8", b"\x96", b"\xF0", b"\x9F", b"\x8C", b"\x8D", b"\xFF", b"\x80", b"\xE2",
    b"\x94", b"\xC0", b"\xED", b"\xA0", b"\xC2",
];

#[test]
fn utf8_decoder_matches_lossy_decoding_at_every_boundary() {
    let mut rng = SwarmRng::new(0x5554_4638);
    let (mut swarm, mut bytes) = (Vec::new(), Vec::new());
    for _ in 0..4096 {
        rng.swarm(&BYTE_PIECES, &mut swarm);
        bytes.clear();
        for _ in 0..rng.range(0, 24) {
            bytes.extend_from_slice(swarm[rng.range(0, swarm.len())]);
        }

        let mut decoder = Utf8StreamDecoder::new();
        let mut decoded = String::new();
        for byte in &bytes {
            decoded.push_str(&decoder.push(std::slice::from_ref(byte)));
        }
        decoded.push_str(&decoder.finish());

        assert_eq!(decoded, String::from_utf8_lossy(&bytes), "bytes {bytes:02x?}");
    }
}

#[test]
fn text_streams_match_one_shot_at_every_boundary() {
    let mut rng = SwarmRng::new(0x414e_5349);
    let (mut swarm, mut text) = (Vec::new(), String::new());
    for round in 0..512 {
        // Every 32nd text is long enough to cross the redactor's carry window
        // and arrives in pieces of a few characters; the others arrive one
        // character at a time, so every boundary between two characters is
        // tried on them.
        let long = round % 32 == 0;
        let pieces = if long { rng.range(0, 1100) } else { rng.range(0, 24) };
        let piece_chars = if long { rng.range(1, 65) } else { 1 };
        rng.swarm(&TEXT_PIECES, &mut swarm);
        text.clear();
        for _ in 0..pieces {
            text.push_str(swarm[rng.range(0, swarm.len())]);
        }

        let mut escape_stream = AnsiStripStream::new();
        let mut redactor = StreamingSecretRedactor::default();
        let (mut stripped, mut redacted) = (String::new(), String::new());
        let mut rest = text.as_str();
        while !rest.is_empty() {
            let end = rest.char_indices().nth(piece_chars).map_or(rest.len(), |(index, _)| index);
            let (piece, tail) = rest.split_at(end);
            stripped.push_str(&escape_stream.strip_chunk(piece));
            redacted.push_str(&redactor.push(piece));
            rest = tail;
        }
        redacted.push_str(&redactor.finish());
        stripped.push_str(&escape_stream.finish());

        assert_eq!(stripped, strip_ansi(&text), "escape stream of {text:?}");
        assert_eq!(redacted, redact_secrets(text.clone()), "redaction of {text:?}");
    }
}
