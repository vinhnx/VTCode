use super::AgentRunner;
use super::constants::ROLE_USER;
use crate::config::constants::tools;
use crate::core::agent::session::AgentSessionState;
use crate::core::agent::task::TaskOutcome;
use crate::core::loop_detector::READ_PAUSE_PREFIX;
use crate::llm::providers::gemini::wire::{Content, Part};
use serde_json::Value;
use std::path::Path;

/// Tool-free final turn after a hard loop stop.
pub(super) const LOOP_SYNTHESIS_DIRECTIVE: &str = "Tool loop detected: repeated tool calls stopped. Tools are disabled for this final turn. Report your findings now using only evidence already collected, state what remains unknown or unverified, and do not claim work you did not complete.";

fn push_loop_warning(session_state: &mut AgentSessionState, warning: String) {
    session_state.push_warning(warning.clone());
    session_state.conversation.push(Content {
        role: ROLE_USER.to_owned(),
        parts: vec![Part::Text { text: warning, thought_signature: None }],
    });
}

/// What loop detection decided about a call that has not run yet.
pub(super) enum LoopCheck {
    Proceed,
    /// Answer the call with this reason instead of running it; the run goes on.
    Skip(String),
    /// A hard limit was exceeded for this reason.
    Stop(String),
}

impl AgentRunner {
    /// Record a tool call for loop detection.
    ///
    /// On [`LoopCheck::Stop`] the caller must
    /// settle the turn's tool calls and then call [`Self::stop_for_loop`], so
    /// the stop message follows every tool response in the history.
    pub(super) fn check_for_loop(&self, name: &str, args: &Value, session_state: &mut AgentSessionState) -> LoopCheck {
        let (warning, hard_limit) = {
            let mut detector = self.loop_detector.lock();
            let warning = detector.record_call(name, args);
            let hard_limit = warning.is_some() && detector.is_hard_limit_exceeded(name);
            (warning, hard_limit)
        };
        let Some(warning) = warning else {
            return LoopCheck::Proceed;
        };
        if !self.quiet {
            tracing::warn!(?warning, "Loop detector warning");
        }
        if hard_limit {
            return LoopCheck::Stop(warning);
        }
        if warning.starts_with(READ_PAUSE_PREFIX) {
            return LoopCheck::Skip(warning);
        }
        // Inject soft loop warnings into conversation so the LLM sees them
        // and can self-correct (re-plan, use alternatives, synthesize).
        push_loop_warning(session_state, warning);
        LoopCheck::Proceed
    }

    /// End tool use after a hard loop stop: the first one grants a tool-free
    /// synthesis turn, a second one ends the run.
    pub(super) fn stop_for_loop(&self, reason: String, session_state: &mut AgentSessionState) {
        push_loop_warning(session_state, reason);
        if session_state.loop_synthesis_used {
            session_state.is_completed = true;
            session_state.outcome = TaskOutcome::LoopDetected;
        } else {
            // Stopping here discarded everything the run had learned (a
            // subagent returned no findings). Grant one tool-free turn.
            session_state.loop_synthesis_used = true;
            session_state.loop_synthesis_pending = true;
            session_state.add_synthetic_user_message(LOOP_SYNTHESIS_DIRECTIVE.to_owned());
        }
    }

    pub(super) fn normalize_tool_args(&self, name: &str, args: Value, session_state: &mut AgentSessionState) -> Value {
        let mut normalized = match args {
            Value::Object(map) => map,
            other => return other,
        };

        let workspace_path = self._workspace.to_string_lossy().into_owned();
        let fallback_dir = session_state.last_dir_path.clone().unwrap_or_else(|| workspace_path.clone());

        if name == tools::LIST_FILES {
            normalized
                .entry("path".to_string())
                .or_insert_with(|| Value::String(fallback_dir));
        }

        if matches!(name, tools::READ_FILE | tools::WRITE_FILE | tools::EDIT_FILE | tools::CREATE_FILE)
            && !(name == tools::READ_FILE && normalized.contains_key("file_path"))
            && let Some(last_file) = session_state.last_file_path.clone()
        {
            normalized.entry("path".to_string()).or_insert_with(|| Value::String(last_file));
        }

        let normalized = Value::Object(normalized);
        if let Some(transform) = &self.tool_arg_transform {
            return transform(name, normalized);
        }
        normalized
    }

    pub(super) fn update_last_paths_from_args(&self, name: &str, args: &Value, session_state: &mut AgentSessionState) {
        let remember_file = |state: &mut AgentSessionState, path: &str| {
            state.last_file_path = Some(path.to_string());
            if let Some(parent) = Path::new(path).parent() {
                state.last_dir_path = Some(parent.to_string_lossy().into_owned());
            }
        };

        if let Some(path) = args.get("file_path").and_then(|value| value.as_str()) {
            remember_file(session_state, path);
            return;
        }

        let Some(path) = args.get("path").and_then(|value| value.as_str()) else {
            return;
        };
        if matches!(name, tools::READ_FILE | tools::WRITE_FILE | tools::EDIT_FILE | tools::CREATE_FILE) {
            remember_file(session_state, path);
        } else {
            session_state.last_dir_path = Some(path.to_string());
        }
    }
}
