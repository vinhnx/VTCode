use super::{
    ExecutionSummaryStatus, RefusedTurnRollback, checkpoint_unavailable_notice, classify_execution_summary,
    degraded_checkpoint_warning, skipped_paths_turn_warning,
};
use crate::agent::runloop::unified::turn::context::TurnLoopResult;
use serde_json::json;
use vtcode_core::core::agent::snapshots::{SnapshotSkippedPath, SnapshotSkippedPaths};

#[test]
fn checkpoint_unavailable_notice_names_safety_lock_and_options_for_busy_session() {
    let err = anyhow::anyhow!("Another turn is using this session: operation would block");
    let notice = checkpoint_unavailable_notice(&err);
    assert!(notice.starts_with("Prompt kept"), "notice must confirm the prompt is kept: {notice}");
    assert!(notice.contains("safety lock"), "notice must name the safety reason: {notice}");
    assert!(notice.contains("wait then retry"), "notice must offer wait+retry: {notice}");
    assert!(notice.contains("another terminal"), "notice must point at the duplicate session holder: {notice}");
}

#[test]
fn checkpoint_unavailable_notice_routes_interrupted_rewind_to_recover() {
    let err = anyhow::anyhow!("Interrupted rewind; run again before continuing");
    let notice = checkpoint_unavailable_notice(&err);
    assert_eq!(notice, "Prompt kept — rewind interrupted. Run /rewind again to auto-recover, then retry.");
}

#[test]
fn checkpoint_unavailable_notice_falls_back_to_retry_with_bounded_cause() {
    let err = anyhow::anyhow!("checkpoint preparation worker failed");
    let notice = checkpoint_unavailable_notice(&err);
    assert!(
        notice.starts_with("Prompt kept — checkpoint unavailable ("),
        "fallback must keep the prompt-kept prefix: {notice}"
    );
    assert!(notice.contains("checkpoint preparation worker failed"), "fallback must name the cause: {notice}");
    assert!(notice.ends_with("Wait a moment and retry."), "fallback must offer retry: {notice}");
}

#[test]
fn checkpoint_unavailable_notice_bounds_multiline_cause_to_one_line() {
    let err = anyhow::anyhow!(format!("line one\nline two\n{}", "x".repeat(500)));
    let notice = checkpoint_unavailable_notice(&err);
    assert!(!notice.contains('\n'), "notice must stay one line: {notice}");
    assert!(notice.contains("line one line two"), "whitespace must collapse, not vanish: {notice}");
    assert!(notice.len() < 300, "detail must stay bounded: {} bytes", notice.len());
}

#[test]
fn degraded_checkpoint_warning_names_cause_and_missing_rewind() {
    let err = anyhow::anyhow!("storage unreachable");
    let warning = degraded_checkpoint_warning(&err);
    assert!(warning.contains("storage unreachable"), "warning must name the cause: {warning}");
    assert!(
        warning.contains("proceeding without rewind for this turn"),
        "warning must stay honest about rewind: {warning}"
    );
}

#[test]
fn skipped_paths_turn_warning_names_exclusions_and_remedy() {
    let skipped = SnapshotSkippedPaths {
        total: 1,
        sample: vec![SnapshotSkippedPath {
            path: "resources/gif/demo-desktop.mp4".to_string(),
            reason: "larger than the 16 MiB snapshot size limit".to_string(),
        }],
    };
    let warning = skipped_paths_turn_warning(&skipped);
    assert!(warning.contains("demo-desktop.mp4"), "warning must name the skipped path: {warning}");
    assert!(warning.contains(".filesnapignore"), "warning must name the remedy: {warning}");
    assert!(warning.contains("may be incomplete"), "warning must stay honest about rewind: {warning}");
}

#[tokio::test]
async fn exec_session_resume_note_is_none_without_sessions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let registry = vtcode_core::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;

    let note = super::build_exec_session_resume_note(&registry).await;
    assert!(note.is_none(), "no sessions must produce no hint");
}

#[tokio::test]
#[cfg(unix)]
async fn exec_session_resume_note_carries_identity_and_wait_args() {
    let temp = tempfile::tempdir().expect("tempdir");
    let registry = vtcode_core::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;

    // Start a long-running command through the public exec surface so the
    // session lands in the live registry.
    let run = registry
        .execute_public_tool_ref(
            vtcode_core::config::constants::tools::EXEC_COMMAND,
            &json!({"cmd": "sleep 5", "yield_time_ms": 100}),
        )
        .await
        .expect("run should start");
    let session_id = run["session_id"].as_str().expect("session id present").to_string();

    let note = super::build_exec_session_resume_note(&registry).await.expect("hint present");
    assert!(note.contains(&session_id), "hint must carry the session id: {note}");
    assert!(note.contains("sleep 5"), "hint must carry the command: {note}");
    assert!(note.contains("\"action\": \"wait\""), "hint must pre-fill the wait action: {note}");
    assert!(note.contains("wait_timeout_seconds"), "hint must pre-fill the deadline: {note}");
    assert!(note.len() < 1_024, "hint must stay bounded: {} bytes", note.len());

    registry.close_harness_exec_session(&session_id).await.expect("close session");
    let note_after = super::build_exec_session_resume_note(&registry).await;
    assert!(note_after.is_none(), "closed session must clear the hint");
}

#[tokio::test]
#[cfg(unix)]
async fn exec_session_resume_note_bounds_a_long_command() {
    let temp = tempfile::tempdir().expect("tempdir");
    let registry = vtcode_core::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;

    // A command body large enough to blow any per-line bound if inlined
    // whole; the note must still stay within its few-hundred-byte budget.
    let long_command = format!("sleep 5 # {}", "x".repeat(4_000));
    let run = registry
        .execute_public_tool_ref(
            vtcode_core::config::constants::tools::EXEC_COMMAND,
            &json!({"cmd": long_command, "yield_time_ms": 100}),
        )
        .await
        .expect("run should start");
    let session_id = run["session_id"].as_str().expect("session id present").to_string();

    let note = super::build_exec_session_resume_note(&registry).await.expect("hint present");
    assert!(note.len() < 1_024, "a long command must not inflate the hint: {} bytes", note.len());
    assert!(!note.contains(&"x".repeat(4_000)), "the command body must be truncated");
    assert!(note.contains(&session_id));

    registry.close_harness_exec_session(&session_id).await.expect("close session");
}

#[tokio::test]
#[cfg(unix)]
async fn exec_session_resume_note_lists_each_running_session() {
    let temp = tempfile::tempdir().expect("tempdir");
    let registry = vtcode_core::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;

    // Three sessions: the manager's background-slot limit is three, so the
    // four-session hint cap itself is covered at the manager layer
    // (`in_progress_foreground_sessions_honor_the_cap` in vtcode-core).
    let mut session_ids = Vec::new();
    for index in 0..3 {
        // Distinct commands: the loop detector blocks identical repeats.
        let run = registry
            .execute_public_tool_ref(
                vtcode_core::config::constants::tools::EXEC_COMMAND,
                &json!({"cmd": format!("sleep {}", 5 + index), "yield_time_ms": 100}),
            )
            .await
            .expect("run should start");
        let session_id = run["session_id"]
            .as_str()
            .unwrap_or_else(|| panic!("session id present in run output: {run}"));
        session_ids.push(session_id.to_string());
    }

    let note = super::build_exec_session_resume_note(&registry).await.expect("hint present");
    let session_lines = note.lines().filter(|line| line.starts_with("- ")).count();
    assert_eq!(session_lines, 3, "hint must list every running session: {note}");
    assert!(note.contains("3 foreground command session(s)"), "count must match the listed sessions: {note}");
    assert!(note.contains("capped at 4"), "prose must state the cap: {note}");

    for session_id in &session_ids {
        registry.close_harness_exec_session(session_id).await.expect("close session");
    }
}

#[tokio::test]
#[cfg(unix)]
async fn exec_session_resume_note_shape_is_stable_contract() {
    let temp = tempfile::tempdir().expect("tempdir");
    let registry = vtcode_core::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;

    let run = registry
        .execute_public_tool_ref(
            vtcode_core::config::constants::tools::EXEC_COMMAND,
            &json!({"cmd": "sleep 5", "yield_time_ms": 100}),
        )
        .await
        .expect("run should start");
    let session_id = run["session_id"].as_str().expect("session id present").to_string();

    let note = super::build_exec_session_resume_note(&registry).await.expect("hint present");
    assert!(note.starts_with("Exec session resume:"), "stable prefix: {note}");
    assert!(note.contains("are still running:"), "stable running header: {note}");
    assert!(
        note.contains(&format!("- {session_id} (`")),
        "stable session line without guessing shell prefix or elapsed secs: {note}"
    );
    assert!(note.contains("sleep 5"), "stable command body: {note}");
    assert!(note.contains("Settle them before starting new work"), "stable settle directive: {note}");
    assert!(
        note.contains(&format!(
            "{{\"session_id\": \"{session_id}\", \"action\": \"wait\", \"wait_timeout_seconds\": 600}}"
        )),
        "stable pre-filled wait shape: {note}"
    );
    assert!(note.contains("excluded from the per-turn"), "stable budget exclusion: {note}");
    assert!(note.contains("deadline-expired wait"), "stable deadline language: {note}");
    assert!(note.len() < 1_024, "contract stays bounded: {} bytes", note.len());

    registry.close_harness_exec_session(&session_id).await.expect("close session");
}

#[tokio::test]
async fn cancelled_note_preparation_does_not_publish_transient_history() {
    use super::{Notify, ToolRegistry};
    use crate::agent::runloop::unified::state::CtrlCState;
    use crate::agent::runloop::unified::stop_requests::await_with_stop;
    use vtcode_core::llm::provider::Message;
    let temp = tempfile::tempdir().unwrap();
    let registry = ToolRegistry::new(temp.path().to_path_buf()).await;
    let state = CtrlCState::new();
    let notify = Notify::new();
    let mut history = vec![Message::user("preserved request".to_owned())];
    let preparation = async {
        let (notes, _) =
            super::prepare_transient_turn_notes(temp.path(), &registry, Some("dirty workspace evidence".to_owned()))
                .await;
        assert_eq!(notes, ["dirty workspace evidence"]);
        // Exercise the harder boundary: preparation finished, but stop is
        // accepted before its result is admitted to the request history.
        state.request_local_cancel();
        notes
    };
    if let Some(notes) = await_with_stop(&state, &notify, preparation).await {
        history.extend(notes.into_iter().map(Message::system));
    }
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].content.as_text(), "preserved request");
}

#[tokio::test]
async fn prepare_transient_turn_notes_omits_resume_hint_without_sessions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let registry = vtcode_core::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;
    let (transient, _) = super::prepare_transient_turn_notes(temp.path(), &registry, None).await;
    assert!(!transient.iter().any(|note| note.starts_with("Exec session resume:")));
    assert!(transient.is_empty(), "no sessions must produce no notes");
}

#[tokio::test]
#[cfg(unix)]
async fn prepare_transient_turn_notes_injects_bounded_resume_hint() {
    let temp = tempfile::tempdir().expect("tempdir");
    let registry = vtcode_core::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;
    let run = registry
        .execute_public_tool_ref(
            vtcode_core::config::constants::tools::EXEC_COMMAND,
            &json!({"cmd": "sleep 5", "yield_time_ms": 100}),
        )
        .await
        .expect("run should start");
    let session_id = run["session_id"].as_str().expect("session id present").to_string();

    let (transient, _) = super::prepare_transient_turn_notes(temp.path(), &registry, None).await;

    let hint = transient
        .iter()
        .find(|note| note.starts_with("Exec session resume:"))
        .expect("transient list must carry the resume hint");
    assert!(hint.contains(&session_id));
    assert!(hint.len() < 1_024);
    assert_eq!(transient.len(), 1, "exactly one resume note");

    // Hint suggests the wait; it must not settle the session on its own.
    assert!(
        !registry.in_progress_exec_sessions(4).await.is_empty(),
        "injection must not auto-wait the live session"
    );
    registry.close_harness_exec_session(&session_id).await.expect("close session");
}

#[tokio::test]
#[cfg(unix)]
async fn prepare_transient_turn_notes_omits_retained_background_sessions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let registry = vtcode_core::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;
    let run = registry
        .execute_public_tool_ref(
            vtcode_core::config::constants::tools::EXEC_COMMAND,
            &json!({"cmd": "sleep 5", "background": true, "yield_time_ms": 100}),
        )
        .await
        .expect("background run should start");
    let session_id = run["session_id"].as_str().expect("session id present").to_string();

    let (transient, _) = super::prepare_transient_turn_notes(temp.path(), &registry, None).await;

    assert!(!transient.iter().any(|note| note.starts_with("Exec session resume:")));
    assert!(transient.is_empty(), "retained background work must not force a resume wait");
    registry.close_harness_exec_session(&session_id).await.expect("close session");
}

#[test]
fn pending_approved_plan_checklist_cannot_be_completed() {
    let checklist = json!({
        "total": 3,
        "completed": 1,
        "pending": 1,
        "in_progress": 1,
        "blocked": 0
    });
    let result = TurnLoopResult::Completed { plan_approved_execution_pending: false };

    assert_eq!(classify_execution_summary(&result, false, Some(&checklist), true), ExecutionSummaryStatus::Blocked);
}

#[test]
fn completed_approved_plan_requires_all_checklist_items() {
    let checklist = json!({
        "total": 2,
        "completed": 2,
        "pending": 0,
        "in_progress": 0,
        "blocked": 0
    });
    let result = TurnLoopResult::Completed { plan_approved_execution_pending: false };

    assert_eq!(
        classify_execution_summary(&result, false, Some(&checklist), true),
        ExecutionSummaryStatus::Completed
    );
}

#[test]
fn recovery_fallback_is_blocked_even_with_a_complete_tracker() {
    let checklist = json!({
        "total": 1,
        "completed": 1,
        "pending": 0,
        "in_progress": 0,
        "blocked": 0
    });
    let result = TurnLoopResult::Completed { plan_approved_execution_pending: false };

    assert_eq!(classify_execution_summary(&result, true, Some(&checklist), true), ExecutionSummaryStatus::Blocked);
}

#[test]
fn completed_plan_without_file_changes_is_blocked() {
    let checklist = json!({
        "total": 1,
        "completed": 1,
        "pending": 0,
        "in_progress": 0,
        "blocked": 0,
        "items": [{"description": "Implement feature", "status": "completed"}]
    });
    let result = TurnLoopResult::Completed { plan_approved_execution_pending: false };

    assert_eq!(classify_execution_summary(&result, false, Some(&checklist), false), ExecutionSummaryStatus::Blocked);
}

#[test]
fn completed_review_only_plan_without_file_changes_is_completed() {
    let checklist = json!({
        "total": 3,
        "completed": 3,
        "pending": 0,
        "in_progress": 0,
        "blocked": 0,
        "items": [
            {"description": "Review background completion monitoring", "status": "completed"},
            {"description": "Review bounded completion-event handling", "status": "completed"},
            {"description": "Inspect additional runtime diffs", "status": "completed"}
        ]
    });
    let result = TurnLoopResult::Completed { plan_approved_execution_pending: false };

    assert_eq!(
        classify_execution_summary(&result, false, Some(&checklist), false),
        ExecutionSummaryStatus::Completed
    );
    assert!(super::checklist_is_review_only(&checklist));
}

#[test]
fn review_only_checklist_rejects_mutation_descriptions() {
    let mixed = json!({
        "items": [
            {"description": "Review background completion", "status": "completed"},
            {"description": "Implement fix", "status": "completed"}
        ]
    });
    assert!(!super::checklist_is_review_only(&mixed));

    let empty_items = json!({"items": []});
    assert!(!super::checklist_is_review_only(&empty_items));

    let missing_items = json!({"total": 1});
    assert!(!super::checklist_is_review_only(&missing_items));

    // Asymmetric boundary: colon/suffix forms still count as mutation,
    // and `prefix` fail-closes toward implementation (safe direction:
    // preserves the file-change requirement rather than waiving it).
    let fix_colon = json!({"items": [{"description": "Review then Fix: race", "status": "completed"}]});
    assert!(!super::checklist_is_review_only(&fix_colon));

    let prefix_mention = json!({"items": [{"description": "Review prefix handling", "status": "completed"}]});
    assert!(!super::checklist_is_review_only(&prefix_mention));
}

fn pre_turn_history() -> Vec<vtcode_core::llm::provider::Message> {
    use vtcode_core::llm::provider::Message;
    vec![
        Message::system("system prompt".to_string()),
        Message::user("first request".to_string()),
        Message::assistant("first answer".to_string()),
    ]
}

fn run_refused_turn(history: &mut Vec<vtcode_core::llm::provider::Message>) {
    use vtcode_core::llm::provider::Message;
    // Transient note, tool round-trip, and a partial assistant response
    // accumulated before the provider refused.
    history.push(Message::system("Freshness note: transient".to_string()));
    history.push(Message::assistant("partial answer".to_string()));
    history.push(Message::system("recovery directive".to_string()));
}

#[test]
fn refused_turn_rollback_restores_history_before_the_turn() {
    use vtcode_core::llm::provider::Message;
    let before = pre_turn_history();
    let mut history = before.clone();
    let prompt_index = history.len();
    history.push(Message::user("refused request".to_string()));

    let rollback = RefusedTurnRollback::capture(&history, Some(prompt_index), "refused request");
    run_refused_turn(&mut history);

    assert!(rollback.apply(&mut history));
    assert_eq!(history, before);
}

#[test]
fn refused_turn_rollback_finds_queued_follow_up_prompt_without_index() {
    use vtcode_core::llm::provider::Message;
    let before = pre_turn_history();
    let mut history = before.clone();
    history.push(Message::user("queued follow-up".to_string()));

    let rollback = RefusedTurnRollback::capture(&history, None, "queued follow-up");
    run_refused_turn(&mut history);

    assert!(rollback.apply(&mut history));
    assert_eq!(history, before);
}

#[test]
fn refused_turn_rollback_relocates_shifted_prompt() {
    use vtcode_core::llm::provider::Message;
    let mut history = pre_turn_history();
    let prompt_index = history.len();
    history.push(Message::user("refused request".to_string()));
    let rollback = RefusedTurnRollback::capture(&history, Some(prompt_index), "refused request");

    // An in-turn rewrite removed an earlier message, shifting the prompt.
    history.remove(0);
    let rewritten_prefix = history[..prompt_index - 1].to_vec();
    run_refused_turn(&mut history);

    assert!(rollback.apply(&mut history));
    assert_eq!(history, rewritten_prefix);
}

#[test]
fn refused_turn_rollback_leaves_history_when_boundary_is_lost() {
    use vtcode_core::llm::provider::Message;
    let mut history = pre_turn_history();
    let prompt_index = history.len();
    history.push(Message::user("refused request".to_string()));
    let rollback = RefusedTurnRollback::capture(&history, Some(prompt_index), "refused request");

    history.pop();
    history.push(Message::user("summarized request".to_string()));
    let unchanged = history.clone();

    assert!(!rollback.apply(&mut history));
    assert_eq!(history, unchanged);
}

#[test]
fn withdrawn_turn_changes_note_lists_bounded_relative_paths() {
    let workspace = std::path::Path::new("/workspace");
    assert!(super::build_withdrawn_turn_changes_note(workspace, &Default::default()).is_none());

    let paths: std::collections::BTreeSet<std::path::PathBuf> = (0..super::MAX_WITHDRAWN_TURN_PATHS + 3)
        .map(|i| workspace.join(format!("src/f{i:02}.rs")))
        .collect();
    let note = super::build_withdrawn_turn_changes_note(workspace, &paths).expect("note");
    assert!(note.contains("- src/f00.rs\n"), "{note}");
    assert!(!note.contains("/workspace/"), "paths must be workspace-relative: {note}");
    assert_eq!(note.matches("\n- src/").count(), super::MAX_WITHDRAWN_TURN_PATHS);
    assert!(note.contains("- and 3 more\n"), "{note}");
    assert!(note.contains("read them again"), "{note}");
}

#[test]
fn refused_turn_rollback_without_prompt_restores_pre_turn_length() {
    let before = pre_turn_history();
    let mut history = before.clone();
    let rollback = RefusedTurnRollback::capture(&history, None, "prompt that was never appended");
    run_refused_turn(&mut history);

    assert!(rollback.apply(&mut history));
    assert_eq!(history, before);
}

fn seed_peer_question(workspace: &std::path::Path, from: &str, to: &str, question: &str) -> String {
    let mail = vtcode_memory::NewMail::question(
        to,
        vec![vtcode_memory::MailQuestion {
            id: "q1".to_owned(),
            question: question.to_owned(),
            options: Vec::new(),
        }],
        "",
        None,
    )
    .expect("valid question");
    vtcode_memory::send_mail(workspace, from, &mail)
        .expect("send peer mail")
        .message_id
}

#[tokio::test]
async fn turn_notes_deliver_peer_messages_with_reply_hint_and_ack() {
    let temp = tempfile::tempdir().expect("tempdir");
    let registry = vtcode_core::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;
    registry.set_harness_session("self-sess");
    let _live = vtcode_memory::open(temp.path(), "self-sess", vtcode_memory::DEFAULT_MAX_EVENTS).expect("live self");

    let question_id = seed_peer_question(temp.path(), "peer-a", "self-sess", "should we retry the cache?");
    let answer_id = vtcode_memory::send_mail(
        temp.path(),
        "peer-b",
        &vtcode_memory::NewMail::answer("self-sess", &question_id, "retry with backoff", None).expect("valid answer"),
    )
    .expect("send answer")
    .message_id;

    let (transient, delivery) = super::prepare_transient_turn_notes(temp.path(), &registry, None).await;
    let note = transient
        .iter()
        .find(|note| note.starts_with("Peer session messages"))
        .expect("peer note present");
    assert!(note.contains("should we retry the cache?"), "question text surfaced: {note}");
    assert!(note.contains("retry with backoff"), "answer text surfaced: {note}");
    assert!(note.contains("answer_session"), "reply hint present: {note}");
    assert!(note.contains(&question_id), "question id present for correlation: {note}");

    let pending_ids: Vec<&str> = delivery.pending.iter().map(|receipt| receipt.message_id.as_str()).collect();
    assert!(pending_ids.contains(&question_id.as_str()), "question receipt: {pending_ids:?}");
    assert!(pending_ids.contains(&answer_id.as_str()), "answer receipt: {pending_ids:?}");
    assert!(
        delivery
            .pending
            .iter()
            .any(|receipt| receipt.kind_label == "question" && receipt.peer_session == "peer-a")
    );
    assert!(
        delivery
            .pending
            .iter()
            .any(|receipt| receipt.kind_label == "answer" && receipt.peer_session == "peer-b")
    );

    // The caller acks after admitting the note; acked mail is not redelivered.
    let received = super::ack_peer_messages(temp.path(), "self-sess", &delivery.pending);
    assert_eq!(received.len(), 2);
    let (transient, delivery) = super::prepare_transient_turn_notes(temp.path(), &registry, None).await;
    assert!(!transient.iter().any(|note| note.starts_with("Peer session messages")));
    assert!(delivery.pending.is_empty());
}

#[tokio::test]
async fn unacked_peer_messages_redeliver_on_the_next_turn() {
    let temp = tempfile::tempdir().expect("tempdir");
    let registry = vtcode_core::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;
    registry.set_harness_session("self-sess");
    let _live = vtcode_memory::open(temp.path(), "self-sess", vtcode_memory::DEFAULT_MAX_EVENTS).expect("live self");

    seed_peer_question(temp.path(), "peer-a", "self-sess", "should we retry the cache?");

    // First preparation formats but does not ack (simulating a stop accepted
    // before admission): the next preparation must surface the same mail.
    let (transient, delivery) = super::prepare_transient_turn_notes(temp.path(), &registry, None).await;
    assert!(transient.iter().any(|note| note.starts_with("Peer session messages")));
    assert_eq!(delivery.pending.len(), 1);

    let (transient, delivery) = super::prepare_transient_turn_notes(temp.path(), &registry, None).await;
    let note = transient
        .iter()
        .find(|note| note.starts_with("Peer session messages"))
        .expect("redelivered peer note");
    assert!(note.contains("should we retry the cache?"), "mail kept: {note}");
    assert_eq!(delivery.pending.len(), 1);
}

#[tokio::test]
async fn turn_notes_render_every_structured_question_before_ack() {
    let temp = tempfile::tempdir().expect("tempdir");
    let registry = vtcode_core::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;
    registry.set_harness_session("self-sess");
    let _live = vtcode_memory::open(temp.path(), "self-sess", vtcode_memory::DEFAULT_MAX_EVENTS).expect("live self");

    let mail = vtcode_memory::NewMail::question(
        "self-sess",
        vec![
            vtcode_memory::MailQuestion {
                id: "q1".to_owned(),
                question: "retry the cache?".to_owned(),
                options: Vec::new(),
            },
            vtcode_memory::MailQuestion {
                id: "q2".to_owned(),
                question: "bump the timeout?".to_owned(),
                options: vec![
                    vtcode_memory::MailOption {
                        label: "600s".to_owned(),
                        description: "Wait longer.".to_owned(),
                    },
                    vtcode_memory::MailOption {
                        label: "60s".to_owned(),
                        description: "Fail fast.".to_owned(),
                    },
                ],
            },
        ],
        "deploy context",
        None,
    )
    .expect("valid multi-question");
    vtcode_memory::send_mail(temp.path(), "peer-a", &mail).expect("send");

    let (transient, _) = super::prepare_transient_turn_notes(temp.path(), &registry, None).await;
    let note = transient
        .iter()
        .find(|note| note.starts_with("Peer session messages"))
        .expect("peer note present");
    assert!(note.contains("retry the cache?"), "first question kept: {note}");
    assert!(note.contains("bump the timeout?"), "second question kept: {note}");
    assert!(note.contains("600s / 60s"), "options kept: {note}");
    assert!(note.contains("deploy context"), "body kept: {note}");
}

#[tokio::test]
async fn turn_notes_surface_expired_peer_messages_as_receipts_without_note_lines() {
    let temp = tempfile::tempdir().expect("tempdir");
    let registry = vtcode_core::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;
    registry.set_harness_session("self-sess");
    let _live = vtcode_memory::open(temp.path(), "self-sess", vtcode_memory::DEFAULT_MAX_EVENTS).expect("live self");

    // Hand-craft an already-expired envelope: the drain moves it aside and
    // reports the id without a model-visible line.
    let inbox = vtcode_memory::session_directory(temp.path(), "self-sess").join(vtcode_memory::MAILBOX_DIR);
    std::fs::create_dir_all(&inbox).expect("inbox dir");
    let stale = vtcode_memory::MailMessage {
        schema_version: vtcode_memory::MAILBOX_SCHEMA_VERSION,
        message_id: "11111111-1111-1111-1111-111111111111".to_owned(),
        from_session: "peer-a".to_owned(),
        to_session: "self-sess".to_owned(),
        kind: vtcode_memory::MailKind::Question,
        in_reply_to: None,
        questions: Vec::new(),
        text: String::new(),
        created_at: "2020-01-01T00:00:00Z".to_owned(),
        expires_at: "2020-01-01T01:00:00Z".to_owned(),
    };
    std::fs::write(inbox.join(format!("{}.json", stale.message_id)), serde_json::to_vec(&stale).expect("ser"))
        .expect("write stale");

    let (transient, delivery) = super::prepare_transient_turn_notes(temp.path(), &registry, None).await;
    assert!(!transient.iter().any(|note| note.starts_with("Peer session messages")));
    assert_eq!(delivery.expired_ids, vec![stale.message_id]);
}

fn resume_note_session(
    id: &str,
    command: String,
    started_at: Option<chrono::DateTime<chrono::Utc>>,
) -> vtcode_core::tools::types::VTCodeExecSession {
    vtcode_core::tools::types::VTCodeExecSession {
        id: vtcode_core::tools::ExecSessionId::new(id.to_string()),
        backend: "pipe".to_string(),
        command,
        args: Vec::new(),
        working_dir: None,
        background: false,
        rows: None,
        cols: None,
        child_pid: None,
        started_at,
        lifecycle_state: None,
        exit_code: None,
    }
}

/// Invariant 22: a single-session resume hint stays under the 1 KiB bound even
/// with a maximal command, a long id, and an elapsed suffix present.
#[test]
fn resume_note_single_session_stays_under_1kib() {
    let id = format!("run-{}", "i".repeat(60));
    let started = chrono::Utc::now() - chrono::Duration::try_hours(2).expect("duration");
    let session = resume_note_session(&id, "x".repeat(10_000), Some(started));
    let note = super::format_exec_session_resume_note(std::slice::from_ref(&session)).expect("note present");
    assert!(note.len() < 1024, "single-session hint must stay under 1 KiB, got {} bytes", note.len());
    assert!(note.contains(&id), "session id must be copied exactly for the wait call");
    assert!(!note.contains(&"x".repeat(200)), "command display must be truncated to the 160-byte budget");
}

#[test]
fn resume_note_empty_and_missing_start() {
    assert!(super::format_exec_session_resume_note(&[]).is_none());
    let session = resume_note_session("run-abc", "cargo test".to_string(), None);
    let note = super::format_exec_session_resume_note(std::slice::from_ref(&session)).expect("note present");
    assert!(note.contains("run-abc (`cargo test`)"), "no elapsed suffix without a start time: {note}");
}

#[test]
fn resume_note_lists_at_most_the_caller_cap() {
    let sessions: Vec<_> = (0..6)
        .map(|i| resume_note_session(&format!("run-{i}"), format!("cmd-{i}"), None))
        .collect();
    let capped = &sessions[..super::EXEC_SESSION_RESUME_HINT_CAP];
    let note = super::format_exec_session_resume_note(capped).expect("note present");
    let listed = note.lines().filter(|line| line.starts_with("- run-")).count();
    assert_eq!(listed, super::EXEC_SESSION_RESUME_HINT_CAP);
}
