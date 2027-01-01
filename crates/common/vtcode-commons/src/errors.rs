pub const ERR_WRITE_FILE: &str = "failed to write file";
pub const ERR_CREATE_DIR: &str = "failed to create directory";

// Audit/Logging errors
pub const ERR_CREATE_AUDIT_DIR: &str = "Failed to create audit directory";

// Checkpoint/Snapshot errors
pub const ERR_CREATE_CHECKPOINT_DIR: &str = "failed to create checkpoint directory";

// Policy errors
pub const ERR_CREATE_POLICY_DIR: &str = "Failed to create directory for tool policy config";

/// Helper macro for context errors
/// Usage: ctx_err!(operation, context) -> "operation context"
#[macro_export]
macro_rules! ctx_err {
    ($op:expr, $ctx:expr) => {
        format!("{}: {}", $op, $ctx)
    };
}

#[cfg(test)]
mod tests {
    #[test]
    fn ctx_err_joins_operation_and_context() {
        assert_eq!(ctx_err!("llm factory", "lock poisoned"), "llm factory: lock poisoned");
    }
}
