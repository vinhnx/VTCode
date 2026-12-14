use crate::utils::current_timestamp;
use hashbrown::HashMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Represents a single decision made by the agent
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Decision {
    pub id: String,
    pub timestamp: u64,
    pub context: DecisionContext,
    pub reasoning: String,
    pub action: Action,
    pub outcome: Option<DecisionOutcome>,
    pub confidence_score: Option<f64>,
}

/// Context information that led to a decision
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionContext {
    pub conversation_turn: usize,
    pub user_input: Option<String>,
    pub previous_actions: Vec<String>,
    pub available_tools: Vec<String>,
    pub current_state: HashMap<String, Value>,
}

/// Action taken as a result of the decision
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Action {
    ToolCall {
        name: String,
        args: Value,
        expected_outcome: String,
    },
    Response {
        content: String,
        response_type: ResponseType,
    },

    ErrorRecovery {
        error_type: String,
        recovery_strategy: String,
    },
}

/// Type of response given to user
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum ResponseType {
    Text,
    ToolExecution,
    ErrorHandling,
    ContextSummary,
}

/// Outcome of a decision
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DecisionOutcome {
    Success {
        result: String,
        metrics: HashMap<String, Value>,
    },
    Failure {
        error: String,
        recovery_attempts: usize,
        context_preserved: bool,
    },
    Partial {
        result: String,
        issues: Vec<String>,
    },
}

/// Decision tracker for maintaining transparency
pub struct DecisionTracker {
    decisions: Vec<Decision>,
    current_context: DecisionContext,
    session_start: u64,
}

impl Default for DecisionTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl DecisionTracker {
    pub fn new() -> Self {
        let now = current_timestamp();

        Self {
            decisions: Vec::new(),
            current_context: DecisionContext {
                conversation_turn: 0,
                user_input: None,
                previous_actions: Vec::new(),
                available_tools: Vec::new(),
                current_state: HashMap::new(),
            },
            session_start: now,
        }
    }

    /// Record a decision
    /// Note: Takes ownership of action to avoid cloning when possible
    pub fn record_decision(&mut self, reasoning: String, action: Action, confidence_score: Option<f64>) -> String {
        let decision_id = format!("decision_{}_{}", self.session_start, self.decisions.len());

        // Generate action summary before moving action into decision
        let action_summary: String = match &action {
            Action::ToolCall { name, .. } => format!("tool_call:{name}"),
            Action::Response { response_type, .. } => format!("response:{response_type:?}"),
            Action::ErrorRecovery { .. } => "error_recovery".into(),
        };

        let decision = Decision {
            id: decision_id.clone(),
            timestamp: current_timestamp(),
            context: self.current_context.clone(),
            reasoning,
            action, // Move instead of clone
            outcome: None,
            confidence_score,
        };

        self.decisions.push(decision);

        // Update previous actions for next decision
        self.current_context.previous_actions.push(action_summary);

        decision_id
    }

    /// Get the latest decision made
    pub fn latest_decision(&self) -> Option<&Decision> {
        self.decisions.last()
    }

    /// Get the N most recent decisions
    pub fn recent_decisions(&self, count: usize) -> Vec<&Decision> {
        self.decisions.iter().rev().take(count).collect()
    }

    /// Prune decisions older than the specified duration (in seconds)
    /// Returns the number of decisions removed
    pub fn prune_old_decisions(&mut self, max_age_secs: u64) -> usize {
        let now = current_timestamp();
        let cutoff = now.saturating_sub(max_age_secs);
        let before_len = self.decisions.len();

        self.decisions.retain(|d| d.timestamp >= cutoff);

        before_len.saturating_sub(self.decisions.len())
    }

    /// Prune decisions to keep only the most recent N entries
    /// Returns the number of decisions removed
    pub fn prune_to_count(&mut self, max_count: usize) -> usize {
        if self.decisions.len() <= max_count {
            return 0;
        }

        let excess = self.decisions.len() - max_count;
        self.decisions.drain(0..excess);
        excess
    }

    /// Auto-prune based on sensible defaults: keep last 500 decisions or last 30 minutes
    /// Call this periodically (e.g., at turn start) to prevent unbounded growth
    pub fn auto_prune(&mut self) -> usize {
        const MAX_DECISIONS: usize = 500;
        const MAX_AGE_SECS: u64 = 30 * 60; // 30 minutes

        let by_age = self.prune_old_decisions(MAX_AGE_SECS);
        let by_count = self.prune_to_count(MAX_DECISIONS);

        by_age + by_count
    }
}
