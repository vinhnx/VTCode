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
    transcript.prepare_visible();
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
        assert_eq!(row.text.as_ref(), text);
    }
    // No parse ran for either upsert: the swapped-in snapshot still carries
    // empty projections until render preparation.
    assert_eq!(transcript.get(0).unwrap().markdown.as_ref(), "");
    transcript.prepare_visible();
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
    transcript.prepare_visible();
    let row = transcript.get(0).unwrap();
    assert!(!row.render_dirty);
    assert_eq!(row.markdown.as_ref(), full_text.as_str());
    assert!(row.accessibility_text.contains("bold"));
}
