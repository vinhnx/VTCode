use anyhow::{Context, Result};
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::Mutex;

use vtcode_core::mcp::{ElicitationAction, McpElicitationHandler, McpElicitationRequest, McpElicitationResponse};
use vtcode_core::{NotificationEvent, send_global_notification};

use crate::agent::runloop::unified::approval_prompts::ApprovalPrompts;

/// Interactive handler that prompts the user on the terminal when an MCP provider
/// requests additional input via the elicitation flow.
pub(crate) struct InteractiveMcpElicitationHandler {
    prompt_lock: Mutex<()>,
    approval_prompts: Arc<parking_lot::RwLock<ApprovalPrompts>>,
}

impl InteractiveMcpElicitationHandler {
    pub(crate) fn new(approval_prompts: Arc<parking_lot::RwLock<ApprovalPrompts>>) -> Self {
        Self { prompt_lock: Mutex::new(()), approval_prompts }
    }
}

/// Scrub server-originated elicitation text before it reaches logs: redact
/// secrets, neutralize terminal control/bidi characters, and bound length.
fn elicitation_log_text(text: &str, max_chars: usize) -> String {
    let redacted = vtcode_commons::sanitizer::redact_secrets(text.to_string());
    vtcode_commons::sanitizer::sanitize_terminal_text(&redacted, max_chars)
}

#[async_trait]
impl McpElicitationHandler for InteractiveMcpElicitationHandler {
    async fn handle_elicitation(
        &self,
        provider: &str,
        request: McpElicitationRequest,
    ) -> Result<McpElicitationResponse> {
        use std::io::{self, Write};

        if *self.approval_prompts.read() == ApprovalPrompts::Refuse {
            tracing::info!("Auto-declining MCP elicitation from '{}' due to approval policy", provider);
            return Ok(McpElicitationResponse {
                action: ElicitationAction::Decline,
                content: None,
                meta: None,
            });
        }

        let _guard = self.prompt_lock.lock().await;

        tracing::info!("MCP elicitation request from '{}'", provider);
        tracing::info!("{}", elicitation_log_text(&request.message, 500));

        if !request.requested_schema.is_null() {
            let schema_display = serde_json::to_string_pretty(&request.requested_schema)
                .context("Failed to format MCP elicitation schema")?;
            tracing::debug!("Expected response schema:\n{}", elicitation_log_text(&schema_display, 2000));
        }

        // In TUI mode crossterm owns the terminal; raw print!/stdin would
        // corrupt the display and block the event loop.  Auto-decline so
        // the MCP server gets a clear response instead of hanging.
        if vtcode_tui_runtime::ui::is_tui_mode() {
            tracing::info!("MCP elicitation auto-declined in TUI mode");
            return Ok(McpElicitationResponse {
                action: ElicitationAction::Decline,
                content: None,
                meta: None,
            });
        }

        // Notify only once a visible terminal prompt will actually be shown.
        // The global manager applies event, focus, and security gates; never
        // fall back to a raw bell here, which would bypass those preferences.
        if let Err(err) = send_global_notification(NotificationEvent::PermissionPrompt {
            title: "VT Code input required".to_string(),
            message: format!("MCP provider `{provider}` is waiting for input."),
        })
        .await
        {
            tracing::debug!(error = %err, "Failed to emit MCP HITL notification");
        }

        tracing::info!("Enter JSON to accept, press Enter to decline, or type 'cancel' to cancel the operation.");
        print!("Response> ");
        io::stdout().flush().ok();

        let input = tokio::task::spawn_blocking(|| {
            let mut buffer = String::new();
            io::stdin().read_line(&mut buffer).map(|_| buffer)
        })
        .await
        .context("Failed to read elicitation response")??;

        let trimmed = input.trim();

        if trimmed.eq_ignore_ascii_case("cancel") {
            tracing::info!("Cancelling elicitation request from '{}'.", provider);
            return Ok(McpElicitationResponse {
                action: ElicitationAction::Cancel,
                content: None,
                meta: None,
            });
        }

        if trimmed.is_empty() {
            tracing::info!("Declining elicitation request from '{}'.", provider);
            return Ok(McpElicitationResponse {
                action: ElicitationAction::Decline,
                content: None,
                meta: None,
            });
        }

        let content: Value = serde_json::from_str(trimmed).context("Elicitation response must be valid JSON")?;

        tracing::info!("Submitting elicitation response to '{}'.", provider);

        Ok(McpElicitationResponse {
            action: ElicitationAction::Accept,
            content: Some(content),
            meta: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn refused_prompts_decline_the_elicitation() {
        let prompts = Arc::new(parking_lot::RwLock::new(ApprovalPrompts::Refuse));
        let request = McpElicitationRequest {
            message: "Your name?".to_string(),
            requested_schema: json!({"type": "object"}),
        };
        let response = InteractiveMcpElicitationHandler::new(prompts)
            .handle_elicitation("notes", request)
            .await
            .expect("declined response");
        assert!(matches!(response.action, ElicitationAction::Decline));
    }

    #[test]
    fn elicitation_log_text_redacts_secrets_and_neutralizes_controls() {
        let secret = format!("{}-{}", "sk-test1234567890abcdef", "elicitation");
        let scrubbed = elicitation_log_text(&format!("need {secret}\nnext\u{202e}line"), 500);
        assert!(!scrubbed.contains(&secret), "secret must not reach logs: {scrubbed}");
        assert!(scrubbed.contains("[REDACTED_SECRET]"), "{scrubbed}");
        assert!(!scrubbed.contains('\n'), "controls must be neutralized: {scrubbed}");
        assert!(!scrubbed.contains('\u{202e}'), "bidi controls must be neutralized: {scrubbed}");

        let bounded = elicitation_log_text(&"y".repeat(100), 10);
        assert!(bounded.chars().count() <= 11, "output must be bounded: {bounded}");
    }
}
