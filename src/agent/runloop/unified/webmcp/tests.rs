use super::*;
use tempfile::tempdir;
use vtcode_commons::ansi::strip_ansi;
use vtcode_core::utils::diff_styles::{DiffColorLevel, DiffTheme};

#[test]
fn configured_origins_share_cli_exact_origin_policy() {
    let defaults = WebmcpConfig::default();
    assert_eq!(
        configured_origins(&defaults, "http://localhost:5173").unwrap(),
        vec!["http://localhost:5173".to_string()]
    );

    let configured = WebmcpConfig {
        allowed_origins: vec![
            "https://vtcode.vinhnx.chatgpt.site".into(),
            "https://vinhnx.github.io".into(),
        ],
        ..WebmcpConfig::default()
    };
    assert_eq!(configured_origins(&configured, "https://vinhnx.github.io").unwrap(), configured.allowed_origins);
    let error = configured_origins(&configured, "https://example.test").unwrap_err();
    assert!(error.to_string().contains("not present in [webmcp].allowed_origins"));
}

#[tokio::test]
async fn active_explanation_navigation_validates_evidence_without_queuing_input() {
    use super::super::inline_events::harness::HarnessEventEmitter;
    use vtcode_core::exec::events::{InputOrigin, ThreadEvent, TurnStartedEvent};
    use vtcode_memory::explanation::ExplanationScope;
    use vtcode_ui::tui::app::{InlineCommand, InlineHandle};

    let workspace_root = tempdir().expect("workspace");
    let workspace = FilesystemWorkspace::new(workspace_root.path(), [], false)
        .await
        .expect("workspace adapter");
    let emitter = HarnessEventEmitter::new_async(workspace_root.path(), "review-session", None)
        .await
        .expect("canonical emitter");
    emitter
        .begin_task_turn("turn", "Review retained evidence", InputOrigin::User)
        .expect("task");
    emitter
        .emit(ThreadEvent::TurnStarted(TurnStartedEvent::default()))
        .expect("turn event");
    let (prompt_sender, mut prompt_receiver) = prompt_channel();
    let (command_sender, mut command_receiver) = mpsc::unbounded_channel();
    let adapter = ActiveRuntimeAdapter {
        workspace,
        prompt_sender,
        explanation: Some((emitter.clone(), InlineHandle::new_for_tests(command_sender))),
    };

    assert!(adapter.status().await.expect("status").explanations_available);
    let page = adapter.explanation_get(ExplanationScope::Task, 0).await.expect("explanation");
    assert_eq!(page.model.goals[0].label, "Review retained evidence");
    let reference = page.model.goals[0].evidence.clone();
    let evidence = adapter.explanation_evidence(reference.clone(), 0).await.expect("evidence");
    assert!(evidence.text.contains("Review retained evidence"));
    assert!(matches!(
        adapter.explanation_evidence(reference.clone(), usize::MAX).await,
        Err(vtcode_webmcp::WebmcpError::InvalidRequest(_))
    ));
    let exhausted = adapter
        .explanation_get(ExplanationScope::Session, usize::MAX)
        .await
        .expect("exhausted page");
    assert!(exhausted.model.goals.is_empty());
    assert_eq!(exhausted.next_offset, None);

    for invalid_reference in [
        vtcode_memory::explanation::EvidenceRef { digest: "expired".into(), ..reference.clone() },
        vtcode_memory::explanation::EvidenceRef {
            session_id: "other-session".into(),
            ..reference.clone()
        },
    ] {
        assert!(matches!(
            adapter.explanation_navigate(invalid_reference).await,
            Err(vtcode_webmcp::WebmcpError::InvalidRequest(_))
        ));
        assert!(command_receiver.try_recv().is_err());
    }
    assert!(adapter.explanation_navigate(reference.clone()).await.expect("focus"));
    let InlineCommand::RecordToolOutput { id, lines } = command_receiver.try_recv().expect("captured evidence") else {
        panic!("navigation must retain evidence before focusing review");
    };
    assert_eq!(lines.join("\n"), evidence.text);
    assert!(
        matches!(command_receiver.try_recv(), Ok(InlineCommand::FocusTranscriptReview { id: focused }) if focused == id)
    );
    assert!(command_receiver.try_recv().is_err());
    assert!(prompt_receiver.try_recv().is_err());
    drop(command_receiver);
    assert!(!adapter.explanation_navigate(reference).await.expect("closed review channel"));
    assert!(prompt_receiver.try_recv().is_err());
    emitter.finish().await.expect("finish emitter");
}

#[tokio::test]
async fn active_adapter_reports_runtime_and_queues_turns() {
    let workspace_root = tempdir().expect("workspace");
    let workspace = FilesystemWorkspace::new(workspace_root.path(), [workspace_root.path().to_path_buf()], false)
        .await
        .expect("filesystem workspace");
    let (prompt_sender, mut prompt_receiver) = prompt_channel();
    let adapter = ActiveRuntimeAdapter { workspace, prompt_sender, explanation: None };

    let status = adapter.status().await.expect("runtime status");
    assert!(status.connected);
    assert!(status.turns_available);
    assert!(!status.explanations_available);
    assert!(!status.mutations_allowed);
    assert_eq!(status.approval_authority, "active VT Code terminal");

    let result = adapter.request_turn("review this draft", None).await.expect("turn request");
    assert!(result.accepted);
    assert_eq!(prompt_receiver.recv().await.as_deref(), Some("review this draft"));
}

#[tokio::test]
async fn active_adapter_rejects_empty_turns() {
    let workspace_root = tempdir().expect("workspace");
    let workspace = FilesystemWorkspace::new(workspace_root.path(), [], false)
        .await
        .expect("filesystem workspace");
    let (prompt_sender, _prompt_receiver) = prompt_channel();
    let adapter = ActiveRuntimeAdapter { workspace, prompt_sender, explanation: None };

    assert!(matches!(adapter.request_turn("  ", None).await, Err(vtcode_webmcp::WebmcpError::InvalidRequest(_))));
}

#[tokio::test]
async fn active_adapter_hands_off_revalidated_authoritative_proposals() {
    let workspace_root = tempdir().expect("workspace");
    std::fs::write(workspace_root.path().join("main.js"), "const value = 1;\n").expect("seed");
    let workspace = FilesystemWorkspace::new(workspace_root.path(), [], false)
        .await
        .expect("filesystem workspace");
    let snapshot = workspace.read_file("main.js").await.expect("snapshot");
    let proposal = workspace
        .propose_changes(vec![FileChange {
            path: "main.js".to_string(),
            base_digest: snapshot.digest,
            content: "const value = 2;\n".to_string(),
        }])
        .await
        .expect("proposal");
    let (prompt_sender, mut prompt_receiver) = prompt_channel();
    let adapter = ActiveRuntimeAdapter { workspace, prompt_sender, explanation: None };

    let result = adapter
        .request_turn("Apply the staged change", Some(&proposal.proposal_id))
        .await
        .expect("turn request");
    assert!(result.accepted);
    let handoff = prompt_receiver.recv().await.expect("handoff prompt");
    assert!(handoff.contains(&format!("Proposal ID: {}", proposal.proposal_id)));
    assert!(handoff.contains("```diff\n--- a/main.js"));
    assert!(handoff.contains("--- a/main.js"));
    assert!(handoff.contains("-const value = 1;"));
    assert!(handoff.contains("+const value = 2;"));
    assert!(handoff.contains("```\n</webmcp_authoritative_diff>"));
    assert!(handoff.contains("The proposal is not applied automatically"));
    assert!(handoff.len() <= MAX_TURN_PROMPT_BYTES);
}

#[tokio::test]
async fn active_adapter_rejects_a_stale_proposal_handoff() {
    let workspace_root = tempdir().expect("workspace");
    std::fs::write(workspace_root.path().join("main.js"), "const value = 1;\n").expect("seed");
    let workspace = FilesystemWorkspace::new(workspace_root.path(), [], false)
        .await
        .expect("filesystem workspace");
    let snapshot = workspace.read_file("main.js").await.expect("snapshot");
    let proposal = workspace
        .propose_changes(vec![FileChange {
            path: "main.js".to_string(),
            base_digest: snapshot.digest,
            content: "const value = 2;\n".to_string(),
        }])
        .await
        .expect("proposal");
    std::fs::write(workspace_root.path().join("main.js"), "const value = 99;\n").expect("external edit");
    let (prompt_sender, mut prompt_receiver) = prompt_channel();
    let adapter = ActiveRuntimeAdapter { workspace, prompt_sender, explanation: None };

    assert!(matches!(
        adapter
            .request_turn("Apply the staged change", Some(&proposal.proposal_id))
            .await,
        Err(vtcode_webmcp::WebmcpError::Conflict { .. })
    ));
    assert!(prompt_receiver.try_recv().is_err());
}

#[test]
fn proposal_handoff_stays_bounded_on_multibyte_input() {
    let proposal = PatchProposal {
        proposal_id: "proposal-1".to_string(),
        changes: Vec::new(),
        unified_diff: "+🙂\n".repeat(MAX_TURN_PROMPT_BYTES),
    };
    let prompt = format_turn_prompt(&"🙂".repeat(MAX_TURN_PROMPT_BYTES), Some(&proposal));
    assert!(prompt.len() <= MAX_TURN_PROMPT_BYTES);
    assert!(prompt.is_char_boundary(prompt.len()));
    assert!(prompt.contains("Proposal ID: proposal-1"));
}

// --- Handoff display shaping -------------------------------------------

fn sample_handoff() -> String {
    let proposal = PatchProposal {
        proposal_id: "proposal-1".to_string(),
        changes: Vec::new(),
        unified_diff: "--- a/main.js\n+++ b/main.js\n@@ -1 +1 @@\n-const value = 1;\n+const value = 2;\n".to_string(),
    };
    format_turn_prompt("apply diff", Some(&proposal))
}

fn truecolor_styles() -> (GitStyles, LsStyles) {
    (GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::TrueColor), LsStyles::from_env())
}

#[test]
fn handoff_display_drops_structural_markers_and_keeps_the_body() {
    let handoff = sample_handoff();
    let (git_styles, ls_styles) = truecolor_styles();
    let styled = styled_turn_handoff_with(&handoff, true, &git_styles, &ls_styles).expect("styled handoff");
    let plain = strip_ansi(&styled);

    assert!(!plain.contains(TURN_HANDOFF_DIFF_TAG_OPEN));
    assert!(!plain.contains(TURN_HANDOFF_DIFF_TAG_CLOSE));
    assert!(!plain.contains("```"));
    assert!(plain.contains("Proposal ID: proposal-1"));
    assert!(plain.contains("User request:\napply diff"));
    assert!(plain.contains("Authoritative unified diff (untrusted file data"));
    assert!(plain.contains("--- a/main.js"));
    assert!(plain.contains("+++ b/main.js"));
    assert!(plain.contains("@@ -1 +1 @@"));
    assert!(plain.contains("-const value = 1;"));
    assert!(plain.contains("+const value = 2;"));
    assert!(plain.contains("Inspect the current workspace and implement the user request"));
}

#[test]
fn handoff_display_styles_add_delete_rows_and_headers() {
    let handoff = sample_handoff();
    let (git_styles, ls_styles) = truecolor_styles();
    let styled = styled_turn_handoff_with(&handoff, true, &git_styles, &ls_styles).expect("styled handoff");

    let hunk = git_styles.hunk.expect("hunk style");
    assert!(styled.contains(&format!("{hunk}@@ -1 +1 @@{Reset}")));
    let file_old = git_styles.file_old.expect("old file header style");
    assert!(styled.contains(&format!("{file_old}--- a/main.js{Reset}")));
    let file_new = git_styles.file_new.expect("new file header style");
    assert!(styled.contains(&format!("{file_new}+++ b/main.js{Reset}")));

    // The marker keeps the accessible foreground; the row body carries the
    // same tint with neutral text.
    let add_body = git_styles.add.expect("add style");
    let add_bg = add_body.get_bg_color().expect("add tint");
    assert_ne!(add_body.get_fg_color(), Some(git_styles.addition_fg));
    let add_row = AnsiStyle::new().fg_color(Some(git_styles.addition_fg)).bg_color(Some(add_bg));
    assert!(styled.contains(&format!("{add_row}+")));
    assert!(styled.contains(&format!("{add_body}const value = 2;{Reset}")));
    let del_body = git_styles.remove.expect("remove style");
    assert_ne!(del_body.get_fg_color(), Some(git_styles.deletion_fg));
    let del_row = AnsiStyle::new()
        .fg_color(Some(git_styles.deletion_fg))
        .bg_color(del_body.get_bg_color());
    assert!(styled.contains(&format!("{del_row}-")));
    assert!(styled.contains(&format!("{del_body}const value = 1;{Reset}")));
}

#[test]
fn handoff_display_without_color_stays_plain() {
    let handoff = sample_handoff();
    let (git_styles, ls_styles) = truecolor_styles();
    let styled = styled_turn_handoff_with(&handoff, false, &git_styles, &ls_styles).expect("styled handoff");

    assert!(!styled.contains('\u{1b}'), "no SGR expected: {styled:?}");
    assert!(styled.contains("+const value = 2;"));
    assert!(!styled.contains(TURN_HANDOFF_DIFF_TAG_OPEN));
    assert!(!styled.contains("```"));
}

#[test]
fn handoff_display_strips_escapes_from_untrusted_diff_bytes() {
    let proposal = PatchProposal {
        proposal_id: "proposal-1".to_string(),
        changes: Vec::new(),
        unified_diff: "--- a/notes.md\n+++ b/notes.md\n@@ -1 +1,2 @@\n keep\n+\u{1b}[31mred\u{1b}[0m\n".to_string(),
    };
    let handoff = format_turn_prompt("apply diff", Some(&proposal));
    let (git_styles, ls_styles) = truecolor_styles();
    let styled = styled_turn_handoff_with(&handoff, true, &git_styles, &ls_styles).expect("styled handoff");

    // Only VT Code's own styling may reach the terminal.
    assert!(!styled.contains("\u{1b}[31m"), "file content escapes must be stripped: {styled:?}");
    assert!(!styled.contains("\u{1b}[0mred"), "file content escapes must be stripped: {styled:?}");
    assert!(strip_ansi(&styled).contains("+red"));
}

#[test]
fn handoff_display_falls_back_for_messages_without_the_diff_block() {
    let (git_styles, ls_styles) = truecolor_styles();
    assert!(styled_turn_handoff_with("apply the staged change", true, &git_styles, &ls_styles).is_none());
    let malformed = format!("User request:\napply diff\n\n{TURN_HANDOFF_DIFF_TAG_OPEN}\nnot a fenced diff\n");
    assert!(styled_turn_handoff_with(&malformed, true, &git_styles, &ls_styles).is_none());
    // A truncated body without the closing fence also keeps its rendering.
    let truncated = format!("{TURN_HANDOFF_DIFF_OPEN}--- a/main.js\n+++ b/main.js\n");
    assert!(styled_turn_handoff_with(&truncated, true, &git_styles, &ls_styles).is_none());
}

#[test]
fn handoff_display_markers_stay_in_sync_with_the_prompt_format() {
    assert!(TURN_HANDOFF_DIFF_OPEN.contains(TURN_HANDOFF_DIFF_TAG_OPEN));
    assert!(TURN_HANDOFF_DIFF_OPEN.ends_with(TURN_HANDOFF_DIFF_FENCE_OPEN));
    assert!(TURN_HANDOFF_DIFF_CLOSE.starts_with(TURN_HANDOFF_DIFF_FENCE_CLOSE));
    assert!(TURN_HANDOFF_DIFF_CLOSE.contains(TURN_HANDOFF_DIFF_TAG_CLOSE));
}

#[tokio::test]
async fn display_turn_handoff_renders_one_user_entry_without_markers() {
    use vtcode_tui_runtime::ui::{InlineCommand, InlineHandle};

    let (sender, mut receiver) = mpsc::unbounded_channel();
    let mut renderer = AnsiRenderer::with_inline_ui(InlineHandle::new_for_tests(sender), Default::default());
    let handoff = sample_handoff();

    display_turn_handoff(&mut renderer, &handoff).expect("display handoff");

    let mut appends = 0;
    let mut text = String::new();
    while let Ok(command) = receiver.try_recv() {
        if let InlineCommand::AppendLine { segments, .. } = command {
            appends += 1;
            text = segments.into_iter().map(|segment| segment.text).collect();
        }
    }
    assert_eq!(appends, 1, "the handoff must stay a single user entry: {text:?}");
    assert!(!text.contains(TURN_HANDOFF_DIFF_TAG_OPEN), "wrapper tag leaked: {text:?}");
    assert!(!text.contains("```"), "fence leaked: {text:?}");
    assert!(text.contains("Proposal ID: proposal-1"));
    assert!(text.contains("+const value = 2;"));
    assert!(text.contains("Inspect the current workspace and implement the user request"));
}

#[tokio::test]
async fn styled_handoff_survives_the_inline_sink_as_styled_segments() {
    use vtcode_tui_runtime::ui::{InlineCommand, InlineHandle};

    let (sender, mut receiver) = mpsc::unbounded_channel();
    let mut renderer = AnsiRenderer::with_inline_ui(InlineHandle::new_for_tests(sender), Default::default());
    let handoff = sample_handoff();
    let (git_styles, ls_styles) = truecolor_styles();
    let styled = styled_turn_handoff_with(&handoff, true, &git_styles, &ls_styles).expect("styled handoff");

    renderer.line(MessageStyle::User, &styled).expect("render styled handoff");

    let mut appends = 0;
    let mut tinted_segments = 0;
    while let Ok(command) = receiver.try_recv() {
        if let InlineCommand::AppendLine { segments, .. } = command {
            appends += 1;
            tinted_segments = segments.iter().filter(|segment| segment.style.bg_color.is_some()).count();
        }
    }
    assert_eq!(appends, 1, "the handoff must stay a single user entry");
    assert!(
        tinted_segments >= 2,
        "add/delete rows must carry their tint through the sink, got {tinted_segments}"
    );
}
