use super::{ReplyKind, completion_reply_text, latest_direct_background_completion_identity};
use vtcode_core::config::constants::tools as tool_names;
use vtcode_core::llm::provider as uni;
use vtcode_core::llm::provider::{LLMError, LLMRequest, LLMResponse};

struct PanicProvider;

#[async_trait::async_trait]
impl uni::LLMProvider for PanicProvider {
    fn name(&self) -> &str {
        "panic"
    }

    async fn generate(&self, _request: LLMRequest) -> Result<LLMResponse, LLMError> {
        panic!("immediate direct tool completion should not call generate");
    }

    fn supported_models(&self) -> Vec<String> {
        vec!["panic-model".to_string()]
    }

    fn validate_request(&self, _request: &LLMRequest) -> Result<(), LLMError> {
        Ok(())
    }
}

#[test]
fn completion_reply_text_reports_successful_run_command() {
    let history = vec![
        uni::Message::assistant_with_tools(
            String::new(),
            vec![uni::ToolCall::function(
                "direct_command_session_1".to_string(),
                tool_names::UNIFIED_EXEC.to_string(),
                serde_json::json!({"action":"run","command":"cargo check"}).to_string(),
            )],
        ),
        uni::Message::tool_response(
            "direct_command_session_1".to_string(),
            serde_json::json!({"exit_code":0}).to_string(),
        ),
    ];

    let text = completion_reply_text(&history, ReplyKind::Immediate).expect("completion text");
    assert!(text.contains("`cargo check` completed successfully (exit code 0)."));
    assert!(text.contains("Suggested next steps:"));
    assert!(text.contains("cargo nextest run"));
}

#[test]
fn completion_reply_text_reports_success_with_implicit_exec_run_action() {
    let history = vec![
        uni::Message::assistant_with_tools(
            String::new(),
            vec![uni::ToolCall::function(
                "direct_command_session_1".to_string(),
                tool_names::UNIFIED_EXEC.to_string(),
                serde_json::json!({"command":"cargo check"}).to_string(),
            )],
        ),
        uni::Message::tool_response(
            "direct_command_session_1".to_string(),
            serde_json::json!({"exit_code":0}).to_string(),
        ),
    ];

    let text = completion_reply_text(&history, ReplyKind::Immediate).expect("completion text");
    assert!(text.contains("`cargo check` completed successfully (exit code 0)."));
}

#[test]
fn completion_reply_text_reports_failed_read_call() {
    let history = vec![
        uni::Message::assistant_with_tools(
            String::new(),
            vec![uni::ToolCall::function(
                "direct_file_operation_1".to_string(),
                tool_names::UNIFIED_FILE.to_string(),
                serde_json::json!({"action":"read","path":"docs/project/TODO.md"}).to_string(),
            )],
        ),
        uni::Message::tool_response(
            "direct_file_operation_1".to_string(),
            serde_json::json!({"error":"limit must be greater than zero"}).to_string(),
        ),
    ];

    let text = completion_reply_text(&history, ReplyKind::Immediate).expect("completion text");
    assert!(text.contains("`read docs/project/TODO.md` completed with an error."));
    assert!(text.contains("Failure details are shown above."));
}

#[test]
fn completion_reply_text_reports_started_background_subagent() {
    let history = vec![
        uni::Message::assistant_with_tools(
            String::new(),
            vec![uni::ToolCall::function(
                "direct_spawn_agent_1".to_string(),
                tool_names::SPAWN_AGENT.to_string(),
                serde_json::json!({
                    "agent_type":"rust-engineer",
                    "message":"review code",
                    "background": true
                })
                .to_string(),
            )],
        ),
        uni::Message::tool_response(
            "direct_spawn_agent_1".to_string(),
            serde_json::json!({
                "agent_name":"rust-engineer",
                "background": true,
                "status":"queued"
            })
            .to_string(),
        ),
    ];

    let text = completion_reply_text(&history, ReplyKind::Immediate).expect("direct completion reply");
    assert!(text.contains("`rust-engineer subagent` started in the background."));
    assert!(text.contains("Use `/agent` to inspect or continue it."));
}

#[test]
fn completion_reply_text_reports_started_background_subprocess() {
    let history = vec![
        uni::Message::assistant_with_tools(
            String::new(),
            vec![uni::ToolCall::function(
                "direct_spawn_background_subprocess_1".to_string(),
                tool_names::SPAWN_BACKGROUND_SUBPROCESS.to_string(),
                serde_json::json!({
                    "agent_type":"background-demo",
                    "message":"run demo",
                })
                .to_string(),
            )],
        ),
        uni::Message::tool_response(
            "direct_spawn_background_subprocess_1".to_string(),
            serde_json::json!({
                "agent_name":"background-demo",
                "status":"starting",
                "desired_enabled": true
            })
            .to_string(),
        ),
    ];

    let text = completion_reply_text(&history, ReplyKind::Immediate).expect("direct completion reply");
    assert!(text.contains("`background-demo subagent` started in the background."));
    assert!(text.contains("Use `/agent` to inspect or continue it."));
}

#[test]
fn direct_background_completion_identity_matches_raw_and_managed_events() {
    let raw_history = vec![
        uni::Message::assistant_with_tools(
            String::new(),
            vec![uni::ToolCall::function(
                "direct_exec_command_1".to_string(),
                tool_names::UNIFIED_EXEC.to_string(),
                serde_json::json!({"action":"run","command":"cargo check"}).to_string(),
            )],
        ),
        uni::Message::tool_response(
            "direct_exec_command_1".to_string(),
            serde_json::json!({
                "background": true,
                "session_id": "run-123",
                "lifecycle_state": "running"
            })
            .to_string(),
        ),
    ];
    assert_eq!(latest_direct_background_completion_identity(&raw_history).as_deref(), Some("exec:run-123:run-123"));

    let managed_history = vec![
        uni::Message::assistant_with_tools(
            String::new(),
            vec![uni::ToolCall::function(
                "direct_spawn_background_subprocess_1".to_string(),
                tool_names::SPAWN_BACKGROUND_SUBPROCESS.to_string(),
                serde_json::json!({"agent_type":"background-demo","message":"run"}).to_string(),
            )],
        ),
        uni::Message::tool_response(
            "direct_spawn_background_subprocess_1".to_string(),
            serde_json::json!({
                "id": "background-background-demo",
                "exec_session_id": "exec-session-123",
                "status": "running"
            })
            .to_string(),
        ),
    ];
    assert_eq!(
        latest_direct_background_completion_identity(&managed_history).as_deref(),
        Some("background-background-demo:exec-session-123")
    );
}

#[test]
fn completion_reply_text_reports_failed_spawn_agent() {
    let history = vec![
        uni::Message::assistant_with_tools(
            String::new(),
            vec![uni::ToolCall::function(
                "direct_spawn_agent_1".to_string(),
                tool_names::SPAWN_AGENT.to_string(),
                serde_json::json!({
                    "agent_type":"rust-engineer",
                    "message":"review code changes",
                    "background": false
                })
                .to_string(),
            )],
        ),
        uni::Message::tool_response(
            "direct_spawn_agent_1".to_string(),
            serde_json::json!({
                "error": {
                    "message": "Failed to resolve model 'claude-haiku-4.5' for subagent rust-engineer",
                    "error_summary": "[Execution failed] Failed to resolve model 'claude-haiku-4.5' for subagent rust-engineer"
                }
            })
            .to_string(),
        ),
    ];

    let text = completion_reply_text(&history, ReplyKind::Immediate).expect("direct completion reply");
    assert!(text.contains("`rust-engineer subagent` failed to start."));
    assert!(text.contains("The subagent did not start. Failure details are shown above."));
    assert!(!text.contains("Use `/agent` to inspect or continue it."));
    assert!(text.contains("Retry the subagent with a supported model or provider configuration."));
}

#[test]
fn completion_reply_text_reports_failed_spawn_agent_with_background_fallback() {
    let history = vec![
        uni::Message::assistant_with_tools(
            String::new(),
            vec![uni::ToolCall::function(
                "direct_spawn_agent_1".to_string(),
                tool_names::SPAWN_AGENT.to_string(),
                serde_json::json!({
                    "agent_type":"background-demo",
                    "message":"run demo",
                    "background": false
                })
                .to_string(),
            )],
        ),
        uni::Message::tool_response(
            "direct_spawn_agent_1".to_string(),
            serde_json::json!({
                "error": {
                    "message": "spawn_agent no longer launches managed background helpers. Use spawn_background_subprocess for agent 'background-demo' instead."
                },
                "fallback_tool": tool_names::SPAWN_BACKGROUND_SUBPROCESS,
                "fallback_tool_args": {
                    "agent_type": "background-demo",
                    "message": "run demo"
                }
            })
            .to_string(),
        ),
    ];

    let text = completion_reply_text(&history, ReplyKind::Immediate).expect("direct completion reply");
    assert!(text.contains("`background-demo subagent` failed to start."));
    assert!(text.contains("Retry the subagent with `spawn_background_subprocess`."));
    assert!(!text.contains("supported model or provider configuration"));
}

#[test]
fn completion_reply_text_reports_background_subprocess_config_error() {
    let history = vec![
        uni::Message::assistant_with_tools(
            String::new(),
            vec![uni::ToolCall::function(
                "direct_spawn_background_subprocess_1".to_string(),
                tool_names::SPAWN_BACKGROUND_SUBPROCESS.to_string(),
                serde_json::json!({
                    "agent_type":"background-demo",
                    "message":"run demo",
                })
                .to_string(),
            )],
        ),
        uni::Message::tool_response(
            "direct_spawn_background_subprocess_1".to_string(),
            serde_json::json!({
                "error": {
                    "message": "Background subagents are disabled by configuration"
                }
            })
            .to_string(),
        ),
    ];

    let text = completion_reply_text(&history, ReplyKind::Immediate).expect("direct completion reply");
    assert!(text.contains("`background-demo subagent` failed to start."));
    assert!(text.contains("Enable `[subagents.background] enabled = true`"));
    assert!(text.contains("launch the subagent in the foreground instead"));
    assert!(!text.contains("supported model or provider configuration"));
}

#[test]
fn completion_reply_text_returns_none_without_direct_tool_tail() {
    let history = vec![
        uni::Message::tool_response(
            "direct_command_session_1".to_string(),
            serde_json::json!({"exit_code":0}).to_string(),
        ),
        uni::Message::assistant("cargo check completed.".to_string()),
    ];

    assert!(completion_reply_text(&history, ReplyKind::Immediate).is_none());
}

#[test]
fn completion_reply_text_immediate_for_cargo_fmt_suggests_next_steps() {
    let history = vec![
        uni::Message::assistant_with_tools(
            String::new(),
            vec![uni::ToolCall::function(
                "direct_command_session_1".to_string(),
                tool_names::UNIFIED_EXEC.to_string(),
                serde_json::json!({"action":"run","command":"cargo fmt"}).to_string(),
            )],
        ),
        uni::Message::tool_response(
            "direct_command_session_1".to_string(),
            serde_json::json!({"exit_code":0,"output":""}).to_string(),
        ),
    ];

    let text = completion_reply_text(&history, ReplyKind::Immediate).expect("direct completion reply");
    assert!(text.contains("`cargo fmt` completed successfully (exit code 0)."));
    assert!(text.contains("No terminal output was produced."));
    assert!(text.contains("cargo check"));
    assert!(text.contains("cargo clippy --workspace --all-targets -- -D warnings"));
}

#[tokio::test]
async fn immediate_completion_skips_llm_suggestion_generation() {
    let history = vec![
        uni::Message::assistant_with_tools(
            String::new(),
            vec![uni::ToolCall::function(
                "direct_command_session_1".to_string(),
                tool_names::UNIFIED_EXEC.to_string(),
                serde_json::json!({"action":"run","command":"cargo fmt"}).to_string(),
            )],
        ),
        uni::Message::tool_response(
            "direct_command_session_1".to_string(),
            serde_json::json!({"exit_code":0,"output":""}).to_string(),
        ),
    ];

    let text = super::generate_completion_reply_with_suggestions(
        &history,
        ReplyKind::Immediate,
        &PanicProvider,
        "panic-model",
    )
    .await
    .expect("direct completion reply");

    assert!(text.contains("`cargo fmt` completed successfully (exit code 0)."));
    assert!(text.contains("cargo check"));
}

#[test]
fn completion_reply_text_finds_latest_tool_before_assistant_summary() {
    let history = vec![
        uni::Message::assistant_with_tools(
            String::new(),
            vec![uni::ToolCall::function(
                "direct_command_session_1".to_string(),
                tool_names::UNIFIED_EXEC.to_string(),
                serde_json::json!({"action":"run","command":"cargo fmt"}).to_string(),
            )],
        ),
        uni::Message::tool_response(
            "direct_command_session_1".to_string(),
            serde_json::json!({"exit_code":0,"output":""}).to_string(),
        ),
        uni::Message::assistant("`cargo fmt` completed successfully.".to_string()),
    ];

    let text = completion_reply_text(&history, ReplyKind::Immediate).expect("completion text");
    assert!(text.contains("`cargo fmt` completed successfully (exit code 0)."));
}

#[test]
fn parse_suggestion_lines_strips_bullet_prefixes() {
    let input = "- Verify the build with `cargo check`.\n• Run tests.\n3. Check clippy.\n  \n";
    let steps = super::parse_suggestion_lines(input);
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[0], "Verify the build with `cargo check`.");
    assert_eq!(steps[1], "Run tests.");
    assert_eq!(steps[2], "Check clippy.");
}

#[test]
fn parse_suggestion_lines_caps_at_four() {
    let input = "a\nb\nc\nd\ne\nf\n";
    let steps = super::parse_suggestion_lines(input);
    assert_eq!(steps.len(), 4);
}

#[test]
fn parse_suggestion_lines_handles_empty_input() {
    assert!(super::parse_suggestion_lines("").is_empty());
    assert!(super::parse_suggestion_lines("   \n  \n").is_empty());
}

#[test]
fn append_next_steps_empty_returns_base() {
    let base = "command completed.";
    assert_eq!(super::append_next_steps(base, &[]), base);
}

#[test]
fn append_next_steps_formats_bullets() {
    let base = "status";
    let steps = vec!["step one".to_string(), "step two".to_string()];
    let result = super::append_next_steps(base, &steps);
    assert_eq!(result, "status\n\nSuggested next steps:\n- step one\n- step two");
}

fn yielded_exec_history(tool_name: &str, payload: serde_json::Value) -> Vec<uni::Message> {
    vec![
        uni::Message::assistant_with_tools(
            String::new(),
            vec![uni::ToolCall::function(
                "direct_exec_command_1".to_string(),
                tool_name.to_string(),
                serde_json::json!({"action":"run","command":"cargo check"}).to_string(),
            )],
        ),
        uni::Message::tool_response("direct_exec_command_1".to_string(), payload.to_string()),
    ]
}

#[test]
fn exec_command_yielded_run_keeps_a_direct_completion_identity() {
    for tool_name in [tool_names::EXEC_COMMAND, tool_names::UNIFIED_EXEC] {
        let history = yielded_exec_history(
            tool_name,
            serde_json::json!({
                "background": false,
                "session_id": "run-be90fd8c",
                "lifecycle_state": "running",
                "next_continue_args": {"session_id": "run-be90fd8c"},
                "next_wait_args": {"session_id": "run-be90fd8c", "action": "wait"},
            }),
        );
        assert_eq!(
            latest_direct_background_completion_identity(&history).as_deref(),
            Some("exec:run-be90fd8c:run-be90fd8c"),
            "tool {tool_name} must hand a yielded session back to the same completion identity"
        );
        let text = completion_reply_text(&history, ReplyKind::Immediate).expect("status reply");
        assert!(text.contains("`cargo check` is still running in the background (session `run-be90fd8c`)."));
        assert!(text.contains("`next_wait_args`"));
    }
}

#[test]
fn exec_command_background_run_still_has_a_completion_identity() {
    let history = yielded_exec_history(
        tool_names::EXEC_COMMAND,
        serde_json::json!({"background": true, "session_id": "run-bg", "status": "running"}),
    );
    assert_eq!(latest_direct_background_completion_identity(&history).as_deref(), Some("exec:run-bg:run-bg"));
}
