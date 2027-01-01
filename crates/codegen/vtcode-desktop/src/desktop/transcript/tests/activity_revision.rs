//! Activity-only revision regression tests.

use super::*;

#[test]
fn activity_revision_ignores_output_text_deltas() {
    let mut transcript = Transcript::default();
    transcript.push(item(1, "tool", "running"));
    // Establish output presence first: the none→some boundary does change an
    // activity row (`has_output`) and must bump. Everything after it is text.
    transcript.set_output("1", Some("first chunk".into()));
    let activity_before = transcript.activity_revision();
    let revision_before = transcript.revision();

    // A streaming command replaces its captured text on every chunk. The row
    // still has output, so the Activity projection must stay cached.
    transcript.set_output("1", Some("first chunk\nsecond chunk".into()));
    transcript.set_output_truncated("1", true);
    assert_eq!(transcript.activity_revision(), activity_before);
    assert!(transcript.revision() > revision_before, "output consumers still see every delta");

    // The none→some boundary changes `has_output`, which activity rows read.
    let mut transcript = Transcript::default();
    transcript.push(item(1, "tool", "running"));
    let before = transcript.activity_revision();
    transcript.set_output("1", Some("output".into()));
    assert_eq!(transcript.activity_revision(), before + 1);
}

#[test]
fn upsert_output_presence_bumps_activity_revision() {
    // upsert's no-content-change branch attaches output to a row that had
    // none. That crosses the same none→some `has_output` boundary as
    // set_output, so the Activity projection cache must be invalidated too.
    let mut transcript = Transcript::default();
    let row = item(1, "tool", "running");
    transcript.push(row);
    let before = transcript.activity_revision();

    let mut with_output = item(1, "tool", "running");
    with_output.output = Some("captured".into());
    transcript.upsert(with_output);
    assert_eq!(
        transcript.activity_revision(),
        before + 1,
        "upsert crossing none→some output must bump activity_revision",
    );

    // A later text delta on a row that already has output must NOT bump:
    // the Activity projection reads presence, not the captured bytes.
    let after_presence = transcript.activity_revision();
    let mut grown = item(1, "tool", "running");
    grown.output = Some("captured and more".into());
    transcript.upsert(grown);
    assert_eq!(
        transcript.activity_revision(),
        after_presence,
        "output text growth must keep the Activity cache warm",
    );
}

/// Perf pin: many deltas for one streaming row must not parse Markdown per
/// delta. Appends only flag the row dirty; one render-time
/// `prepare_visible` produces the final projections. Also pins
/// `position_by_id` correctness after removal and prepend.
#[test]
fn streaming_deltas_defer_markdown_until_render_preparation() {
    let mut transcript = Transcript::default();
    // ~14 KiB of prose grown in 56-byte deltas, like a fast token stream.
    let chunk = "The quick brown fox jumps over the lazy dog. ";
    for _ in 0..300 {
        transcript.append_text("stream".to_string(), "assistant", "Answer".into(), chunk);
    }
    let row = transcript.get(0).unwrap();
    assert!(row.render_dirty, "appends must defer preparation to render");
    // Only the creating delta was prepared; follow-ups must not re-parse.
    assert_eq!(row.markdown.len(), chunk.len(), "no re-parse may run before render preparation");
    assert_eq!(transcript.prepare_visible(), None);
    let row = transcript.get(0).unwrap();
    assert!(!row.render_dirty);
    assert_eq!(row.markdown.len(), 300 * chunk.len());
    assert!(row.accessibility_text.contains("quick brown fox"));

    // Index correctness across structural mutations.
    let mut indexed = Transcript::default();
    for i in 0..50 {
        indexed.push(item(i, "assistant", "row"));
    }
    assert_eq!(indexed.position_by_id("49"), Some(49));
    assert_eq!(indexed.position_by_id("0"), Some(0));
    indexed.remove("0");
    assert_eq!(indexed.position_by_id("1"), Some(0), "removal shifts later rows");
    assert_eq!(indexed.position_by_id("0"), None);
    let _ = indexed.prepend_prepared(vec![item(1000, "assistant", "head")]);
    assert_eq!(indexed.position_by_id("1000"), Some(0), "prepend reindexes");
    assert_eq!(indexed.position_by_id("1"), Some(1));
}

/// Perf pin: snapshot upserts with changed text must defer the Markdown
/// parse to render, like streaming appends. Intermediate snapshots in one
/// tick are never drawn, so parsing each one is wasted main-thread work.
#[test]
fn snapshot_upserts_defer_markdown_until_render_preparation() {
    let mut transcript = Transcript::default();
    transcript.push(item(1, "assistant", "first snapshot"));
    for text in ["second snapshot", "third snapshot with more text"] {
        transcript.upsert(item(1, "assistant", text));
        let row = transcript.get(0).unwrap();
        assert!(row.render_dirty, "upserts must defer preparation to render");
        assert_eq!(row.text.as_str(), text);
    }
    // No parse ran for either upsert: the swapped-in snapshot still carries
    // empty projections until render preparation.
    assert_eq!(transcript.get(0).unwrap().markdown.as_ref(), "");
    assert_eq!(transcript.prepare_visible(), None);
    let row = transcript.get(0).unwrap();
    assert!(!row.render_dirty);
    assert_eq!(row.markdown.as_ref(), "third snapshot with more text");
    assert_eq!(row.accessibility_text.as_ref(), "third snapshot with more text");
}

/// Regression pin: an unchanged-text upsert landing after a streaming
/// append (same tick, before render) clones the existing row's stale
/// projections. It must carry `render_dirty` over, or `prepare_visible`
/// would skip the row and the stale clone would render forever.
#[test]
fn unchanged_text_upsert_after_append_keeps_projections_dirty() {
    let mut transcript = Transcript::default();
    transcript.push(item(1, "assistant", "base"));
    transcript.append_text("1".to_owned(), "assistant", "title".into(), " plus **bold** tail");
    let appended = transcript.get(0).unwrap();
    assert!(appended.render_dirty, "append defers preparation");
    let full_text = appended.text.to_string();
    let stale_markdown = appended.markdown.clone();
    // Same text as the appended row, so the upsert takes the clone branch.
    transcript.upsert(item(1, "assistant", &full_text));
    let row = transcript.get(0).unwrap();
    assert!(row.render_dirty, "cloned stale projections must stay dirty");
    assert_eq!(row.markdown, stale_markdown, "no parse may run during upsert");
    assert_eq!(transcript.prepare_visible(), None);
    let row = transcript.get(0).unwrap();
    assert!(!row.render_dirty);
    assert_eq!(row.markdown.as_ref(), full_text.as_str());
    assert!(row.accessibility_text.contains("bold"));
}

/// Perf probe (ignored by default): times the streaming hot path —
/// `append_text` + `prepare_visible` — over a full 2,000-row transcript
/// with a long growing Markdown row. Run with `--ignored --nocapture`.
/// Remove once the optimized numbers are recorded in the perf notes.
#[test]
#[ignore = "perf probe: run explicitly with --ignored --nocapture"]
fn perf_probe_streaming_hot_path() {
    use std::time::Instant;

    let mut transcript = Transcript::default();
    // 1,999 settled rows (prepared, clean) + 1 streaming row.
    for i in 0..1_999 {
        transcript.push(item(i, "assistant", "settled **markdown** row with some text"));
    }
    assert_eq!(transcript.prepare_visible(), None);
    transcript.push(item(1_999, "assistant", ""));
    assert_eq!(transcript.prepare_visible(), None);

    // Phase A: 2,000 deltas of ~40 bytes growing one row to ~80KB,
    // preparing once per 64-delta tick (the drain batch size).
    let delta = "streamed **chunk** of markdown text here. ";
    let start = Instant::now();
    for tick in 0..2_000 {
        transcript.append_text("1999".to_owned(), "assistant", "Activity".into(), delta);
        if tick % 64 == 63 {
            let _throttled = transcript.prepare_visible();
        }
        let _ = transcript.take_layout_changes();
    }
    let _throttled = transcript.prepare_visible();
    let append_and_prepare = start.elapsed();

    // Phase B: empty prepare_visible over 2,000 clean rows (the scan cost).
    let start = Instant::now();
    for _ in 0..1_000 {
        let _throttled = transcript.prepare_visible();
    }
    let empty_scan = start.elapsed();

    let row = transcript.get(1_999).unwrap();
    eprintln!(
        "PERF append+prepare(2000 deltas, ~80KB row): {:?} | empty scan x1000: {:?} | row bytes: {} | markdown bytes: {}",
        append_and_prepare,
        empty_scan,
        row.text.len(),
        row.markdown.len(),
    );

    // Phase C: append-only (no prepares) isolates the per-delta full-text
    // copy from the per-tick Markdown re-parse.
    let mut append_only = Transcript::default();
    append_only.push(item(0, "assistant", ""));
    let start = Instant::now();
    for _ in 0..2_000 {
        append_only.append_text("0".to_owned(), "assistant", "Activity".into(), delta);
    }
    eprintln!(
        "PERF append-only(2000 deltas): {:?} | grown row bytes: {}",
        start.elapsed(),
        append_only.get(0).unwrap().text.len(),
    );

    // Phase D: PlanDelta-shaped per-delta work — accepts check, append,
    // and both turn stamps — over a full transcript. The production
    // caller passes role "assistant" (see thread_events PlanDelta), so
    // this mirrors that; a tool-row variant would take the upsert path.
    let mut plan = Transcript::default();
    for i in 0..1_999 {
        plan.push(item(i, "assistant", "settled row"));
    }
    plan.push(item(1_999, "assistant", ""));
    plan.set_item_turn("1999", "turn-1");
    plan.set_item_canonical_turn("1999", "turn-1");
    let start = Instant::now();
    for _ in 0..2_000 {
        let _ = plan.accepts_item_turn("1999", Some("turn-1"));
        plan.append_text("1999".to_owned(), "assistant", "Activity".into(), delta);
        plan.set_item_turn("1999", "turn-1");
        plan.set_item_canonical_turn("1999", "turn-1");
        let _ = plan.take_layout_changes();
    }
    eprintln!(
        "PERF plan-delta-shape(2000 deltas, assistant row): {:?} | row bytes: {}",
        start.elapsed(),
        plan.get(1_999).unwrap().text.len(),
    );
}

/// A long row that grows right after a parse waits for the throttle, and says
/// so: with no later event, nothing else would draw its last text.
#[test]
fn throttled_row_asks_for_another_frame_and_then_shows_its_last_text() {
    let mut transcript = Transcript::default();
    transcript.push(item(1, "assistant", &"word ".repeat(2_000)));
    assert!(transcript.extend_text("1", 10_000, "final"));

    let wait = transcript.prepare_visible().expect("the parse is deferred");
    assert!(wait <= std::time::Duration::from_millis(100));
    assert!(!transcript.get(0).unwrap().markdown.ends_with("final"));

    std::thread::sleep(wait);
    assert_eq!(transcript.prepare_visible(), None);
    assert!(transcript.get(0).unwrap().markdown.ends_with("final"));
}

/// A delta extends only the exact text it was cut from.
#[test]
fn streamed_text_extends_only_at_its_offset() {
    let mut transcript = Transcript::default();
    transcript.push(item(1, "assistant", "h\u{e9}llo"));
    let revision = transcript.revision();
    assert!(!transcript.extend_text("1", 5, " world"), "offsets count bytes, not characters");
    assert!(!transcript.extend_text("1", 7, " world"), "a gap waits for the next snapshot");
    assert!(!transcript.extend_text("2", 0, " world"), "an unknown row is not created");
    assert_eq!(transcript.revision(), revision);
    assert!(transcript.extend_text("1", 6, " world"));
    assert_eq!(transcript.get(0).unwrap().text, "h\u{e9}llo world");
}
