//! SACP `AgentToClient` handler registration for `ZedAgent`.
//!
//! The bridge translates SACP request/notification handlers into calls on
//! the existing [`ZedAgent`] methods. The methods themselves are mostly
//! preserved from the pre-1.0.0 trait-based implementation; the only thing
//! that changed is the wiring layer (this file) and the connection storage
//! ([`crate::zed::connection::ConnectionHandle`]).
//!
//! ## Spawn pattern
//!
//! [`acp::PromptRequest`] is the one handler that needs to
//! drive the SACP event loop forward *while* it runs. Per the SACP docs we
//! therefore use [`ConnectionTo::spawn`] from inside the handler closure,
//! and the actual prompt logic runs in the spawned task. The spawned task
//! has full access to `block_task()` and the agent's client-side helpers.
//!
//! All other handlers are quick and can be served synchronously without
//! `spawn`.
//!
//! ## Connection access
//!
//! The canonical `ConnectionHandle` is stashed in
//! [`crate::register_acp_connection`] by `run_acp_agent` before the
//! SACP event loop starts. Handlers reach the same handle through the
//! agent's `self.client()` accessor — they must **not** re-wrap the
//! per-handler `cx` into a new `ConnectionHandle` or they will race
//! each other on the global `Mutex<Option<Arc<ConnectionHandle>>>`
//! inside the agent.

use super::super::constants::*;
use super::super::helpers::{agent_implementation_info, text_chunk};
use super::super::types::{PlanProgress, SessionHandle, ToolRuntime};
use super::ZedAgent;
use crate::acp;
use crate::acp::Error as SdkError;
use agent_client_protocol::v1::schema::{
    AuthenticateRequest, AuthenticateResponse, CancelNotification, CloseSessionRequest, CloseSessionResponse,
    DeleteSessionRequest, DeleteSessionResponse, InitializeRequest, InitializeResponse, ListSessionsRequest,
    ListSessionsResponse, LoadSessionRequest, LoadSessionResponse, LogoutRequest, LogoutResponse, NewSessionRequest,
    NewSessionResponse, PromptRequest, PromptResponse, ResumeSessionRequest, ResumeSessionResponse,
    SetSessionConfigOptionRequest, SetSessionConfigOptionResponse,
};
use agent_client_protocol::v1::{Builder, ConnectionTo, Responder};
use agent_client_protocol::{
    Agent, Client, HandleDispatchFrom, RunWithConnectionTo, on_receive_notification, on_receive_request,
};
use futures::StreamExt;
use serde_json::json;
use std::sync::Arc;
use tracing::warn;
use vtcode_core::core::agent::config::provider_api_key;
use vtcode_core::error::{ErrorCode, VtCodeError};
use vtcode_core::llm::factory::ProviderConfig;
use vtcode_core::llm::factory::create_provider_with_config;
use vtcode_core::llm::provider::{LLMError, LLMProvider, LLMRequest, LLMStreamEvent, Message};
use vtcode_core::retry::{RetryEvent, run_with_retry, task_retry_policy};

/// Register every SACP `AgentToClient` request/notification handler that the
/// vtcode bridge implements. The agent must be `Send + Sync + 'static` so
/// that the SACP `Builder` can move the handlers onto its background task.
pub fn install_handlers<H, R>(
    builder: Builder<Agent, H, R>,
    agent: Arc<ZedAgent>,
) -> Builder<Agent, impl HandleDispatchFrom<Client>, R>
where
    H: HandleDispatchFrom<Client>,
    R: RunWithConnectionTo<Client>,
{
    builder
        .on_receive_request(
            {
                let agent = Arc::clone(&agent);
                move |req: InitializeRequest, request_cx: Responder<InitializeResponse>, _cx| {
                    let agent = Arc::clone(&agent);
                    async move { handle_initialize(agent, req, request_cx).await }
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                let agent = Arc::clone(&agent);
                move |_req: AuthenticateRequest, request_cx: Responder<AuthenticateResponse>, _cx| {
                    let agent = Arc::clone(&agent);
                    async move { handle_authenticate(agent, request_cx).await }
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                let agent = Arc::clone(&agent);
                move |req: NewSessionRequest, request_cx: Responder<NewSessionResponse>, _cx| {
                    let agent = Arc::clone(&agent);
                    async move { handle_new_session(agent, req, request_cx).await }
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                let agent = Arc::clone(&agent);
                move |req: LoadSessionRequest, request_cx: Responder<LoadSessionResponse>, _cx| {
                    let agent = Arc::clone(&agent);
                    async move { handle_load_session(agent, req, request_cx).await }
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                let agent = Arc::clone(&agent);
                move |req: SetSessionConfigOptionRequest, request_cx: Responder<SetSessionConfigOptionResponse>, _cx| {
                    let agent = Arc::clone(&agent);
                    async move { handle_set_session_config_option(agent, req, request_cx).await }
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                let agent = Arc::clone(&agent);
                move |req: ListSessionsRequest, request_cx: Responder<ListSessionsResponse>, _cx| {
                    let agent = Arc::clone(&agent);
                    async move { handle_list_sessions(agent, req, request_cx).await }
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                let agent = Arc::clone(&agent);
                move |req: ResumeSessionRequest, request_cx: Responder<ResumeSessionResponse>, _cx| {
                    let agent = Arc::clone(&agent);
                    async move { handle_resume_session(agent, req, request_cx).await }
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                let agent = Arc::clone(&agent);
                move |req: CloseSessionRequest, request_cx: Responder<CloseSessionResponse>, _cx| {
                    let agent = Arc::clone(&agent);
                    async move { handle_close_session(agent, req, request_cx).await }
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                let agent = Arc::clone(&agent);
                move |req: DeleteSessionRequest, request_cx: Responder<DeleteSessionResponse>, _cx| {
                    let agent = Arc::clone(&agent);
                    async move { handle_delete_session(agent, req, request_cx).await }
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                move |_req: LogoutRequest, request_cx: Responder<LogoutResponse>, _cx| async move {
                    handle_logout(request_cx).await
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                let agent = Arc::clone(&agent);
                move |req: PromptRequest, request_cx: Responder<PromptResponse>, cx| {
                    let agent = Arc::clone(&agent);
                    async move { handle_prompt(agent, req, request_cx, cx).await }
                }
            },
            on_receive_request!(),
        )
        .on_receive_notification(
            {
                let agent = Arc::clone(&agent);
                move |notif: CancelNotification, _cx: ConnectionTo<Client>| {
                    let agent = Arc::clone(&agent);
                    async move { handle_cancel(agent, notif).await }
                }
            },
            on_receive_notification!(),
        )
}

async fn handle_initialize(
    agent: Arc<ZedAgent>,
    args: InitializeRequest,
    request_cx: Responder<InitializeResponse>,
) -> Result<(), SdkError> {
    let caps = args.client_capabilities.clone();
    if let Ok(mut guard) = agent.client_capabilities.lock() {
        *guard = Some(caps);
    }
    if args.protocol_version != acp::ProtocolVersion::V1 {
        warn!(
            requested = %args.protocol_version,
            "{}",
            INITIALIZE_VERSION_MISMATCH_LOG
        );
    }
    let mut capabilities = acp::AgentCapabilities::default();
    capabilities.prompt_capabilities.embedded_context = true;
    capabilities.prompt_capabilities.image = true;
    capabilities.prompt_capabilities.audio = true;
    capabilities.mcp_capabilities.http = true;
    capabilities.mcp_capabilities.sse = false;
    capabilities.load_session = true;
    capabilities.session_capabilities = acp::SessionCapabilities::new()
        .list(acp::SessionListCapabilities::new())
        .resume(acp::SessionResumeCapabilities::new())
        .close(acp::SessionCloseCapabilities::new())
        .delete(acp::SessionDeleteCapabilities::new());
    capabilities.auth = acp::AgentAuthCapabilities::new().logout(acp::LogoutCapabilities::new());

    let auth_methods = build_auth_methods();
    let response = InitializeResponse::new(acp::ProtocolVersion::V1)
        .agent_capabilities(capabilities)
        .agent_info(agent_implementation_info(agent.title()))
        .auth_methods(auth_methods);
    request_cx.respond(response)
}

fn build_auth_methods() -> Vec<acp::AuthMethod> {
    // Env-var auth methods (API keys / base URLs collected by the client) were
    // removed from the ACP protocol schema upstream (schema 1.6+ dropped
    // `AuthMethod::EnvVar`); advertise only the methods the wire still
    // supports. vtcode's own env-var and API-key configuration is unaffected —
    // it is read from the environment/config at startup regardless.
    vec![
        acp::AuthMethod::Agent(
            acp::AuthMethodAgent::new("oauth-openrouter", "OpenRouter OAuth")
                .description("Authenticate with OpenRouter via OAuth 2.0 with PKCE"),
        ),
        acp::AuthMethod::Terminal(
            acp::AuthMethodTerminal::new("terminal-login", "Terminal Login")
                .description("Interactive terminal-based authentication via vtcode login command")
                .args(vec!["login".to_string()]),
        ),
    ]
}

async fn handle_authenticate(
    _agent: Arc<ZedAgent>,
    request_cx: Responder<AuthenticateResponse>,
) -> Result<(), SdkError> {
    request_cx.respond(AuthenticateResponse::default())
}

async fn handle_new_session(
    agent: Arc<ZedAgent>,
    req: NewSessionRequest,
    request_cx: Responder<NewSessionResponse>,
) -> Result<(), SdkError> {
    let response = agent.new_session(req).await?;
    request_cx.respond(response)
}

async fn handle_load_session(
    agent: Arc<ZedAgent>,
    req: LoadSessionRequest,
    request_cx: Responder<LoadSessionResponse>,
) -> Result<(), SdkError> {
    let response = agent.load_session(req).await?;
    request_cx.respond(response)
}

async fn handle_set_session_config_option(
    agent: Arc<ZedAgent>,
    req: SetSessionConfigOptionRequest,
    request_cx: Responder<SetSessionConfigOptionResponse>,
) -> Result<(), SdkError> {
    let response = agent.set_session_config_option(req).await?;
    request_cx.respond(response)
}

async fn handle_list_sessions(
    agent: Arc<ZedAgent>,
    req: ListSessionsRequest,
    request_cx: Responder<ListSessionsResponse>,
) -> Result<(), SdkError> {
    let response = agent.list_sessions(req).await?;
    request_cx.respond(response)
}

async fn handle_resume_session(
    agent: Arc<ZedAgent>,
    req: ResumeSessionRequest,
    request_cx: Responder<ResumeSessionResponse>,
) -> Result<(), SdkError> {
    let response = agent.resume_session(req).await?;
    request_cx.respond(response)
}

async fn handle_close_session(
    agent: Arc<ZedAgent>,
    req: CloseSessionRequest,
    request_cx: Responder<CloseSessionResponse>,
) -> Result<(), SdkError> {
    let response = agent.close_session(req).await?;
    request_cx.respond(response)
}

async fn handle_delete_session(
    agent: Arc<ZedAgent>,
    req: DeleteSessionRequest,
    request_cx: Responder<DeleteSessionResponse>,
) -> Result<(), SdkError> {
    let response = agent.delete_session(req).await?;
    request_cx.respond(response)
}

async fn handle_logout(request_cx: Responder<LogoutResponse>) -> Result<(), SdkError> {
    // No server-side auth token is issued (`handle_authenticate` returns the
    // default success without a token; credentials live in the client's env /
    // terminal login flow), so logout is a no-op success consistent with it.
    request_cx.respond(LogoutResponse::new())
}

async fn handle_cancel(agent: Arc<ZedAgent>, notif: CancelNotification) -> Result<(), SdkError> {
    if let Some(session) = agent.session_handle(&notif.session_id) {
        session.cancel.cancel();
    }
    Ok(())
}

async fn handle_prompt(
    agent: Arc<ZedAgent>,
    req: PromptRequest,
    request_cx: Responder<PromptResponse>,
    cx: ConnectionTo<Client>,
) -> Result<(), SdkError> {
    // The prompt handler drives several SACP RPCs (`fs/read_text_file`,
    // `terminal/create`, `session/request_permission`) from inside the
    // prompt loop. Those would deadlock if called directly on the
    // dispatch loop's task, so we spawn the work onto a child task that
    // is allowed to use `block_task()`. The canonical `ConnectionHandle`
    // was registered globally by `run_acp_agent` — we do not re-wrap
    // `cx` into a new handle here, that would race with concurrent
    // prompts on the agent's internal `Mutex<Option<Arc<ConnectionHandle>>>`.
    //
    // Begin the prompt here, not in the spawned task: a cancel that arrives
    // before that task first runs would otherwise count as an earlier one.
    let session = agent.session_handle(&req.session_id).map(SessionHandle::begin_prompt);
    cx.spawn({
        let agent = Arc::clone(&agent);
        async move {
            let result = run_prompt(Arc::clone(&agent), session.clone(), req).await;
            if let Some(session) = session.filter(|session| session.cancel.is_cancelled()) {
                agent.stop_prompt_commands(&session).await;
            }
            if let Err(error) = request_cx.respond_with_result(result) {
                warn!(%error, "Failed to send prompt response");
            }
            Ok(())
        }
    })
    .map_err(|error| SdkError::internal_error().data(error.to_string()))?;
    Ok(())
}

/// Send a model request, and resend it while the failure is transient.
async fn with_retry<T, F, Fut>(max_retries: u32, mut send: F) -> Result<T, SdkError>
where
    F: FnMut() -> Fut + Send,
    Fut: Future<Output = Result<T, LLMError>> + Send,
{
    run_with_retry(
        &task_retry_policy(max_retries),
        &mut send,
        |_, event| {
            if let RetryEvent::Backoff { attempt, error, delay, .. } = event {
                warn!(attempt = attempt + 1, %error, ?delay, "Model request failed; retrying");
            }
        },
        |send| Box::pin(async move { send().await }),
        |_| VtCodeError::execution(ErrorCode::LLMProviderError, "the model request was not sent"),
    )
    .await
    .map_err(|error| SdkError::internal_error().data(error.to_string()))
}

async fn run_prompt(
    agent: Arc<ZedAgent>,
    session: Option<SessionHandle>,
    args: PromptRequest,
) -> Result<PromptResponse, SdkError> {
    let Some(session) = session else {
        return Err(SdkError::invalid_params().data(json!({ "reason": "unknown_session" })));
    };

    let user_message = agent.resolve_prompt(&args.session_id, &args.prompt).await?;

    agent.push_message(&session, Message::user(user_message.clone()));

    let (session_provider_name, session_model, session_reasoning_effort) = {
        let data = session.data.lock().map_err(|_err| SdkError::internal_error())?;
        (data.provider.clone(), data.model.clone(), data.reasoning_effort)
    };

    let provider = build_session_provider(&agent, &session_provider_name, &session_model)?;

    let max_retries = agent.settings.agent.max_task_retries;
    let supports_streaming = provider.supports_streaming();
    let reasoning_effort = if session_reasoning_effort == vtcode_core::config::types::ReasoningEffortLevel::None {
        None
    } else {
        let mapping = vtcode_core::llm::reasoning_effort::ReasoningEffortMapper::resolve(
            provider.as_ref(),
            &session_model,
            session_reasoning_effort,
            agent.settings.agent.allow_reasoning_effort_downgrade,
        )
        .map_err(|error| {
            SdkError::invalid_params().data(json!({
                "reason": "unsupported_reasoning_effort",
                "detail": error.to_string(),
            }))
        })?;
        if mapping.degraded() {
            warn!(
                requested = %mapping.requested,
                effective = %mapping.effective,
                model = %session_model,
                "ACP reasoning effort explicitly downgraded"
            );
        }
        Some(mapping.effective)
    };

    let mut stop_reason = acp::StopReason::EndTurn;
    let mut assistant_message = String::with_capacity(4096);
    let client_supports_read_text_file = agent.client_supports_read_text_file();
    let provider_supports_tools = provider.supports_tools(&session_model);
    let mut primary_agent = {
        let data = session.data.lock().map_err(|_err| SdkError::internal_error())?;
        data.primary_agent.clone()
    };
    let availability = agent.tool_availability(provider_supports_tools, client_supports_read_text_file);
    let mut enabled_tools = Vec::with_capacity(5);
    for (tool, runtime) in availability {
        if matches!(runtime, ToolRuntime::Enabled) {
            enabled_tools.push(tool);
        }
    }

    let mut has_local_tools = agent.local_tools_available(&primary_agent);
    let mut tools_allowed = provider_supports_tools && (!enabled_tools.is_empty() || has_local_tools);
    let mut tool_definitions = agent
        .tool_definitions(provider_supports_tools, &enabled_tools, &primary_agent)
        .map(Arc::new);
    let mut messages = agent.resolved_messages(&session);
    let allow_streaming = supports_streaming && !tools_allowed;

    let mut plan = PlanProgress::new(tools_allowed);
    if plan.has_entries() {
        drop(agent.send_plan_update(&args.session_id, &plan).await);
        if plan.complete_analysis() {
            drop(agent.send_plan_update(&args.session_id, &plan).await);
        }
    }

    if allow_streaming {
        let request = LLMRequest {
            messages: Arc::new(messages.clone()),
            model: session_model.clone(),
            stream: true,
            tools: tool_definitions,
            tool_choice: agent.tool_choice(tools_allowed),
            reasoning_effort,
            ..Default::default()
        };

        // Only opening the stream is retried: after the first event, the
        // client has already shown part of the answer.
        let opening = with_retry(max_retries, || provider.stream(request.clone()));
        let Some(opened) = session.cancel.race(opening).await else {
            return Ok(PromptResponse::new(acp::StopReason::Cancelled));
        };
        let mut stream = opened?;

        drop(agent.advance_plan_to_response(&args.session_id, &mut plan).await);

        loop {
            let Some(next) = session.cancel.race(stream.next()).await else {
                stop_reason = acp::StopReason::Cancelled;
                break;
            };
            let Some(event) = next else {
                break;
            };
            let event = match event {
                Ok(event) => event,
                Err(error) => {
                    // The client keeps showing this text, so the model has to
                    // know about it when the user follows up.
                    if !assistant_message.is_empty() {
                        agent.push_message(&session, Message::assistant(assistant_message));
                    }
                    return Err(SdkError::internal_error().data(error.to_string()));
                }
            };

            match event {
                LLMStreamEvent::Token { delta } => {
                    if !delta.is_empty() {
                        assistant_message.push_str(&delta);
                        let chunk = text_chunk(delta);
                        drop(
                            agent
                                .send_update(&args.session_id, acp::SessionUpdate::AgentMessageChunk(chunk))
                                .await,
                        );
                    }
                }
                LLMStreamEvent::Reasoning { delta } => {
                    if !delta.is_empty() {
                        let chunk = text_chunk(delta);
                        drop(
                            agent
                                .send_update(&args.session_id, acp::SessionUpdate::AgentThoughtChunk(chunk))
                                .await,
                        );
                    }
                }
                LLMStreamEvent::ReasoningStage { .. } => {}
                LLMStreamEvent::ReasoningSignature { .. } => {}
                LLMStreamEvent::Completed { response } => {
                    if assistant_message.is_empty()
                        && let Some(content) = response.content
                    {
                        if !content.is_empty() {
                            let chunk = text_chunk(content.clone());
                            drop(
                                agent
                                    .send_update(&args.session_id, acp::SessionUpdate::AgentMessageChunk(chunk))
                                    .await,
                            );
                        }
                        assistant_message.push_str(&content);
                    }

                    if let Some(reasoning) = response.reasoning.filter(|reasoning| !reasoning.is_empty()) {
                        let chunk = text_chunk(reasoning);
                        drop(
                            agent
                                .send_update(&args.session_id, acp::SessionUpdate::AgentThoughtChunk(chunk))
                                .await,
                        );
                    }

                    stop_reason = ZedAgent::stop_reason_from_finish(response.finish_reason);
                    break;
                }
            }
        }
    } else {
        loop {
            let request = LLMRequest {
                messages: Arc::new(messages.clone()),
                model: session_model.clone(),
                tools: tool_definitions.clone(),
                tool_choice: agent.tool_choice(tools_allowed),
                reasoning_effort,
                ..Default::default()
            };

            let answer = with_retry(max_retries, || provider.generate(request.clone()));
            let Some(response) = session.cancel.race(answer).await else {
                stop_reason = acp::StopReason::Cancelled;
                break;
            };
            let response = response?;

            if tools_allowed && let Some(tool_calls) = response.tool_calls.clone().filter(|calls| !calls.is_empty()) {
                if plan.start_context() {
                    drop(agent.send_plan_update(&args.session_id, &plan).await);
                }
                agent.push_message(
                    &session,
                    Message::assistant_with_tools(response.content.clone().unwrap_or_default(), tool_calls.clone()),
                );
                let tool_results = match agent.execute_tool_calls(&session, &args.session_id, &tool_calls).await {
                    Ok(results) => results,
                    Err(error) => {
                        warn!(%error, "Tool execution failed");
                        break;
                    }
                };
                if plan.complete_context() {
                    drop(agent.send_plan_update(&args.session_id, &plan).await);
                }
                for result in tool_results {
                    agent.push_message(&session, Message::tool_response(result.tool_call_id, result.llm_response));
                }
                if session.cancel.is_cancelled() {
                    stop_reason = acp::StopReason::Cancelled;
                    break;
                }
                messages = agent.resolved_messages(&session);
                primary_agent = {
                    let data = session.data.lock().map_err(|_err| SdkError::internal_error())?;
                    data.primary_agent.clone()
                };
                has_local_tools = agent.local_tools_available(&primary_agent);
                tools_allowed = provider_supports_tools && (!enabled_tools.is_empty() || has_local_tools);
                tool_definitions = agent
                    .tool_definitions(provider_supports_tools, &enabled_tools, &primary_agent)
                    .map(Arc::new);
                continue;
            }

            if let Some(content) = &response.content {
                if !content.is_empty() {
                    drop(agent.advance_plan_to_response(&args.session_id, &mut plan).await);
                    if session.cancel.is_cancelled() {
                        stop_reason = acp::StopReason::Cancelled;
                        break;
                    }
                    let chunk = text_chunk(content.clone());
                    drop(
                        agent
                            .send_update(&args.session_id, acp::SessionUpdate::AgentMessageChunk(chunk))
                            .await,
                    );
                }
                assistant_message = content.clone();
            }

            if let Some(reasoning) = response.reasoning.filter(|reasoning| !reasoning.is_empty()) {
                if session.cancel.is_cancelled() {
                    stop_reason = acp::StopReason::Cancelled;
                    break;
                }
                let chunk = text_chunk(reasoning);
                drop(
                    agent
                        .send_update(&args.session_id, acp::SessionUpdate::AgentThoughtChunk(chunk))
                        .await,
                );
            }

            stop_reason = ZedAgent::stop_reason_from_finish(response.finish_reason);
            break;
        }
    }

    if stop_reason != acp::StopReason::Cancelled && !assistant_message.is_empty() {
        agent.push_message(&session, Message::assistant(assistant_message));
    }

    if stop_reason != acp::StopReason::Cancelled {
        if plan.complete_context() {
            drop(agent.send_plan_update(&args.session_id, &plan).await);
        }
        if plan.complete_response() {
            drop(agent.send_plan_update(&args.session_id, &plan).await);
        }
    }

    Ok(PromptResponse::new(stop_reason))
}

/// Build the LLM provider for a session's provider/model route. Shared by the
/// prompt handler and the `session/compact` lifecycle extension.
pub(super) fn build_session_provider(
    agent: &ZedAgent,
    provider_name: &str,
    model: &str,
) -> Result<Box<dyn LLMProvider>, SdkError> {
    // Enforce the operator's provider whitelist at construction — after
    // selection-time filtering — so prompts and compaction can never route
    // session content to an excluded provider, and no credential is loaded
    // for one.
    if !agent.settings.providers_whitelist.is_empty()
        && !agent
            .settings
            .providers_whitelist
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(provider_name))
    {
        return Err(
            SdkError::invalid_params().data(format!("Provider '{provider_name}' is not in providers_whitelist"))
        );
    }
    let api_key = if provider_name.eq_ignore_ascii_case(&agent.config.provider) && !agent.config.api_key.is_empty() {
        Some(agent.config.api_key.clone())
    } else {
        provider_api_key(&agent.settings, provider_name, model, &agent.config.workspace)
            .map_err(|err| SdkError::internal_error().data(err.to_string()))?
    };
    create_provider_with_config(
        provider_name,
        ProviderConfig {
            api_key,
            model: Some(model.to_string()),
            prompt_cache: Some(agent.config.prompt_cache.clone()),
            model_behavior: agent.config.model_behavior.clone(),
            workspace_root: Some(agent.config.workspace.clone()),
            ..Default::default()
        }
        .with_settings(provider_name, &agent.settings),
    )
    .map_err(|err| SdkError::internal_error().data(err.to_string()))
}
