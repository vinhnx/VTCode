#![allow(
    missing_docs,
    clippy::expect_used,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
//! Command safety detection and sandboxing for VT Code.
//!
//! This crate provides the safety subsystem extracted from `vtcode-core`:
//!
//! - **command_safety**: Granular command safety evaluation based on subcommands and options
//! - **sandboxing**: Sandbox policies and execution environment transformations

pub mod command_safety;
pub mod mcp_sandbox;
pub mod sandboxing;
