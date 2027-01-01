use super::*;
use crate::desktop::view::NoticeSeverity;
use vtcode_exec_events::{Diagnostic, DiagnosticSeverity, ReasoningItem, ThreadItem, ThreadItemDetails};

fn diagnostic_item(id: &str, details: &str, severity: DiagnosticSeverity) -> ThreadItem {
    diagnostic_item_with_code(id, details, severity, "tool.execution_failed")
}

fn diagnostic_item_with_code(id: &str, details: &str, severity: DiagnosticSeverity, code: &str) -> ThreadItem {
    ThreadItem {
        id: id.into(),
        context: None,
        details: ThreadItemDetails::Reasoning(Box::new(ReasoningItem {
            text: "Tool 'task_tracker' failed.".into(),
            stage: Some("diagnosis".into()),
            diagnostic: Some(Box::new(Diagnostic {
                severity,
                code: code.into(),
                summary: "Tool 'task_tracker' failed.".into(),
                agent_details: details.into(),
                correlation_id: id.into(),
                actions: Vec::new(),
            })),
        })),
    }
}

fn set_communication_style(view: &mut DesktopView, style: &str) {
    view.configuration = Some(
        serde_json::from_value(json!({
            "provider": "openai", "model": "test", "authenticated": true, "credentialSetupCommand": "",
            "sharedUi": {"theme": "ciapre", "communicationStyle": style}
        }))
        .expect("test configuration parses"),
    );
}

#[gpui_kit::test]
fn reasoning_diagnostic_projects_to_collapsible_notice(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let item = diagnostic_item(
        "tool-diagnosis:task-tracker",
        "Likely cause: duplicate create.\nEvidence: two create calls in one batch.",
        DiagnosticSeverity::Warning,
    );
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            // Routine incidents paint under Verbose; Balanced coverage lives
            // in the style-matrix test below.
            set_communication_style(view, "verbose");
            view.update_runtime_item(&item);
        });
        window.render_frame(cx);

        let row = view
            .read(cx)
            .transcript
            .items()
            .find(|row| row.id == "tool-diagnosis:task-tracker")
            .cloned()
            .expect("diagnostic projects a transcript row");
        assert!(row.is_notice(), "a diagnostic payload renders as a severity notice");
        assert_eq!(row.title.as_str(), "Tool 'task_tracker' failed.");
        assert!(!row.expanded, "diagnostic details start collapsed");
        assert!(row.text.contains("duplicate create"), "collapsed rows retain the details payload");

        let toggle = window.find("notice-details-tool-diagnosis:task-tracker");
        assert_eq!(toggle.role(), Some(gpui_kit::Role::Button));
        let header = window.find("notice-header-tool-diagnosis:task-tracker").bounds();
        let toggle_bounds = toggle.bounds();
        assert!(
            toggle_bounds.origin.y >= header.origin.y && toggle_bounds.bottom() <= header.bottom(),
            "details toggle shares the title row: toggle={toggle_bounds:?} header={header:?}"
        );
        let header_right = header.origin.x + header.size.width;
        let toggle_right = toggle_bounds.origin.x + toggle_bounds.size.width;
        assert!(
            toggle_right >= header_right - px(1.) && toggle_right <= header_right + px(1.),
            "details toggle docks at the header trailing edge: toggle={toggle_bounds:?} header={header:?}"
        );
        assert_eq!(
            window.find("notice-text-tool-diagnosis:task-tracker").label(),
            Some("Likely cause: duplicate create."),
            "collapsed notice shows only the lead line"
        );
        let header_before = window.find("notice-header-tool-diagnosis:task-tracker").bounds();
        window.click("notice-details-tool-diagnosis:task-tracker", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("notice-header-tool-diagnosis:task-tracker").bounds(),
            header_before,
            "expanding must not move the icon/title/CTA row"
        );
        assert!(
            view.read(cx)
                .transcript
                .items()
                .find(|row| row.id == "tool-diagnosis:task-tracker")
                .is_some_and(|row| row.expanded),
            "clicking Show details expands the notice"
        );
        assert!(
            window.try_find("notice-details-body-tool-diagnosis:task-tracker").is_some(),
            "expanded notices render the details body"
        );
        assert!(
            window
                .find("notice-tool-diagnosis:task-tracker")
                .label()
                .is_some_and(|label| label.contains("duplicate create")),
            "the notice exposes the details to assistive tech"
        );

        // A streaming update refreshes the payload without collapsing it.
        view.update(cx, |view, _| {
            view.update_runtime_item(&diagnostic_item(
                "tool-diagnosis:task-tracker",
                "Likely cause: duplicate create. Attempts: 2.",
                DiagnosticSeverity::Warning,
            ));
        });
        let row = view
            .read(cx)
            .transcript
            .items()
            .find(|row| row.id == "tool-diagnosis:task-tracker")
            .cloned()
            .expect("diagnostic row survives updates");
        assert!(row.expanded, "streaming updates preserve expansion");
        assert!(row.text.contains("Attempts: 2"), "streaming updates refresh the details");
    })
    .unwrap();
}

#[gpui_kit::test]
fn short_diagnostic_renders_full_markdown_without_a_details_toggle(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            set_communication_style(view, "verbose");
            view.update_runtime_item(&diagnostic_item(
                "short-markdown",
                "Command: `cargo check`",
                DiagnosticSeverity::Warning,
            ));
        });
        window.render_frame(cx);

        assert!(window.try_find("notice-details-body-short-markdown").is_some());
        assert!(window.try_find("notice-details-short-markdown").is_none());
        assert!(
            window.try_find("notice-text-short-markdown").is_none(),
            "a complete diagnostic should use the Markdown body rather than the literal preview"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn reasoning_diagnostic_severity_maps_to_notice_tone(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            set_communication_style(view, "verbose");
            view.update_runtime_item(&diagnostic_item("diag-err", "boom.", DiagnosticSeverity::Error));
            view.update_runtime_item(&diagnostic_item("diag-info", "fyi.", DiagnosticSeverity::Info));
        });
        window.render_frame(cx);

        for (id, expected) in [("diag-err", NoticeSeverity::Error), ("diag-info", NoticeSeverity::Info)] {
            let row = view
                .read(cx)
                .transcript
                .items()
                .find(|row| row.id == id)
                .cloned()
                .unwrap_or_else(|| panic!("{id} projects a transcript row"));
            assert!(row.is_notice(), "{id} renders as a severity notice");
            assert_eq!(row.notice_severity, expected, "{id} keeps its diagnostic tone");
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn diagnostic_projection_follows_communication_style(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    // (style, code, projects): routine incidents stay out under Balanced and
    // Quiet; command incidents collapse under Quiet; Verbose shows everything.
    for (style, code, projects) in [
        ("balanced", "tool.execution_failed", false),
        ("balanced", "tool.command_failed", true),
        ("balanced", "tool.policy_denied", true),
        ("balanced", "provider.retry_stopped", true),
        ("quiet", "tool.execution_failed", false),
        ("quiet", "tool.command_failed", false),
        ("quiet", "tool.policy_denied", true),
        ("verbose", "tool.execution_failed", true),
        ("verbose", "provider.retrying", true),
    ] {
        let id = format!("style-{style}-{code}");
        cx.update_window(window, |_, _, cx| {
            view.update(cx, |view, _| {
                set_communication_style(view, style);
                view.update_runtime_item(&diagnostic_item_with_code(
                    &id,
                    "Observed: something failed.",
                    DiagnosticSeverity::Warning,
                    code,
                ));
            });
            let projected = view.read(cx).transcript.items().any(|row| row.id == id);
            assert_eq!(projected, projects, "{style} must treat {code} as projected={projects}");
        })
        .unwrap();
    }
    // Absent projection (older services) falls back to Balanced.
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, _| {
            view.configuration = None;
            view.update_runtime_item(&diagnostic_item(
                "style-fallback",
                "Observed: something failed.",
                DiagnosticSeverity::Warning,
            ));
        });
        assert!(
            view.read(cx).transcript.items().all(|row| row.id != "style-fallback"),
            "missing projection must behave as Balanced"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn silent_update_clears_a_stale_visible_notice_row(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, _| {
            set_communication_style(view, "verbose");
            view.update_runtime_item(&diagnostic_item(
                "stale-notice",
                "Observed: something failed.",
                DiagnosticSeverity::Warning,
            ));
        });
        assert!(
            view.read(cx).transcript.items().any(|row| row.id == "stale-notice"),
            "verbose projects the routine incident"
        );
        view.update(cx, |view, _| {
            set_communication_style(view, "balanced");
            view.update_runtime_item(&diagnostic_item(
                "stale-notice",
                "Observed: something failed again.",
                DiagnosticSeverity::Warning,
            ));
        });
        assert!(
            view.read(cx).transcript.items().all(|row| row.id != "stale-notice"),
            "a silent update must not leave a stale visible row"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn expanded_diagnostic_details_render_evidence_as_markdown(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            set_communication_style(view, "verbose");
            view.update_runtime_item(&diagnostic_item(
                "diag-markdown",
                "Observed: exit 1\n\n```text\nattempts=3\n```",
                DiagnosticSeverity::Warning,
            ));
        });
        window.render_frame(cx);
        window.click("notice-details-diag-markdown", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("notice-details-body-diag-markdown").is_some(),
            "expanded notices render the details body"
        );
        assert!(
            window
                .find("notice-diag-markdown")
                .label()
                .is_some_and(|label| label.contains("attempts=3")),
            "expanded evidence exposes fenced details to assistive tech"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn reasoning_without_diagnostic_keeps_reasoning_role(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let item = ThreadItem {
        id: "planning-thought".into(),
        context: None,
        details: ThreadItemDetails::Reasoning(Box::new(ReasoningItem {
            text: "Considering two approaches.".into(),
            stage: Some("analysis".into()),
            diagnostic: None,
        })),
    };
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.update_runtime_item(&item);
        });
        window.render_frame(cx);

        let row = view
            .read(cx)
            .transcript
            .items()
            .find(|row| row.id == "planning-thought")
            .cloned()
            .expect("reasoning projects a transcript row");
        assert!(row.is_reasoning(), "payload-less reasoning keeps its subordinate role");
        assert!(!row.is_assistant(), "reasoning is not assistant prose");
        assert!(
            window.try_find("message-body-planning-thought").is_some(),
            "payload-less reasoning still renders its summary text"
        );
        assert!(
            window.try_find("notice-details-planning-thought").is_none(),
            "payload-less reasoning offers no details toggle"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_failed_request_reads_as_text_and_is_reported_once(cx: &mut TestAppContext) {
    use vtcode_exec_events::{ThreadEvent, TurnFailedEvent, VersionedThreadEvent};

    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.selected_session_id = Some("session".into());
            view.update_runtime_item(&diagnostic_item_with_code(
                "retry",
                r#"{"reason":"status 500","remaining_allowance":0,"category":null}"#,
                DiagnosticSeverity::Error,
                "provider.retry_stopped",
            ));
            view.update_runtime_item(&diagnostic_item_with_code(
                "error",
                "LLM request failed: status 500",
                DiagnosticSeverity::Error,
                "runtime.error",
            ));
            // Only the repeat is dropped: another cause still gets its notice.
            for message in ["LLM request failed: status 500", "Service stopped"] {
                view.handle_backend_event(
                    BackendEvent::ThreadEvent(vtcode_desktop_protocol::ThreadEventNotification {
                        session_id: "session".into(),
                        turn_id: Some("turn-1".into()),
                        event: VersionedThreadEvent::new(ThreadEvent::TurnFailed(TurnFailedEvent {
                            completed_at: None,
                            message: message.into(),
                            usage: None,
                        })),
                    }),
                    cx,
                );
                assert!(!view.running);
            }
            let texts: Vec<_> = view
                .transcript
                .items()
                .flat_map(|item| {
                    std::iter::once(item.text.clone())
                        .chain(item.notice_stack.iter().map(|entry| entry.text.to_string()))
                })
                .collect();
            assert_eq!(
                texts,
                [
                    "Reason: status 500\n\nRemaining allowance: 0",
                    "LLM request failed: status 500",
                    "Service stopped"
                ]
            );
        });
    })
    .unwrap();
}
