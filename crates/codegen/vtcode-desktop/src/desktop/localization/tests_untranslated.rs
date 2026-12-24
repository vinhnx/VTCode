//! Resolution pins for English-literal copy: keys that stay English in
//! every locale until full translations ship. Translated keys belong in
//! the per-namespace `assert_ne!` lists instead; move these there (and
//! delete this file) once translators cover them.

use super::UiLanguage;

#[test]
fn discard_copy_resolves_in_every_language() {
    // English literals by design until full translations ship: every locale
    // carries the English text, so this pins resolution (no assert_ne).
    for language in UiLanguage::ALL {
        let locale = language.locale();
        for key in [
            "app.settings.discard_title",
            "app.settings.discard_detail",
            "app.configuration.discard_title",
            "app.navigation.discard",
        ] {
            let text = rust_i18n::t!(key, locale = locale).to_string();
            assert!(!text.is_empty(), "{locale}/{key}");
            assert_ne!(text, key, "{locale}/{key} echoed the key instead of resolving");
        }
        let detail = rust_i18n::t!("app.configuration.discard_detail", locale = locale, path = "demo.path").to_string();
        assert!(detail.contains("demo.path"), "{locale} dropped the path");
    }
    assert_eq!(rust_i18n::t!("app.navigation.discard", locale = "en").to_string(), "Discard");
}

#[test]
fn computer_use_copy_resolves_in_every_language() {
    // English literals by design until full translations ship: this pins
    // resolution (no assert_ne).
    for language in UiLanguage::ALL {
        let locale = language.locale();
        for key in [
            "app.settings.tab.computer_use",
            "app.settings.computer_use.group",
            "app.settings.computer_use.enable",
            "app.settings.computer_use.enable_description",
            "app.settings.computer_use.decisions",
            "app.settings.computer_use.decisions_description",
            "app.settings.computer_use.target",
            "app.settings.computer_use.image",
            "app.settings.computer_use.limits",
            "app.settings.computer_use.not_configured",
            "app.settings.computer_use.configure",
            "app.settings.computer_use.status_on",
            "app.settings.computer_use.status_off",
            "app.settings.computer_use.guide_title",
            "app.settings.computer_use.guide_setup",
            "app.settings.computer_use.guide_run",
            "app.settings.computer_use.guide_safety",
            "app.settings.computer_use.guide_models",
            "app.settings.computer_use.unavailable",
        ] {
            let text = rust_i18n::t!(key, locale = locale).to_string();
            assert!(!text.is_empty(), "{locale}/{key}");
            assert_ne!(text, key, "{locale}/{key} echoed the key instead of resolving");
        }
    }
    assert_eq!(rust_i18n::t!("app.settings.tab.computer_use", locale = "en").to_string(), "Computer use");
    for language in UiLanguage::ALL {
        let locale = language.locale();
        let text = rust_i18n::t!("app.settings.computer_use.status_aria", locale = locale, state = "On").to_string();
        assert!(!text.is_empty(), "{locale}/status_aria");
        assert!(text.contains("On"), "{locale}/status_aria keeps its interpolation: {text}");
    }
}

#[test]
fn computer_use_guide_models_names_every_supported_provider() {
    // The guide note is static locale prose; native route admission is the
    // source of truth. Pin them together so adding a route fails here until
    // the guide names its provider.
    let routes = vtcode_computer_use::gate::NATIVE_ROUTES;
    assert!(!routes.is_empty(), "a supported-list note needs at least one route");
    let text = rust_i18n::t!("app.settings.computer_use.guide_models", locale = "en").to_string();
    let lowered = text.to_lowercase();
    for (provider, _protocol) in routes {
        let provider = provider.to_string().to_lowercase();
        assert!(lowered.contains(&provider), "guide note must name provider {provider}: {text}");
    }
}

#[test]
fn login_items_copy_resolves_in_every_language() {
    // English literals by design until full translations ship: this pins
    // resolution (no assert_ne).
    for language in UiLanguage::ALL {
        let locale = language.locale();
        for key in [
            "app.settings.login_items.title",
            "app.settings.login_items.description",
            "app.settings.login_items.approval_title",
            "app.settings.login_items.approval_hint",
            "app.settings.login_items.open_settings",
        ] {
            let text = rust_i18n::t!(key, locale = locale).to_string();
            assert!(!text.is_empty(), "{locale}/{key}");
            assert_ne!(text, key, "{locale}/{key} echoed the key instead of resolving");
        }
        let failure =
            rust_i18n::t!("app.settings.login_items.unavailable", locale = locale, error = "EACCES").to_string();
        assert!(failure.contains("EACCES"), "{locale} dropped the error");
    }
    assert_eq!(rust_i18n::t!("app.settings.login_items.title", locale = "en").to_string(), "Launch at login");
}

#[test]
fn update_install_copy_resolves_in_every_language() {
    // English literals by design until full translations ship: every locale
    // carries the English text, so this pins resolution (no assert_ne).
    for language in UiLanguage::ALL {
        let locale = language.locale();
        for key in [
            "app.settings.about.install_update",
            "app.settings.about.checking",
            "app.settings.about.verifying",
            "app.settings.about.extracting",
            "app.settings.about.replacing",
            "app.settings.about.install_disconnected",
            "app.settings.about.install_cli_fallback",
        ] {
            let text = rust_i18n::t!(key, locale = locale).to_string();
            assert!(!text.is_empty(), "{locale}/{key}");
            assert_ne!(text, key, "{locale}/{key} echoed the key instead of resolving");
        }
        let progress = rust_i18n::t!(
            "app.settings.about.download_progress",
            locale = locale,
            downloaded = "1.0 MB",
            total = "2.0 MB"
        )
        .to_string();
        assert!(progress.contains("1.0 MB") && progress.contains("2.0 MB"), "{locale} dropped byte counts");
        let unknown =
            rust_i18n::t!("app.settings.about.download_progress_unknown_total", locale = locale, downloaded = "1.0 MB")
                .to_string();
        assert!(unknown.contains("1.0 MB"), "{locale} dropped the byte count");
        let installed = rust_i18n::t!("app.settings.about.installed", locale = locale).to_string();
        assert!(!installed.is_empty(), "{locale}/installed");
        let gated = rust_i18n::t!(
            "app.settings.about.installed_gatekeeper",
            locale = locale,
            done = "Update installed (0.181.8)"
        )
        .to_string();
        assert!(gated.contains("Open Anyway"), "{locale} dropped the approval step");
        let failed = rust_i18n::t!("app.settings.about.install_failed", locale = locale, message = "boom").to_string();
        assert!(failed.contains("boom"), "{locale} dropped the failure message");
        let fallback = rust_i18n::t!("app.settings.about.install_cli_fallback", locale = locale).to_string();
        assert!(fallback.contains("vtcode update"), "{locale} dropped the CLI fallback");
    }
    assert_eq!(rust_i18n::t!("app.settings.about.install_update", locale = "en").to_string(), "Install update");
}

#[test]
fn command_preview_copy_resolves_in_every_language() {
    // English literals by design until full translations ship.
    for language in UiLanguage::ALL {
        let locale = language.locale();
        for key in ["app.transcript.show_full_command", "app.transcript.hide_full_command"] {
            let text = rust_i18n::t!(key, locale = locale).to_string();
            assert!(!text.is_empty(), "{locale}/{key}");
            assert_ne!(text, key, "{locale}/{key} echoed the key instead of resolving");
        }
    }
    assert_eq!(rust_i18n::t!("app.transcript.show_full_command", locale = "en").to_string(), "Show full command");
    assert_eq!(rust_i18n::t!("app.transcript.hide_full_command", locale = "en").to_string(), "Hide full command");
}

#[test]
fn connections_builtin_terminal_copy_resolves_in_every_language() {
    // English literals by design until full translations ship: this pins
    // resolution (no assert_ne).
    for language in UiLanguage::ALL {
        let locale = language.locale();
        for key in [
            "app.settings.connections.terminal_builtin",
            "app.settings.connections.terminal_builtin_run",
        ] {
            let text = rust_i18n::t!(key, locale = locale).to_string();
            assert!(!text.is_empty(), "{locale}/{key}");
            assert_ne!(text, key, "{locale}/{key} echoed the key instead of resolving");
        }
    }
    assert_eq!(
        rust_i18n::t!("app.settings.connections.terminal_builtin", locale = "en").to_string(),
        "Built-in terminal"
    );
    assert_eq!(rust_i18n::t!("app.settings.connections.terminal_builtin_run", locale = "en").to_string(), "Run");
}

#[test]
fn chat_width_copy_resolves_in_every_language() {
    // English literals by design until full translations ship: this pins
    // resolution (no assert_ne).
    for language in UiLanguage::ALL {
        let locale = language.locale();
        for key in [
            "app.settings.appearance.chat_width",
            "app.settings.appearance.chat_width_description",
            "app.settings.appearance.chat_width_comfortable",
            "app.settings.appearance.chat_width_wide",
            "app.settings.appearance.chat_width_full",
        ] {
            let text = rust_i18n::t!(key, locale = locale).to_string();
            assert!(!text.is_empty(), "{locale}/{key}");
            assert_ne!(text, key, "{locale}/{key} echoed the key instead of resolving");
        }
    }
    assert_eq!(rust_i18n::t!("app.settings.appearance.chat_width", locale = "en").to_string(), "Chat width");
}

#[test]
fn queue_button_copy_resolves_in_every_language() {
    // English literals by design until full translations ship: this pins
    // resolution (no assert_ne).
    for language in UiLanguage::ALL {
        let locale = language.locale();
        for key in ["app.composer.queue", "app.composer.queue_tooltip"] {
            let text = rust_i18n::t!(key, locale = locale).to_string();
            assert!(!text.is_empty(), "{locale}/{key}");
            assert_ne!(text, key, "{locale}/{key} echoed the key instead of resolving");
        }
    }
    assert_eq!(rust_i18n::t!("app.composer.queue", locale = "en").to_string(), "Queue message");
    assert_eq!(rust_i18n::t!("app.composer.queue_tooltip", locale = "en").to_string(), "Queue message (Tab)");
}

#[test]
fn welcome_context_labels_resolve_in_every_language() {
    // English literals by design until full translations ship: this pins
    // resolution (no assert_ne).
    for language in UiLanguage::ALL {
        let locale = language.locale();
        for key in ["app.composer.context_workspace", "app.composer.context_cli"] {
            let text = rust_i18n::t!(key, locale = locale).to_string();
            assert!(!text.is_empty(), "{locale}/{key}");
            assert_ne!(text, key, "{locale}/{key} echoed the key instead of resolving");
        }
    }
    assert_eq!(rust_i18n::t!("app.composer.context_workspace", locale = "en").to_string(), "Workspace");
    assert_eq!(rust_i18n::t!("app.composer.context_cli", locale = "en").to_string(), "VT Code CLI");
}

#[test]
fn onboarding_copy_resolves_in_every_language() {
    // English literals by design until full translations ship: this pins
    // resolution (no assert_ne).
    for language in UiLanguage::ALL {
        let locale = language.locale();
        for key in [
            "app.welcome.onboarding_title",
            "app.welcome.onboarding_permissions_label",
            "app.welcome.onboarding_permissions_detail",
            "app.welcome.onboarding_agent_label",
            "app.welcome.onboarding_agent_detail",
            "app.welcome.onboarding_trust_note",
            "app.welcome.onboarding_ready",
            "app.welcome.onboarding_progress",
            "app.welcome.onboarding_save_failed",
            "app.welcome.onboarding_auth_command",
        ] {
            let text = rust_i18n::t!(key, locale = locale).to_string();
            assert!(!text.is_empty(), "{locale}/{key}");
            assert_ne!(text, key, "{locale}/{key} echoed the key instead of resolving");
        }
        let ready = rust_i18n::t!(
            "app.welcome.onboarding_auth_ready",
            locale = locale,
            provider = "openai",
            model = "gpt-6.2-astra"
        )
        .to_string();
        assert!(ready.contains("openai"), "{locale} dropped the provider");
        assert!(ready.contains("gpt-6.2-astra"), "{locale} dropped the model");
    }
    assert_eq!(rust_i18n::t!("app.welcome.onboarding_title", locale = "en").to_string(), "Set up this workspace");
}

#[test]
fn workspace_trust_copy_resolves_in_every_language() {
    // English literals by design until full translations ship: this pins
    // resolution (no assert_ne) and keeps interpolation intact.
    for language in UiLanguage::ALL {
        let locale = language.locale();
        for key in [
            "app.trust.banner_text",
            "app.trust.banner_manage",
            "app.trust.banner_learn_more",
            "app.trust.banner_dismiss",
            "app.trust.chip_label",
            "app.trust.chip_tooltip",
            "app.trust.wizard_title",
            "app.trust.wizard_description",
            "app.trust.wizard_settings_prefix",
            "app.trust.wizard_settings_link",
            "app.trust.wizard_or",
            "app.trust.wizard_learn_more",
            "app.trust.trusted_card_title",
            "app.trust.trusted_card_description",
            "app.trust.trusted_bullet_1",
            "app.trust.trusted_bullet_2",
            "app.trust.trusted_bullet_3",
            "app.trust.restricted_card_title",
            "app.trust.restricted_card_description",
            "app.trust.restricted_bullet_1",
            "app.trust.restricted_bullet_2",
            "app.trust.restricted_bullet_3",
            "app.trust.current_label",
            "app.trust.trust_button",
            "app.trust.stay_restricted",
            "app.trust.trusted_section_title",
            "app.trust.trusted_section_detail",
            "app.trust.table_host",
            "app.trust.table_path",
            "app.trust.table_actions",
            "app.trust.host_local",
            "app.trust.revoke",
            "app.trust.empty_entries",
            "app.trust.confirm_title",
            "app.trust.confirm_body",
            "app.trust.confirm_risk",
            "app.trust.confirm_cancel",
            "app.trust.confirm_action",
            "app.trust.notice_granted",
        ] {
            let text = rust_i18n::t!(key, locale = locale).to_string();
            assert!(!text.is_empty(), "{locale}/{key}");
            assert_ne!(text, key, "{locale}/{key} echoed the key instead of resolving");
        }
        let revoke = rust_i18n::t!("app.trust.revoke_aria", locale = locale, path = "/tmp/ws").to_string();
        assert!(revoke.contains("/tmp/ws"), "{locale} dropped the trust path");
        let failure = rust_i18n::t!("app.trust.notice_failed", locale = locale, error = "EIO").to_string();
        assert!(failure.contains("EIO"), "{locale} dropped the error");
    }
    assert_eq!(rust_i18n::t!("app.trust.wizard_title", locale = "en").to_string(), "You are in Restricted Mode");
}

#[test]
fn side_pane_copy_resolves_in_every_language() {
    // English literals by design until full translations ship: this pins
    // resolution (no assert_ne).
    for language in UiLanguage::ALL {
        let locale = language.locale();
        for key in [
            "app.side_pane.environment",
            "app.side_pane.workspace",
            "app.side_pane.no_workspace",
            "app.side_pane.branch",
            "app.side_pane.model",
            "app.side_pane.sandbox",
            "app.side_pane.trust",
            "app.side_pane.trust_restricted",
            "app.side_pane.trust_trusted",
            "app.side_pane.trust_full_auto",
            "app.side_pane.usage",
            "app.side_pane.context",
            "app.side_pane.input_tokens",
            "app.side_pane.cached_tokens",
            "app.side_pane.output_tokens",
            "app.side_pane.changes_not_loaded",
            "app.side_pane.review_changes",
            "app.side_pane.review_waiting",
            "app.side_pane.review_waiting_hint",
            "app.side_pane.review_options",
            "app.side_pane.empty_activity_description",
            "app.side_pane.running_section",
            "app.side_pane.finished_section",
            "app.side_pane.stop_commands",
            "app.side_pane.stop_commands_hint",
            "app.side_pane.open_full_output",
            "app.side_pane.no_output",
            "app.side_pane.state_waiting",
            "app.side_pane.state_queued",
            "app.side_pane.kind_agent",
            "app.side_pane.kind_background_agent",
            "app.side_pane.kind_command",
            "app.side_pane.kind_background_command",
            "app.side_pane.back_to_activity",
            "app.side_pane.filter_files",
            "app.side_pane.no_matching_files",
            "app.side_pane.preview_capped",
            "app.side_pane.back_to_files",
            "app.side_pane.open_file",
            "app.side_pane.open_in_editor",
            "app.side_pane.reveal_in_finder",
            "app.side_pane.copy_path",
            "app.side_pane.mention_file",
            "app.side_pane.rename_file",
            "app.side_pane.delete_file",
            "app.side_pane.file_actions",
            "app.side_pane.rename_action",
            "app.side_pane.rename_cancel",
            "app.side_pane.delete_detail",
            "app.side_pane.delete_action",
            "app.side_pane.show_request",
            "app.side_pane.review_stale",
            "app.side_pane.source_edits",
            "app.side_pane.source_tree",
            "app.side_pane.edits_without_preview",
            "app.side_pane.edits_note_conversation",
            "app.side_pane.edits_note_turn",
            "app.side_pane.edits_note_call",
            "app.side_pane.edits_partial",
            "app.side_pane.terminal_description",
            "app.side_pane.terminal_hint",
            "app.side_pane.terminal_idle",
            "app.side_pane.terminal_ended",
            "app.side_pane.terminal_start",
            "app.side_pane.terminal_type_command",
            "app.side_pane.terminal_add_selection",
            "app.side_pane.terminal_add_selection_description",
            "app.side_pane.terminal_busy",
            "app.side_pane.terminal_not_typeable",
            "app.side_pane.terminal_no_selection",
            "app.files.name_blank",
            "app.files.name_invalid",
        ] {
            let text = rust_i18n::t!(key, locale = locale).to_string();
            assert!(!text.is_empty(), "{locale}/{key}");
            assert_ne!(text, key, "{locale}/{key} echoed the key instead of resolving");
        }
        let running = rust_i18n::t!("app.side_pane.running_count", locale = locale, count = 4).to_string();
        assert!(running.contains('4'), "{locale} dropped the count");
        let capped = rust_i18n::t!("app.side_pane.finished_capped", locale = locale, count = 8, total = 9).to_string();
        assert!(["8", "9"].iter().all(|part| capped.contains(part)), "{locale} dropped a total: {capped}");
        for (key, text) in [
            ("name_taken", rust_i18n::t!("app.files.name_taken", locale = locale, name = "a.rs")),
            ("rename_title", rust_i18n::t!("app.side_pane.rename_title", locale = locale, name = "a.rs")),
            ("delete_title", rust_i18n::t!("app.side_pane.delete_title", locale = locale, name = "a.rs")),
        ] {
            assert!(text.contains("a.rs"), "{locale} {key} dropped the name: {text}");
        }
        let files = rust_i18n::t!("app.side_pane.files_capped", locale = locale, count = 5000, depth = 12).to_string();
        assert!(["5000", "12"].iter().all(|part| files.contains(part)), "{locale} dropped a limit: {files}");
        let more = rust_i18n::t!("app.side_pane.more_tasks", locale = locale, count = 7).to_string();
        assert!(more.contains('7'), "{locale} dropped the count");
        let totals =
            rust_i18n::t!("app.side_pane.changes_totals", locale = locale, count = 3, additions = 12, deletions = 5)
                .to_string();
        assert!(["3", "12", "5"].iter().all(|part| totals.contains(part)), "{locale} dropped a total: {totals}");
    }
}

#[test]
fn browser_pane_copy_resolves_in_every_language() {
    // English literals by design until full translations ship.
    for language in UiLanguage::ALL {
        let locale = language.locale();
        for key in [
            "app.web_pane.tab",
            "app.web_pane.address",
            "app.web_pane.address_placeholder",
            "app.web_pane.back",
            "app.web_pane.forward",
            "app.web_pane.reload",
            "app.web_pane.stop",
            "app.web_pane.menu",
            "app.web_pane.copy_link",
            "app.web_pane.open_externally",
            "app.web_pane.save_screenshot",
            "app.web_pane.width",
            "app.web_pane.width_fit",
            "app.web_pane.width_tablet",
            "app.web_pane.width_phone",
            "app.web_pane.keep_cookies",
            "app.web_pane.cookies_until_quit",
            "app.web_pane.cookies_per_session",
            "app.web_pane.cookies_shared",
            "app.web_pane.links_in_app",
            "app.web_pane.clear",
            "app.web_pane.clear_title",
            "app.web_pane.clear_detail",
            "app.web_pane.clear_action",
            "app.web_pane.cancel",
            "app.web_pane.retry",
            "app.web_pane.loading",
            "app.web_pane.empty_title",
            "app.web_pane.empty_description",
            "app.web_pane.setup_failed",
            "app.web_pane.address_invalid",
            "app.web_pane.address_scheme",
            "app.web_pane.address_credentials",
            "app.web_pane.address_private",
            "app.web_pane.refused_local",
            "app.web_pane.refused_download",
            "app.web_pane.refused_upload",
            "app.web_pane.failed_offline",
            "app.web_pane.failed_unreachable",
            "app.web_pane.failed_timeout",
            "app.web_pane.failed_certificate",
            "app.web_pane.failed_other",
            "app.web_pane.crashed",
            "app.web_pane.screenshot_failed",
            "app.web_pane.minimize",
            "app.web_pane.expand",
            "app.web_pane.close_page",
            "app.web_pane.position",
            "app.web_pane.top_right",
            "app.web_pane.top_left",
            "app.web_pane.bottom_right",
            "app.web_pane.bottom_left",
            "app.web_pane.small_view",
            "app.web_pane.agent_has_page",
            "app.web_pane.stop_agent",
        ] {
            let text = rust_i18n::t!(key, locale = locale).to_string();
            assert!(!text.is_empty() && text != key, "{locale}/{key}");
        }
    }
}
