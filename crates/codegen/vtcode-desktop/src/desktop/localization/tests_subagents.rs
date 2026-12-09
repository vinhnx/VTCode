use super::UiLanguage;
use super::test_support::assert_localized;

#[test]
fn subagents_copy_is_localized_for_every_language() {
    // Correct translations that are byte-identical to English: shared
    // cognates ("Message", "Subagent", "Error") in these locales.
    const IDENTICAL_TO_ENGLISH: &[(&str, &str)] = &[
        ("fr", "app.subagents.role_message"),
        ("de", "app.subagents.role_subagent"),
        ("nl", "app.subagents.role_subagent"),
        ("sv", "app.subagents.role_subagent"),
        ("de", "app.subagents.kind_delegated"),
        ("nl", "app.subagents.kind_delegated"),
        ("sv", "app.subagents.kind_delegated"),
        ("es", "app.subagents.state_error"),
    ];
    assert_localized(
        &[
            "app.subagents.overview_tab",
            "app.subagents.tab",
            "app.subagents.empty",
            "app.subagents.show_details",
            "app.subagents.hide_details",
            "app.subagents.no_transcript",
            "app.subagents.read_only",
            "app.subagents.load_earlier",
            "app.subagents.refresh",
            "app.subagents.loading",
            "app.subagents.empty_live",
            "app.subagents.empty_idle",
            "app.subagents.role_message",
            "app.subagents.role_subagent",
            "app.subagents.invalid_page",
            "app.subagents.kind_delegated",
            "app.subagents.kind_background",
            "app.subagents.kind_command",
            "app.subagents.state_queued",
            "app.subagents.state_starting",
            "app.subagents.state_running",
            "app.subagents.state_waiting",
            "app.subagents.state_completed",
            "app.subagents.state_failed",
            "app.subagents.state_closed",
            "app.subagents.state_stopped",
            "app.subagents.state_error",
            "app.subagents.state_exited",
            "app.subagents.state_unknown",
        ],
        IDENTICAL_TO_ENGLISH,
    );
    // Interpolated keys: distinct values per variable so a dropped variable fails.
    for language in UiLanguage::ALL {
        let locale = language.locale();
        let live = rust_i18n::t!("app.subagents.tab_live", locale = locale, n = 37).to_string();
        assert!(live.contains("37"), "{locale}: {live}");
        let truncated = rust_i18n::t!("app.subagents.truncated", locale = locale, n = 41).to_string();
        assert!(truncated.contains("41"), "{locale}: {truncated}");
        let activity =
            rust_i18n::t!("app.subagents.live_activity_aria", locale = locale, activity = "demo-activity").to_string();
        assert!(activity.contains("demo-activity"), "{locale}: {activity}");
        let code = rust_i18n::t!("app.subagents.state_exited_code", locale = locale, code = 93).to_string();
        assert!(code.contains("93"), "{locale}: {code}");
        for key in ["app.subagents.view", "app.subagents.view_aria"] {
            let value = rust_i18n::t!(key, locale = locale, label = "demo-label").to_string();
            assert!(value.contains("demo-label"), "{locale}/{key}: {value}");
        }
    }
}
