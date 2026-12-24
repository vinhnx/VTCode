mod eval;
mod event_output;
mod prep;
mod run;
mod status;

use anyhow::{Result, bail};
use std::path::PathBuf;
use vtcode_core::config::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;

pub use prep::ExecCommandKind;
pub(crate) use prep::resolve_exec_command;
pub(crate) use run::{
    EXEC_TASK_INSTRUCTIONS_DRY_RUN_PREFIX, EXEC_TASK_INSTRUCTIONS_PREFIX, REVIEW_TASK_INSTRUCTIONS_PREFIX,
};

#[derive(Debug, Clone)]
pub struct ExecCommandOptions {
    pub json: bool,
    pub dry_run: bool,
    pub events_path: Option<PathBuf>,
    pub last_message_file: Option<PathBuf>,
    pub command: ExecCommandKind,
    pub primary_agent_explicitly_configured: bool,
}

pub async fn handle_exec_command(
    config: &CoreAgentConfig,
    vt_cfg: &VTCodeConfig,
    options: ExecCommandOptions,
) -> Result<()> {
    let program_status = status::ExecProgramStatus::start(vt_cfg.ui.program_status.enabled, config.quiet, options.json);
    tokio::select! {
        res = run::handle_exec_command_impl(config, vt_cfg, options) => {
            program_status.finish(res.is_ok());
            res
        }
        _ = vtcode_core::shutdown::shutdown_signal() => {
            program_status.cancel();
            vtcode_commons::diagnostics::stderr(format_args!("{}", crate::cli::messages::warn("Cancelled by user.")));
            bail!("Operation cancelled");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ExecCommandKind;
    use super::event_output::{ExecEventProcessor, human_event_line, render_final_tail, serialize_event_line};
    use super::run::{
        REVIEW_TASK_ID, effective_exec_events_path, ensure_task_succeeded, resolve_exec_event_log_path,
        task_instructions, task_spec,
    };
    use tempfile::TempDir;
    use vtcode_core::core::agent::task::{TaskOutcome, TaskResults};
    use vtcode_core::exec::events::{
        AgentMessageItem, CommandExecutionItem, CommandExecutionStatus, ErrorItem, HarnessEventItem, HarnessEventKind,
        ItemCompletedEvent, ItemStartedEvent, PlanDeltaEvent, ReasoningItem, ThreadErrorEvent, ThreadEvent, ThreadItem,
        ThreadItemDetails, ThreadStartedEvent, TurnCompletedEvent, Usage,
    };

    type TestProcessor = ExecEventProcessor<Vec<u8>, Vec<u8>, Vec<u8>>;

    #[test]
    fn only_a_completed_task_exits_successfully() {
        for outcome in [TaskOutcome::Success, TaskOutcome::StoppedNoAction] {
            assert!(ensure_task_succeeded(&outcome).is_ok(), "{outcome:?}");
        }
        for outcome in [
            TaskOutcome::LoopDetected,
            TaskOutcome::Cancelled,
            TaskOutcome::TurnLimitReached { max_turns: 3, actual_turns: 3 },
            TaskOutcome::Refused { reason: "declined".to_string() },
        ] {
            let error = ensure_task_succeeded(&outcome).expect_err("an unfinished task must fail the command");
            assert!(error.to_string().contains(&outcome.description()), "{error}");
        }
    }

    #[test]
    fn dry_run_instructions_are_read_only_focused() {
        let instructions = task_instructions(true);
        assert!(instructions.contains("read-only"));
        assert!(instructions.contains("without mutating files"));
    }

    #[test]
    fn normal_exec_instructions_do_not_use_dry_run_wording() {
        let instructions = task_instructions(false);
        assert!(!instructions.contains("dry-run execution"));
    }

    #[test]
    fn review_commands_use_review_instructions() {
        let spec = vtcode_core::review::build_review_spec(false, None, Vec::new(), None).expect("review spec");
        let task = task_spec(&ExecCommandKind::Review { spec }, false);

        assert_eq!(task.id, REVIEW_TASK_ID);
        assert!(task.instructions.contains("read-only permissions"));
    }

    #[test]
    fn json_mode_serializes_raw_event_lines() {
        let event = ThreadEvent::ThreadStarted(ThreadStartedEvent { thread_id: "thread-1".to_string() });
        let mut processor = TestProcessor::new(true, false, Some(Vec::new()), None, None);

        processor.process_event(&event);

        let output = String::from_utf8(processor.stdout.take().expect("stdout buffer")).expect("stdout should be utf8");
        assert_eq!(output, serialize_event_line(&event).expect("event should serialize"));
        assert!(processor.stderr.is_none());
    }

    #[test]
    fn tracked_last_message_prefers_agent_over_plan() {
        let mut processor = TestProcessor::new(false, false, None, None, None);
        processor.process_event(&ThreadEvent::PlanDelta(Box::new(PlanDeltaEvent {
            thread_id: "thread-1".to_string(),
            turn_id: "turn-1".to_string(),
            item_id: "plan-1".to_string(),
            delta: "First plan".to_string(),
            recovery: None,
        })));
        assert_eq!(processor.final_message(), Some("First plan"));

        processor.process_event(&ThreadEvent::ItemCompleted(ItemCompletedEvent {
            item: ThreadItem {
                context: None,
                id: "msg-1".to_string(),
                details: ThreadItemDetails::AgentMessage(AgentMessageItem { text: "Final summary".to_string() }),
            },
        }));
        assert_eq!(processor.final_message(), Some("Final summary"));
    }

    #[test]
    fn tracked_last_message_prefers_user_message_over_later_commentary() {
        let mut processor = TestProcessor::new(false, false, None, None, None);
        let complete = |id: &str, details: ThreadItemDetails| {
            ThreadEvent::ItemCompleted(ItemCompletedEvent {
                item: ThreadItem { context: None, id: id.to_string(), details },
            })
        };
        processor.process_event(&complete(
            "post-1",
            ThreadItemDetails::UserMessage(Box::new(vtcode_core::exec::events::UserMessageItem {
                text: "Answer for the user".to_string(),
                is_final: true,
            })),
        ));
        processor.process_event(&complete(
            "msg-1",
            ThreadItemDetails::AgentMessage(AgentMessageItem { text: "Internal commentary".to_string() }),
        ));
        assert_eq!(processor.final_message(), Some("Answer for the user"));
    }

    #[test]
    fn human_mode_uses_stderr_and_preserves_tail_sections() {
        let mut processor = TestProcessor::new(false, true, Some(Vec::new()), None, Some(Vec::new()));
        processor.process_event(&ThreadEvent::ItemStarted(ItemStartedEvent {
            item: ThreadItem {
                context: None,
                id: "cmd-1".to_string(),
                details: ThreadItemDetails::CommandExecution(Box::new(CommandExecutionItem {
                    command: "git status".to_string(),
                    arguments: None,
                    aggregated_output: String::new(),
                    exit_code: None,
                    status: CommandExecutionStatus::InProgress,
                })),
            },
        }));
        processor.process_event(&ThreadEvent::ItemCompleted(ItemCompletedEvent {
            item: ThreadItem {
                context: None,
                id: "warn-1".to_string(),
                details: ThreadItemDetails::Error(ErrorItem { message: "watch out".to_string() }),
            },
        }));

        let result = TaskResults {
            created_contexts: Vec::new(),
            modified_files: vec!["src/main.rs".to_string()],
            executed_commands: vec!["git status".to_string()],
            summary: "done".to_string(),
            final_answer: None,
            stop_reason: None,
            total_cost_usd: None,
            warnings: vec!["watch out".to_string()],
            thread_events: Vec::new(),
            outcome: TaskOutcome::Success,
            turns_executed: 1,
            total_duration_ms: 123,
            average_turn_duration_ms: Some(123.0),
            max_turn_duration_ms: Some(123),
            turn_durations_ms: vec![123],
        };
        processor.finish_output(&result, false);
        processor.take_error().expect("processor should succeed");

        let stdout = String::from_utf8(processor.stdout.take().expect("stdout buffer")).expect("stdout should be utf8");
        let stderr = String::from_utf8(processor.stderr.take().expect("stderr buffer")).expect("stderr should be utf8");

        assert!(stdout.is_empty());
        assert!(stderr.contains("[COMMAND]"));
        assert!(stderr.contains("[WARNING]"));
        assert!(stderr.contains("[SUMMARY]"));
        assert!(stderr.contains("[OUTCOME]"));
        assert!(stderr.contains("[FILES]"));
        assert!(stderr.contains("[COMMANDS]"));
        assert!(stderr.contains("[WARNINGS]"));
    }

    #[test]
    fn human_event_line_formats_failures() {
        let line = human_event_line(&ThreadEvent::Error(ThreadErrorEvent { message: "boom".to_string() }))
            .expect("error event should render");
        assert!(line.contains("[ERROR]"));
        assert!(line.contains("boom"));
    }

    #[test]
    fn human_event_line_formats_sandbox_denial() {
        let line = human_event_line(&ThreadEvent::AppSandboxDenied(Box::new(
            vtcode_core::exec::events::AppSandboxDeniedEvent {
                tool: "mcp::demo::get_time".to_string(),
                tier: "off".to_string(),
                uris: vec!["ui://demo/app.html".to_string()],
            },
        )))
        .expect("denial event should render");
        assert!(line.contains("[APP DENIED]"));
        assert!(line.contains("mcp::demo::get_time"));
        assert!(line.contains("ui://demo/app.html"));
    }

    #[test]
    fn human_event_line_neutralizes_denial_uri_escapes() {
        let line = human_event_line(&ThreadEvent::AppSandboxDenied(Box::new(
            vtcode_core::exec::events::AppSandboxDeniedEvent {
                tool: "mcp::demo::get_time".to_string(),
                tier: "off".to_string(),
                uris: vec!["ui://demo/\u{1b}[2Japp.html".to_string()],
            },
        )))
        .expect("denial event should render");
        // Style codes legitimately contain ESC; the attack sequence (ESC + CSI) must not.
        assert!(!line.contains("\u{1b}[2J"), "erase-screen sequence must be broken: {line}");
        assert!(line.contains("ui://demo/"));
    }

    #[test]
    fn human_event_line_preserves_canonical_updated_diagnostic_details() {
        use vtcode_commons::diagnostics::{Diagnostic, DiagnosticSeverity};
        let event = ThreadEvent::ItemUpdated(vtcode_core::exec::events::ItemUpdatedEvent {
            item: ThreadItem {
                context: None,
                id: "diagnostic-3".into(),
                details: ThreadItemDetails::Reasoning(Box::new(ReasoningItem {
                    text: "short summary".into(),
                    stage: Some("diagnosis".into()),
                    diagnostic: Some(Box::new(Diagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: "planning.awaiting_input".into(),
                        summary: "Planning needs input".into(),
                        agent_details: "attempts=3 password=headless-private-secret".into(),
                        correlation_id: "diagnostic-3".into(),
                        actions: Vec::new(),
                    })),
                })),
            },
        });
        let line = human_event_line(&event).unwrap();
        assert!(line.contains("[ERROR]"));
        assert!(line.contains("Planning needs input"));
        assert!(line.contains("Details:"));
        assert!(line.contains("attempts=3"));
        assert!(!line.contains("headless-private-secret"));
    }

    #[test]
    fn human_event_line_formats_diagnosis_reasoning() {
        let line = human_event_line(&ThreadEvent::ItemCompleted(ItemCompletedEvent {
            item: ThreadItem {
                context: None,
                id: "diagnosis-1".to_string(),
                details: ThreadItemDetails::Reasoning(Box::new(ReasoningItem {
                    diagnostic: None,
                    text: "Diagnosis: exec\nObserved: exit 1".to_string(),
                    stage: Some("diagnosis".to_string()),
                })),
            },
        }))
        .expect("diagnosis should render");

        assert!(line.contains("[DIAGNOSIS]"));
        assert!(line.contains("Observed: exit 1"));
    }

    #[test]
    fn human_event_line_formats_harness_verification_events() {
        let line = human_event_line(&ThreadEvent::ItemCompleted(ItemCompletedEvent {
            item: ThreadItem {
                context: None,
                id: "verify-1".to_string(),
                details: ThreadItemDetails::Harness(Box::new(HarnessEventItem {
                    event: HarnessEventKind::VerificationFailed,
                    message: Some("cargo check failed".to_string()),
                    command: Some("cargo check".to_string()),
                    path: None,
                    exit_code: Some(101),
                    attempt: None,
                    error_category: None,
                    duration_ms: None,
                    task_id: None,
                    session_id: None,
                    correlation_id: None,
                    exec_session_id: None,
                    status: None,
                    transcript_path: None,
                    archive_path: None,
                })),
            },
        }))
        .expect("harness event should render");

        assert!(line.contains("[VERIFY FAILED]"));
        assert!(line.contains("cargo check failed"));
    }

    #[test]
    fn human_event_line_formats_blocked_handoff_events() {
        let line = human_event_line(&ThreadEvent::ItemCompleted(ItemCompletedEvent {
            item: ThreadItem {
                context: None,
                id: "handoff-1".to_string(),
                details: ThreadItemDetails::Harness(Box::new(HarnessEventItem {
                    event: HarnessEventKind::BlockedHandoffWritten,
                    message: Some("Blocked handoff written".to_string()),
                    command: None,
                    path: Some("/tmp/current_blocked.md".to_string()),
                    exit_code: None,
                    attempt: None,
                    error_category: None,
                    duration_ms: None,
                    task_id: None,
                    session_id: None,
                    correlation_id: None,
                    exec_session_id: None,
                    status: None,
                    transcript_path: None,
                    archive_path: None,
                })),
            },
        }))
        .expect("harness event should render");

        assert!(line.contains("[HANDOFF]"));
        assert!(line.contains("/tmp/current_blocked.md"));
    }

    #[test]
    fn resolve_exec_event_log_path_appends_jsonl_when_given_directory() {
        let temp = TempDir::new().expect("tempdir");
        let resolved = resolve_exec_event_log_path(temp.path().to_str().expect("tempdir path"), "session-123");

        assert_eq!(resolved.parent(), Some(temp.path()));
        let file_name = resolved.file_name().and_then(|value| value.to_str()).expect("file name");
        assert!(file_name.starts_with("harness-session-123-"));
        assert!(file_name.ends_with(".jsonl"));
    }

    #[test]
    fn effective_exec_events_path_uses_config_when_cli_path_is_absent() {
        let temp = TempDir::new().expect("tempdir");
        let configured = temp.path().join("events.jsonl");

        let resolved =
            effective_exec_events_path(None, Some(configured.to_str().expect("configured path")), "session-123")
                .expect("resolved path");

        assert_eq!(resolved, configured);
    }

    #[test]
    fn effective_exec_events_path_does_not_create_default_harness_artifact() {
        let resolved = effective_exec_events_path(None, Some(""), "session-123");
        assert!(resolved.is_none(), "empty config must not select a global harness path");
        assert!(
            effective_exec_events_path(None, None, "session-123").is_none(),
            "unset config must not select a global harness path"
        );
    }

    #[test]
    fn effective_exec_events_path_prefers_cli_path_over_config() {
        let temp = TempDir::new().expect("tempdir");
        let cli = temp.path().join("cli-events.jsonl");
        let configured = temp.path().join("configured-events.jsonl");

        let resolved = effective_exec_events_path(
            Some(cli.as_path()),
            Some(configured.to_str().expect("configured path")),
            "session-123",
        )
        .expect("resolved path");

        assert_eq!(resolved, cli);
    }

    #[test]
    fn final_tail_includes_summary_and_metrics() {
        let result = TaskResults {
            created_contexts: Vec::new(),
            modified_files: Vec::new(),
            executed_commands: Vec::new(),
            summary: "Completed work".to_string(),
            final_answer: None,
            stop_reason: None,
            total_cost_usd: None,
            warnings: Vec::new(),
            thread_events: vec![ThreadEvent::TurnCompleted(TurnCompletedEvent {
                final_response_item_id: None,
                completed_at: None,
                usage: Usage::default(),
                in_progress_exec_sessions: Vec::new(),
            })],
            outcome: TaskOutcome::Success,
            turns_executed: 2,
            total_duration_ms: 250,
            average_turn_duration_ms: Some(125.0),
            max_turn_duration_ms: Some(200),
            turn_durations_ms: vec![50, 200],
        };

        let rendered = render_final_tail(&result, true);
        assert!(rendered.contains("[SUMMARY]"));
        assert!(rendered.contains("Completed work"));
        assert!(rendered.contains("dry_run"));
        assert!(rendered.contains("true"));
    }
}
