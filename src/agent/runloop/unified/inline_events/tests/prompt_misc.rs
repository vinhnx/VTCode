use super::*;

#[tokio::test]
async fn inline_prompt_suggestion_event_maps_to_inline_action() {
    let (handle, mut renderer) = renderer_with_handle();
    let (ctrl_c_state, _ctrl_c_notify) = ctrl_c_handles();
    let interrupts = InlineInterruptCoordinator::new(ctrl_c_state.as_ref());
    let mut ctrl_c_notice_displayed = false;
    let mut model_picker_state: Option<ModelPickerState> = None;
    let mut palette_state: Option<ActivePalette> = None;
    let mut config = runtime_config();
    let mut vt_cfg = None;
    let mut provider_client: Box<dyn uni::LLMProvider> = Box::new(DummyProvider);
    let session_bootstrap = SessionBootstrap::default();
    let mut header_context = vtcode_ui::tui::app::InlineHeaderContext::default();
    let mut history = Vec::<uni::Message>::new();
    let mut session_stats = SessionStats::default();
    let mut context_manager = ContextManager::default_for_test();
    let mut context = InlineEventContext::new(
        &mut renderer,
        &handle,
        interrupts,
        &mut ctrl_c_notice_displayed,
        &mut header_context,
        &mut model_picker_state,
        &mut palette_state,
        &mut config,
        &mut vt_cfg,
        &mut provider_client,
        &ctrl_c_state,
        &session_bootstrap,
        false,
        &mut history,
        &mut session_stats,
        &mut context_manager,
        "test-session",
        "test-thread",
        None,
        None,
    );
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    let action = context
        .process_event(InlineEvent::RequestInlinePromptSuggestion("Review the current".to_string()), &mut queue)
        .await
        .expect("process inline prompt suggestion request");

    assert!(matches!(
        action,
        InlineLoopAction::RequestInlinePromptSuggestion(ref draft)
            if draft == "Review the current"
    ));
}

#[tokio::test]
async fn toggle_tool_display_mode_syncs_live_config_slot() {
    use vtcode_core::config::ToolDisplayMode;

    async fn toggle_once(initial: ToolDisplayMode) -> (bool, Option<ToolDisplayMode>) {
        let (handle, mut renderer) = renderer_with_handle();
        renderer.set_tool_display_mode(initial);
        let (ctrl_c_state, _ctrl_c_notify) = ctrl_c_handles();
        let interrupts = InlineInterruptCoordinator::new(ctrl_c_state.as_ref());
        let mut ctrl_c_notice_displayed = false;
        let mut model_picker_state: Option<ModelPickerState> = None;
        let mut palette_state: Option<ActivePalette> = None;
        let mut config = runtime_config();
        let mut vt_cfg = Some({
            let mut cfg = VTCodeConfig::default();
            cfg.ui.tool_display_mode = initial;
            cfg
        });
        let mut provider_client: Box<dyn uni::LLMProvider> = Box::new(DummyProvider);
        let session_bootstrap = SessionBootstrap::default();
        let mut header_context = vtcode_ui::tui::app::InlineHeaderContext::default();
        let mut history = Vec::<uni::Message>::new();
        let mut session_stats = SessionStats::default();
        let mut context_manager = ContextManager::default_for_test();
        let mut context = InlineEventContext::new(
            &mut renderer,
            &handle,
            interrupts,
            &mut ctrl_c_notice_displayed,
            &mut header_context,
            &mut model_picker_state,
            &mut palette_state,
            &mut config,
            &mut vt_cfg,
            &mut provider_client,
            &ctrl_c_state,
            &session_bootstrap,
            false,
            &mut history,
            &mut session_stats,
            &mut context_manager,
            "test-session",
            "test-thread",
            None,
            None,
        );
        let mut queued_inputs = VecDeque::new();
        let mut prefer_latest_once = false;
        let mut queue_paused = false;
        let mut queue =
            InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

        context
            .process_event(InlineEvent::ToggleToolDisplayMode, &mut queue)
            .await
            .expect("toggle tool display mode");
        drop(context);

        (renderer.is_compact_display(), vt_cfg.as_ref().map(|cfg| cfg.ui.tool_display_mode))
    }

    let (renderer_compact, slot_mode) = toggle_once(ToolDisplayMode::Expanded).await;
    assert!(renderer_compact, "renderer toggles expanded -> compact");
    assert_eq!(
        slot_mode,
        Some(ToolDisplayMode::Compact),
        "live config slot follows the toggle so execution derives the same mode"
    );

    let (renderer_compact, slot_mode) = toggle_once(ToolDisplayMode::Compact).await;
    assert!(!renderer_compact, "renderer toggles compact -> expanded");
    assert_eq!(slot_mode, Some(ToolDisplayMode::Expanded));
}
