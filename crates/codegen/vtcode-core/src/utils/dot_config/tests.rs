use super::*;
use tempfile::TempDir;

fn test_manager(temp_dir: &TempDir) -> DotManager {
    let config_dir = temp_dir.path().join(".vtcode");
    DotManager {
        config_dir: config_dir.clone(),
        cache_dir: config_dir.join("cache"),
        state_dir: config_dir.join("state"),
        config_file: config_dir.join("config.toml"),
    }
}

#[test]
fn desktop_notice_defaults_when_missing_from_stored_config() {
    // Pre-feature config files lack the section entirely.
    let mut stored = serde_json::to_value(DotConfig::default()).expect("serialize default");
    stored.as_object_mut().expect("object").remove("desktop_notice");

    let config: DotConfig = serde_json::from_value(stored).expect("old config parses");

    assert_eq!(config.desktop_notice.last_shown_unix_secs, None);
}

#[tokio::test]
async fn test_dot_manager_initialization() {
    let temp_dir = TempDir::new().unwrap();
    let config_dir = temp_dir.path().join(".vtcode");

    // Test directory creation
    assert!(!config_dir.exists());

    let manager = test_manager(&temp_dir);

    manager.initialize().await.unwrap();
    assert!(config_dir.exists());
    assert!(config_dir.join("cache").exists());
    assert!(manager.state_dir.join("logs").exists());
}

#[tokio::test]
async fn test_config_save_load() {
    let temp_dir = TempDir::new().unwrap();
    let manager = test_manager(&temp_dir);

    manager.initialize().await.unwrap();

    let mut config = DotConfig::default();
    config.preferences.default_model = "test-model".to_owned();

    manager.save_config(&config).await.unwrap();
    let loaded_config = manager.load_config().await.unwrap();

    assert_eq!(loaded_config.preferences.default_model, "test-model");
}

#[tokio::test]
async fn lifecycle_hook_approval_round_trip() {
    let temp_dir = TempDir::new().unwrap();
    let manager = test_manager(&temp_dir);
    manager.initialize().await.unwrap();

    let workspace = temp_dir.path().join("ws");
    std::fs::create_dir_all(&workspace).unwrap();

    assert!(
        manager.lifecycle_hook_approval(&workspace).await.unwrap().is_none(),
        "no approval before any is granted"
    );

    manager
        .update_lifecycle_hook_approval(&workspace, "digest-1".to_owned())
        .await
        .unwrap();
    let record = manager.lifecycle_hook_approval(&workspace).await.unwrap().unwrap();
    assert_eq!(record.config_digest, "digest-1");

    // A newer approval replaces the earlier one for the same workspace.
    manager
        .update_lifecycle_hook_approval(&workspace, "digest-2".to_owned())
        .await
        .unwrap();
    let record = manager.lifecycle_hook_approval(&workspace).await.unwrap().unwrap();
    assert_eq!(record.config_digest, "digest-2");

    // A different workspace keeps its own (absent) record.
    let other_workspace = temp_dir.path().join("other");
    std::fs::create_dir_all(&other_workspace).unwrap();
    assert!(manager.lifecycle_hook_approval(&other_workspace).await.unwrap().is_none());
}

#[tokio::test]
async fn trust_entries_are_listed_in_path_order_and_revoke_removes_only_its_key() {
    let temp_dir = TempDir::new().unwrap();
    let manager = test_manager(&temp_dir);
    manager.initialize().await.unwrap();

    let first = temp_dir.path().join("a-ws");
    let second = temp_dir.path().join("b-ws");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&second).unwrap();

    manager
        .update_workspace_trust(&second, WorkspaceTrustLevel::ToolsPolicy)
        .await
        .unwrap();
    manager
        .update_workspace_trust(&first, WorkspaceTrustLevel::FullAuto)
        .await
        .unwrap();

    let entries = manager.workspace_trust_entries().await.unwrap();
    assert_eq!(entries.len(), 2, "both workspaces are listed");
    assert!(entries[0].workspace < entries[1].workspace, "ordered by canonical path");
    assert_eq!(entries[0].level, WorkspaceTrustLevel::FullAuto);
    assert_eq!(entries[1].level, WorkspaceTrustLevel::ToolsPolicy);
    assert!(entries.iter().all(|entry| entry.trusted_at > 0));

    let first_key = workspace_trust_key(&first);
    assert!(manager.revoke_workspace_trust_key(&first_key).await.unwrap());
    assert!(!manager.revoke_workspace_trust_key(&first_key).await.unwrap(), "revoke is idempotent");
    assert_eq!(manager.workspace_trust_level(&first).await.unwrap(), None);
    assert_eq!(
        manager.workspace_trust_level(&second).await.unwrap(),
        Some(WorkspaceTrustLevel::ToolsPolicy),
        "the other workspace keeps its trust"
    );

    // A key that merely resembles a path must never match another entry.
    assert!(!manager.revoke_workspace_trust_key("../b-ws").await.unwrap());
    assert_eq!(manager.workspace_trust_entries().await.unwrap().len(), 1);
}

#[tokio::test]
async fn revoke_workspace_trust_uses_the_canonical_key() {
    let temp_dir = TempDir::new().unwrap();
    let manager = test_manager(&temp_dir);
    manager.initialize().await.unwrap();

    let workspace = temp_dir.path().join("ws");
    std::fs::create_dir_all(&workspace).unwrap();
    manager
        .update_workspace_trust(&workspace, WorkspaceTrustLevel::FullAuto)
        .await
        .unwrap();

    assert!(
        manager
            .revoke_workspace_trust_key(&workspace_trust_key(&workspace))
            .await
            .unwrap()
    );
    assert_eq!(manager.workspace_trust_level(&workspace).await.unwrap(), None);
    assert!(manager.workspace_trust_entries().await.unwrap().is_empty());
}

#[test]
fn legacy_top_level_default_provider_promotes_to_preferences() {
    let mut value: toml::Value = toml::from_str("default_provider = \"ollama\"\n").expect("legacy toml");
    normalize_legacy_top_level_provider_aliases(&mut value);
    assert_eq!(
        value
            .get("preferences")
            .and_then(|prefs| prefs.get("default_provider"))
            .and_then(|v| v.as_str()),
        Some("ollama")
    );
}

#[test]
fn explicit_preferences_win_over_legacy_top_level_alias() {
    let mut value: toml::Value =
        toml::from_str("default_provider = \"ollama\"\n[preferences]\ndefault_provider = \"openai\"\n")
            .expect("mixed toml");
    normalize_legacy_top_level_provider_aliases(&mut value);
    assert_eq!(
        value
            .get("preferences")
            .and_then(|prefs| prefs.get("default_provider"))
            .and_then(|v| v.as_str()),
        Some("openai")
    );
}
