use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;

use anyhow::{Context, Result};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::process::Command;

use crate::config::HooksConfig;
use crate::exec::events::{CompactionMode, CompactionTrigger};
use crate::permissions::{PermissionRequest, PermissionRequestKind};
use crate::utils::dot_config::load_lifecycle_hook_approval;

use super::compiled::{CompiledHook, HookEvent, compile_hooks};
use super::permission::read_permission_decision;
use super::reply::{HookCommandResult, HookReply, HookVerdict, cap_block_reason, read_reply, text_field};
use super::types::{
    HookMessage, NotificationHookType, PermissionRequestHookOutcome, PostToolHookOutcome, PreToolHookDecision,
    PreToolHookOutcome, SessionEndReason, SessionStartHookOutcome, SessionStartTrigger, StopHookOutcome,
    SubagentHookContext, UserPromptHookOutcome,
};

const DEFAULT_TIMEOUT_SECS: u64 = 60;

mod process_guard;
mod process_io;

#[derive(Clone)]
pub struct LifecycleHookEngine {
    inner: Arc<LifecycleHookInner>,
}

impl LifecycleHookEngine {
    /// Construct the engine with the workspace approval gate.
    ///
    /// When `workspace_gated` is true, the workspace configuration (a
    /// workspace-root `vtcode.toml`, the workspace `.vtcode/` fallback, a
    /// project profile, or a workspace-sourced agent spec with hooks) contains
    /// lifecycle hook commands. No lifecycle command then executes until the
    /// user explicitly approves the exact command set this engine will run,
    /// bound to its digest. Callers must pass `true` whenever
    /// `VTCodeConfig.workspace_lifecycle_hooks` is non-empty or the active
    /// primary agent contributes workspace-controlled hooks.
    pub fn new_with_session_gated(
        workspace: PathBuf,
        config: &HooksConfig,
        trigger: SessionStartTrigger,
        session_id: impl Into<String>,
        workspace_gated: bool,
    ) -> Result<Option<Self>> {
        let hooks = compile_hooks(&config.lifecycle)?;
        if hooks.is_empty() {
            return Ok(None);
        }

        Ok(Some(Self {
            inner: Arc::new(LifecycleHookInner {
                workspace,
                session_id: session_id.into(),
                trigger,
                command_digest: commands_digest(&hooks),
                hooks,
                quiet_success_output: config.lifecycle.quiet_success_output,
                workspace_gated,
                state: Mutex::new(LifecycleHookState {
                    transcript_path: None,
                    approved_workspace_digest: None,
                }),
            }),
        }))
    }

    pub async fn run_session_start(&self) -> SessionStartHookOutcome {
        let mut outcome = SessionStartHookOutcome::default();
        let source = self.inner.trigger.as_str();
        let (hooks, payload) = self.prepare(HookEvent::SessionStart, source, || json!({ "source": source }));
        for hook in hooks {
            let reply = self.call(hook, &payload, &mut outcome.messages).await;
            outcome.additional_context.extend(reply.context);
        }
        outcome
    }

    pub async fn run_session_end(&self, turn_id: &str, reason: SessionEndReason) -> Vec<HookMessage> {
        let reason = reason.as_str();
        self.notify(HookEvent::SessionEnd, reason, || json!({ "turn_id": turn_id, "reason": reason }))
            .await
    }

    pub(crate) async fn run_subagent_start(&self, subagent: &SubagentHookContext) -> Vec<HookMessage> {
        self.notify(HookEvent::SubagentStart, &subagent.agent_name, || subagent.payload())
            .await
    }

    pub(crate) async fn run_subagent_stop(&self, subagent: &SubagentHookContext) -> Vec<HookMessage> {
        self.notify(HookEvent::SubagentStop, &subagent.agent_name, || subagent.payload())
            .await
    }

    pub async fn run_pre_compact(
        &self,
        trigger: CompactionTrigger,
        mode: CompactionMode,
        original_message_count: usize,
        compacted_message_count: usize,
    ) -> Vec<HookMessage> {
        self.notify(HookEvent::PreCompact, trigger.as_str(), || {
            json!({
                "trigger": trigger,
                "mode": mode,
                "original_message_count": original_message_count,
                "compacted_message_count": compacted_message_count,
                "history_artifact_path": null,
            })
        })
        .await
    }

    pub(crate) async fn run_notification(
        &self,
        notification_type: NotificationHookType,
        title: &str,
        message: &str,
    ) -> Vec<HookMessage> {
        let kind = notification_type.as_str();
        self.notify(
            HookEvent::Notification,
            kind,
            || json!({ "notification_type": kind, "title": title, "message": message }),
        )
        .await
    }

    /// Run the `UserPromptSubmit` hooks that match the prompt, until one refuses it.
    pub async fn run_user_prompt_submit(&self, turn_id: &str, prompt: &str) -> UserPromptHookOutcome {
        let mut outcome = UserPromptHookOutcome::default();
        let (hooks, payload) =
            self.prepare(HookEvent::UserPromptSubmit, prompt, || json!({ "turn_id": turn_id, "prompt": prompt }));
        for hook in hooks {
            let reply = self.call(hook, &payload, &mut outcome.messages).await;
            outcome.additional_context.extend(reply.context);
            if let HookVerdict::Refused(Some(reason)) = reply.verdict {
                outcome.block_reason = Some(reason);
                break;
            }
        }
        outcome
    }

    /// Run the `PermissionRequest` hooks that match the tool name, until one decides.
    pub async fn run_permission_request(
        &self,
        tool_name: &str,
        tool_input: Option<&Value>,
        permission_request: &PermissionRequest,
        permission_suggestions: &[Value],
    ) -> PermissionRequestHookOutcome {
        let mut outcome = PermissionRequestHookOutcome::default();
        let (hooks, payload) = self.prepare(HookEvent::PermissionRequest, tool_name, || {
            json!({
                "tool_name": tool_name,
                "tool_input": tool_input,
                "permission_request": build_permission_request_summary(permission_request),
                "permission_suggestions": permission_suggestions,
            })
        });
        for hook in hooks {
            let reply = self.call(hook, &payload, &mut outcome.messages).await;
            outcome.decision = read_permission_decision(&reply.specific, &mut outcome.messages);
            if outcome.decision.is_some() {
                break;
            }
        }
        outcome
    }

    /// Run the `PreToolUse` hooks that match the tool name.
    ///
    /// Hooks run in configuration order. When a hook returns
    /// `hookSpecificOutput.updatedInput`, later hooks receive the rewritten
    /// tool input in their payload, so policy hooks placed after rewrite
    /// hooks observe the final command. The first Allow/Deny decision still
    /// short-circuits the remaining hooks.
    pub async fn run_pre_tool_use(
        &self,
        tool_name: &str,
        tool_input: Option<&Value>,
        tool_call_id: Option<&str>,
    ) -> PreToolHookOutcome {
        let mut outcome = PreToolHookOutcome::default();
        let (hooks, mut payload) = self.prepare(
            HookEvent::PreToolUse,
            tool_name,
            || json!({ "tool_name": tool_name, "tool_input": tool_input, "tool_call_id": tool_call_id }),
        );
        for hook in hooks {
            let HookReply { verdict, specific, .. } = self.call(hook, &payload, &mut outcome.messages).await;
            match verdict {
                HookVerdict::Accepted => {}
                HookVerdict::Refused(_) => outcome.decision = PreToolHookDecision::Deny,
                HookVerdict::Incomplete if matches!(outcome.decision, PreToolHookDecision::Ask) => {}
                HookVerdict::Incomplete => {
                    outcome.decision = PreToolHookDecision::Deny;
                    outcome.messages.push(HookMessage::error(format!(
                        "Tool call blocked because hook `{}` did not complete",
                        hook.preview.command
                    )));
                }
            }
            if matches!(outcome.decision, PreToolHookDecision::Deny) {
                break;
            }

            if let Some(reason) = text_field(&specific, "permissionDecisionReason") {
                outcome.messages.push(HookMessage::info(reason));
            }
            match specific.get("updatedInput") {
                None | Some(Value::Null) => {}
                Some(input @ Value::Object(_)) => {
                    payload["tool_input"] = input.clone();
                    outcome.updated_input = Some(input.clone());
                }
                Some(_) => outcome.messages.push(HookMessage::warning(format!(
                    "PreToolUse hook `{}` returned non-object updatedInput; ignoring rewrite",
                    hook.preview.command
                ))),
            }
            outcome.decision = match specific.get("permissionDecision").and_then(Value::as_str) {
                Some("allow") => PreToolHookDecision::Allow,
                Some("deny") => PreToolHookDecision::Deny,
                Some("ask") => PreToolHookDecision::Ask,
                _ => outcome.decision,
            };
            if matches!(outcome.decision, PreToolHookDecision::Allow | PreToolHookDecision::Deny) {
                break;
            }
        }
        outcome
    }

    /// Run every `PostToolUse` hook that matches the tool name.
    pub async fn run_post_tool_use(
        &self,
        tool_name: &str,
        tool_input: Option<&Value>,
        tool_output: &Value,
        tool_call_id: Option<&str>,
    ) -> PostToolHookOutcome {
        let mut outcome = PostToolHookOutcome::default();
        let (hooks, payload) = self.prepare(HookEvent::PostToolUse, tool_name, || {
            json!({
                "tool_name": tool_name,
                "tool_input": tool_input,
                "tool_response": tool_output,
                "tool_call_id": tool_call_id,
            })
        });
        for hook in hooks {
            let reply = self.call(hook, &payload, &mut outcome.messages).await;
            outcome.additional_context.extend(reply.context);
            if let HookVerdict::Refused(Some(reason)) = reply.verdict {
                outcome.block_reason = Some(cap_block_reason(reason));
            }
        }
        outcome
    }

    /// Run the `Stop` hooks until one refuses to stop.
    ///
    /// `stop_hook_active` means a previous hook already blocked this sequence
    /// and the turn continued. Honoring a second block would loop full model
    /// calls indefinitely on a deterministic failing hook, so the hooks still
    /// run and report, but only the first block counts.
    pub async fn run_stop(&self, last_assistant_message: &str, stop_hook_active: bool) -> StopHookOutcome {
        let mut outcome = StopHookOutcome::default();
        let (hooks, payload) = self.prepare(
            HookEvent::Stop,
            "stop",
            || json!({ "last_assistant_message": last_assistant_message, "stop_hook_active": stop_hook_active }),
        );
        for hook in hooks {
            let reply = self.call(hook, &payload, &mut outcome.messages).await;
            if let HookVerdict::Refused(Some(reason)) = reply.verdict {
                outcome.block_reason = (!stop_hook_active).then(|| cap_block_reason(reason));
                break;
            }
        }
        outcome
    }

    /// Run hooks that can only report, never decide.
    async fn notify(&self, event: HookEvent, subject: &str, fields: impl FnOnce() -> Value) -> Vec<HookMessage> {
        let mut messages = Vec::new();
        let (hooks, payload) = self.prepare(event, subject, fields);
        for hook in hooks {
            self.call(hook, &payload, &mut messages).await;
        }
        messages
    }

    /// The hooks to run for `subject`, with the payload they read from stdin.
    fn prepare(&self, event: HookEvent, subject: &str, fields: impl FnOnce() -> Value) -> (Vec<&CompiledHook>, Value) {
        let hooks: Vec<_> = self.inner.hooks.iter().filter(|hook| hook.matches(event, subject)).collect();
        if hooks.is_empty() {
            return (hooks, Value::Null);
        }
        let mut payload = json!({
            "session_id": self.inner.session_id,
            "cwd": self.inner.workspace.to_string_lossy(),
            "hook_event_name": event.name(),
            "transcript_path": self.current_transcript_path(),
        });
        if let (Value::Object(payload), Value::Object(fields)) = (&mut payload, fields()) {
            payload.extend(fields);
        }
        (hooks, payload)
    }

    /// Run one hook and read its reply. A hook that could not start leaves only a message.
    async fn call(&self, hook: &CompiledHook, payload: &Value, messages: &mut Vec<HookMessage>) -> HookReply {
        match self.execute(hook, payload).await {
            Ok(result) => read_reply(hook, &result, self.inner.quiet_success_output, messages),
            Err(err) => {
                messages.push(HookMessage::error(format!(
                    "{} hook `{}` failed: {err}",
                    hook.event.name(),
                    hook.preview.command
                )));
                HookReply::default()
            }
        }
    }

    /// Update the transcript path that hooks can access via the `VT_TRANSCRIPT_PATH` env var.
    pub fn update_transcript_path(&self, path: Option<PathBuf>) {
        self.inner.state.lock().transcript_path = path;
    }

    /// Return the current transcript path, if set.
    pub fn transcript_path(&self) -> Option<PathBuf> {
        self.inner.state.lock().transcript_path.clone()
    }

    /// Whether the workspace approval gate is active for this engine.
    pub(crate) fn workspace_gated(&self) -> bool {
        self.inner.workspace_gated
    }

    /// Digest of the exact lifecycle command set this engine will execute.
    /// Approvals are bound to this digest and revalidated before every spawn.
    pub fn command_digest(&self) -> &str {
        &self.inner.command_digest
    }

    /// Every lifecycle command this engine will execute, with its canonical
    /// event key — the exact set an approval covers.
    pub fn command_previews(&self) -> Vec<LifecycleHookCommandPreview> {
        self.inner.hooks.iter().map(|hook| hook.preview.clone()).collect()
    }

    /// Mark this engine's exact command set as approved for the session.
    /// Only a digest equal to `command_digest()` satisfies the gate.
    pub fn approve_workspace_hooks(&self) {
        self.inner.state.lock().approved_workspace_digest = Some(self.inner.command_digest.clone());
    }

    /// Whether the gate is active and the current command set is not yet
    /// approved. The binary prompts the user before the first lifecycle run
    /// when this is true.
    ///
    /// Fail-closed gate: while this is true the engine refuses to spawn any
    /// lifecycle command.
    pub fn workspace_hooks_need_approval(&self) -> bool {
        self.inner.workspace_gated
            && self.inner.state.lock().approved_workspace_digest.as_deref() != Some(self.inner.command_digest.as_str())
    }

    async fn execute(&self, hook: &CompiledHook, payload: &Value) -> Result<HookCommandResult> {
        let event_name = hook.event.name();
        let command = &hook.preview;
        if self.workspace_hooks_need_approval() {
            return Err(anyhow::anyhow!(
                "skipped: the workspace configuration defines lifecycle hooks that are not approved for this workspace. \
                 Approve workspace lifecycle hooks at session start to enable `{}` (event: {event_name}).",
                command.command
            ));
        }

        let mut process = Command::new("sh");
        process.arg("-c").arg(&command.command);
        process.current_dir(&self.inner.workspace);
        process.stdin(Stdio::piped());
        process.stdout(Stdio::piped());
        process.stderr(Stdio::piped());
        process.kill_on_drop(true);
        // Own process group (PGID == PID) on Unix so timeout/abort kills reach
        // shell grandchildren via killpg, not just the direct `sh` child.
        #[cfg(unix)]
        process.process_group(0);

        let workspace_str = self.inner.workspace.to_string_lossy().into_owned();
        process.env("VT_PROJECT_DIR", &workspace_str);
        process.env("CLAUDE_PROJECT_DIR", &workspace_str);
        process.env("VT_SESSION_ID", &self.inner.session_id);
        process.env("CLAUDE_SESSION_ID", &self.inner.session_id);
        process.env("VT_HOOK_EVENT", event_name);

        if let Some(transcript_path) = self.current_transcript_path() {
            process.env("VT_TRANSCRIPT_PATH", &transcript_path);
            process.env("CLAUDE_TRANSCRIPT_PATH", &transcript_path);
        }

        let child = process
            .spawn()
            .with_context(|| format!("failed to spawn lifecycle hook `{}`", command.command))?;
        let timeout_secs = command.timeout_seconds.unwrap_or(DEFAULT_TIMEOUT_SECS).max(1);
        process_io::capture_hook_output(child, payload, timeout_secs).await
    }

    fn current_transcript_path(&self) -> Option<String> {
        self.transcript_path().map(|path| path.to_string_lossy().into_owned())
    }
}

struct LifecycleHookInner {
    workspace: PathBuf,
    session_id: String,
    trigger: SessionStartTrigger,
    hooks: Vec<CompiledHook>,
    quiet_success_output: bool,
    workspace_gated: bool,
    command_digest: String,
    state: Mutex<LifecycleHookState>,
}

struct LifecycleHookState {
    transcript_path: Option<PathBuf>,
    approved_workspace_digest: Option<String>,
}

/// A lifecycle hook command exactly as the engine will execute it, with its
/// canonical snake_case event key. Displayed to the user so an approval covers
/// the precise command set.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LifecycleHookCommandPreview {
    /// Canonical event key, e.g. `session_start`.
    pub event: &'static str,
    /// Optional regex matcher of the containing group.
    pub matcher: Option<String>,
    /// The shell command string executed via `sh -c`.
    pub command: String,
    /// Optional execution timeout in seconds.
    pub(crate) timeout_seconds: Option<u64>,
}

fn build_permission_request_summary(permission_request: &PermissionRequest) -> Value {
    let (kind, details) = match &permission_request.kind {
        PermissionRequestKind::Bash { command } => ("bash", json!({ "command": command })),
        PermissionRequestKind::Read { paths } => ("read", json!({ "paths": paths })),
        PermissionRequestKind::Edit { paths } => ("edit", json!({ "paths": paths })),
        PermissionRequestKind::Write { paths } => ("write", json!({ "paths": paths })),
        PermissionRequestKind::WebFetch { domains } => ("webfetch", json!({ "domains": domains })),
        PermissionRequestKind::Mcp { server, tool } => ("mcp", json!({ "server": server, "tool": tool })),
        PermissionRequestKind::Other => ("other", Value::Object(Default::default())),
    };

    json!({
        "tool_name": permission_request.exact_tool_name,
        "kind": kind,
        "details": details,
        "builtin_file_mutation": permission_request.builtin_file_mutation,
        "protected_write_paths": permission_request.protected_write_paths,
        "requires_protected_write_prompt": permission_request.requires_protected_write_prompt(),
    })
}

mod approval;
pub use approval::carry_or_restore_workspace_hook_approval;
use approval::commands_digest;
pub(crate) use approval::restore_workspace_hook_approval;
