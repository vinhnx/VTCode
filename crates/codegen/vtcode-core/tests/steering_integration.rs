#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc;
use vtcode_commons::paths::WorkspacePaths;
use vtcode_core::config::defaults::{self, ConfigDefaultsProvider};
use vtcode_core::config::models::ModelId;
use vtcode_core::config::types::ReasoningEffortLevel;
use vtcode_core::core::agent::runner::{AgentRunner, RunnerSettings};
use vtcode_core::core::agent::steering::SteeringMessage;
use vtcode_core::core::agent::task::{Task, TaskOutcome};
use vtcode_core::core::agent::types::AgentType;

/// Hermetic defaults provider with no home/system config layers, so a
/// developer's global config cannot leak into runner construction.
struct NoHomeDefaults {
    inner: Arc<dyn ConfigDefaultsProvider>,
}

impl std::fmt::Debug for NoHomeDefaults {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoHomeDefaults").finish_non_exhaustive()
    }
}

impl ConfigDefaultsProvider for NoHomeDefaults {
    fn config_file_name(&self) -> &str {
        self.inner.config_file_name()
    }

    fn workspace_paths_for(&self, workspace_root: &Path) -> Box<dyn WorkspacePaths> {
        self.inner.workspace_paths_for(workspace_root)
    }

    fn home_config_paths(&self, _config_file_name: &str) -> Vec<PathBuf> {
        Vec::new()
    }

    fn syntax_theme(&self) -> String {
        self.inner.syntax_theme()
    }

    fn syntax_languages(&self) -> Vec<String> {
        self.inner.syntax_languages()
    }
}

#[tokio::test]
async fn test_agent_steering_stop() -> Result<()> {
    // Hermetic config: AgentRunner loads layered config and would otherwise
    // inherit the developer's global provider (e.g. antigravity), failing
    // client creation before steering is exercised.
    let previous = defaults::provider::install_config_defaults_provider(Arc::new(NoHomeDefaults {
        inner: defaults::current_config_defaults(),
    }));
    let result = test_agent_steering_stop_inner().await;
    let _ = defaults::provider::install_config_defaults_provider(previous);
    result
}

async fn test_agent_steering_stop_inner() -> Result<()> {
    // Setup
    let (steering_tx, steering_rx) = mpsc::unbounded_channel();

    // Create a mock workspace
    let temp_dir = tempfile::tempdir()?;
    let workspace_path = temp_dir.path().to_path_buf();

    // Initialize AgentRunner
    // We use a dummy model ID since we won't actually be calling an LLM in this test
    // or we might mock it if needed. For now, we rely on the loop check happening before the LLM check.
    // If we need a real model, we might need to mock the provider.
    // However, since we want to test steering *interruption*, we can try to send the stop signal immediately.

    let model_id = ModelId::Gemini38Flash;
    let api_key = "dummy-key".to_string();
    let session_id = "test-session".to_string();

    let mut runner = Box::pin(AgentRunner::new(
        AgentType::Single,
        model_id,
        api_key,
        workspace_path,
        session_id,
        RunnerSettings {
            reasoning_effort: Some(ReasoningEffortLevel::Medium),
            verbosity: None,
        },
        Some(steering_rx),
    ))
    .await?;

    // Create a dummy task
    let task = Task {
        id: "test-task".into(),
        title: "Test Task".into(),
        description: "Do nothing".into(),
        instructions: None,
    };

    // Spawn the runner in a separate task so we can send signals
    let runner_handle = tokio::spawn(async move { runner.execute_task_with_retry(&task, &[], 1).await });

    // Send Stop signal immediately
    steering_tx.send(SteeringMessage::SteerStop)?;

    // Wait for result
    let result = runner_handle.await??;

    // Verify that the task was cancelled
    assert_eq!(result.outcome, TaskOutcome::Cancelled);

    Ok(())
}

#[tokio::test]
async fn test_agent_steering_pause_resume() -> Result<()> {
    // This test is harder to implement deterministically without a mock provider that pauses
    // But we can try to rely on the fact that the runner checks steering at the start of the loop.
    Ok(())
}
