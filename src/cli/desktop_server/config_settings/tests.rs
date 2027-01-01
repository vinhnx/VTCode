use super::{
    contains_sensitive_content, effective_cli_config, is_sensitive_key, project_settings, same_json_kind, validate_path,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use vtcode_core::config::{ConfigLayerView, ConfigReadResponse};

fn empty_response() -> ConfigReadResponse {
    ConfigReadResponse {
        effective_config: json!({}),
        merged_version: "version".into(),
        layers: Vec::<ConfigLayerView>::new(),
        origins: BTreeMap::new(),
    }
}

fn project_raw_settings(response: &ConfigReadResponse) -> super::CatalogBuilder {
    project_settings(response, &response.effective_config, &[])
}

#[test]
fn settings_projection_hides_credential_leaves_but_keeps_safe_siblings() {
    let response = empty_response();
    let response = ConfigReadResponse {
        effective_config: json!({
        "agent": {
            "default_model": "model-a",
            "api_key": "must-not-escape"
        },
        "mcp": {
            "providers": {
                "local": {"http_headers": {"Authorization": "must-not-escape"}}
            }
        },
        "custom_provider": {"api_key_env": "MY_PROVIDER_KEY"}
        }),
        ..response
    };
    let settings = project_raw_settings(&response);
    assert_eq!(settings.settings.len(), 2);
    assert_eq!(settings.settings[0].path, "agent.default_model");
    assert_eq!(settings.settings[0].value, json!("model-a"));
    assert_eq!(settings.settings[1].path, "custom_provider.api_key_env");
    assert_eq!(settings.settings[1].value, json!("MY_PROVIDER_KEY"));
    assert!(settings.omitted_sensitive >= 2);
    assert!(
        !serde_json::to_string(&settings.settings)
            .expect("settings JSON")
            .contains("must-not-escape")
    );
}

#[test]
fn settings_projection_omits_urls_with_inline_credentials() {
    let response = ConfigReadResponse {
        effective_config: json!({
            "provider_overrides": {
                "safe": {"base_url": "https://api.example/v1"},
                "credentialed": {"base_url": "https://user:password@example.test/v1"},
                "query_token": {"base_url": "https://api.example/v1?access_token=hidden"}
            }
        }),
        ..empty_response()
    };
    let settings = project_raw_settings(&response);
    assert_eq!(settings.settings.len(), 1);
    assert_eq!(settings.settings[0].path, "provider_overrides.safe.base_url");
    assert_eq!(settings.omitted_sensitive, 2);
    assert!(contains_sensitive_content(&json!("https://user:password@example.test/v1")));
    assert!(contains_sensitive_content(&json!("https://api.example/v1?access_token=hidden")));
}

#[test]
fn config_setting_paths_reject_ambiguous_segments() {
    assert!(validate_path("agent.model").is_ok());
    assert!(validate_path("agent..model").is_err());
    assert!(validate_path("agent.model[0]").is_err());
    assert!(validate_path("provider.api-key").is_err());
    assert!(validate_path("provider.api_key").is_err());
    assert!(validate_path(&"x".repeat(513)).is_err());
}

#[test]
fn settings_projection_bounds_catalog_and_value_sizes() {
    let mut config = serde_json::Map::new();
    config.insert("large_value".into(), json!("x".repeat(16 * 1024 + 1)));
    for index in 0..2_050 {
        config.insert(format!("setting_{index:04}"), json!(index));
    }
    let response = ConfigReadResponse {
        effective_config: Value::Object(config),
        ..empty_response()
    };
    let settings = project_raw_settings(&response);
    assert_eq!(settings.settings.len(), 2_048);
    assert_eq!(settings.omitted_large, 1);
    assert_eq!(settings.omitted_limit, 2);
}

#[test]
fn settings_projection_stays_well_below_the_protocol_frame_limit() {
    let mut config = serde_json::Map::new();
    for index in 0..128 {
        config.insert(format!("large_{index:03}"), json!("x".repeat(8 * 1024)));
    }
    let response = ConfigReadResponse {
        effective_config: Value::Object(config),
        ..empty_response()
    };
    let settings = project_raw_settings(&response);
    let encoded = serde_json::to_vec(&settings.settings).expect("settings JSON");
    assert!(!settings.settings.is_empty());
    assert!(encoded.len() <= super::MAX_SETTINGS_RESPONSE_BYTES);
    assert!(settings.omitted_limit > 0);
}

#[test]
fn config_writes_reject_credentials_and_oversized_values_before_io() {
    let workspace = std::path::Path::new("/workspace-does-not-need-to-exist");
    let credential_url = super::protocol::ConfigSettingsWriteParams {
        target: super::protocol::ConfigTarget::Workspace,
        path: "provider_overrides.local.base_url".into(),
        value: json!("https://user:password@example.test/v1"),
        expected_layer_version: None,
    };
    assert!(super::write_blocking(workspace, credential_url).is_err());

    let oversized = super::protocol::ConfigSettingsWriteParams {
        target: super::protocol::ConfigTarget::Workspace,
        path: "agent.default_model".into(),
        value: json!("x".repeat(16 * 1024 + 1)),
        expected_layer_version: None,
    };
    assert!(super::write_blocking(workspace, oversized).is_err());

    let invalid_version = super::protocol::ConfigSettingsWriteParams {
        target: super::protocol::ConfigTarget::Workspace,
        path: "agent.default_model".into(),
        value: json!("model"),
        expected_layer_version: Some("x".repeat(257)),
    };
    assert!(super::write_blocking(workspace, invalid_version).is_err());
}

#[test]
fn config_editor_requires_values_to_keep_the_original_toml_shape() {
    assert!(is_sensitive_key("api-key"));
    assert!(!is_sensitive_key("api_key_env"));
    assert!(same_json_kind(&json!(true), &json!(false)));
    assert!(!same_json_kind(&json!(true), &json!("false")));
    assert!(same_json_kind(&json!(3), &json!(4)));
    assert!(!same_json_kind(&json!(3), &json!(4.5)));
    assert!(same_json_kind(&json!("old"), &json!("new")));
    assert!(same_json_kind(&json!(["a"]), &json!(["b"])));
    assert!(same_json_kind(&json!({"a": 1}), &json!({"b": 2})));
}

#[test]
fn shared_catalog_includes_cli_defaults_groups_and_documented_optional_fields() {
    let response = empty_response();
    let (config, effective) = effective_cli_config(&response).expect("default config projection");
    let fields = crate::agent::runloop::unified::settings_interactive::desktop_config_catalog(&config)
        .expect("CLI config field catalog");
    let settings = project_settings(&response, &effective, &fields);

    let default_model = settings
        .settings
        .iter()
        .find(|setting| setting.path == "agent.default_model")
        .expect("default model in full CLI catalog");
    assert_eq!(default_model.group.as_deref(), Some("Model & Provider"));
    assert!(default_model.description.is_some());
    assert!(!default_model.value.is_null());
    assert!(settings.settings.len() > 100, "the default config should expose the full CLI surface");
    assert!(
        settings
            .settings
            .iter()
            .any(|setting| setting.value.is_null() && !setting.options.is_empty())
    );
    let optional_storage = settings
        .settings
        .iter()
        .find(|setting| setting.path == "agent.checkpointing.storage_dir")
        .expect("unset documented config value");
    assert!(optional_storage.value.is_null());
    assert!(optional_storage.editable, "typed optional settings can be initialized from Desktop");
    assert!(settings.settings.iter().all(|setting| !setting.path.contains('[')));
    assert!(
        !serde_json::to_string(&settings.settings)
            .expect("settings JSON")
            .contains("api_key\":"),
        "credential leaves remain filtered from the full default catalog"
    );
}

#[test]
fn absent_documented_setting_uses_its_cli_schema_type_for_write_validation() {
    assert!(super::json_value_matches_type(&json!("fast"), "Option<String>"));
    assert!(super::json_value_matches_type(&json!(true), "Option<bool>"));
    assert!(super::json_value_matches_type(&json!(4), "integer"));
    assert!(!super::json_value_matches_type(&json!("4"), "integer"));
    assert!(!super::json_value_matches_type(&json!(4), "PointConfig"));
    assert!(super::json_value_matches_setting_type(
        &json!("high"),
        Some("ReasoningEffortLevel | null"),
        &["low".into(), "high".into()]
    ));
}

#[test]
fn open_target_creates_a_missing_layer_file_but_preserves_existing_content() {
    let directory = tempfile::tempdir().expect("workspace");
    let missing = directory.path().join("nested").join("vtcode.toml");
    let created = super::ensure_open_file(&missing).expect("create missing layer file");
    assert_eq!(created, missing);
    assert_eq!(std::fs::read_to_string(&missing).expect("read created file"), "");

    std::fs::write(&missing, "agent.provider = \"openai\"\n").expect("seed layer file");
    let kept = super::ensure_open_file(&missing).expect("keep existing layer file");
    assert_eq!(kept, missing);
    assert_eq!(std::fs::read_to_string(&missing).expect("read kept file"), "agent.provider = \"openai\"\n");
}

#[test]
fn open_target_rejects_a_directory_at_the_layer_path() {
    let directory = tempfile::tempdir().expect("workspace");
    let nested = directory.path().join("vtcode.toml");
    std::fs::create_dir(&nested).expect("seed directory");
    let error = super::ensure_open_file(&nested).expect_err("directories are not openable");
    assert!(error.to_string().contains("directory"));
}

#[cfg(unix)]
#[test]
fn open_target_never_writes_through_a_symlinked_layer_file() {
    let directory = tempfile::tempdir().expect("workspace");
    let target = directory.path().join("real.toml");
    std::fs::write(&target, "agent.provider = \"openai\"\n").expect("seed link target");
    let link = directory.path().join("vtcode.toml");
    std::os::unix::fs::symlink(&target, &link).expect("seed symlink");
    let kept = super::ensure_open_file(&link).expect("symlinks open as-is");
    assert_eq!(kept, link);
    assert_eq!(
        std::fs::read_to_string(&target).expect("read link target"),
        "agent.provider = \"openai\"\n",
        "creation must not write through the link"
    );
}

#[test]
fn writes_reject_values_outside_the_cli_documented_choices() {
    let options = vec!["auto".to_string(), "fast".to_string()];
    assert!(super::json_value_matches_options(&json!("auto"), &options));
    assert!(!super::json_value_matches_options(&json!("ultrafast"), &options));
    assert!(!super::json_value_matches_options(&json!(true), &options));
    assert!(super::json_value_matches_options(&json!("freeform"), &[]));
}
