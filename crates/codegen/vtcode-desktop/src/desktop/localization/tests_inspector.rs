use super::UiLanguage;

#[test]
fn inspector_copy_is_localized_for_every_language() {
    // Only the partial-history/diff notices that survived the inspector
    // panel removal remain; their keys live in app.inspector.yml.
    for language in UiLanguage::ALL {
        let locale = language.locale();
        for key in [
            "app.inspector.copy_loaded",
            "app.inspector.copy_loaded_notice",
            "app.inspector.truncation_notice",
            "app.inspector.view_captured_output",
            "app.inspector.partial_activity_history",
            "app.inspector.partial_diff",
            "app.inspector.partial_review_history",
        ] {
            let value = rust_i18n::t!(key, locale = locale).to_string();
            assert!(!value.is_empty(), "{locale}/{key}");
            if language != UiLanguage::English {
                assert_ne!(value, rust_i18n::t!(key, locale = "en").to_string(), "{locale}/{key}");
            }
        }
        let view_output =
            rust_i18n::t!("app.inspector.view_output_for", locale = locale, title = "demo-title").to_string();
        assert!(view_output.contains("demo-title"), "{locale}: {view_output}");
    }
}
