//! Generic stdio ACP client for external agent harnesses.
//!
//! VT Code launches a vendor agent binary (Antigravity, Copilot CLI, ...) and
//! speaks the Agent Client Protocol to it as the *client*: the vendor binary
//! owns the loop, tools, auth and quota, while VT Code renders the session
//! through `ThreadEvent`s, answers permission requests and enforces its own
//! launch policy. This is distinct from `vtcode-acp`, where VT Code is the
//! *agent* for editors. Design: `docs/project/external-acp-agents-plan.md`.

mod client;
mod connection;
mod events;
mod permissions;
mod preset;
mod router;
mod runtime;

pub(crate) use preset::{PresetSpec, PresetStatus};
pub(crate) use runtime::{
    ExternalAcpExecOptions, ExternalAcpSessionRuntime, handle_external_acp_ask_command,
    handle_external_acp_exec_command, run_external_acp_desktop_session, unsupported_command_error,
};

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
