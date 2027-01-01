use super::*;

#[test]
fn permission_view_summary_includes_mode_and_rule_counts() {
    let mut config = VTCodeConfig::default();
    config.permissions.allow = vec!["Read".to_string()];
    config.permissions.ask = vec!["Bash".to_string(), "Write".to_string()];
    config.permissions.deny = vec!["Edit".to_string()];

    let summary = format_permission_summary(&config);
    assert!(summary.contains("Rules"));
    assert!(summary.contains("deny 1"));
    assert!(summary.contains("ask 2"));
    assert!(summary.contains("allow 1"));
}
#[test]
fn settings_header_shows_target_source_and_breadcrumbs() {
    for view in [
        None,
        Some("group:model_provider"),
        Some(SETTINGS_ADVANCED_VIEW_PATH),
        Some("advanced.agent.harness.max_tool_wall_clock_secs"),
        Some("permissions"),
        Some(RESET_CONFIRMATION_VIEW),
    ] {
        let state = header_test_state(view);
        let lines = settings_header_lines(&state);
        assert!(lines.iter().any(|line| line.contains("Writing to vtcode.toml")));
        assert!(lines.iter().any(|line| line == "test"));
        assert!(lines.iter().all(|line| !line.contains("Enter") && !line.contains("Esc")));
    }
    let root = settings_header_lines(&header_test_state(None));
    assert_eq!(root.first().map(String::as_str), Some("Pick a group to edit."));
    let advanced = settings_header_lines(&header_test_state(Some(SETTINGS_ADVANCED_VIEW_PATH)));
    assert!(advanced.iter().any(|line| line.contains("Advanced settings")));
}
#[test]
fn settings_header_omits_source_notice_when_config_file_exists() {
    let mut state = header_test_state(None);
    state.source_label = None;
    let lines = settings_header_lines(&state);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines.first().map(String::as_str), Some("Pick a group to edit."));
    assert!(lines[1].starts_with("Writing to "));
    assert!(lines.iter().all(|line| !line.contains("Configuration source")));
}
#[test]
fn settings_search_config_enables_fuzzy_with_view_specific_placeholder() {
    let state = header_test_state(None);
    let config = settings_search_config(&state);
    assert!(config.fuzzy);
    assert_eq!(config.placeholder.as_deref(), Some(SETTINGS_SEARCH_PLACEHOLDER));

    let advanced = header_test_state(Some(SETTINGS_ADVANCED_VIEW_PATH));
    let config = settings_search_config(&advanced);
    assert!(config.fuzzy);
    assert_eq!(config.placeholder.as_deref(), Some(ADVANCED_SEARCH_PLACEHOLDER));
}
#[test]
fn short_display_path_prefers_workspace_relative_then_home() {
    let workspace = Path::new("/repo");
    assert_eq!(short_display_path(Path::new("/repo/vtcode.toml"), workspace), "vtcode.toml");
    assert_eq!(short_display_path(Path::new("/repo/sub/dir/vtcode.toml"), workspace), "sub/dir/vtcode.toml");
    if let Some(home) = dirs::home_dir() {
        assert_eq!(short_display_path(&home.join("vtcode.toml"), Path::new("/elsewhere")), "~/vtcode.toml");
    }
    assert_eq!(
        short_display_path(Path::new("/opt/other/vtcode.toml"), Path::new("/elsewhere")),
        "/opt/other/vtcode.toml"
    );
}
#[test]
fn desktop_config_catalog_reuses_cli_advanced_fields_and_curated_groups() {
    let config = VTCodeConfig::default();
    let draft = TomlValue::try_from(config.clone()).expect("default config draft");
    let fields = desktop_config_catalog(&config).expect("desktop CLI config catalog");
    let label = |path: &str| fields.iter().find(|field| field.path == path).map(|field| field.label.as_str());
    assert_eq!(label("acp.zed.enabled"), Some("Zed Enabled"), "a generic name carries its section");
    assert_eq!(label("acp.zed.auth.auth_url"), Some("Auth URL"));
    let default_model = fields
        .iter()
        .find(|field| field.path == "agent.default_model")
        .expect("default model field");
    assert_eq!(default_model.group, "Model & Provider");
    assert!(!default_model.description.is_empty());
    assert!(fields.len() > 100, "all typed and documented CLI settings are included");
    assert!(fields.iter().any(|field| !field.options.is_empty()));
    let optional_storage = fields
        .iter()
        .find(|field| field.path == "agent.checkpointing.storage_dir")
        .expect("unset documented CLI setting");
    assert!(optional_storage.type_name.contains("string"));
    assert!(optional_storage.editable, "typed optional fields can be initialized from Desktop");
    let master = fields
        .iter()
        .find(|field| field.path == "computer_use.enabled")
        .expect("computer-use master switch");
    assert_eq!(master.group, "Computer Use");
    assert!(master.editable, "desktop Switch writes the master switch");
    let target = fields
        .iter()
        .find(|field| field.path == "computer_use.browser_build")
        .expect("browser target field");
    assert!(target.editable, "unset target can be initialized from Desktop");
    let theme = fields
        .iter()
        .find(|field| field.path == "agent.theme")
        .expect("CLI theme field");
    assert_eq!(
        theme.options,
        mutations::resolve_cycle_options(Some(&draft), "agent.theme", "ciapre"),
        "dynamic CLI choices are shared with the desktop editor"
    );
    for group in items::curated_groups() {
        assert!(
            fields.iter().any(|field| field.group == group.title),
            "desktop catalog should include CLI group {}",
            group.title
        );
    }
    assert!(
        fields
            .iter()
            .filter(|field| items::is_schema_path(&field.path))
            .all(|field| !field.editable),
        "wildcard schema paths remain reference-only"
    );
    assert!(desktop_type_is_editable("null | string"));
    assert!(!desktop_type_is_editable("PointConfig"));
    assert!(
        fields
            .iter()
            .all(|field| !field.path.contains('[') && !field.path.contains(']'))
    );
}

#[test]
fn desktop_config_catalog_exposes_curated_dropdown_options() {
    let config = VTCodeConfig::default();
    let fields = desktop_config_catalog(&config).expect("desktop CLI config catalog");
    // Options are sorted by extract_options; order here follows that contract.
    for (path, expected) in [
        ("sandbox.default_policy", vec!["danger_full_access", "external", "read_only", "workspace_write"]),
        ("sandbox.network.policy", vec!["allow_all", "allowlist_only", "block_all"]),
        ("tools.web_search.provider", vec!["auto", "duckduckgo"]),
        ("agent.verbosity", vec!["high", "low", "medium"]),
        ("ui.reasoning_display_mode", vec!["always", "hidden", "toggle"]),
        ("ui.communication_style", vec!["balanced", "quiet", "verbose"]),
    ] {
        let field = fields.iter().find(|field| field.path == path).expect("curated catalog field");
        assert_eq!(
            field.options,
            expected.into_iter().map(str::to_string).collect::<Vec<_>>(),
            "{path} must expose every documented choice"
        );
        assert!(field.editable, "{path} is selectable from the desktop editor");
    }
}

#[test]
fn desktop_config_catalog_exposes_mcp_apps_tier_with_all_options() {
    let config = VTCodeConfig::default();
    let fields = desktop_config_catalog(&config).expect("desktop CLI config catalog");
    let apps = fields
        .iter()
        .find(|field| field.path == "mcp.ui.apps")
        .expect("mcp.ui.apps catalog field");
    // Options are sorted by extract_options; order here follows that contract.
    assert_eq!(apps.options, vec!["interactive".to_string(), "off".to_string(), "static".to_string()]);
    assert!(apps.editable, "tier is selectable from the desktop editor");
    assert!(
        apps.description.contains("currently rejected"),
        "catalog must stay honest that interactive has no engine yet"
    );
}

/// A custom provider can be selected before it has a default model.
#[test]
fn small_model_options_without_a_main_model_offer_automatic_only() {
    let draft: TomlValue = toml::from_str("[agent]\nprovider = \"acme\"\ndefault_model = \"\"\n").expect("draft");
    let small_model = vtcode_commons::config_keys::ConfigKey::SMALL_MODEL_NAME;
    assert_eq!(mutations::resolve_cycle_options(Some(&draft), small_model, ""), [""]);
    assert_eq!(mutations::resolve_cycle_options(Some(&draft), small_model, "acme-mini"), ["", "acme-mini"]);
}

#[test]
fn code_theme_settings_offer_auto_and_themes_of_their_lightness() {
    for (path, own, other) in [
        ("syntax_highlighting.light_theme", "github-light", "github-dark"),
        ("syntax_highlighting.dark_theme", "github-dark", "github-light"),
    ] {
        let options = mutations::resolve_cycle_options(None, path, "auto");
        assert_eq!(options[0], "auto", "{path}");
        assert!(options.iter().any(|id| id == own), "{path}: {options:?}");
        assert!(!options.iter().any(|id| id == other), "{path}: {options:?}");
    }
}
