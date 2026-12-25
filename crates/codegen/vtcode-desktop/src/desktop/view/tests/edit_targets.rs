//! Edits without a recorded change still count files, not calls.

use super::*;
use vtcode_exec_events::*;

fn complete(view: &mut DesktopView, id: &str, details: ThreadItemDetails) {
    view.handle_thread_event(vtcode_desktop_protocol::ThreadEventNotification {
        session_id: "session".into(),
        turn_id: Some("turn".into()),
        event: VersionedThreadEvent::new(ThreadEvent::ItemCompleted(ItemCompletedEvent {
            item: ThreadItem { id: id.into(), context: None, details },
        })),
    });
}

fn write(view: &mut DesktopView, id: &str, path: &str) {
    complete(
        view,
        id,
        ThreadItemDetails::ToolInvocation(Box::new(ToolInvocationItem {
            tool_name: "write_file".into(),
            arguments: Some(serde_json::json!({"path": path})),
            tool_call_id: None,
            status: ToolCallStatus::Completed,
            outcome: None,
        })),
    );
}

fn record(view: &mut DesktopView, call: &str, path: &str, kind: PatchChangeKind) {
    complete(
        view,
        &format!("{call}:changes"),
        ThreadItemDetails::FileChange(Box::new(FileChangeItem {
            changes: vec![FileUpdateChange {
                path: path.into(),
                kind,
                terminators_normalized: None,
            }],
            status: PatchApplyStatus::Completed,
            unified_diff: Some(format!("--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old\n+new\n")),
            additions: Some(1),
            deletions: Some(1),
            diff_incomplete: None,
        })),
    );
}

/// Label of the row that sums up one edit of each path. Only the edit at the
/// `recorded` index changed its file: writing the same text again records
/// nothing.
fn group_label(cx: &mut TestAppContext, paths: [&str; 2], recorded: Option<(usize, PatchChangeKind)>) -> String {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            for (index, path) in paths.into_iter().enumerate() {
                let id = format!("call-{index}");
                write(view, &id, path);
                if let Some((_, kind)) = recorded.filter(|(changed, _)| *changed == index) {
                    record(view, &id, path, kind);
                }
            }
        });
        window.render_frame(cx);
        window.find("activity-group-call-0").label().unwrap().to_owned()
    })
    .unwrap()
}

#[gpui_kit::test]
fn edits_of_one_file_count_once_without_a_recorded_change(cx: &mut TestAppContext) {
    let same = ["src/a/mod.rs", "src/a/mod.rs"];
    for (paths, recorded, expected) in [
        (same, None, "Expand Edited mod.rs"),
        (same, Some((1, PatchChangeKind::Update)), "Expand Edited mod.rs"),
        (same, Some((0, PatchChangeKind::Add)), "Expand Created a file"),
        (["/elsewhere/mod.rs", "/elsewhere/mod.rs"], None, "Expand Edited mod.rs"),
        (["src/a/mod.rs", "src/b/mod.rs"], None, "Expand Edited 2 files"),
    ] {
        assert_eq!(group_label(cx, paths, recorded), expected, "{paths:?} {recorded:?}");
    }
}
