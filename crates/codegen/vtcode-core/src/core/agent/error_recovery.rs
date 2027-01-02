use std::collections::VecDeque;
use std::time::Instant;

// Re-export from vtcode-config so call sites outside this module keep compiling.
pub use vtcode_config::constants::execution::DEFAULT_MAX_RECENT_ERRORS;

/// Minimum time between interactive recovery prompts.
const RECOVERY_PROMPT_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(Debug, Clone, Default)]
pub struct ErrorRecoveryState {
    /// Newest first, capped at [`DEFAULT_MAX_RECENT_ERRORS`].
    pub recent_errors: VecDeque<RecentError>,
    last_recovery_prompt: Option<Instant>,
}

#[derive(Debug, Clone)]
pub struct RecentError {
    pub tool_name: String,
    pub error_message: String,
    pub error_type: ErrorType,
}

/// Operation domain in which an error occurred.
///
/// Groups failures by *where* they happened. This is a different axis from
/// [`vtcode_commons::ErrorCategory`], which classifies *why* an operation
/// failed; do not use this enum for retry decisions.
#[derive(Debug, Clone, Copy, Eq, Hash, PartialEq)]
pub enum ErrorType {
    ToolExecution,
    Timeout,
    Other,
}

impl ErrorRecoveryState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_error(&mut self, tool_name: &str, error_message: String, error_type: ErrorType) {
        self.recent_errors.push_front(RecentError {
            tool_name: tool_name.to_string(),
            error_message,
            error_type,
        });

        if self.recent_errors.len() > DEFAULT_MAX_RECENT_ERRORS {
            self.recent_errors.pop_back();
        }
    }

    /// Returns `true` if enough time has elapsed since the last recovery prompt
    /// to show another one.
    pub fn can_prompt_user(&self) -> bool {
        self.last_recovery_prompt
            .is_none_or(|last_prompt| last_prompt.elapsed() >= RECOVERY_PROMPT_COOLDOWN)
    }

    /// Records that a recovery prompt was shown to the user, resetting the cooldown.
    pub fn mark_prompt_shown(&mut self) {
        self.last_recovery_prompt = Some(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::constants::tools;

    #[test]
    fn test_record_error() {
        let mut state = ErrorRecoveryState::new();

        state.record_error(tools::GREP_FILE, "Pattern not found".to_string(), ErrorType::ToolExecution);

        assert_eq!(state.recent_errors.len(), 1);
        assert_eq!(state.recent_errors[0].tool_name, tools::GREP_FILE);
    }

    #[test]
    fn test_error_limit() {
        let mut state = ErrorRecoveryState::new();

        for i in 0..15 {
            state.record_error(&format!("tool_{}", i % 3), format!("error {i}"), ErrorType::ToolExecution);
        }

        assert_eq!(state.recent_errors.len(), DEFAULT_MAX_RECENT_ERRORS);
    }

    #[test]
    fn test_cooldown() {
        let mut state = ErrorRecoveryState::new();

        assert!(state.can_prompt_user());

        state.mark_prompt_shown();
        assert!(!state.can_prompt_user());
    }
}
