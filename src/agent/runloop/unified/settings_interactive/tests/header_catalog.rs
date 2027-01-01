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
