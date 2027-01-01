use vtcode_core::config::constants::output_limits;
use vtcode_core::hooks::{HookMessage, HookMessageLevel};
use vtcode_core::llm::provider as uni;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};

pub(crate) fn render_hook_messages(renderer: &mut AnsiRenderer, messages: &[HookMessage]) {
    for message in messages {
        let text = message.text.trim();
        if text.is_empty() {
            continue;
        }

        let style = match message.level {
            HookMessageLevel::Info => MessageStyle::Info,
            HookMessageLevel::Warning => MessageStyle::Warning,
            HookMessageLevel::Error => MessageStyle::Error,
        };

        // Rendering is cosmetic; a failed render must not stop the turn. Log and continue.
        if let Err(err) = renderer.line(style, text) {
            tracing::warn!(error = %err, "Failed to render lifecycle hook message");
        }
    }
}

pub(crate) fn append_additional_context(history: &mut Vec<uni::Message>, additional_context: Vec<String>) {
    for context in additional_context {
        if !context.trim().is_empty() {
            history.push(uni::Message::system(context));
        }
    }
}

pub(crate) fn truncate_message_content(content: &str) -> String {
    let mut result = String::with_capacity(content.len().min(output_limits::MAX_AGENT_MESSAGES_SIZE));
    let mut truncated = false;

    for line in content.lines() {
        let mut line_bytes = 0;
        let mut end = 0;
        for (idx, ch) in line.char_indices() {
            let ch_len = ch.len_utf8();
            if line_bytes + ch_len > output_limits::MAX_LINE_LENGTH {
                truncated = true;
                break;
            }
            line_bytes += ch_len;
            end = idx + ch_len;
        }
        let trimmed_line = &line[..end];
        if result.len() + trimmed_line.len() + 1 > output_limits::MAX_AGENT_MESSAGES_SIZE {
            truncated = true;
            break;
        }
        result.push_str(trimmed_line);
        result.push('\n');
    }

    if truncated {
        result.push_str("[... content truncated due to size limit ...]");
    }

    result
}

pub(crate) fn enforce_history_limits(history: &mut Vec<uni::Message>) {
    let max_messages = output_limits::DEFAULT_MESSAGE_LIMIT.min(output_limits::MAX_MESSAGE_LIMIT);
    while history.len() > max_messages {
        if !remove_oldest_non_system(history) {
            break;
        }
    }

    loop {
        let total_bytes: usize = history.iter().map(|msg| msg.content.as_text().len()).sum();
        if total_bytes <= output_limits::MAX_ALL_MESSAGES_SIZE {
            break;
        }
        if !remove_oldest_non_system(history) {
            break;
        }
    }
}

fn remove_oldest_non_system(history: &mut Vec<uni::Message>) -> bool {
    if history.is_empty() {
        return false;
    }
    if history[0].role != uni::MessageRole::System {
        history.remove(0);
        return true;
    }
    if history.len() > 1 {
        history.remove(1);
        return true;
    }
    false
}
/// Fixed turn-loop horizon for the churn balancer. It used to scale with the
/// removed per-turn tool-loop budget; the repetition-evidence gate keeps the
/// trigger behavior-bounded on a fixed window.
const TURN_BALANCER_WINDOW: usize = 20;

pub(crate) fn should_trigger_turn_balancer(step_count: usize, repeated: usize, repeat_limit: usize) -> bool {
    let step_threshold = TURN_BALANCER_WINDOW.saturating_mul(3) / 4;
    let effective_repeat_limit = repeat_limit.max(3);
    step_count > step_threshold && repeated >= effective_repeat_limit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balancer_triggers_after_three_quarters_and_effective_repeat_limit() {
        assert!(should_trigger_turn_balancer(16, 3, 3));
        assert!(!should_trigger_turn_balancer(15, 3, 3));
        assert!(!should_trigger_turn_balancer(16, 2, 3));
        assert!(!should_trigger_turn_balancer(16, 2, 2));
    }

    #[test]
    fn truncate_message_content_limits_lines_and_size() {
        let long_line = "a".repeat(output_limits::MAX_LINE_LENGTH + 16);
        let truncated = truncate_message_content(&long_line);

        assert!(truncated.contains("content truncated"));
        assert!(truncated.len() <= output_limits::MAX_AGENT_MESSAGES_SIZE);
    }

    #[test]
    fn enforce_history_limits_caps_message_count_and_keeps_system() {
        let mut history = Vec::new();
        history.push(uni::Message::system("system".to_string()));
        for idx in 0..(output_limits::DEFAULT_MESSAGE_LIMIT + 1) {
            history.push(uni::Message::assistant(format!("msg {idx}")));
        }

        enforce_history_limits(&mut history);

        assert!(history.len() <= output_limits::DEFAULT_MESSAGE_LIMIT);
        assert_eq!(history.first().map(|m| m.role), Some(uni::MessageRole::System));
    }

    #[test]
    fn append_additional_context_skips_empty_entries() {
        let mut history = vec![uni::Message::user("prompt".to_string())];

        append_additional_context(
            &mut history,
            vec!["keep me".to_string(), "   ".to_string(), "also keep me".to_string()],
        );

        assert_eq!(history.len(), 3);
        assert_eq!(history[1].role, uni::MessageRole::System);
        assert_eq!(history[1].get_text_content().as_ref(), "keep me");
        assert_eq!(history[2].role, uni::MessageRole::System);
        assert_eq!(history[2].get_text_content().as_ref(), "also keep me");
    }

    #[test]
    fn hook_warning_keeps_warning_severity_and_redacts_operational_details() {
        use vtcode_ui::tui::app::{InlineCommand, InlineHandle};
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let mut renderer = AnsiRenderer::with_inline_ui(InlineHandle::new_for_tests(sender), Default::default());
        render_hook_messages(
            &mut renderer,
            &[HookMessage::warning(
                "Hook needs attention\npassword=hook-private-secret",
            )],
        );
        let InlineCommand::Diagnostic(diagnostic) = receiver.try_recv().unwrap() else {
            panic!("canonical hook warning");
        };
        assert_eq!(diagnostic.severity, vtcode_commons::diagnostics::DiagnosticSeverity::Warning);
        assert_eq!(diagnostic.summary, "Hook needs attention");
        assert!(!diagnostic.agent_details.contains("hook-private-secret"));
    }
}
