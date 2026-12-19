//! Model-set run yield bounds (Freehand, arXiv:2612.02442, A2): a fixed
//! command timeout forces polling round-trips whose cost is a full context
//! re-send per turn. The initial `run` must honor an explicit long yield up
//! to the same bound the `wait` action already trusts (600s), while peek
//! paths (poll/write/inspect) keep their short clamp.

use serde_json::json;

use super::{ExecRunBackendKind, clamp_exec_yield_ms};
use crate::tools::registry::ToolRegistry;

async fn prepared_yield_ms(args: serde_json::Value) -> u64 {
    let temp = tempfile::tempdir().expect("tempdir");
    let registry = ToolRegistry::new(temp.path().to_path_buf()).await;
    let prepared = registry
        .prepare_exec_run_request(&args, ExecRunBackendKind::Pipe, "cmd is required", "cmd is empty")
        .await
        .expect("prepare run request");
    prepared.yield_duration.as_millis() as u64
}

#[tokio::test]
async fn run_yield_above_30s_is_honored_up_to_the_wait_bound() {
    // A build expected to take two minutes is stated once, in one call,
    // instead of expiring at 30s and costing a second full-context turn
    // to continue waiting.
    let yield_ms = prepared_yield_ms(json!({"cmd": "printf hi", "yield_time_ms": 120_000})).await;
    assert_eq!(yield_ms, 120_000);
}

#[tokio::test]
async fn run_yield_over_the_wait_bound_clamps_to_it() {
    let yield_ms = prepared_yield_ms(json!({"cmd": "printf hi", "yield_time_ms": 3_600_000})).await;
    assert_eq!(yield_ms, 600_000);
}

#[tokio::test]
async fn run_yield_default_and_background_window_are_unchanged() {
    let default_ms = prepared_yield_ms(json!({"cmd": "printf hi"})).await;
    assert_eq!(default_ms, 10_000);

    let background_ms =
        prepared_yield_ms(json!({"cmd": "printf hi", "background": true, "yield_time_ms": 120_000})).await;
    assert_eq!(background_ms, 1_000);
}

#[test]
fn peek_yield_clamp_stays_at_30s() {
    // Poll/write peeks answer "latest output now"; their clamp must not
    // grow with the run bound or a peek could block for minutes.
    assert_eq!(clamp_exec_yield_ms(Some(600_000), 1_000), 30_000);
    assert_eq!(clamp_exec_yield_ms(None, 250), 250);
}
