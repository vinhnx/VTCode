use super::{
    AnsiStripStream, CAN, MAX_STRING_SEQUENCE_BYTES, SUB, parse_ansi_sequence_bytes, push_visible_byte, strip_ansi,
    strip_ansi_ascii_only,
};

#[test]
fn strips_esc_csi_sequences() {
    let input = "a\x1b[31mred\x1b[0mz";
    assert_eq!(strip_ansi(input), "aredz");
    assert_eq!(strip_ansi_ascii_only(input), "aredz");
}

#[test]
fn utf8_encoded_c1_is_not_reprocessed_as_control() {
    // XTerm/ECMA-48: controls are processed once; decoded UTF-8 text is not reprocessed as C1.
    let input = "a\u{009b}31mred";
    assert_eq!(strip_ansi(input), input);
}

#[test]
fn strip_removes_ascii_del_control() {
    let input = format!("a{}b", char::from(0x7f));
    assert_eq!(strip_ansi(&input), "ab");
}

#[test]
fn strip_removes_c0_controls_except_line_whitespace() {
    // anstream treats FF (0x0C) as printable ASCII whitespace; the shared
    // stripper must still remove it so raw control bytes never reach a
    // transcript. VT (0x0B) and the other C0 controls are filtered too.
    // ESC (0x1B) is an escape-sequence introducer, not a plain control
    // byte; its behavior is covered by the sequence tests above.
    for code in (0x00..0x20).filter(|&code| !matches!(code, b'\n' | b'\r' | b'\t' | 0x1b)) {
        let input = format!("a{}b", char::from(code));
        assert_eq!(strip_ansi(&input), "ab", "control byte 0x{code:02x}");

        let mut stream = AnsiStripStream::new();
        assert_eq!(stream.strip_chunk(&input), "ab", "control byte 0x{code:02x}");
    }
}

#[test]
fn csi_aborts_on_esc_then_new_sequence_parses() {
    let input = "a\x1b[31\x1b[32mgreen\x1b[0mz";
    assert_eq!(strip_ansi(input), "agreenz");
}

#[test]
fn csi_aborts_on_can_and_sub() {
    let can = format!("a\x1b[31{}b", char::from(CAN));
    let sub = format!("a\x1b[31{}b", char::from(SUB));
    assert_eq!(strip_ansi(&can), "ab");
    assert_eq!(strip_ansi(&sub), "ab");
}

#[test]
fn osc_aborts_on_esc_non_st() {
    let input = "a\x1b]title\x1b[31mred\x1b[0mz";
    assert_eq!(strip_ansi(input), "aredz");
}

#[test]
fn osc_program_status_reports_are_stripped() {
    // Nested OSC 7501 from child output must never reach the terminal:
    // VT Code re-projects children with generic labels instead. Both
    // terminator forms apply; surrounding text survives on both sides.
    let st = "out\x1b]7501;state=working:app=tool:msg=V29ya2luZw==\x1b\\done";
    assert_eq!(strip_ansi(st), "outdone");
    let bel = "out\x1b]7501;state=blocked:kind=permission\x07done";
    assert_eq!(strip_ansi(bel), "outdone");
}

#[test]
fn incomplete_sequence_drops_tail() {
    let input = "text\x1b[31";
    assert_eq!(strip_ansi(input), "text");
}

#[test]
fn ascii_only_incomplete_sequence_drops_tail() {
    // The old ASCII fast path kept the unterminated tail, which leaked raw
    // escape bytes into transcripts when a PTY chunk split a sequence.
    let input = "text\x1b[31";
    assert_eq!(strip_ansi_ascii_only(input), "text");
}

#[test]
fn strips_common_progress_redraw_sequences() {
    // Common pattern for dynamic CLI updates:
    // carriage return + erase line + redraw text.
    let input = "\r\x1b[2KProgress 10%\r\x1b[2KDone\n";
    assert_eq!(strip_ansi(input), "\rProgress 10%\rDone\n");
}

#[test]
fn strips_cursor_navigation_sequences() {
    let input = "left\x1b[1D!\nup\x1b[1Arow";
    assert_eq!(strip_ansi(input), "left!\nuprow");
}

#[test]
fn strip_ansi_bytes_supports_raw_c1_csi() {
    let input = [b'a', 0x9b, b'3', b'1', b'm', b'r', b'e', b'd', 0x9b, b'0', b'm', b'z'];
    let out = super::strip_ansi_bytes(&input);
    assert_eq!(out, b"aredz");
}

#[test]
fn strip_ansi_bytes_supports_raw_c1_osc_and_st() {
    let mut input = b"pre".to_vec();
    input.extend_from_slice(&[0x9d]);
    input.extend_from_slice(b"8;;https://example.com");
    input.extend_from_slice(&[0x9c]);
    input.extend_from_slice(b"link");
    input.extend_from_slice(&[0x9d]);
    input.extend_from_slice(b"8;;");
    input.extend_from_slice(&[0x9c]);
    input.extend_from_slice(b"post");
    let out = super::strip_ansi_bytes(&input);
    assert_eq!(out, b"prelinkpost");
}

#[test]
fn csi_respects_parameter_intermediate_final_grammar() {
    // Parameter bytes ("1;2"), intermediate bytes (" "), then final ("m")
    let input = "a\x1b[1;2 mred\x1b[0mz";
    assert_eq!(strip_ansi(input), "aredz");
}

#[test]
fn malformed_csi_control_byte_lets_next_final_byte_terminate() {
    // Per the ECMA-48/DEC state machine, a C0 control inside CSI is
    // executed but does not abort the sequence. The next byte in 0x40..=0x7e
    // ('v') is therefore the final byte and is consumed with the sequence.
    let malformed = format!("a\x1b[12{}visible", char::from(0x10));
    assert_eq!(strip_ansi(&malformed), "aisible");
}

#[test]
fn boundary_parser_stays_conservative_on_malformed_csi() {
    // Echo suppression relies on the boundary parser not swallowing text
    // that follows a malformed CSI, so it intentionally disagrees with
    // `strip_ansi` about where the sequence ends.
    let malformed = format!("\x1b[12{}visible", char::from(0x10));
    let len = super::parse_ansi_sequence(&malformed).expect("sequence length");
    assert_eq!(malformed.split_at(len).0, "\x1b[12");
    assert_eq!(strip_ansi(&malformed), "isible");
}

#[test]
fn strips_wikipedia_sgr_8bit_color_pattern() {
    let input = "x\x1b[38;5;196mred\x1b[0my";
    assert_eq!(strip_ansi(input), "xredy");
}

#[test]
fn strips_wikipedia_sgr_truecolor_pattern() {
    let input = "x\x1b[48;2;12;34;56mblock\x1b[0my";
    assert_eq!(strip_ansi(input), "xblocky");
}

#[test]
fn strips_wikipedia_osc8_hyperlink_pattern() {
    let input = "go \x1b]8;;https://example.com\x1b\\here\x1b]8;;\x1b\\ now";
    assert_eq!(strip_ansi(input), "go here now");
}

#[test]
fn strips_dec_private_mode_csi() {
    let input = "a\x1b[?25lb\x1b[?25hc";
    assert_eq!(strip_ansi(input), "abc");
}

#[test]
fn strips_mintty_overstrike_mode_sequences() {
    // mintty/VK100 overstrike switching: SGR `8:7` enables overstrike,
    // `28` returns to overwriting mode, and `?20h`/`?20l` are the
    // private-mode forms. All are consumed like any other CSI sequence.
    let input = "a\x1b[8:7mb\x1b[28mc\x1b[?20hd\x1b[?20le";
    assert_eq!(strip_ansi(input), "abcde");
    assert_eq!(strip_ansi_ascii_only(input), "abcde");
}

#[test]
fn strips_three_byte_esc_sequences() {
    // ESC # 8 = DEC screen alignment test
    let input = "a\x1b#8b";
    assert_eq!(strip_ansi(input), "ab");

    // ESC ( B = designate US ASCII as G0
    let input2 = "a\x1b(Bb";
    assert_eq!(strip_ansi(input2), "ab");

    // ESC SP F = 7-bit controls
    let input3 = "a\x1b Fb";
    assert_eq!(strip_ansi(input3), "ab");

    // ESC % G = select UTF-8
    let input4 = "a\x1b%Gb";
    assert_eq!(strip_ansi(input4), "ab");
}

#[test]
fn incomplete_three_byte_esc_sequence_drops_tail() {
    // ESC # at end — incomplete, should not consume past end
    let input = "text\x1b#";
    assert_eq!(strip_ansi(input), "text");
}

/// Reference stripper built from the in-tree boundary parser, independent
/// of `anstream`. Used as the oracle for the delegation refactor.
fn legacy_strip(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let next_esc = bytes[index..]
            .iter()
            .position(|&b| b == b'\x1b')
            .map_or(bytes.len(), |o| index + o);
        for &byte in &bytes[index..next_esc] {
            push_visible_byte(&mut output, byte);
        }
        index = next_esc;
        if index >= bytes.len() {
            break;
        }
        if let Some(len) = parse_ansi_sequence_bytes(&bytes[index..]) {
            index += len;
        } else {
            break;
        }
    }
    String::from_utf8(output).expect("filtering ASCII controls cannot break UTF-8")
}

#[test]
fn anstream_matches_legacy_stripper_on_structured_corpus() {
    let cases = [
        "plain text",
        "a\x1b[31mred\x1b[0mz",
        "\r\x1b[2KProgress 10%\r\x1b[2KDone\n",
        "go \x1b]8;;https://example.com\x1b\\here\x1b]8;;\x1b\\ now",
        "out\x1b]7501;state=working\x07done",
        "a\x1b#8b",
        "a\x1b(Bb",
        "a\x1b Fb",
        "a\x1b%Gb",
        "a\x1b[31\x1b[32mgreen\x1b[0mz",
        "a\u{009b}31mred",
        "x\x1b[38;5;196mred\x1b[0my",
        "a\x1b[?25lb\x1b[?25hc",
        "text\x1b[31",
    ];
    for case in cases {
        assert_eq!(strip_ansi(case), legacy_strip(case), "case {case:?}");
    }
}

#[test]
fn strip_stream_keeps_parser_state_across_split_sequences() {
    let mut stream = AnsiStripStream::new();
    let mut visible = stream.strip_chunk("text\x1b[3");
    // Neither half is a valid sequence on its own; only together do they
    // form SGR. A stateless stripper would leak "31m" into the output.
    visible.push_str(&stream.strip_chunk("1mred\x1b[0mz"));
    assert_eq!(visible, "textredz");

    let mut stream = AnsiStripStream::new();
    let mut visible = stream.strip_chunk("pre\x1b]8;;https://exa");
    visible.push_str(&stream.strip_chunk("mple.com\x1b\\linkpost"));
    assert_eq!(visible, "prelinkpost");
}

#[test]
fn strip_stream_output_is_independent_of_chunk_boundaries() {
    // A C0 control inside CSI is executed, not an abort: the next 0x40..=0x7e
    // byte is the sequence's final byte. Both the boundary detector and
    // anstream must agree, or visible text appears/disappears based on the
    // arbitrary PTY read boundary.
    let whole = "PRE\x1b[31mMID\x1b[12\x10visiblePOST";
    let expected = strip_ansi(whole);
    for split in 0..=whole.len() {
        if !whole.is_char_boundary(split) {
            continue;
        }
        let (first, second) = whole.split_at(split);
        let mut stream = AnsiStripStream::new();
        let mut visible = stream.strip_chunk(first);
        visible.push_str(&stream.strip_chunk(second));
        assert_eq!(visible, expected, "split at byte {split}");
    }
}

#[test]
fn strip_stream_passes_plain_text_through_unchanged() {
    let mut stream = AnsiStripStream::new();
    assert_eq!(stream.strip_chunk("plain text\n"), "plain text\n");
    assert_eq!(stream.strip_chunk("second\rline"), "second\rline");
}

/// The retained suffix is capped, but an overlong OSC string must still
/// not leak its continuation into the transcript when a PTY read splits it.
#[test]
fn strip_stream_handles_overlong_incomplete_sequence_at_chunk_boundary() {
    for terminator in ["\x1b\\", "\x07"] {
        let mut payload = String::from("PRE\x1b]8;;");
        payload.push_str(&"x".repeat(MAX_STRING_SEQUENCE_BYTES + 16));
        payload.push_str(terminator);
        payload.push_str("POST");
        let expected = strip_ansi(&payload);
        assert_eq!(expected, "PREPOST", "terminator {terminator:?}");

        for split in [
            "PRE\x1b]8;;".len() + 8,
            "PRE\x1b]8;;".len() + MAX_STRING_SEQUENCE_BYTES - 1,
            "PRE\x1b]8;;".len() + MAX_STRING_SEQUENCE_BYTES + 8,
            payload.len() - terminator.len(),
        ] {
            let (first, second) = payload.split_at(split);
            let mut stream = AnsiStripStream::new();
            let mut visible = stream.strip_chunk(first);
            assert!(stream.pending.len() <= MAX_STRING_SEQUENCE_BYTES, "retention cap");
            visible.push_str(&stream.strip_chunk(second));
            assert!(stream.pending.is_empty(), "buffer released after terminator");
            assert_eq!(visible, expected, "split at {split}, terminator {terminator:?}");
        }
    }
}

/// A PTY read can end at any byte boundary. Streaming output must match
/// one-shot stripping for every possible split, not just hand-picked ones.
#[test]
fn strip_stream_matches_one_shot_for_every_chunk_boundary() {
    let cases = [
        "a\x1b[31mred\x1b[0mz",
        "go \x1b]8;;https://example.com\x1b\\here\x1b]8;;\x1b\\ now",
        "out\x1b]7501;state=working\x07done",
        "a\x1b#8b",
        "a\x1b(Bb",
        "a\x1b[31\x1b[32mgreen\x1b[0mz",
        "\r\x1b[2KProgress 10%\r\x1b[2KDone\n",
        "text\x1b[31",
        "text\x1b\n ",
        "a\u{009b}31mred",
        "x\x1b[38;5;196mred\x1b[0my",
    ];
    for case in cases {
        let expected = strip_ansi(case);
        for index in 0..=case.len() {
            if !case.is_char_boundary(index) {
                continue;
            }
            let (first, second) = case.split_at(index);
            let mut stream = AnsiStripStream::new();
            let mut visible = stream.strip_chunk(first);
            visible.push_str(&stream.strip_chunk(second));
            visible.push_str(&stream.finish());
            assert_eq!(visible, expected, "split at {index} of {case:?}");
        }
    }
}

#[test]
fn strip_stream_finish_releases_what_a_dangling_escape_executed() {
    // The stream cannot know a held sequence will never complete, so
    // without `finish` the break it executed is lost at the end of input.
    let mut stream = AnsiStripStream::new();
    assert_eq!(stream.strip_chunk("out\x1b\n "), "out");
    assert_eq!(stream.finish(), "\n ");
    assert!(stream.finish().is_empty(), "finish leaves nothing held");
}
