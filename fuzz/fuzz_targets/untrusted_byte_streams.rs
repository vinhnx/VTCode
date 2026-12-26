#![no_main]

//! Stream parsers of untrusted bytes must give the same result wherever a read
//! lands, and must never panic: a release build aborts on the first one. Every
//! parser is fed one byte or character at a time, so each input exercises all
//! read boundaries at once, and compared with its one-shot result.

use libfuzzer_sys::fuzz_target;
use vtcode_commons::ansi::{strip_ansi, strip_ansi_bytes, AnsiStripStream};
use vtcode_commons::clipboard_5522::parse_read_packet;
use vtcode_commons::sanitizer::{redact_secrets, StreamingSecretRedactor};
use vtcode_commons::utf8_stream::Utf8StreamDecoder;

// Past `MAX_STRING_SEQUENCE_BYTES`, so an overlong escape sequence is reached.
const MAX_INPUT_BYTES: usize = 4608;

fuzz_target!(|data: &[u8]| {
    let data = &data[..data.len().min(MAX_INPUT_BYTES)];
    if data.is_empty() {
        return;
    }

    // A code point split across reads must decode as it does in one read.
    let mut decoder = Utf8StreamDecoder::new();
    let mut decoded = String::new();
    for byte in data {
        decoded.push_str(&decoder.push(std::slice::from_ref(byte)));
    }
    decoded.push_str(&decoder.finish());
    assert_eq!(decoded, String::from_utf8_lossy(data), "utf8_stream depends on the read boundary");

    let text = String::from_utf8_lossy(data).into_owned();

    // An escape sequence split across reads must strip as it does in one read.
    let mut stream = AnsiStripStream::new();
    let mut stripped = String::new();
    for character in text.chars() {
        stripped.push_str(&stream.strip_chunk(&character.to_string()));
    }
    stripped.push_str(&stream.finish());
    assert_eq!(stripped, strip_ansi(&text), "AnsiStripStream depends on the read boundary");
    std::hint::black_box(strip_ansi_bytes(data));

    // A secret split across reads must redact as it does in one pass.
    let mut redactor = StreamingSecretRedactor::default();
    let mut redacted = String::new();
    for character in text.chars() {
        redacted.push_str(&redactor.push(&character.to_string()));
    }
    redacted.push_str(&redactor.finish());
    assert_eq!(redacted, redact_secrets(text), "streaming redaction depends on the read boundary");

    // A clipboard read packet only ever parses or fails.
    if let Ok(packet) = std::str::from_utf8(data) {
        std::hint::black_box(parse_read_packet(packet));
    }
});
