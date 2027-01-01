//! Shared interface definitions bridging the CLI binary and reusable
//! vtcode-core abstractions.
//!
//! The traits exposed here let the binary depend on narrow contracts for
//! driving sessions and interacting with the inline UI session.

pub mod session;

pub use session::{SessionRuntime, SessionRuntimeParams};
