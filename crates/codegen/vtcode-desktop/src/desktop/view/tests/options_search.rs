use super::super::{PaletteAction, PaletteKind};
use super::*;

fn config_setting(path: &str, label: &str) -> vtcode_desktop_protocol::ConfigSetting {
    vtcode_desktop_protocol::ConfigSetting {
        path: path.into(),
        value: json!("value"),
        origin: None,
        label: Some(label.into()),
        type_name: Some("string".into()),
        default_value: None,
        description: Some("CLI setting for options search".into()),
        options: Vec::new(),
        group: Some("Agent".into()),
        group_description: None,
        editable: true,
    }
}

fn seeded_view(
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<DesktopView>, tokio::sync::mpsc::Receiver<BackendCommand>) {
    let (window, view) = open_desktop(cx);
    let (commands, requests) = tokio::sync::mpsc::channel(16);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.workspace = Some(PathBuf::from("/workspace/demo"));
            view.configuration = Some(runtime_options_config());
            view.models = vec![
                vtcode_desktop_protocol::ModelInfo {
                    provider: "google".into(),
                    id: "gemini-3.8-flash".into(),
                    display_name: "Gemini Flash".into(),
                    context_window: Some(1_000_000),
                    current: true,
                    recommended_rank: Some(0),
                    capabilities: None,
                },
                vtcode_desktop_protocol::ModelInfo {
                    provider: "openai".into(),
                    id: "sol-model".into(),
                    display_name: "Sol Model".into(),
                    context_window: None,
                    current: false,
                    recommended_rank: None,
                    capabilities: None,
                },
            ];
            view.config_page.cli_config_settings =
                Some(std::rc::Rc::new(vtcode_desktop_protocol::ConfigSettingsSnapshot {
                    settings: vec![config_setting("agent.default_model", "Default model")],
                    target_versions: Vec::new(),
                    omitted_sensitive: 0,
                    omitted_large: 0,
                    omitted_limit: 0,
                }));
            view.composer_panel
                .composer
                .update(cx, |input, cx| input.set_value("Keep this draft", window, cx));
        });
    })
    .unwrap();
    (window, view, requests)
}

/// Reopen through the palette action so the query starts empty on every pass.
fn open_options(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<DesktopView>) {
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.run_palette_action(PaletteAction::OpenOptionsSearch, window, cx));
        window.render_frame(cx);
        view.update(cx, |view, cx| view.focus_palette_state(window, cx));
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// Session option changes are pending until the service acknowledges them;
/// without this, later rows are correctly withheld by the availability gate.
fn acknowledge(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<DesktopView>, method: &str) {
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.handle_backend_event(
                BackendEvent::Response {
                    method: method.into(),
                    error: None,
                    result: Some(json!(runtime_options_config())),
                },
                cx,
            );
        });
    })
    .unwrap();
    cx.run_until_parked();
}

fn model_action() -> PaletteAction {
    PaletteAction::SelectModel {
        provider: "google".into(),
        model: "gemini-3.8-flash".into(),
    }
}

fn mode_action() -> PaletteAction {
    PaletteAction::SelectSessionOptions(vtcode_desktop_protocol::SessionOptionsSelectParams {
        mode: Some("duck".into()),
        ..Default::default()
    })
}

fn permission_action() -> PaletteAction {
    PaletteAction::SelectSessionOptions(vtcode_desktop_protocol::SessionOptionsSelectParams {
        permission_mode: Some(vtcode_desktop_protocol::PermissionMode::AutoApproveCommands),
        ..Default::default()
    })
}

fn effort_action() -> PaletteAction {
    PaletteAction::SelectSessionOptions(vtcode_desktop_protocol::SessionOptionsSelectParams {
        reasoning_effort: Some("high".into()),
        ..Default::default()
    })
}

fn config_action() -> PaletteAction {
    PaletteAction::EditConfigSetting("agent.default_model".into())
}

#[gpui_kit::test]
fn options_search_collects_session_options_and_cli_settings_in_one_palette(cx: &mut TestAppContext) {
    let (window, view, _requests) = seeded_view(cx);
    open_options(cx, window, &view);

    cx.update_window(window, |_, window, cx| {
        assert_eq!(window.find("command-palette").label(), Some("Search all options"));
        assert!(matches!(view.read(cx).palette_panel.palette_kind, PaletteKind::OptionsSearch));

        let labels = view
            .read(cx)
            .palette_panel
            .palette_groups
            .iter()
            .map(|(label, _)| label.to_string())
            .collect::<Vec<_>>();
        for label in [
            rust_i18n::t!("app.composer.choose_model").to_string(),
            rust_i18n::t!("app.palette.title.modes").to_string(),
            rust_i18n::t!("app.palette.title.permissions").to_string(),
            rust_i18n::t!("app.composer.palette_group_effort").to_string(),
        ] {
            assert!(labels.contains(&label), "missing group {label}: {labels:?}");
        }
        assert!(
            labels.iter().any(|label| label.starts_with("CLI config · ")),
            "CLI settings must join the same corpus: {labels:?}"
        );

        // The palette virtualizes rows, so assert corpus membership on the
        // retained groups; the filtered queries below pin rendered rows.
        let ids = view
            .read(cx)
            .palette_panel
            .palette_groups
            .iter()
            .flat_map(|(_, entries)| entries)
            .map(|entry| palette_action_id(&entry.action))
            .collect::<Vec<_>>();
        for action in [
            model_action(),
            mode_action(),
            permission_action(),
            effort_action(),
            config_action(),
        ] {
            let id = palette_action_id(&action);
            assert!(ids.contains(&id), "missing corpus row {id} for {action:?}");
        }
        assert_eq!(view.read(cx).composer_panel.composer.read(cx).value(), "Keep this draft");
    })
    .unwrap();
}

#[gpui_kit::test]
fn options_search_filters_each_source_without_cross_matches(cx: &mut TestAppContext) {
    let (window, view, _requests) = seeded_view(cx);

    // Each query has an asymmetric oracle: its own row stays and a row from a
    // different source disappears, so a corpus that drops a source is caught.
    for (query, expected, absent) in [
        ("gemini", model_action(), mode_action()),
        ("duck", mode_action(), model_action()),
        ("auto-approve", permission_action(), effort_action()),
        ("high", effort_action(), config_action()),
        ("agent.default_model", config_action(), model_action()),
    ] {
        open_options(cx, window, &view);
        cx.update_window(window, |_, window, cx| {
            window.within("command-palette").input(query, cx);
            window.render_frame(cx);
            let state = view.read(cx).palette_panel.palette.clone().expect("open palette");
            assert_eq!(state.read(cx).matched_count(), 1, "query {query} should isolate one row");
            assert!(window.try_find(palette_action_id(&expected)).is_some(), "query {query} lost its row");
            assert!(window.try_find(palette_action_id(&absent)).is_none(), "query {query} leaked another row");
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn options_search_dispatches_typed_session_options_and_cli_settings(cx: &mut TestAppContext) {
    let (window, view, mut requests) = seeded_view(cx);

    for (action, query) in [
        (model_action(), "gemini"),
        (mode_action(), "duck"),
        (permission_action(), "auto-approve"),
        (effort_action(), "high"),
    ] {
        open_options(cx, window, &view);
        cx.update_window(window, |_, window, cx| {
            window.within("command-palette").input(query, cx);
            window.render_frame(cx);
            let state = view.read(cx).palette_panel.palette.clone().expect("open palette");
            assert_eq!(state.read(cx).matched_count(), 1, "query {query} must isolate its row");
            assert!(window.try_find(palette_action_id(&action)).is_some(), "query {query} must render its own row");
            window.within("command-palette").click(palette_action_id(&action), cx);
        })
        .unwrap();
        // Kit defers `on_confirm`; flush it before reading the emitted request.
        cx.run_until_parked();
        let expected_method = match &action {
            PaletteAction::SelectModel { .. } => vtcode_desktop_protocol::method::CONFIG_SELECT,
            _ => vtcode_desktop_protocol::method::CONFIG_OPTIONS,
        };
        // Acknowledging a model switch also refreshes the catalog in the
        // background, so select by method instead of assuming queue order.
        let mut received = Vec::new();
        while let Ok(command) = requests.try_recv() {
            received.push(command);
        }
        let params = received
            .iter()
            .find_map(|command| match command {
                BackendCommand::Request { method, params } if method == expected_method => Some(params.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {expected_method} for {query}: {received:?}"));
        match action {
            PaletteAction::SelectModel { .. } => {
                assert_eq!(params["provider"], "google");
                assert_eq!(params["model"], "gemini-3.8-flash");
            }
            _ => {
                let decoded: vtcode_desktop_protocol::SessionOptionsSelectParams =
                    serde_json::from_value(params).expect("typed session options");
                assert!(
                    decoded.mode.is_some() || decoded.permission_mode.is_some() || decoded.reasoning_effort.is_some(),
                    "selection must carry the typed field, not a reconstructed label: {decoded:?}"
                );
                match query {
                    "duck" => assert_eq!(decoded.mode.as_deref(), Some("duck")),
                    "auto-approve" => assert_eq!(
                        decoded.permission_mode,
                        Some(vtcode_desktop_protocol::PermissionMode::AutoApproveCommands)
                    ),
                    "high" => assert_eq!(decoded.reasoning_effort.as_deref(), Some("high")),
                    _ => panic!("unexpected query {query}"),
                }
            }
        }
        acknowledge(cx, window, &view, expected_method);
    }

    open_options(cx, window, &view);
    cx.update_window(window, |_, window, cx| {
        window.within("command-palette").input("agent.default_model", cx);
        window.render_frame(cx);
        assert!(window.try_find(palette_action_id(&config_action())).is_some());
        window.within("command-palette").click(palette_action_id(&config_action()), cx);
    })
    .unwrap();
    // Kit defers `on_confirm`; flush it before reading the editor state.
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        assert!(view.read(cx).config_page.config_editor.is_some(), "CLI setting opens its editor");
        assert_eq!(view.read(cx).composer_panel.composer.read(cx).value(), "Keep this draft");
    })
    .unwrap();
}

#[gpui_kit::test]
fn options_search_full_access_row_still_requires_consent(cx: &mut TestAppContext) {
    let (window, view, mut requests) = seeded_view(cx);
    let action = PaletteAction::SelectSessionOptions(vtcode_desktop_protocol::SessionOptionsSelectParams {
        permission_mode: Some(vtcode_desktop_protocol::PermissionMode::FullAccess),
        ..Default::default()
    });
    open_options(cx, window, &view);
    cx.update_window(window, |_, window, cx| {
        window.within("command-palette").input("Full access", cx);
        window.render_frame(cx);
        assert!(window.try_find(palette_action_id(&action)).is_some());
        window.within("command-palette").click(palette_action_id(&action), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(view.read(cx).confirm_dialogs.full_access_confirm.is_some());
        assert!(window.try_find("full-access-confirm-dialog").is_some());
    })
    .unwrap();
    assert!(requests.try_recv().is_err(), "search must not bypass the consent gate");
}

#[gpui_kit::test]
fn options_search_omits_sources_that_cannot_be_edited_and_toggles_closed(cx: &mut TestAppContext) {
    let (window, view, _requests) = seeded_view(cx);
    view.update(cx, |view, _| {
        // No session options: every session row would be refused on selection.
        view.configuration.as_mut().unwrap().session_options = None;
        // No service: CLI settings cannot be written.
        view.backend = None;
    });
    open_options(cx, window, &view);

    cx.update_window(window, |_, window, cx| {
        let groups = &view.read(cx).palette_panel.palette_groups;
        assert!(groups.is_empty(), "no editable source means no dead rows: {groups:?}");
        view.update(cx, |view, cx| view.open_options_search(window, cx));
        window.render_frame(cx);
        assert!(view.read(cx).palette_panel.palette.is_none(), "the same opener toggles the palette closed");
        assert_eq!(view.read(cx).composer_panel.composer.read(cx).value(), "Keep this draft");
    })
    .unwrap();
}

#[gpui_kit::test]
fn options_search_is_reachable_from_the_command_palette(cx: &mut TestAppContext) {
    let (window, view, _requests) = seeded_view(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_command_palette(window, cx));
        window.render_frame(cx);
        view.update(cx, |view, cx| view.focus_palette_state(window, cx));
        window.render_frame(cx);
        window.within("command-palette").input("options", cx);
        window.render_frame(cx);
        assert!(
            window.try_find(palette_action_id(&PaletteAction::OpenOptionsSearch)).is_some(),
            "the command palette advertises the unified search"
        );
        window
            .within("command-palette")
            .click(palette_action_id(&PaletteAction::OpenOptionsSearch), cx);
    })
    .unwrap();
    // Kit defers `on_confirm` to the next turn, so flush before asserting.
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(view.read(cx).palette_panel.palette_kind, PaletteKind::OptionsSearch));
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(view.read(cx).palette_panel.palette.is_none());
        assert_eq!(view.read(cx).composer_panel.composer.read(cx).value(), "Keep this draft");
    })
    .unwrap();
}
