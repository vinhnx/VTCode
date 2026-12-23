use super::*;

#[test]
fn model_catalog_preserves_cli_recommended_model_order() {
    let recommended = ModelId::fallback_models();
    let models = default_catalog("custom-provider", "custom-model");

    for (rank, model) in recommended.iter().enumerate() {
        let expected_provider = model.provider().as_ref().to_string();
        let expected_id = model.as_str();
        let actual = models
            .iter()
            .find(|entry| entry.provider == expected_provider && entry.id == expected_id)
            .expect("recommended model is available in catalog");
        assert_eq!(actual.recommended_rank, Some(u8::try_from(rank).expect("small recommendation rank")));
    }
    assert!(models.iter().any(|model| model.recommended_rank.is_none()));
    let gemini = models
        .iter()
        .find(|model| model.provider == "gemini" && model.id == "gemini-3.8-flash")
        .expect("Gemini model is available in the catalog");
    let capabilities = gemini.capabilities.as_ref().expect("CLI catalog capabilities are projected");
    assert!(capabilities.reasoning && capabilities.vision && capabilities.tool_call);
    assert!(capabilities.structured_output);
    assert!(capabilities.input_modalities.iter().any(|modality| modality == "audio"));
}
#[test]
fn model_catalog_orders_generations_newest_first_within_each_provider() {
    // The CLI picker lists one Copilot row; the others need a live sign-in.
    let mut expected_models = ModelId::all_models();
    expected_models.retain(|model| model.provider().as_ref() != "copilot" || *model == ModelId::CopilotAuto);
    expected_models.sort_by_key(|model| model.generation_sort_key());
    let mut expected: Vec<(String, String)> = expected_models
        .into_iter()
        .map(|model| (model.provider().as_ref().to_string(), model.as_str().to_string()))
        .collect();
    expected.extend(
        vtcode_commons::provider::ExternalAcpPresetId::ALL
            .into_iter()
            .map(|preset| (preset.as_str().to_string(), preset.as_str().to_string())),
    );

    let actual: Vec<(String, String)> = default_catalog("", "")
        .into_iter()
        .map(|model| (model.provider, model.id))
        .collect();

    assert_eq!(actual, expected, "catalog mirrors the newest-first model order");
}

#[test]
fn model_catalog_lists_external_presets_with_availability() {
    let catalog = default_catalog("antigravity", "");

    let antigravity = catalog
        .iter()
        .find(|model| model.provider == "antigravity" && model.id == "antigravity")
        .expect("antigravity preset row");
    assert!(antigravity.display_name.contains("external agent"), "{}", antigravity.display_name);
    assert!(antigravity.current, "the active preset is current");
    assert_eq!(antigravity.capabilities, None);
    assert_eq!(antigravity.context_window, None);

    let codex_acp = catalog
        .iter()
        .find(|model| model.provider == "codex-acp" && model.id == "codex-acp")
        .expect("codex-acp preset row");
    assert!(
        codex_acp.display_name.contains("external agent"),
        "supported presets carry the external-agent label: {}",
        codex_acp.display_name
    );
    assert!(!codex_acp.display_name.contains("not available yet"), "{}", codex_acp.display_name);
    assert!(!codex_acp.current);
}

#[test]
fn supported_and_native_providers_have_no_deferred_refusal() {
    // No preset is deferred today; the guard reactivates if one is gated.
    assert_eq!(deferred_external_preset_error("codex-acp"), None);
    assert_eq!(deferred_external_preset_error("antigravity"), None);
    assert_eq!(deferred_external_preset_error("copilot-cli"), None);
    assert_eq!(deferred_external_preset_error("openai"), None);
}

#[test]
fn failed_interaction_delivery_keeps_response_retryable() {
    let interaction = InteractionRequest {
        session_id: "session-a".into(),
        turn_id: "turn-9".into(),
        interaction_id: "interaction-x".into(),
        kind: InteractionKind::Question,
        wizard: false,
        title: "Confirm action".into(),
        details: Vec::new(),
        choices: Vec::new(),
        steps: Vec::new(),
        selected_choice_id: None,
        selected_choice_ids: Vec::new(),
        plan_markdown: None,
    };
    let response = protocol::InteractionResponse {
        session_id: interaction.session_id.clone(),
        turn_id: interaction.turn_id.clone(),
        interaction_id: interaction.interaction_id.clone(),
        choice_id: None,
        choice_ids: Vec::new(),
        choice_id_groups: Vec::new(),
        text: None,
        answer_texts: Vec::new(),
        cancelled: true,
        hotkey: None,
    };
    let view = HostInteraction {
        kind: vtcode_ui::tui::app::HostInteractionKind::Question,
        wizard: false,
        title: interaction.title.clone(),
        details: Vec::new(),
        steps: Vec::new(),
        selected_choice_ids: Vec::new(),
        plan_markdown: None,
    };
    let mut state = ServerState::default();
    state.interaction_registry.insert(&interaction).expect("register interaction");
    state.pending_interactions.insert(
        interaction.interaction_id.clone(),
        PendingInteraction {
            session_id: interaction.session_id.clone(),
            turn_id: interaction.turn_id.clone(),
            view,
        },
    );

    let (closed_input, closed_receiver) = mpsc::unbounded_channel();
    drop(closed_receiver);
    let error = dispatch_interaction_response(&mut state, &response, &[], &[], &closed_input)
        .expect_err("closed runtime rejects delivery");
    assert!(error.to_string().contains("runtime has stopped"));
    assert!(state.pending_interactions.contains_key(&interaction.interaction_id));
    assert_eq!(state.interaction_registry.validate(&response), Ok(()));

    let (live_input, mut live_receiver) = mpsc::unbounded_channel();
    dispatch_interaction_response(&mut state, &response, &[], &[], &live_input).expect("retry reaches runtime");
    assert!(matches!(live_receiver.try_recv(), Ok(InlineEvent::Transient(_))));
    assert!(!state.pending_interactions.contains_key(&interaction.interaction_id));
    assert!(state.interaction_registry.validate(&response).is_err());
    assert!(dispatch_interaction_response(&mut state, &response, &[], &[], &live_input).is_err());
    assert!(live_receiver.try_recv().is_err(), "a consumed response must not be delivered twice");
}

fn pending_plan_approval() -> (InteractionRequest, HostInteraction) {
    let interaction = InteractionRequest {
        session_id: "session-a".into(),
        turn_id: "turn-9".into(),
        interaction_id: "interaction-plan".into(),
        kind: InteractionKind::PlanApproval,
        wizard: false,
        title: "Ready to code?".into(),
        details: Vec::new(),
        choices: Vec::new(),
        steps: Vec::new(),
        selected_choice_id: None,
        selected_choice_ids: Vec::new(),
        plan_markdown: Some("# Plan\n\nDo the thing.".into()),
    };
    let view = HostInteraction {
        kind: vtcode_ui::tui::app::HostInteractionKind::PlanApproval,
        wizard: false,
        title: interaction.title.clone(),
        details: Vec::new(),
        steps: Vec::new(),
        selected_choice_ids: Vec::new(),
        plan_markdown: interaction.plan_markdown.clone(),
    };
    (interaction, view)
}

fn hotkey_response(interaction: &InteractionRequest) -> protocol::InteractionResponse {
    protocol::InteractionResponse {
        session_id: interaction.session_id.clone(),
        turn_id: interaction.turn_id.clone(),
        interaction_id: interaction.interaction_id.clone(),
        choice_id: None,
        choice_ids: Vec::new(),
        choice_id_groups: Vec::new(),
        text: None,
        answer_texts: Vec::new(),
        cancelled: false,
        hotkey: Some(protocol::InteractionHotkey::LaunchEditor),
    }
}

#[test]
fn interaction_hotkey_launch_editor_reaches_runtime_for_plan_approval() {
    use vtcode_ui::tui::app::{TransientEvent, TransientSubmission};

    let (interaction, view) = pending_plan_approval();
    let mut state = ServerState::default();
    state.interaction_registry.insert(&interaction).expect("register interaction");
    state.pending_interactions.insert(
        interaction.interaction_id.clone(),
        PendingInteraction {
            session_id: interaction.session_id.clone(),
            turn_id: interaction.turn_id.clone(),
            view,
        },
    );

    let response = hotkey_response(&interaction);
    let (live_input, mut live_receiver) = mpsc::unbounded_channel();
    dispatch_interaction_response(&mut state, &response, &[], &[], &live_input).expect("hotkey reaches runtime");
    assert!(matches!(
        live_receiver.try_recv(),
        Ok(InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Hotkey(_))))
    ));
    assert!(!state.pending_interactions.contains_key(&interaction.interaction_id));
}

#[test]
fn interaction_hotkey_outside_plan_approval_is_rejected_and_stays_pending() {
    let (mut interaction, _) = pending_plan_approval();
    interaction.interaction_id = "interaction-question".into();
    interaction.kind = InteractionKind::Question;
    interaction.plan_markdown = None;
    let view = HostInteraction {
        kind: vtcode_ui::tui::app::HostInteractionKind::Question,
        wizard: false,
        title: interaction.title.clone(),
        details: Vec::new(),
        steps: Vec::new(),
        selected_choice_ids: Vec::new(),
        plan_markdown: None,
    };
    let mut state = ServerState::default();
    state.interaction_registry.insert(&interaction).expect("register interaction");
    state.pending_interactions.insert(
        interaction.interaction_id.clone(),
        PendingInteraction {
            session_id: interaction.session_id.clone(),
            turn_id: interaction.turn_id.clone(),
            view,
        },
    );

    let response = hotkey_response(&interaction);
    let (live_input, mut live_receiver) = mpsc::unbounded_channel();
    let error = dispatch_interaction_response(&mut state, &response, &[], &[], &live_input)
        .expect_err("non-plan hotkey is rejected");
    assert!(error.to_string().contains("hotkey is invalid"));
    assert!(state.pending_interactions.contains_key(&interaction.interaction_id));
    assert!(live_receiver.try_recv().is_err(), "rejected hotkey must not reach the runtime");
}

#[cfg(unix)]
#[test]
fn restored_review_uses_latest_canonical_items_without_lifecycle_replay() {
    use vtcode_core::exec::events::*;
    let dir = tempfile::tempdir().unwrap();
    let workspace = vtcode_commons::canonicalize(dir.path()).unwrap();
    assert_eq!(restored_inspector_history(&workspace, "legacy").unwrap(), RestoredInspectorHistory::default());
    let log = vtcode_memory::open(&workspace, "review", vtcode_memory::DEFAULT_MAX_EVENTS).unwrap();
    log.append(&ThreadEvent::ThreadStarted(ThreadStartedEvent { thread_id: "review".into() }))
        .unwrap();
    log.append(&ThreadEvent::ItemStarted(ItemStartedEvent { item: review_item("first", "old patch") }))
        .unwrap();
    log.append(&ThreadEvent::ItemCompleted(ItemCompletedEvent { item: review_item("other", "other patch") }))
        .unwrap();
    log.append(&ThreadEvent::ItemCompleted(ItemCompletedEvent { item: review_item("first", "latest patch") }))
        .unwrap();
    log.flush().unwrap();
    let RestoredInspectorHistory {
        items,
        incomplete,
        timeline_events,
        timeline_incomplete,
        ..
    } = restored_inspector_history(&workspace, "review").unwrap();
    assert!(!incomplete);
    assert!(!timeline_incomplete);
    assert_eq!(timeline_events.len(), 4);
    assert!(matches!(timeline_events[0].event(), ThreadEvent::ThreadStarted(_)));
    assert!(matches!(timeline_events[1].event(), ThreadEvent::ItemStarted(event) if event.item.id == "first"));
    assert!(matches!(timeline_events[2].event(), ThreadEvent::ItemCompleted(event) if event.item.id == "other"));
    assert!(matches!(timeline_events[3].event(), ThreadEvent::ItemCompleted(event) if event.item.id == "first"));
    assert_eq!(
        items,
        vec![
            review_item("other", "other patch"),
            review_item("first", "latest patch")
        ]
    );
    // An oversized newest patch must not expose an older patch as current.
    log.append(&ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: review_item("huge", &"x".repeat(210 * 1024)),
    }))
    .unwrap();
    log.flush().unwrap();
    let RestoredInspectorHistory { items, incomplete, .. } = restored_inspector_history(&workspace, "review").unwrap();
    assert!(items.is_empty());
    assert!(incomplete);
}
#[cfg(unix)]
#[test]
fn restored_activity_is_latest_ordered_and_cannot_displace_saved_patches() {
    use vtcode_core::exec::events::*;
    let dir = tempfile::tempdir().unwrap();
    let workspace = vtcode_commons::canonicalize(dir.path()).unwrap();
    let log = vtcode_memory::open(&workspace, "activity", vtcode_memory::DEFAULT_MAX_EVENTS).unwrap();
    let command = |id: &str, output: &str, status| ThreadItem {
        id: id.into(),
        context: None,
        details: ThreadItemDetails::CommandExecution(Box::new(CommandExecutionItem {
            command: "cargo check --locked".into(),
            arguments: None,
            aggregated_output: output.into(),
            exit_code: None,
            status,
        })),
    };
    log.append(&ThreadEvent::ItemStarted(ItemStartedEvent {
        item: command("checked", "starting", CommandExecutionStatus::InProgress),
    }))
    .unwrap();
    log.append(&ThreadEvent::ItemCompleted(ItemCompletedEvent { item: review_item("edit", "saved patch") }))
        .unwrap();
    let completed = command("checked", "check passed", CommandExecutionStatus::Completed);
    log.append(&ThreadEvent::ItemCompleted(ItemCompletedEvent { item: completed.clone() }))
        .unwrap();
    let interrupted = command("unfinished", "partial output", CommandExecutionStatus::InProgress);
    log.append(&ThreadEvent::ItemUpdated(ItemUpdatedEvent { item: interrupted.clone() }))
        .unwrap();
    log.flush().unwrap();
    let restored = restored_inspector_history(&workspace, "activity").unwrap();
    assert_eq!(restored.items, vec![review_item("edit", "saved patch")]);
    assert_eq!(restored.activity_items, vec![completed, interrupted]);
    assert!(!restored.activity_incomplete);
    // Oversized activity stops only its own suffix; review remains intact.
    log.append(&ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: command("huge", &"x".repeat(65 * 1024), CommandExecutionStatus::Completed),
    }))
    .unwrap();
    log.flush().unwrap();
    let restored = restored_inspector_history(&workspace, "activity").unwrap();
    assert_eq!(restored.items, vec![review_item("edit", "saved patch")]);
    assert!(!restored.incomplete);
    assert!(restored.activity_items.is_empty());
    assert!(restored.activity_incomplete);
    // The count cap retains a contiguous newest suffix in persisted order.
    for index in 0..81 {
        log.append(&ThreadEvent::ItemCompleted(ItemCompletedEvent {
            item: command(&format!("command-{index}"), "ok", CommandExecutionStatus::Completed),
        }))
        .unwrap();
    }
    log.flush().unwrap();
    let restored = restored_inspector_history(&workspace, "activity").unwrap();
    assert_eq!(restored.activity_items.len(), 80);
    assert_eq!(restored.activity_items[0].id, "command-1");
    assert_eq!(restored.activity_items[79].id, "command-80");
    assert!(restored.activity_incomplete);
    assert_eq!(restored.items.len(), 1);
}
