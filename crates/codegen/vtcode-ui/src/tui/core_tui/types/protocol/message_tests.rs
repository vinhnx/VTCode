use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;
use vtcode_commons::diagnostics::{Diagnostic, DiagnosticSeverity};
use vtcode_commons::ui_protocol::{
    InlineLinkRange, InlineLinkTarget, InlineMessageKind, InlineSegment, InlineTextStyle, InlineTranscriptLine,
};

use super::{InlineCommand, InlineHandle};

#[test]
fn handle_preserves_message_payloads() {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let style = Arc::new(InlineTextStyle::default());
    let first = InlineSegment { text: "first".into(), style: style.clone() };
    let second = InlineSegment { text: "second".into(), style: style.clone() };
    let link_rows = vec![
        vec![InlineLinkRange {
            start: 1,
            end: 4,
            target: InlineLinkTarget::Url("https://example.com/first".into()),
        }],
        Vec::new(),
    ];
    handle.append_line(InlineMessageKind::Agent, vec![first.clone(), second.clone()]);
    handle.append_pasted_message(InlineMessageKind::Info, "left\nright".into(), 42);
    handle.inline(InlineMessageKind::Tool, second.clone());
    handle.replace_last(2, InlineMessageKind::Error, vec![vec![first.clone()], Vec::new()]);
    handle.replace_last_with_links(
        1,
        InlineMessageKind::Warning,
        vec![vec![second.clone()], Vec::new()],
        link_rows.clone(),
    );

    match receiver.try_recv().expect("append") {
        InlineCommand::AppendLine { kind, segments } => {
            assert_eq!(kind, InlineMessageKind::Agent);
            assert_eq!(segments.iter().map(|segment| segment.text.as_str()).collect::<Vec<_>>(), ["first", "second"]);
            assert!(segments.iter().all(|segment| Arc::ptr_eq(&segment.style, &style)));
        }
        _ => panic!("expected AppendLine"),
    }
    match receiver.try_recv().expect("paste") {
        InlineCommand::AppendPastedMessage { kind, text, line_count } => {
            assert_eq!(kind, InlineMessageKind::Info);
            assert_eq!(text, "left\nright");
            assert_eq!(line_count, 42);
        }
        _ => panic!("expected AppendPastedMessage"),
    }
    match receiver.try_recv().expect("inline") {
        InlineCommand::Inline { kind, segment } => {
            assert_eq!(kind, InlineMessageKind::Tool);
            assert_eq!(segment.text, "second");
            assert!(Arc::ptr_eq(&segment.style, &style));
        }
        _ => panic!("expected Inline"),
    }
    match receiver.try_recv().expect("replace") {
        InlineCommand::ReplaceLast { count, kind, lines, link_ranges } => {
            assert_eq!(count, 2);
            assert_eq!(kind, InlineMessageKind::Error);
            assert_eq!(lines.len(), 2);
            assert_eq!(lines[0][0].text, "first");
            assert!(Arc::ptr_eq(&lines[0][0].style, &style));
            assert!(lines[1].is_empty());
            assert!(link_ranges.is_none());
        }
        _ => panic!("expected ReplaceLast without links"),
    }
    match receiver.try_recv().expect("replace links") {
        InlineCommand::ReplaceLast { count, kind, lines, link_ranges } => {
            assert_eq!(count, 1);
            assert_eq!(kind, InlineMessageKind::Warning);
            assert_eq!(lines.len(), 2);
            assert_eq!(lines[0][0].text, "second");
            assert!(lines[1].is_empty());
            assert_eq!(link_ranges, Some(link_rows));
        }
        _ => panic!("expected ReplaceLast with links"),
    }
    handle.replace_last_with_links(0, InlineMessageKind::Info, Vec::new(), Vec::new());
    assert!(matches!(receiver.try_recv().expect("empty linked replacement"),
        InlineCommand::ReplaceLast { count: 0, link_ranges: Some(links), lines, .. }
        if links.is_empty() && lines.is_empty()));
    handle.append_lines(vec![
        InlineTranscriptLine {
            kind: InlineMessageKind::User,
            segments: vec![first.clone()],
        },
        InlineTranscriptLine {
            kind: InlineMessageKind::Info,
            segments: Vec::new(),
        },
    ]);
    match receiver.try_recv().expect("append lines") {
        InlineCommand::AppendLines { lines } => {
            assert_eq!(lines.len(), 2);
            assert_eq!(lines[0].kind, InlineMessageKind::User);
            assert_eq!(lines[0].segments[0].text, "first");
            assert!(Arc::ptr_eq(&lines[0].segments[0].style, &style));
            assert_eq!(lines[1].kind, InlineMessageKind::Info);
            assert!(lines[1].segments.is_empty());
        }
        _ => panic!("expected AppendLines"),
    }
    assert!(matches!(receiver.try_recv(), Err(mpsc::error::TryRecvError::Empty)));

    // The runner drain coalesces adjacent appends in place, keeping
    // the line order and folding into an existing batch.
    let mut merged = InlineCommand::AppendLine {
        kind: InlineMessageKind::Agent,
        segments: vec![first.clone()],
    };
    assert!(
        merged
            .absorb_append(InlineCommand::AppendLine {
                kind: InlineMessageKind::Info,
                segments: vec![second.clone()],
            })
            .is_ok()
    );
    assert!(
        merged
            .absorb_append(InlineCommand::AppendLine {
                kind: InlineMessageKind::User,
                segments: Vec::new(),
            })
            .is_ok()
    );
    match &merged {
        InlineCommand::AppendLines { lines } => {
            assert_eq!(lines.len(), 3);
            assert_eq!(lines[0].kind, InlineMessageKind::Agent);
            assert_eq!(lines[1].kind, InlineMessageKind::Info);
            assert_eq!(lines[1].segments[0].text, "second");
            assert_eq!(lines[2].kind, InlineMessageKind::User);
            assert!(lines[2].segments.is_empty());
        }
        _ => panic!("expected merged AppendLines"),
    }
    // A non-append command is never absorbed; it separates runs and
    // comes back unchanged so the drain can handle it in order.
    let unmerged = merged
        .absorb_append(InlineCommand::Inline {
            kind: InlineMessageKind::Tool,
            segment: second.clone(),
        })
        .expect_err("non-append command must not merge");
    assert!(matches!(unmerged, InlineCommand::Inline { .. }));
    assert!(matches!(&merged, InlineCommand::AppendLines { lines } if lines.len() == 3));
}

#[test]
fn diagnostic_observer_preserves_order_and_isolation() {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let clone = handle.clone();
    let captured = Arc::new(Mutex::new(Vec::<Diagnostic>::new()));
    let evidence = Arc::clone(&captured);
    handle
        .set_diagnostic_sink(Arc::new(move |diagnostic| {
            evidence.lock().unwrap().push(diagnostic.clone());
            Ok(())
        }))
        .unwrap();
    let segment = |text: &str| InlineSegment {
        text: text.into(),
        style: Arc::new(InlineTextStyle::default()),
    };
    clone.append_line(InlineMessageKind::Warning, vec![segment("Visible warning\npassword=direct-ui-private-secret")]);
    let InlineCommand::Diagnostic(diagnostic) = receiver.try_recv().unwrap() else {
        panic!("canonical warning");
    };
    assert_eq!(diagnostic.summary, "Visible warning");
    assert!(!diagnostic.agent_details.contains("direct-ui-private-secret"));
    assert_eq!(captured.lock().unwrap().len(), 1, "cloned handles share one session observer");
    clone.diagnostic(*diagnostic.clone());
    assert!(matches!(receiver.try_recv().unwrap(), InlineCommand::Diagnostic(_)));
    assert_eq!(captured.lock().unwrap().len(), 1, "identical state persists once");
    handle.present_diagnostic(*diagnostic.clone());
    assert!(matches!(receiver.try_recv().unwrap(), InlineCommand::Diagnostic(_)));
    assert_eq!(captured.lock().unwrap().len(), 1, "presentation and restore never re-emit");
    handle.append_lines(vec![
        InlineTranscriptLine {
            kind: InlineMessageKind::Agent,
            segments: vec![segment("before")],
        },
        InlineTranscriptLine {
            kind: InlineMessageKind::Error,
            segments: vec![segment("failure")],
        },
        InlineTranscriptLine {
            kind: InlineMessageKind::Info,
            segments: vec![segment("after help")],
        },
    ]);
    assert!(
        matches!(receiver.try_recv().unwrap(), InlineCommand::AppendLines { lines } if lines[0].segments[0].text == "before")
    );
    assert!(
        matches!(receiver.try_recv().unwrap(), InlineCommand::Diagnostic(d) if d.severity == DiagnosticSeverity::Error)
    );
    assert!(
        matches!(receiver.try_recv().unwrap(), InlineCommand::AppendLines { lines } if lines[0].segments[0].text == "after help")
    );
    clone
        .set_diagnostic_sink(Arc::new(|_| anyhow::bail!("password=sink-private-secret")))
        .unwrap();
    handle.append_pasted_message(InlineMessageKind::Error, "Summary stays visible".into(), 1);
    let InlineCommand::Diagnostic(failed) = receiver.try_recv().unwrap() else {
        panic!("failed persistence retains summary");
    };
    assert_eq!(failed.summary, "Summary stays visible");
    assert!(failed.agent_details.contains("Diagnostic persistence failed"));
    assert!(!failed.agent_details.contains("sink-private-secret"));
    let (other_sender, mut other_receiver) = mpsc::unbounded_channel();
    let other = InlineHandle::new_for_tests(other_sender);
    other.append_line(InlineMessageKind::Warning, vec![segment("Other session warning")]);
    let InlineCommand::Diagnostic(other) = other_receiver.try_recv().unwrap() else {
        panic!("isolated session diagnostic");
    };
    assert!(other.agent_details.is_empty(), "observer failure cannot leak across sessions");
}
