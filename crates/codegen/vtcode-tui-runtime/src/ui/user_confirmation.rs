//! User confirmation utilities for safety-critical operations
//!
//! This module provides utilities for asking user confirmation before
//! performing operations that may be expensive or require explicit consent.

use anyhow::Result;
use dialoguer::Confirm;

/// User confirmation utilities for safety-critical operations
pub struct UserConfirmation;

impl UserConfirmation {
    /// Simple yes/no confirmation with custom message
    #[must_use = "confirmation action failure is silently ignored"]
    pub fn confirm_action(message: &str, default: bool) -> Result<bool> {
        Confirm::new()
            .with_prompt(message)
            .default(default)
            .interact()
            .map_err(Into::into)
    }
}
