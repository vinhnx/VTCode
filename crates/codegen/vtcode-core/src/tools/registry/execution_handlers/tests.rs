use super::*;
use crate::config::types::CapabilityLevel;
use crate::tool_policy::ToolPolicy;
use crate::tools::traits::Tool;
use async_trait::async_trait;
use futures::future::BoxFuture;
use serde_json::json;
use std::sync::Arc;
use tempfile::TempDir;

const TOOL_NAME: &str = "handler_probe";
const TOOL_ALIAS: &str = "handler_probe_alias";

struct TaggedTool(&'static str);

#[async_trait]
impl Tool for TaggedTool {
    async fn execute(&self, args: Value) -> Result<Value> {
        Ok(json!({"handler": self.0, "received": args}))
    }

    fn name(&self) -> &str {
        TOOL_NAME
    }

    fn description(&self) -> &str {
        "Identifies the selected handler"
    }
}

fn function_handler<'a>(_registry: &'a ToolRegistry, args: Value) -> BoxFuture<'a, Result<Value>> {
    Box::pin(async move { Ok(json!({"handler": "function", "received": args})) })
}

fn failing_handler<'a>(_registry: &'a ToolRegistry, _args: Value) -> BoxFuture<'a, Result<Value>> {
    Box::pin(async { Err(anyhow::anyhow!("handler root cause").context("handler context")) })
}

#[tokio::test]
async fn handlers_receive_unmodified_arguments() -> Result<()> {
    let workspace = TempDir::new()?;
    let registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    let args = json!({"ordered": [3, 1], "label": "input"});
    for (handler, registration) in [
        ("function", ToolRegistration::new(TOOL_NAME, CapabilityLevel::CodeSearch, function_handler)),
        (
            "trait",
            ToolRegistration::from_tool_instance(TOOL_NAME, CapabilityLevel::CodeSearch, TaggedTool("trait")),
        ),
    ] {
        let result = registry.execute_registered_handler(&registration, args.clone()).await?;
        assert_eq!(result, json!({"handler": handler, "received": args}));
    }
    Ok(())
}

#[tokio::test]
async fn handler_error_chain_remains_raw_until_facade_records_it() -> Result<()> {
    let workspace = TempDir::new()?;
    let registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    let registration = ToolRegistration::new(TOOL_NAME, CapabilityLevel::CodeSearch, failing_handler);
    let err = registry.execute_registered_handler(&registration, json!({})).await.unwrap_err();
    assert_eq!(err.to_string(), "handler context");
    assert_eq!(err.root_cause().to_string(), "handler root cause");
    assert!(registry.execution_history.get_recent_records(10).is_empty());
    Ok(())
}

#[tokio::test]
async fn public_function_alias_retains_canonical_history_and_handler_args() -> Result<()> {
    let workspace = TempDir::new()?;
    let registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    registry
        .register_tool(
            ToolRegistration::new(TOOL_NAME, CapabilityLevel::CodeSearch, function_handler)
                .with_aliases([TOOL_ALIAS])
                .with_permission(ToolPolicy::Allow),
        )
        .await?;
    registry.set_tool_policy(TOOL_NAME, ToolPolicy::Allow).await?;
    let args = json!({"ordered": [8, 2], "max_output_tokens": 333});
    let result = registry.execute_tool_ref(TOOL_ALIAS, &args).await?;
    assert_eq!(result, json!({"success": true, "handler": "function", "received": {"ordered": [8, 2]}}));
    let records = registry.execution_history.get_recent_records(10);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].tool_name, TOOL_NAME);
    assert_eq!(records[0].args, json!({"ordered": [8, 2]}));
    assert!(records[0].is_success());
    assert_eq!(args["max_output_tokens"], 333);
    Ok(())
}

struct RejectingTool;

#[async_trait]
impl Tool for RejectingTool {
    async fn execute(&self, _args: Value) -> Result<Value> {
        Ok(json!({"executed": true}))
    }

    fn name(&self) -> &str {
        TOOL_NAME
    }

    fn description(&self) -> &str {
        "Accepts only arguments marked valid"
    }

    fn validate_args(&self, args: &Value) -> Result<()> {
        anyhow::ensure!(args["valid"] == true, "arguments rejected");
        Ok(())
    }
}

#[tokio::test]
async fn trait_handler_validates_arguments_before_execution() -> Result<()> {
    let workspace = TempDir::new()?;
    let registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    let registration = ToolRegistration::from_tool_instance(TOOL_NAME, CapabilityLevel::CodeSearch, RejectingTool);
    let err = registry
        .execute_registered_handler(&registration, json!({"valid": false}))
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "arguments rejected");
    let accepted = registry
        .execute_registered_handler(&registration, json!({"valid": true}))
        .await?;
    assert_eq!(accepted, json!({"executed": true}));
    Ok(())
}

struct PausingTool {
    entered: Arc<tokio::sync::Notify>,
    drops: Arc<std::sync::atomic::AtomicUsize>,
}

struct ExecutionDrop(Arc<std::sync::atomic::AtomicUsize>);

impl Drop for ExecutionDrop {
    fn drop(&mut self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[async_trait]
impl Tool for PausingTool {
    async fn execute(&self, args: Value) -> Result<Value> {
        if args["pause"] == true {
            let _drop = ExecutionDrop(Arc::clone(&self.drops));
            self.entered.notify_one();
            std::future::pending::<()>().await;
        }
        Ok(json!({"resumed": true}))
    }

    fn name(&self) -> &str {
        TOOL_NAME
    }

    fn description(&self) -> &str {
        "Pauses until the caller cancels execution"
    }
}

#[tokio::test]
async fn cancellation_drops_handler_before_retry() -> Result<()> {
    let workspace = TempDir::new()?;
    let registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let drops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    registry
        .register_tool(
            ToolRegistration::from_tool_instance(
                TOOL_NAME,
                CapabilityLevel::CodeSearch,
                PausingTool {
                    entered: Arc::clone(&entered),
                    drops: Arc::clone(&drops),
                },
            )
            .with_permission(ToolPolicy::Allow),
        )
        .await?;
    registry.set_tool_policy(TOOL_NAME, ToolPolicy::Allow).await?;
    let registry = Arc::new(registry);
    let task_registry = Arc::clone(&registry);
    let task = tokio::spawn(async move { task_registry.execute_tool_ref(TOOL_NAME, &json!({"pause": true})).await });
    let reached = tokio::time::timeout(std::time::Duration::from_secs(5), entered.notified()).await;
    if reached.is_err() {
        task.abort();
        let _ = task.await;
        anyhow::bail!("handler did not reach its cancellation boundary");
    }
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(registry.execution_history.get_recent_records(10).is_empty());
    let result = registry.execute_tool_ref(TOOL_NAME, &json!({"pause": false})).await?;
    assert_eq!(result, json!({"success": true, "resumed": true}));
    let records = registry.execution_history.get_recent_records(10);
    assert_eq!(records.len(), 1);
    assert!(records[0].is_success());
    Ok(())
}
