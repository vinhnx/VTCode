use super::ToolRegistry;
use super::exec_support::sanitize_subagent_tool_output_paths;
use crate::subagents::{BackgroundSubprocessEntry, SubagentController, SubagentStatusEntry};
use anyhow::{Context, Result, anyhow};
use futures::future::BoxFuture;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::future::Future;
use std::sync::Arc;

/// Arguments `send_input` reads; every other key is validated against the
/// unified `agent` schema by [`drop_sibling_agent_fields`].
const SEND_INPUT_FIELDS: &[&str] = &["id", "ids", "message", "items", "interrupt"];

/// Drop unified `agent` schema keys that belong to other actions. Models often
/// echo sibling fields (`timeout_ms`, `background`, ...) on a `send_input`
/// call; they do not apply, while keys outside the schema still reach
/// `SendInputRequest` and are rejected as unknown.
fn drop_sibling_agent_fields(args: &mut Value) {
    static SIBLING_FIELDS: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        vtcode_utility_tool_specs::agent_parameters()["properties"]
            .as_object()
            .map(|properties| {
                properties
                    .keys()
                    .filter(|key| !SEND_INPUT_FIELDS.contains(&key.as_str()))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    });
    if let Some(object) = args.as_object_mut() {
        for key in SIBLING_FIELDS.iter() {
            drop(object.remove(key));
        }
    }
}

/// Child ids a `wait` call names.
///
/// `send_input`, `resume`, and `close` name one child with `id`, so models use
/// the same field here; it is the one-element form of `ids`.
fn wait_targets(args: &Value) -> Result<Vec<String>> {
    if let Some(ids) = args.get("ids").and_then(Value::as_array) {
        return Ok(ids.iter().filter_map(Value::as_str).map(ToOwned::to_owned).collect());
    }
    args.get("id")
        .and_then(Value::as_str)
        .map(|id| vec![id.to_owned()])
        .ok_or_else(|| anyhow!("wait_agent requires an ids array with the child ids returned by spawn"))
}

impl ToolRegistry {
    fn require_subagent_controller(&self) -> Result<Arc<SubagentController>> {
        self.subagent_controller()
            .ok_or_else(|| anyhow!("Subagent controller is not active in this session"))
    }

    fn sanitize_subagent_response(&self, mut value: Value) -> Value {
        sanitize_subagent_tool_output_paths(self.workspace_root(), &mut value);
        value
    }

    async fn execute_subagent_call<Response, F, Fut>(&self, executor: F) -> Result<Value>
    where
        Response: Serialize,
        F: FnOnce(Arc<SubagentController>) -> Fut,
        Fut: Future<Output = Result<Response>>,
    {
        let controller = self.require_subagent_controller()?;
        // Refresh the child tool ceiling from this registry's live full-auto
        // allow-list on every delegation call, so children never outgrow it.
        controller.set_runtime_tool_ceiling(self.delegation_tool_ceiling().await).await;
        let response = executor(controller).await?;
        Ok(self.sanitize_subagent_response(json!(response)))
    }

    async fn execute_subagent_request<Request, Response, F, Fut>(
        &self,
        args: Value,
        parse_context: &'static str,
        executor: F,
    ) -> Result<Value>
    where
        Request: DeserializeOwned,
        Response: Serialize,
        F: FnOnce(Arc<SubagentController>, Request) -> Fut,
        Fut: Future<Output = Result<Response>>,
    {
        let request = serde_json::from_value::<Request>(args).with_context(|| parse_context.to_string())?;
        self.execute_subagent_call(|controller| executor(controller, request)).await
    }

    /// Unified `agent` executor: dispatches on `action`
    /// (spawn | spawn_subprocess | send_input | resume | wait | close).
    /// For legacy alias calls that omit `action`, the action is inferred from
    /// the argument shape (see [`infer_agent_action`]). `close` requires an
    /// explicit `action` since the schema marks it required.
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "Legacy agent executor aliases remain available for compatibility tests."
        )
    )]
    pub(crate) fn agent_executor(&self, mut args: Value) -> BoxFuture<'_, Result<Value>> {
        Box::pin(async move {
            if self.matrix_coordinator.load(std::sync::atomic::Ordering::Acquire) {
                let controller = self.require_subagent_controller()?;
                anyhow::ensure!(
                    !controller.matrix_is_executing(),
                    "discovery delegation is available only while matrix is idle"
                );
                let action = args.get("action").and_then(Value::as_str).unwrap_or("spawn");
                anyhow::ensure!(
                    ["spawn", "wait", "close"].contains(&action),
                    "coordinator discovery supports spawn, wait and close only"
                );
                if action == "spawn" {
                    let agent_type = args.get("agent_type").and_then(Value::as_str).unwrap_or("explore").to_owned();
                    let spec = controller
                        .effective_specs()
                        .await
                        .into_iter()
                        .find(|spec| spec.matches_name(&agent_type));
                    anyhow::ensure!(
                        spec.is_some_and(|spec| spec.is_subagent() && spec.is_read_only()),
                        "coordinator discovery must be read-only"
                    );
                    if let Some(obj) = args.as_object_mut() {
                        obj.insert("agent_type".into(), json!(agent_type));
                    }
                }
            }
            let action = args
                .get("action")
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase)
                .unwrap_or_else(|| infer_agent_action(&args).to_string());
            if let Some(obj) = args.as_object_mut() {
                obj.remove("action");
            }
            match action.as_str() {
                "spawn" => self.spawn_agent_executor(args).await,
                "spawn_subprocess" | "spawn_background_subprocess" => {
                    self.spawn_background_subprocess_executor(args).await
                }
                "send_input" => self.send_input_executor(args).await,
                "resume" | "resume_agent" => self.resume_agent_executor(args).await,
                "wait" => self.wait_agent_executor(args).await,
                "close" => self.close_agent_executor(args).await,
                other => Err(anyhow!(
                    "agent: unknown action '{other}'. Use action='spawn' (delegate a task), 'spawn_subprocess' (background daemon), 'send_input' (requires id or ids, plus message), 'resume' (requires id), 'wait' (requires ids), or 'close' (requires id)."
                )),
            }
        })
    }

    /// Whether this call is a `wait` that can still bring something new.
    ///
    /// Collecting a group repeats one identical call for every agent in it.
    /// That is not a loop until every result has been read.
    pub(crate) async fn agent_wait_has_news(&self, args: &Value) -> bool {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or_else(|| infer_agent_action(args));
        if !matches!(action, "wait" | "wait_agent") {
            return false;
        }
        let (Some(controller), Ok(targets)) = (self.subagent_controller(), wait_targets(args)) else {
            return false;
        };
        let (known, _) = controller.partition_known_targets(targets).await;
        !controller.unread_targets(&known).await.is_empty()
    }

    fn spawn_agent_executor(&self, args: Value) -> BoxFuture<'_, Result<Value>> {
        Box::pin(async move {
            self.execute_subagent_request::<crate::subagents::SpawnAgentRequest, _, _, _>(
                args,
                "Invalid spawn_agent arguments",
                |controller, request| async move { controller.spawn(request).await },
            )
            .await
        })
    }

    fn spawn_background_subprocess_executor(&self, args: Value) -> BoxFuture<'_, Result<Value>> {
        Box::pin(async move {
            self.execute_subagent_request::<crate::subagents::SpawnBackgroundSubprocessRequest, _, _, _>(
                args,
                "Invalid spawn_background_subprocess arguments",
                |controller, request| async move { controller.spawn_background_subprocess(request).await },
            )
            .await
        })
    }

    fn send_input_executor(&self, mut args: Value) -> BoxFuture<'_, Result<Value>> {
        Box::pin(async move {
            drop_sibling_agent_fields(&mut args);
            self.execute_subagent_request::<crate::subagents::SendInputRequest, _, _, _>(
                args,
                "Invalid send_input arguments",
                |controller, request| async move { controller.send_input(request).await },
            )
            .await
        })
    }

    fn wait_agent_executor(&self, args: Value) -> BoxFuture<'_, Result<Value>> {
        Box::pin(async move {
            let targets = wait_targets(&args)?;
            let timeout_ms = args.get("timeout_ms").and_then(Value::as_u64);
            self.execute_subagent_call(move |controller| async move {
                // An unknown id never settles. Reported as a timeout it looks
                // like an agent that is still running.
                let (targets, unknown) = controller.partition_known_targets(targets).await;
                if targets.is_empty() {
                    return Err(unknown_wait_targets(&unknown, &controller.known_target_ids().await));
                }
                let scope = WaitScope {
                    controller: &controller,
                    targets: &targets,
                    unknown: &unknown,
                };
                // Wait for news. A result the parent already has would settle
                // every later call at once and hide the agents that are still
                // running or that finished after it.
                let unread = controller.unread_targets(&targets).await;
                let targets = if unread.is_empty() { targets.clone() } else { unread };
                // `agent wait` spans two scopes: delegated child threads
                // (`state.children`) and managed background subprocesses
                // (`state.background_children`). Race both under one deadline
                // so a target that settles in either scope wins immediately,
                // instead of waiting out a still-running target in the other
                // scope or consuming the timeout once per scope.
                //
                // Both futures are cancel-safe: each re-reads state on every
                // loop iteration and holds no lock across `.await`.
                let delegated_wait = controller.wait(&targets, timeout_ms);
                let background_wait = controller.wait_for_background(&targets, timeout_ms);
                tokio::pin!(delegated_wait);
                tokio::pin!(background_wait);

                tokio::select! {
                    result = &mut delegated_wait => {
                        if let Some(entry) = result? {
                            return Ok(scope.agent_result(&entry).await);
                        }
                        if let Some(entry) = (&mut background_wait).await? {
                            return Ok(scope.subprocess_result(&entry).await);
                        }
                    }
                    result = &mut background_wait => {
                        if let Some(entry) = result? {
                            return Ok(scope.subprocess_result(&entry).await);
                        }
                        if let Some(entry) = (&mut delegated_wait).await? {
                            return Ok(scope.agent_result(&entry).await);
                        }
                    }
                }
                Ok(scope.describe(json!({ "completed": false, "entry": None::<Value> })).await)
            })
            .await
        })
    }

    fn resume_agent_executor(&self, args: Value) -> BoxFuture<'_, Result<Value>> {
        Box::pin(async move {
            let target = args
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("resume_agent requires id"))?
                .to_string();
            self.execute_subagent_call(move |controller| async move { controller.resume(&target).await })
                .await
        })
    }

    fn close_agent_executor(&self, args: Value) -> BoxFuture<'_, Result<Value>> {
        Box::pin(async move {
            let target = args
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("close_agent requires id"))?
                .to_string();
            self.execute_subagent_call(move |controller| async move {
                // `spawn_subprocess` returns ids too, so `close` takes them.
                if controller.is_managed_subprocess(&target).await {
                    let entry = controller.close_background(&target).await?;
                    controller.acknowledge_subprocess_end(&entry);
                    return Ok(json!(entry));
                }
                let entry = controller.close(&target).await?;
                controller.acknowledge_finished_agent(&target);
                Ok(json!(entry))
            })
            .await
        })
    }
}

/// The ids of one `wait` call.
struct WaitScope<'a> {
    controller: &'a SubagentController,
    targets: &'a [String],
    unknown: &'a [String],
}

impl WaitScope<'_> {
    /// The parent now has this result, so it must not be resumed for it again.
    async fn agent_result(&self, entry: &SubagentStatusEntry) -> Value {
        self.controller.acknowledge_finished_agent(&entry.id);
        self.describe(json!({ "completed": true, "entry": entry })).await
    }

    async fn subprocess_result(&self, entry: &BackgroundSubprocessEntry) -> Value {
        self.controller.acknowledge_subprocess_end(entry);
        self.describe(json!({ "completed": true, "entry": entry })).await
    }

    /// Name the ids this answer says nothing about: those with a result still
    /// to come, and those that do not exist.
    async fn describe(&self, mut result: Value) -> Value {
        let pending = self.controller.unread_targets(self.targets).await;
        if !pending.is_empty() {
            result["pending_ids"] = json!(pending);
        }
        if !self.unknown.is_empty() {
            result["unknown_ids"] = json!(self.unknown);
            result["known_ids"] = json!(self.controller.known_target_ids().await);
        }
        result
    }
}

fn unknown_wait_targets(unknown: &[String], known: &[String]) -> anyhow::Error {
    let known = if known.is_empty() {
        "no agents have been spawned".to_string()
    } else {
        format!("known ids: {}", known.join(", "))
    };
    anyhow!(
        "wait_agent: unknown agent id {}; {known}. Use the `id` that spawn returned, not a tool call id.",
        unknown.join(", ")
    )
}

/// Infer the `agent` action for alias calls that omit it. A payload that
/// addresses existing children (`id`/`ids`) never falls through to `spawn`, so
/// a misrouted message cannot launch a new agent whose task is that message.
fn infer_agent_action(args: &Value) -> &'static str {
    let has_id = args.get("id").is_some();
    let has_ids = args.get("ids").is_some();
    let has_input = args.get("message").is_some() || args.get("items").is_some();
    match (has_id || has_ids, has_input) {
        (true, true) => "send_input",
        (true, false) if has_ids && !has_id => "wait",
        (true, false) => "resume",
        (false, _) => "spawn",
    }
}

#[cfg(test)]
mod agent_action_dispatch_tests {
    use super::{SEND_INPUT_FIELDS, ToolRegistry, drop_sibling_agent_fields, infer_agent_action};
    use serde_json::json;

    #[test]
    fn inferred_action_never_spawns_when_children_are_addressed() {
        assert_eq!(infer_agent_action(&json!({"ids": ["a", "b"], "message": "hold"})), "send_input");
        assert_eq!(infer_agent_action(&json!({"id": "a", "message": "hold"})), "send_input");
        assert_eq!(infer_agent_action(&json!({"ids": ["a"]})), "wait");
        assert_eq!(infer_agent_action(&json!({"id": "a"})), "resume");
        assert_eq!(infer_agent_action(&json!({"message": "review src"})), "spawn");
    }

    #[test]
    fn send_input_ignores_sibling_agent_fields_but_rejects_foreign_keys() {
        let mut echoed = json!({
            "id": "a",
            "message": "hold",
            "timeout_ms": null,
            "background": false,
            "agent_type": "worker",
        });
        drop_sibling_agent_fields(&mut echoed);
        let request = serde_json::from_value::<crate::subagents::SendInputRequest>(echoed)
            .expect("fields of other agent actions are tolerated");
        assert_eq!(request.message.as_deref(), Some("hold"));

        let mut foreign = json!({"agent_ids": ["a"], "message": "hold", "interupt": true});
        drop_sibling_agent_fields(&mut foreign);
        let error = serde_json::from_value::<crate::subagents::SendInputRequest>(foreign)
            .expect_err("keys outside the agent schema are not silently ignored");
        assert!(error.to_string().contains("agent_ids"), "{error}");
    }

    #[test]
    fn send_input_fields_are_part_of_the_agent_schema() {
        let schema = vtcode_utility_tool_specs::agent_parameters();
        for field in SEND_INPUT_FIELDS {
            assert!(schema["properties"].get(*field).is_some(), "{field} missing from agent schema");
        }
    }

    #[test]
    fn send_input_request_rejects_unknown_fields() {
        let error = serde_json::from_value::<crate::subagents::SendInputRequest>(
            json!({"agent_ids": ["a"], "message": "hold"}),
        )
        .expect_err("unknown fields must not be silently ignored");
        assert!(error.to_string().contains("agent_ids"));
    }

    #[test]
    fn wait_accepts_the_single_id_form_other_actions_use() {
        // Session audit, December 2026: `{"action":"wait","id":...}` failed.
        assert_eq!(super::wait_targets(&json!({"id": "agent-a"})).expect("single id"), ["agent-a"]);
        assert_eq!(super::wait_targets(&json!({"ids": ["agent-b", "agent-c"]})).expect("ids"), ["agent-b", "agent-c"]);
        // An explicit list wins over a stray sibling field.
        assert_eq!(super::wait_targets(&json!({"id": "agent-a", "ids": ["agent-b"]})).expect("ids"), ["agent-b"]);
        assert!(super::wait_targets(&json!({"timeout_ms": 240_000})).is_err());
    }

    /// `agent_executor` must dispatch `action='wait'`/`'close'` to
    /// `wait_agent_executor`/`close_agent_executor`. Both of those validate
    /// their required args (`ids`/`id`) before touching the subagent
    /// controller, so a bare `ToolRegistry::new` (no controller active) still
    /// exercises the routing: the errors below prove the match arm was
    /// reached, not the unknown-action fallback.
    #[tokio::test]
    async fn agent_executor_dispatches_wait_and_close_actions() {
        let temp = tempfile::tempdir().expect("tempdir");
        let registry = ToolRegistry::new(temp.path().to_path_buf()).await;

        let wait_err = registry
            .agent_executor(json!({"action": "wait"}))
            .await
            .expect_err("wait without ids should fail");
        let wait_text = wait_err.to_string();
        assert!(!wait_text.contains("unknown action"));
        assert!(wait_text.contains("wait_agent requires an ids array"));

        let close_err = registry
            .agent_executor(json!({"action": "close"}))
            .await
            .expect_err("close without id should fail");
        let close_text = close_err.to_string();
        assert!(!close_text.contains("unknown action"));
        assert!(close_text.contains("close_agent requires id"));
    }

    #[tokio::test]
    async fn agent_executor_rejects_unknown_action_with_guidance() {
        let temp = tempfile::tempdir().expect("tempdir");
        let registry = ToolRegistry::new(temp.path().to_path_buf()).await;

        let err = registry
            .agent_executor(json!({"action": "bogus"}))
            .await
            .expect_err("unknown agent action should error");
        let text = err.to_string();
        assert!(text.contains("unknown action 'bogus'"));
        assert!(text.contains("wait"));
        assert!(text.contains("close"));
    }
}
