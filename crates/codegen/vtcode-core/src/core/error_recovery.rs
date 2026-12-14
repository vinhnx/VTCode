use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Represents an error that occurred during execution
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionError {
    pub id: String,
    pub timestamp: u64,
    pub error_type: ErrorType,
    pub message: String,
    pub context: ErrorContext,
    pub recovery_attempts: Vec<RecoveryAttempt>,
    pub resolved: bool,
}

/// Operation domain in which an error occurred.
///
/// Used by the global error recovery manager and agent-specific error state
/// tracking to group failures by *where* they happened (tool execution, API
/// call, file system, ...). This is a different axis from
/// [`vtcode_commons::ErrorCategory`], which classifies *why* an operation
/// failed (rate limit, timeout, permission denied, ...); do not use this enum
/// for failure classification or retry decisions.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, Hash, PartialEq)]
pub enum ErrorType {
    ToolExecution,
    ApiCall,
    FileSystem,
    Network,
    Validation,
    CircuitBreaker,
    Timeout,
    PermissionDenied,
    InvalidArguments,
    ResourceNotFound,
    Other,
}

/// Context information about where and why the error occurred
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorContext {
    pub conversation_turn: usize,
    pub user_input: Option<String>,
    pub tool_name: Option<String>,
    pub tool_args: Option<Value>,
    pub api_request_size: Option<usize>,
    pub context_size: Option<usize>,
    pub stack_trace: Option<String>,
}

/// A recovery attempt that was made
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryAttempt {
    pub timestamp: u64,
    pub strategy: RecoveryStrategy,
    pub success: bool,
    pub result: String,
    pub new_context_size: Option<usize>,
}

/// Recovery strategy used to handle the error
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum RecoveryStrategy {
    RetryWithBackoff {
        delay_ms: u64,
        attempt_number: usize,
    },

    SimplifyRequest {
        removed_parameters: Vec<String>,
    },
    AlternativeTool {
        original_tool: String,
        alternative_tool: String,
    },
    ContextReset {
        preserved_data: IndexMap<String, Value>,
    },
    ManualIntervention,
}

/// Error recovery manager
pub struct ErrorRecoveryManager {
    errors: Vec<ExecutionError>,
}

impl Default for ErrorRecoveryManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ErrorRecoveryManager {
    pub fn new() -> Self {
        Self {
            errors: Vec::with_capacity(16), // Pre-allocate for typical session
        }
    }

    /// Get error statistics
    pub fn get_error_statistics(&self) -> ErrorStatistics {
        let total_errors = self.errors.len();
        if total_errors == 0 {
            return ErrorStatistics {
                total_errors: 0,
                resolved_errors: 0,
                unresolved_errors: 0,
                errors_by_type: IndexMap::new(),
                avg_recovery_attempts: 0.0,
                recent_errors: Vec::new(),
            };
        }

        let resolved_errors = self.errors.iter().filter(|e| e.resolved).count();
        let unresolved_errors = total_errors - resolved_errors;

        // Use a more efficient approach for counting by type
        let mut errors_by_type = IndexMap::new();
        let mut total_attempts = 0usize;

        for error in &self.errors {
            *errors_by_type.entry(error.error_type).or_insert(0) += 1;
            total_attempts += error.recovery_attempts.len();
        }

        let avg_recovery_attempts = total_attempts as f64 / total_errors as f64;

        // Get recent errors more efficiently
        let recent_count = total_errors.min(5);
        let recent_errors: Vec<_> = self.errors.iter().rev().take(recent_count).cloned().collect();

        ErrorStatistics {
            total_errors,
            resolved_errors,
            unresolved_errors,
            errors_by_type,
            avg_recovery_attempts,
            recent_errors,
        }
    }
}

/// Statistics about errors in the session
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorStatistics {
    pub total_errors: usize,
    pub resolved_errors: usize,
    pub unresolved_errors: usize,
    pub errors_by_type: IndexMap<ErrorType, usize>,
    pub avg_recovery_attempts: f64,
    pub recent_errors: Vec<ExecutionError>,
}
