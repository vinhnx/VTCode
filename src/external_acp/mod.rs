//! Generic stdio ACP client for external agent harnesses.
//!
//! VT Code launches a vendor agent binary (Antigravity, Copilot CLI, ...) and
//! speaks the Agent Client Protocol to it as the *client*: the vendor binary
//! owns the loop, tools, auth and quota, while VT Code renders the session
//! through `ThreadEvent`s, answers permission requests and enforces its own
//! launch policy. This is distinct from `vtcode-acp`, where VT Code is the
//! *agent* for editors. Design: `docs/project/external-acp-agents-plan.md`.
#![expect(
    dead_code,
    reason = "client core lands before its session runtime wiring (plan Phase 2)"
)]

mod client;
mod connection;
mod events;
mod permissions;
mod preset;
mod router;

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
