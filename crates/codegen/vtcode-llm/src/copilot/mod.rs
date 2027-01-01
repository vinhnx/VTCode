#![expect(
    unused_results,
    reason = "Copilot protocol adapters intentionally discard replacement and background-task results after dispatching them."
)]

mod acp_client;
mod auth;
mod command;
mod error;
mod server_client;
mod transport;
mod types;

pub use acp_client::{
    CopilotAcpClient, CopilotRuntimeRequest, PendingPermissionRequest, PendingTerminalCreateRequest,
    PendingTerminalKillRequest, PendingTerminalOutputRequest, PendingTerminalReleaseRequest,
    PendingTerminalWaitForExitRequest, PendingToolCallRequest, PromptCompletion, PromptSession,
    PromptSessionCancelHandle, PromptUpdate,
};
pub use auth::{login_with_events, logout_with_events, probe_auth_status};
pub use server_client::list_available_models;
pub(crate) use types::COPILOT_MODEL_ID;
pub use types::{
    COPILOT_AUTH_DOC_PATH, COPILOT_PROVIDER_KEY, CopilotAcpCompatibilityState, CopilotAuthEvent, CopilotAuthStatus,
    CopilotAuthStatusKind, CopilotDiscoveredModel, CopilotObservedToolCall, CopilotObservedToolCallStatus,
    CopilotPermissionDecision, CopilotPermissionRequest, CopilotPromptSessionFuture, CopilotShellCommandSummary,
    CopilotTerminalCreateRequest, CopilotTerminalCreateResponse, CopilotTerminalEnvVar, CopilotTerminalExitStatus,
    CopilotTerminalKillRequest, CopilotTerminalOutputRequest, CopilotTerminalOutputResponse,
    CopilotTerminalReleaseRequest, CopilotTerminalWaitForExitRequest, CopilotToolCallFailure, CopilotToolCallRequest,
    CopilotToolCallResponse, CopilotToolCallSuccess,
};
