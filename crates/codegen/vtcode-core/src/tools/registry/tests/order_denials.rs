//! Admission-order pins for `execute_tool_ref_internal`: every denial gate
//! must reject before the registered handler runs. These tests use an
//! instance-owned call counter so a handler invocation cannot hide.

use super::*;

const ORDER_PROBE_TOOL: &str = "order_probe_tool";

struct CountingTool {
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl Tool for CountingTool {
    async fn execute(&self, _args: Value) -> Result<Value> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(json!({"success": true}))
    }

    fn name(&self) -> &str {
        ORDER_PROBE_TOOL
    }

    fn description(&self) -> &str {
        "Counts invocations so admission tests can prove the handler never ran"
    }
}

async fn counting_registry() -> Result<(TempDir, ToolRegistry, Arc<AtomicUsize>)> {
    let temp_dir = TempDir::new()?;
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;
    let calls = Arc::new(AtomicUsize::new(0));
    registry
        .register_tool(ToolRegistration::from_tool_instance(
            ORDER_PROBE_TOOL,
            CapabilityLevel::CodeSearch,
            CountingTool { calls: Arc::clone(&calls) },
        ))
        .await?;
    registry.allow_all_tools().await?;
    Ok((temp_dir, registry, calls))
}

fn chain_text(error: &anyhow::Error) -> String {
    error.chain().map(|cause| cause.to_string()).collect::<Vec<_>>().join(" | ")
}

#[tokio::test]
async fn allowed_call_reaches_handler_exactly_once() -> Result<()> {
    let (_temp_dir, registry, calls) = counting_registry().await?;
    let response = registry.execute_tool_ref(ORDER_PROBE_TOOL, &json!({})).await?;
    assert_eq!(response["success"], json!(true));
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    Ok(())
}

#[tokio::test]
async fn matrix_coordinator_role_denies_before_handler() -> Result<()> {
    let (_temp_dir, registry, calls) = counting_registry().await?;
    registry.set_matrix_coordinator(true);

    let error = registry
        .execute_tool_ref(ORDER_PROBE_TOOL, &json!({}))
        .await
        .expect_err("coordinator role must reject non-coordinator tools");
    assert!(chain_text(&error).contains("coordinator delegates"), "unexpected denial: {error:#}");
    assert_eq!(calls.load(Ordering::Relaxed), 0, "handler must not run");
    Ok(())
}

#[tokio::test]
async fn open_shared_breaker_denies_before_handler() -> Result<()> {
    let (_temp_dir, registry, calls) = counting_registry().await?;
    let breaker = Arc::new(crate::tools::circuit_breaker::CircuitBreaker::new(
        crate::tools::circuit_breaker::CircuitBreakerConfig { failure_threshold: 1, ..Default::default() },
    ));
    breaker.record_failure(ORDER_PROBE_TOOL, vtcode_commons::ErrorCategory::ExecutionError);
    assert!(breaker.admit(ORDER_PROBE_TOOL).is_err(), "breaker must start open");
    registry.set_shared_circuit_breaker(breaker);

    let error = registry
        .execute_tool_ref(ORDER_PROBE_TOOL, &json!({}))
        .await
        .expect_err("open breaker must deny the call");
    assert!(chain_text(&error).contains("tool denied by circuit breaker"), "unexpected denial: {error:#}");
    assert_eq!(calls.load(Ordering::Relaxed), 0, "handler must not run");
    Ok(())
}

#[tokio::test]
async fn policy_deny_denies_before_handler() -> Result<()> {
    let (_temp_dir, registry, calls) = counting_registry().await?;
    registry.set_tool_policy(ORDER_PROBE_TOOL, ToolPolicy::Deny).await?;

    let error = registry
        .execute_tool_ref(ORDER_PROBE_TOOL, &json!({}))
        .await
        .expect_err("policy deny must reject the call");
    assert!(chain_text(&error).contains("denied by policy"), "unexpected denial: {error:#}");
    assert_eq!(calls.load(Ordering::Relaxed), 0, "handler must not run");
    Ok(())
}

/// A minted preapproval reservation must not override a configured Deny:
/// approval is not a policy override (mirrors the ACP gate).
#[tokio::test]
async fn policy_deny_beats_preapproval_before_handler() -> Result<()> {
    let (_temp_dir, registry, calls) = counting_registry().await?;
    registry.set_tool_policy(ORDER_PROBE_TOOL, ToolPolicy::Deny).await?;
    registry.mark_tool_preapproved(ORDER_PROBE_TOOL).await;

    let error = registry
        .execute_tool_ref(ORDER_PROBE_TOOL, &json!({}))
        .await
        .expect_err("policy deny must win over a preapproval reservation");
    assert!(chain_text(&error).contains("denied by policy"), "unexpected denial: {error:#}");
    assert_eq!(calls.load(Ordering::Relaxed), 0, "handler must not run");
    Ok(())
}

#[tokio::test]
async fn full_auto_allowlist_miss_denies_before_handler() -> Result<()> {
    let (_temp_dir, registry, calls) = counting_registry().await?;
    registry.enable_full_auto_permission(&[tools::EXEC_COMMAND.to_string()]).await;

    let error = registry
        .execute_tool_ref(ORDER_PROBE_TOOL, &json!({}))
        .await
        .expect_err("full-auto allowlist must reject unlisted tools");
    assert!(chain_text(&error).contains("full-auto"), "unexpected denial: {error:#}");
    assert_eq!(calls.load(Ordering::Relaxed), 0, "handler must not run");
    Ok(())
}
