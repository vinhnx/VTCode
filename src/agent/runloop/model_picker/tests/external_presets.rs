use super::*;

#[test]
fn external_preset_selection_carries_no_native_model_or_key() {
    let detail = selection_from_external_preset(ExternalAcpPresetId::Antigravity);

    assert_eq!(detail.provider_key, "antigravity");
    assert_eq!(detail.provider_label, "Antigravity");
    assert_eq!(detail.provider_enum, None);
    assert!(detail.model_id.is_empty());
    assert!(!detail.known_model);
    assert!(!detail.reasoning_supported);
    assert!(!detail.requires_api_key);
}

#[test]
fn external_preset_selections_respect_the_provider_whitelist() {
    let only_antigravity = external_preset_selections(&["antigravity".to_string()]);
    assert_eq!(only_antigravity.len(), 1);
    assert_eq!(only_antigravity[0].provider_key, "antigravity");

    let all = external_preset_selections(&[]);
    assert_eq!(all.len(), ExternalAcpPresetId::ALL.len());
    assert!(selection::external_preset_availability(ExternalAcpPresetId::Antigravity).is_ok());
    assert!(selection::external_preset_availability(ExternalAcpPresetId::CopilotCli).is_ok());
    assert!(selection::external_preset_availability(ExternalAcpPresetId::CodexAcp).is_ok());
}

#[test]
fn external_preset_picks_return_preset_progress() {
    let (handle, _session) = session_with_channels();
    let mut renderer = AnsiRenderer::with_inline_ui(handle, Default::default());
    let mut picker = base_picker_state("openai", "gpt-5.6-sol");

    let codex =
        picker.process_model_selection(&mut renderer, selection_from_external_preset(ExternalAcpPresetId::CodexAcp));
    assert!(matches!(codex, Ok(ModelPickerProgress::ExternalPreset(ExternalAcpPresetId::CodexAcp))));

    let antigravity =
        picker.process_model_selection(&mut renderer, selection_from_external_preset(ExternalAcpPresetId::Antigravity));
    assert!(matches!(antigravity, Ok(ModelPickerProgress::ExternalPreset(ExternalAcpPresetId::Antigravity))));
}

#[tokio::test]
async fn persist_external_preset_writes_provider_to_workspace_config() {
    let workspace = tempdir().expect("workspace");
    let mut picker = base_picker_state("openai", "gpt-5.6-sol");
    picker.settings.workspace = Some(workspace.path().to_path_buf());

    picker
        .persist_external_preset(ExternalAcpPresetId::Antigravity)
        .await
        .expect("preset selection persists");

    let loaded = vtcode_config::ConfigManager::load_from_workspace(workspace.path()).expect("load workspace config");
    assert_eq!(loaded.config().agent.provider, "antigravity");
}

#[test]
fn step_one_inline_lists_external_presets_after_native_models() {
    let (command_tx, mut command_rx) = mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(command_tx);
    let mut renderer = AnsiRenderer::with_inline_ui(handle, Default::default());
    let dynamic_models = DynamicModelRegistry::default();
    let external_presets = external_preset_selections(&[]);
    let provider_order = picker_provider_order();

    render_step_one_inline(
        &mut renderer,
        StepOneLists {
            options: MODEL_OPTIONS.as_slice(),
            dynamic_models: &dynamic_models,
            custom_providers: &[],
            external_presets: &external_presets,
            provider_order,
        },
        ReasoningEffortLevel::Medium,
        None,
        "openai",
        "gpt-5.6-sol",
    )
    .expect("step one renders");

    let mut items = None;
    let mut seen = Vec::new();
    while let Ok(command) = command_rx.try_recv() {
        seen.push(match &command {
            vtcode_ui::tui::app::InlineCommand::ShowTransient { request } => match &**request {
                vtcode_ui::tui::app::TransientRequest::List(_) => "transient-list",
                _ => "transient-other",
            },
            vtcode_ui::tui::app::InlineCommand::CloseTransient => "clear-transient",
            _ => "other",
        });
        if let vtcode_ui::tui::app::InlineCommand::ShowTransient { request } = command
            && let vtcode_ui::tui::app::TransientRequest::List(list) = *request
        {
            items = Some(list.items);
        }
    }
    let items = items.unwrap_or_else(|| panic!("step one shows a transient list; commands seen: {seen:?}"));
    let external: Vec<&vtcode_ui::tui::app::InlineListItem> = items
        .iter()
        .filter(|item| matches!(item.selection, Some(InlineListSelection::ExternalProvider(_))))
        .collect();
    assert_eq!(external.len(), ExternalAcpPresetId::ALL.len());
    assert!(external[0].title.contains("Antigravity (external agent)"), "{}", external[0].title);
    let detail_of = |item: &vtcode_ui::tui::app::InlineListItem| {
        item.subtitle
            .as_deref()
            .or(item.value.as_deref())
            .unwrap_or_default()
            .to_string()
    };
    assert!(detail_of(external[0]).contains("next session"), "{}", detail_of(external[0]));
    assert!(detail_of(external[2]).contains("next session"), "{}", detail_of(external[2]));
    assert!(!detail_of(external[2]).contains("Not available yet"), "{}", detail_of(external[2]));

    let last_native = items
        .iter()
        .rposition(|item| matches!(item.selection, Some(InlineListSelection::Model(_))))
        .expect("native model rows");
    let first_external = items
        .iter()
        .position(|item| matches!(item.selection, Some(InlineListSelection::ExternalProvider(_))))
        .expect("external rows");
    let refresh = items
        .iter()
        .position(|item| matches!(item.selection, Some(InlineListSelection::RefreshDynamicModels)))
        .expect("refresh row");
    assert!(
        last_native < first_external && first_external < refresh,
        "external rows sit between native models and refresh"
    );
}
