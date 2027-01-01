//! Shared SSE byte-stream pump.
//!
//! Every provider stream repeats the same skeleton: accumulate network chunks,
//! split on SSE event boundaries, extract the `data:` payload, and dispatch it.
//! The byte-buffer bookkeeping — boundary search, UTF-8 slicing, offset
//! arithmetic, and compaction — lives here; provider loops keep their own
//! payload handling, including `yield`.

use std::borrow::Cow;

/// Advance past the next complete SSE event in `buf`, starting at `*offset`,
/// and return the raw event text.
///
/// Returns `None` when no complete event remains. The returned `&str` borrows
/// `buf`, so the caller must finish handling it before mutating the buffer —
/// then call [`drain_and_bound_sse_tail`] once per chunk to drop the consumed
/// prefix and fail closed when the retained tail tops the bound.
///
/// `*offset` is advanced past the event before it is returned, matching the
/// historical behavior where parse failures and `[DONE]` breaks leave the
/// remaining tail buffered for the next chunk.
///
/// Invalid UTF-8 in the stream surfaces as [`std::str::Utf8Error`]; providers
/// either map it into their own error type or `expect` it away, matching
/// their historical behavior.
pub(crate) fn next_sse_event<'a>(buf: &'a [u8], offset: &mut usize) -> Result<Option<&'a str>, std::str::Utf8Error> {
    let Some((split_idx, delimiter_len)) = find_sse_boundary_bytes(buf, *offset) else {
        return Ok(None);
    };
    let event = std::str::from_utf8(&buf[*offset..split_idx])?;
    *offset = split_idx + delimiter_len;
    Ok(Some(event))
}

/// Compact the consumed prefix of `buf` once it dominates the buffer.
///
/// Call once per chunk, after the [`next_sse_event`] loop ends. A prefix
/// smaller than the retained tail is left in place and `*offset` keeps
/// pointing past it: the next chunk appends after the tail, and
/// [`next_sse_event`] resumes from `*offset`, so the retained bytes are
/// never rescanned. Compacting on every chunk instead moves the whole
/// retained tail per chunk — quadratic for a long event arriving in small
/// pieces. The half-buffer threshold keeps total copying linear.
pub(crate) fn drain_consumed_sse(buf: &mut Vec<u8>, offset: &mut usize) {
    debug_assert!(*offset <= buf.len(), "SSE cursor past buffer end");
    if *offset > 0 && *offset * 2 >= buf.len() {
        buf.drain(..*offset);
        *offset = 0;
    }
}

/// [`drain_consumed_sse`] for `String` line pumps (Ollama pull), whose
/// cursor indexes `&str` slices instead of `&[u8]`. Same amortized-linear
/// compaction contract; the caller measures the tail bound on
/// `buf.len() - *offset`.
pub(crate) fn drain_consumed_sse_string(buf: &mut String, offset: &mut usize) {
    debug_assert!(*offset <= buf.len(), "SSE cursor past buffer end");
    if *offset > 0 && *offset * 2 >= buf.len() {
        buf.drain(..*offset);
        *offset = 0;
    }
}

/// Per-chunk pump epilogue: compact the consumed prefix when it dominates,
/// then fail closed when the retained tail tops
/// [`vtcode_commons::http_body::MAX_SSE_TAIL_BYTES`].
///
/// Every SSE pump must call this once per chunk after its
/// [`next_sse_event`] loop: compaction keeps the wire buffer bounded near
/// the retained tail, and the bound stops a peer that never emits an event
/// boundary from growing memory for the stream lifetime. Measured on the
/// retained tail (`buf[*offset..]`) so one large-but-complete event still
/// parses even before compaction runs.
///
/// # Errors
///
/// Returns [`SseTailOverflow`] when the retained tail tops
/// [`vtcode_commons::http_body::MAX_SSE_TAIL_BYTES`]; the caller must abort the stream.
pub(crate) fn drain_and_bound_sse_tail(buf: &mut Vec<u8>, offset: &mut usize) -> Result<(), SseTailOverflow> {
    drain_consumed_sse(buf, offset);
    check_sse_tail_bound(buf.len() - *offset)
}

// The bound lives in `vtcode-commons` so every SSE consumer (this crate, ACP,
// A2A) shares one limit and one overflow type.
#[cfg(test)]
pub(crate) use vtcode_commons::http_body::MAX_SSE_TAIL_BYTES;
pub(crate) use vtcode_commons::http_body::{SseTailOverflow, check_sse_tail_bound};

#[inline]
pub(crate) fn extract_data_payload<'a>(event: &'a str) -> Option<Cow<'a, str>> {
    // For the common single `data:` line case, return a borrowed slice to
    // avoid allocating a String per SSE event. Multi-line events are joined
    // with `\n` as before, requiring an owned String.
    let mut first: Option<&'a str> = None;
    let mut out = String::new();

    for raw_line in event.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with(':') {
            continue;
        }

        if let Some(value) = line.strip_prefix("data:") {
            let trimmed = value.trim_start();
            if let Some(first_val) = first {
                // Second+ data: line — join into the owned buffer.
                if out.is_empty() {
                    out.push_str(first_val);
                }
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(trimmed);
            } else {
                first = Some(trimmed);
            }
        }
    }

    if !out.is_empty() {
        return Some(Cow::Owned(out));
    }
    // Single data: line — return the borrowed slice (None if empty, matching
    // the original behaviour where an empty `out` yields `None`).
    first.filter(|s| !s.is_empty()).map(Cow::Borrowed)
}

#[inline]
#[cfg(test)]
pub(super) fn find_sse_boundary(buffer: &str) -> Option<(usize, usize)> {
    let newline_boundary = buffer.find("\n\n").map(|idx| (idx, 2));
    let carriage_boundary = buffer.find("\r\n\r\n").map(|idx| (idx, 4));

    match (newline_boundary, carriage_boundary) {
        (Some((n_idx, n_len)), Some((c_idx, c_len))) => {
            if n_idx <= c_idx {
                Some((n_idx, n_len))
            } else {
                Some((c_idx, c_len))
            }
        }
        (Some(boundary), None) => Some(boundary),
        (None, Some(boundary)) => Some(boundary),
        (None, None) => None,
    }
}

#[inline]
pub(crate) fn find_sse_boundary_bytes(buffer: &[u8], offset: usize) -> Option<(usize, usize)> {
    let data = &buffer[offset..];
    // Stop at the first delimiter of either kind. Searching the entire tail
    // for the other kind on every event makes a single-ending burst quadratic.
    data.windows(2).enumerate().find_map(|(index, pair)| match pair {
        b"\n\n" => Some((offset + index, 2)),
        b"\r\n" if data.get(index..index + 4) == Some(b"\r\n\r\n") => Some((offset + index, 4)),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::{drain_consumed_sse, extract_data_payload, find_sse_boundary, find_sse_boundary_bytes, next_sse_event};

    #[test]
    fn byte_boundaries_match_string_search_at_every_offset() {
        // Exhaustively cover overlapping, mixed and incomplete delimiters.
        for length in 0..=8 {
            for mut ordinal in 0..3_usize.pow(length) {
                let mut text = String::new();
                for _ in 0..length {
                    text.push(['x', '\r', '\n'][ordinal % 3]);
                    ordinal /= 3;
                }
                for offset in 0..=text.len() {
                    let expected = [("\n\n", 2), ("\r\n\r\n", 4)]
                        .into_iter()
                        .filter_map(|(delimiter, size)| {
                            text[offset..].find(delimiter).map(|index| (offset + index, size))
                        })
                        .min_by_key(|(index, _)| *index);
                    assert_eq!(find_sse_boundary_bytes(text.as_bytes(), offset), expected, "{text:?} at {offset}");
                }
            }
        }
    }

    #[test]
    fn mixed_unicode_events_survive_every_byte_split() {
        let stream = "data: café\r\n\r\ndata: 東京\n\n\r\n\r\ndata: tail".as_bytes();
        for split in 0..=stream.len() {
            let mut buffer = Vec::new();
            let mut offset = 0;
            let mut events = Vec::new();
            for chunk in [&stream[..split], &stream[split..]] {
                buffer.extend_from_slice(chunk);
                while let Some(event) = next_sse_event(&buffer, &mut offset).expect("complete UTF-8 event") {
                    events.push(event.to_owned());
                }
                drain_consumed_sse(&mut buffer, &mut offset);
            }
            assert_eq!(events, ["data: café", "data: 東京", ""]);
            // Deferred compaction may leave the consumed prefix buffered;
            // the invariant is the retained tail, not the physical layout.
            assert_eq!(&buffer[offset..], b"data: tail");
            assert!(offset <= buffer.len());
        }
    }

    #[test]
    fn invalid_event_does_not_consume_its_boundary() {
        let buffer = b"data: valid\n\ndata: \xff\r\n\r\ndata: later\n\n";
        let mut offset = 0;
        assert_eq!(next_sse_event(buffer, &mut offset).unwrap(), Some("data: valid"));
        let failed_offset = offset;
        assert!(next_sse_event(buffer, &mut offset).is_err());
        assert_eq!(offset, failed_offset);
    }

    /// Drive one chunk through the pump, collecting raw event text.
    fn collect(buf: &mut Vec<u8>, offset: &mut usize, chunk: &str) -> Vec<String> {
        buf.extend_from_slice(chunk.as_bytes());
        let mut events = Vec::new();
        while let Some(event) = next_sse_event(buf, offset).expect("valid utf-8 stream data") {
            events.push(event.to_string());
        }
        drain_consumed_sse(buf, offset);
        events
    }

    #[test]
    fn pumps_events_across_chunk_boundaries() {
        let mut buf = Vec::new();
        let mut offset = 0usize;
        let events = collect(&mut buf, &mut offset, "data: {\"a\":1}\n\n: keep-alive\n\ndata: {\"b\":2}\n\n");
        assert_eq!(events, ["data: {\"a\":1}", ": keep-alive", "data: {\"b\":2}"]);
        assert_eq!(offset, 0);
        assert!(buf.is_empty());
    }

    #[test]
    fn splits_events_arriving_midway_across_chunks() {
        let mut buf = Vec::new();
        let mut offset = 0usize;
        let first = collect(&mut buf, &mut offset, "data: {\"a\"");
        assert!(first.is_empty());
        let second = collect(&mut buf, &mut offset, ":1}\n\ndata: x\n\n");
        assert_eq!(second, ["data: {\"a\":1}", "data: x"]);
    }

    #[test]
    fn buffer_stays_bounded_to_unprocessed_tail() {
        let mut buf = Vec::new();
        let mut offset = 0usize;
        let _ = collect(&mut buf, &mut offset, "data: one\n\ndata: two\n\n");
        let _ = collect(&mut buf, &mut offset, "data: thr");
        assert_eq!(buf, b"data: thr");
        assert_eq!(offset, 0);
    }

    #[test]
    fn event_borrow_ends_before_drain_and_body_can_break() {
        let buf = b"data: a\n\ndata: b\n\n".to_vec();
        let mut offset = 0usize;
        let mut seen = Vec::new();
        while let Some(event) = next_sse_event(&buf, &mut offset).expect("valid utf-8 stream data") {
            seen.push(event.to_string());
            if seen.len() == 1 {
                // Historical `[DONE]`-style break: offset already advanced,
                // the second event stays buffered for the next chunk.
                break;
            }
        }
        assert_eq!(seen, ["data: a"]);
        assert_eq!(offset, 9);
    }

    #[test]
    fn extract_data_payload_merges_lines() {
        let event = ": keep-alive\n".to_string() + "data: {\"a\":1}\n" + "data: {\"b\":2}\n";
        let payload = extract_data_payload(&event);
        assert_eq!(payload.as_deref(), Some("{\"a\":1}\n{\"b\":2}"));
    }

    #[test]
    fn find_sse_boundary_prefers_newline() {
        let buffer = "data: foo\n\nrest";
        assert_eq!(find_sse_boundary(buffer), Some((9, 2)));
    }

    #[test]
    fn sse_tail_bound_accepts_at_most_max_bytes() {
        use super::{MAX_SSE_TAIL_BYTES, SseTailOverflow, check_sse_tail_bound};

        for accepted in [0, 1, MAX_SSE_TAIL_BYTES - 1, MAX_SSE_TAIL_BYTES] {
            assert_eq!(check_sse_tail_bound(accepted), Ok(()), "retained {accepted}");
        }
        assert_eq!(
            check_sse_tail_bound(MAX_SSE_TAIL_BYTES + 1),
            Err(SseTailOverflow { retained_bytes: MAX_SSE_TAIL_BYTES + 1 })
        );
    }

    #[test]
    fn sse_tail_overflow_names_the_bound_and_retained_bytes() {
        use super::{MAX_SSE_TAIL_BYTES, check_sse_tail_bound};

        let overflow = check_sse_tail_bound(MAX_SSE_TAIL_BYTES + 41).expect_err("must trip over the cap");
        let message = overflow.to_string();
        assert!(message.contains(&MAX_SSE_TAIL_BYTES.to_string()), "{message}");
        assert!(message.contains(&(MAX_SSE_TAIL_BYTES + 41).to_string()), "{message}");
    }

    #[test]
    fn drain_and_bound_consumes_first_then_enforces_the_bound() {
        use super::{MAX_SSE_TAIL_BYTES, SseTailOverflow, drain_and_bound_sse_tail};

        // Drain first: one complete event plus a partial tail that together top
        // the cap still pass, because the consumed event is not retained.
        let mut buf = b"data: one\n\n".to_vec();
        let pad = vec![b'x'; MAX_SSE_TAIL_BYTES - buf.len()];
        buf.extend_from_slice(&pad);
        let mut offset = 0usize;
        assert_eq!(next_sse_event(&buf, &mut offset).expect("utf-8"), Some("data: one"));
        assert!(drain_and_bound_sse_tail(&mut buf, &mut offset).is_ok());
        // Deferred compaction may leave the consumed prefix buffered; the
        // invariant is the retained tail, not the physical buffer layout.
        assert_eq!(buf.len() - offset, MAX_SSE_TAIL_BYTES - 11);
        assert!(buf[offset..].iter().all(|&b| b == b'x'));
        assert!(offset <= buf.len());

        // Without a boundary the whole tail is retained, so the bound trips:
        // the (MAX - 11)-byte tail plus 12 more tops the cap by one.
        buf.extend_from_slice(&[b'x'; 12]);
        assert_eq!(
            drain_and_bound_sse_tail(&mut buf, &mut offset),
            Err(SseTailOverflow { retained_bytes: MAX_SSE_TAIL_BYTES + 1 })
        );
        assert_eq!(buf.len() - offset, MAX_SSE_TAIL_BYTES + 1);
    }

    /// Deterministic pseudo-random sweep (no new dependency): an LCG drives
    /// chunk sizes, event sizes, and drain points. Invariants must hold for
    /// every generated stream: events round-trip verbatim and in order, the
    /// retained tail is exactly the unconsumed suffix, and the cursor never
    /// passes the buffer end.
    #[test]
    fn drain_invariants_hold_for_generated_streams() {
        use super::drain_and_bound_sse_tail;

        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = move || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 33) as usize
        };

        for case in 0..256 {
            let event_count = next() % 9;
            let mut expected: Vec<String> = Vec::new();
            let mut stream: Vec<u8> = Vec::new();
            let mut delim_lens: Vec<usize> = Vec::new();
            for _ in 0..event_count {
                let body_len = next() % 40;
                let body: String = (0..body_len).map(|_| (b'a' + (next() % 26) as u8) as char).collect();
                let event = format!("data: {body}");
                let delimiter = if next() % 2 == 0 { "\n\n" } else { "\r\n\r\n" };
                stream.extend_from_slice(event.as_bytes());
                stream.extend_from_slice(delimiter.as_bytes());
                expected.push(event);
                delim_lens.push(delimiter.len());
            }
            let tail: Vec<u8> = (0..next() % 24).map(|_| b'x').collect();
            stream.extend_from_slice(&tail);

            let mut buf: Vec<u8> = Vec::new();
            let mut offset = 0usize;
            let mut seen: Vec<String> = Vec::new();
            let mut consumed = 0usize;
            let mut seen_index = 0usize;
            let mut pos = 0usize;
            while pos < stream.len() {
                let take = (next() % 17 + 1).min(stream.len() - pos);
                buf.extend_from_slice(&stream[pos..pos + take]);
                pos += take;
                while let Some(event) = next_sse_event(&buf, &mut offset).expect("generated stream is valid UTF-8") {
                    seen.push(event.to_owned());
                    consumed += event.len() + delim_lens[seen_index];
                    seen_index += 1;
                }
                assert!(offset <= buf.len(), "case {case}: cursor past buffer end");
                drain_and_bound_sse_tail(&mut buf, &mut offset).expect("generated tails stay under the cap");
                assert!(offset <= buf.len(), "case {case}: cursor past buffer end after drain");
                assert_eq!(
                    &buf[offset..],
                    &stream[consumed..pos],
                    "case {case}: retained bytes diverge from the unconsumed stream suffix"
                );
            }
            assert_eq!(seen, expected, "case {case}: events must round-trip verbatim and in order");
        }
    }

    /// The bound is measured on the retained tail, not the raw buffer: a
    /// consumed prefix larger than the cap must not trip it while the tail
    /// itself stays under the cap, even when compaction is deferred.
    #[test]
    fn tail_bound_measures_retained_tail_not_consumed_prefix() {
        use super::{MAX_SSE_TAIL_BYTES, drain_and_bound_sse_tail};

        // Consumed event + tail that together exceed the cap by the event.
        let mut buf = b"data: one\n\n".to_vec();
        let pad = vec![b'x'; MAX_SSE_TAIL_BYTES - buf.len()];
        buf.extend_from_slice(&pad);
        let mut offset = 0usize;
        assert_eq!(next_sse_event(&buf, &mut offset).expect("utf-8"), Some("data: one"));
        assert!(drain_and_bound_sse_tail(&mut buf, &mut offset).is_ok());

        // A retained tail one byte over the cap trips with the tail length,
        // even with a consumed prefix still buffered ahead of it.
        let mut buf = b"data: one\n\n".to_vec();
        buf.extend_from_slice(&vec![b'x'; MAX_SSE_TAIL_BYTES + 1]);
        let mut offset = 0usize;
        assert_eq!(next_sse_event(&buf, &mut offset).expect("utf-8"), Some("data: one"));
        assert_eq!(
            drain_and_bound_sse_tail(&mut buf, &mut offset),
            Err(super::SseTailOverflow { retained_bytes: MAX_SSE_TAIL_BYTES + 1 })
        );
    }
}
