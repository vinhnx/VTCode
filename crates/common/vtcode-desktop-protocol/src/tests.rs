use super::*;
use std::error::Error;
use std::io;

mod live_events;
mod session_attention;
mod setup_completed;
mod subagents;

#[test]
fn queue_edit_params_and_result_round_trip() {
    let params = TurnQueueEditParams {
        session_id: "session".into(),
        entry_id: "qe-1".into(),
        text: "revised prompt".into(),
    };
    let value = serde_json::to_value(&params).unwrap();
    assert_eq!(value["entryId"], serde_json::json!("qe-1"));
    assert_eq!(serde_json::from_value::<TurnQueueEditParams>(value).unwrap(), params);

    let result = TurnQueueEditResult {
        session_id: "session".into(),
        edited: true,
        queue_depth: 2,
    };
    let value = serde_json::to_value(&result).unwrap();
    assert_eq!(value["edited"], serde_json::json!(true));
    assert_eq!(serde_json::from_value::<TurnQueueEditResult>(value).unwrap(), result);
}

#[test]
fn steer_params_and_result_round_trip() {
    let params = TurnSteerParams {
        session_id: "session".into(),
        text: "ship it".into(),
        entry_id: Some("qe-1".into()),
    };
    let value = serde_json::to_value(&params).unwrap();
    assert_eq!(value["entryId"], serde_json::json!("qe-1"));
    assert_eq!(serde_json::from_value::<TurnSteerParams>(value).unwrap(), params);

    let result = TurnSteerResult {
        session_id: "session".into(),
        steered: true,
        queue_depth: 2,
        pending: true,
        receipt_id: "receipt-1".into(),
    };
    let value = serde_json::to_value(&result).unwrap();
    assert_eq!(value["steered"], serde_json::json!(true));
    assert_eq!(value["pending"], serde_json::json!(true));
    assert_eq!(value["receiptId"], serde_json::json!("receipt-1"));
    assert_eq!(serde_json::from_value::<TurnSteerResult>(value).unwrap(), result);

    let notification = TurnSteerResultNotification {
        session_id: "session".into(),
        turn_id: "turn-1".into(),
        receipt_id: "receipt-1".into(),
        entry_id: "qe-1".into(),
        accepted: true,
        reason: None,
        intent_id: "intent-1".into(),
        queue_depth: 1,
    };
    let value = serde_json::to_value(&notification).unwrap();
    assert_eq!(value["receiptId"], serde_json::json!("receipt-1"));
    assert_eq!(serde_json::from_value::<TurnSteerResultNotification>(value).unwrap(), notification);
}

#[test]
fn legacy_session_load_defaults_review_history() {
    let loaded: SessionLoadResult = serde_json::from_value(serde_json::json!({
        "session": {"sessionId": "legacy", "title": "Legacy", "workspace": "/workspace", "completed": true, "resumable": true},
        "messages": [{"role": "user", "text": "Continue"}]
    })).unwrap();
    assert!(loaded.review_items.is_empty());
    assert!(!loaded.review_history_incomplete);
    assert!(loaded.activity_items.is_empty());
    assert!(loaded.activity_output_cursors.is_empty());
    assert!(!loaded.activity_history_incomplete);
    assert!(loaded.timeline_events.is_empty());
    assert!(!loaded.timeline_incomplete);
    assert_eq!(loaded.history_start_index, 0);
    assert!(!loaded.history_has_earlier);
    assert_eq!(loaded.messages[0].archive_index, None);
    assert_eq!(loaded.messages[0].text, "Continue");
    assert_eq!(loaded.session.size_bytes, 0);
    assert_eq!(loaded.session.updated_at, None);
    let round_trip: SessionLoadResult = serde_json::from_value(serde_json::to_value(&loaded).unwrap()).unwrap();
    assert_eq!(round_trip, loaded);
}

#[test]
fn legacy_turn_cancel_defaults_to_cooperative_queue_preserving_stop() {
    let legacy: TurnCancelParams =
        serde_json::from_value(serde_json::json!({ "sessionId": "session", "turnId": "turn-1" })).unwrap();
    assert!(!legacy.clear_queue);
    assert!(!legacy.force);
    let forced = TurnCancelParams {
        session_id: "session".into(),
        turn_id: "turn-1".into(),
        clear_queue: true,
        force: true,
    };
    let decoded: TurnCancelParams = serde_json::from_value(serde_json::to_value(&forced).unwrap()).unwrap();
    assert_eq!(decoded, forced);
}

#[test]
fn session_history_page_round_trips_archive_cursor_and_request_identity() {
    let params = SessionHistoryParams {
        session_id: "saved-session".into(),
        request_id: "page-2".into(),
        before_index: 160,
        limit: 80,
    };
    let page = SessionHistoryPage {
        session_id: params.session_id.clone(),
        request_id: params.request_id.clone(),
        start_index: 80,
        messages: vec![SessionHistoryMessage {
            event_item_id: None,
            phase: None,
            hidden: false,
            archive_index: Some(80),
            role: "assistant".into(),
            text: "Earlier reply".into(),
        }],
        has_earlier: true,
    };
    let decoded_params: SessionHistoryParams = serde_json::from_value(serde_json::to_value(&params).unwrap()).unwrap();
    let decoded_page: SessionHistoryPage = serde_json::from_value(serde_json::to_value(&page).unwrap()).unwrap();
    assert_eq!(decoded_params, params);
    assert_eq!(decoded_page, page);
    let legacy: SessionHistoryMessage = serde_json::from_value(serde_json::json!({
        "archiveIndex": 1, "role": "user", "text": "hello"
    }))
    .unwrap();
    assert!(!legacy.hidden);
}

#[test]
fn session_output_page_round_trips_bounded_cursor_and_request_identity() {
    let params = SessionOutputReadParams {
        session_id: "saved-session".into(),
        request_id: "output-page-2".into(),
        item_id: "tool-output-1".into(),
        offset: 32_768,
    };
    let page = SessionOutputPage {
        session_id: params.session_id.clone(),
        request_id: params.request_id.clone(),
        item_id: params.item_id.clone(),
        offset: params.offset,
        next_offset: params.offset + 3,
        total_bytes: params.offset + 8,
        text: "界".into(),
        has_more: true,
    };
    let loaded = SessionLoadResult {
        timeline_events: Vec::new(),
        timeline_incomplete: false,
        session: SessionSummary {
            session_id: params.session_id.clone(),
            title: None,
            workspace: "/workspace".into(),
            completed: true,
            resumable: true,
            size_bytes: 0,
            updated_at: None,
            needs_attention: None,
        },
        messages: Vec::new(),
        history_start_index: 0,
        history_has_earlier: false,
        review_items: Vec::new(),
        review_history_incomplete: false,
        activity_items: Vec::new(),
        activity_output_cursors: vec![SessionOutputCursor {
            item_id: params.item_id.clone(),
            next_offset: params.offset,
            total_bytes: page.total_bytes,
        }],
        activity_history_incomplete: true,
    };

    assert_eq!(
        serde_json::from_value::<SessionOutputReadParams>(serde_json::to_value(&params).unwrap()).unwrap(),
        params
    );
    assert_eq!(serde_json::from_value::<SessionOutputPage>(serde_json::to_value(&page).unwrap()).unwrap(), page);
    assert_eq!(serde_json::from_value::<SessionLoadResult>(serde_json::to_value(&loaded).unwrap()).unwrap(), loaded);
}

#[test]
fn mcp_app_read_round_trips_params_and_bounded_result() {
    let params = McpAppReadParams {
        uri: "ui://demo/app.html".into(),
        request_id: "app-1".into(),
    };
    let round_trip: McpAppReadParams = serde_json::from_value(serde_json::to_value(&params).unwrap()).unwrap();
    assert_eq!(round_trip, params);

    let result = McpAppReadResult {
        uri: params.uri.clone(),
        request_id: params.request_id.clone(),
        mime_type: Some("text/html;profile=mcp-app".into()),
        body: "<!doctype html>".into(),
        total_bytes: 15,
        truncated: false,
    };
    let value = serde_json::to_value(&result).unwrap();
    assert_eq!(value["requestId"], serde_json::json!("app-1"));
    assert_eq!(value["mimeType"], serde_json::json!("text/html;profile=mcp-app"));
    assert_eq!(value["totalBytes"], serde_json::json!(15));
    let round_trip: McpAppReadResult = serde_json::from_value(value).unwrap();
    assert_eq!(round_trip, result);
}

#[test]
fn negotiation_selects_server_version_and_rejects_major_mismatch() {
    let range = ProtocolRange {
        minimum: ProtocolVersion { major: 1, minor: 0 },
        maximum: PROTOCOL_VERSION,
    };
    assert_eq!(range.negotiate(PROTOCOL_VERSION), Ok(PROTOCOL_VERSION));
    let tracked_only: WorkspaceReviewParams =
        serde_json::from_value(serde_json::json!({"requestId":"old-client"})).unwrap();
    assert!(!tracked_only.include_untracked);
    let with_untracked: WorkspaceReviewParams =
        serde_json::from_value(serde_json::json!({"requestId":"new-client","includeUntracked":true})).unwrap();
    assert!(with_untracked.include_untracked);
    assert!(matches!(
        ProtocolRange {
            minimum: ProtocolVersion { major: 2, minor: 0 },
            maximum: ProtocolVersion { major: 2, minor: 1 }
        }
        .negotiate(PROTOCOL_VERSION),
        Err(ProtocolError::IncompatibleVersion { .. })
    ));
}

#[test]
fn cli_settings_requests_keep_target_versions_and_typed_values() {
    let request = ConfigSettingsWriteParams {
        target: ConfigTarget::Workspace,
        path: "agent.max_conversation_turns".into(),
        value: serde_json::json!(24),
        expected_layer_version: Some("version-a".into()),
    };
    let serialized = serde_json::to_value(&request).expect("serialize request");
    assert_eq!(serialized["target"], "workspace");
    assert_eq!(serialized["expectedLayerVersion"], "version-a");
    assert_eq!(serialized["value"], 24);
    assert_eq!(
        serde_json::from_value::<ConfigSettingsWriteParams>(serialized).expect("deserialize request"),
        request
    );
    assert!(
        serde_json::from_value::<ConfigSettingsWriteParams>(serde_json::json!({
            "target": "workspace",
            "path": "agent.enabled",
            "value": true,
            "unexpected": "field"
        }))
        .is_err()
    );
}

#[test]
fn legacy_cli_settings_rows_default_to_editable_without_metadata() {
    let setting: ConfigSetting = serde_json::from_value(serde_json::json!({
        "path": "agent.default_model",
        "value": "model-a",
        "origin": "workspace"
    }))
    .expect("legacy settings row");
    assert!(setting.editable);
    assert!(setting.description.is_none());
    assert!(setting.options.is_empty());
}

#[test]
fn interaction_responses_are_session_turn_scoped_and_single_use() {
    let mut registry = InteractionRegistry::default();
    let interaction = InteractionRequest {
        session_id: "session-a".to_string(),
        turn_id: "turn-9".to_string(),
        interaction_id: "interaction-x".to_string(),
        kind: InteractionKind::Approval,
        wizard: false,
        title: "Approve tool".to_string(),
        details: vec![],
        choices: vec![InteractionChoice {
            id: "runtime-choice-allow".to_string(),
            label: "Allow once".to_string(),
            description: None,
            recommended: true,
        }],
        steps: Vec::new(),
        selected_choice_id: None,
        selected_choice_ids: Vec::new(),
        plan_markdown: None,
    };
    registry.insert(&interaction).expect("register request");
    let stale = InteractionResponse {
        session_id: "session-a".to_string(),
        turn_id: "turn-8".to_string(),
        interaction_id: "interaction-x".to_string(),
        choice_id: Some("runtime-choice-allow".to_string()),
        choice_ids: Vec::new(),
        choice_id_groups: Vec::new(),
        text: None,
        answer_texts: Vec::new(),
        cancelled: false,
        hotkey: None,
    };
    assert_eq!(registry.validate(&stale), Err(ProtocolError::StaleInteraction));
    assert_eq!(registry.resolve(&stale), Err(ProtocolError::StaleInteraction));
    let valid = InteractionResponse { turn_id: "turn-9".to_string(), ..stale };
    assert_eq!(registry.validate(&valid), Ok(()));
    assert_eq!(registry.validate(&valid), Ok(()));
    assert_eq!(registry.resolve(&valid), Ok(()));
    assert_eq!(registry.validate(&valid), Err(ProtocolError::UnknownInteraction));
    assert_eq!(registry.resolve(&valid), Err(ProtocolError::UnknownInteraction));
}

#[test]
fn interaction_plan_markdown_round_trips_and_defaults_to_none_for_legacy_payloads() {
    let with_plan: InteractionRequest = serde_json::from_value(serde_json::json!({
        "sessionId": "session-a",
        "turnId": "turn-9",
        "interactionId": "interaction-x",
        "kind": "plan_approval",
        "title": "Ready to code?",
        "details": ["Summary: do the thing"],
        "choices": [],
        "selectedChoiceId": null,
        "planMarkdown": "# Plan\n\nDo the thing."
    }))
    .expect("plan payload");
    assert_eq!(with_plan.plan_markdown.as_deref(), Some("# Plan\n\nDo the thing."));
    let round_trip: InteractionRequest = serde_json::from_value(serde_json::to_value(&with_plan).unwrap()).unwrap();
    assert_eq!(round_trip, with_plan);

    let legacy: InteractionRequest = serde_json::from_value(serde_json::json!({
        "sessionId": "session-a",
        "turnId": "turn-9",
        "interactionId": "interaction-x",
        "kind": "plan_approval",
        "title": "Ready to code?",
        "details": ["Summary: do the thing"],
        "choices": [],
        "selectedChoiceId": null
    }))
    .expect("legacy payload");
    assert_eq!(legacy.plan_markdown, None);
}

#[tokio::test]
async fn bounded_line_reader_accepts_crlf_and_final_unterminated_frame() -> Result<(), Box<dyn Error>> {
    let input = b"{\"jsonrpc\":\"2.0\"}\r\n{}";
    let mut reader = tokio::io::BufReader::new(&input[..]);
    assert_eq!(read_frame(&mut reader).await?, Some(br#"{"jsonrpc":"2.0"}"#.to_vec()));
    assert_eq!(read_frame(&mut reader).await?, Some(b"{}".to_vec()));
    assert_eq!(read_frame(&mut reader).await?, None);
    Ok(())
}

#[tokio::test]
async fn bounded_line_reader_rejects_oversized_input() {
    let input = vec![b'x'; MAX_FRAME_BYTES + 1];
    let mut reader = tokio::io::BufReader::new(&input[..]);
    let error = read_frame(&mut reader).await.expect_err("oversized frame");
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("exceeds"));
}

#[test]
fn protocol_methods_and_wire_structs_use_camel_case() -> Result<(), Box<dyn Error>> {
    let params = InteractionResponse {
        session_id: "s".to_string(),
        turn_id: "t".to_string(),
        interaction_id: "i".to_string(),
        choice_id: Some("choice-opaque".to_string()),
        choice_ids: Vec::new(),
        choice_id_groups: Vec::new(),
        text: None,
        answer_texts: Vec::new(),
        cancelled: false,
        hotkey: None,
    };
    let theme = ThemePreferenceSelectParams { theme: "ciapre-blue".into() };
    let theme_json = serde_json::to_value(theme)?;
    assert_eq!(theme_json, serde_json::json!({ "theme": "ciapre-blue" }));
    assert!(
        serde_json::from_value::<ThemePreferenceSelectParams>(
            serde_json::json!({ "theme": "ciapre-blue", "path": "/tmp/unsafe" })
        )
        .is_err()
    );
    let value = serde_json::to_value(params)?;
    assert_eq!(value["sessionId"], "s");
    assert_eq!(value["interactionId"], "i");
    assert_eq!(value["choiceId"], "choice-opaque");
    assert_eq!(method::SESSION_CREATE, "session/create");

    let webmcp_pair: WebmcpPairParams = serde_json::from_value(serde_json::json!({
        "origin": "https://vtcode.vinhnx.chatgpt.site"
    }))?;
    assert_eq!(webmcp_pair.origin, "https://vtcode.vinhnx.chatgpt.site");
    assert!(!webmcp_pair.replace);
    let webmcp_result = serde_json::to_value(WebmcpPairResult {
        endpoint: "ws://127.0.0.1:4000/webmcp".into(),
        origin: "https://vtcode.vinhnx.chatgpt.site".into(),
        pairing_code: "ephemeral-code".into(),
        expires_in_secs: 60,
    })?;
    assert_eq!(webmcp_result["pairingCode"], "ephemeral-code");
    assert_eq!(webmcp_result["expiresInSecs"], 60);
    assert_eq!(method::WEBMCP_PAIR, "webmcp/pair");
    Ok(())
}

#[test]
fn optional_protocol_extensions_are_camel_cased() -> Result<(), Box<dyn Error>> {
    // A 1.0-era snapshot without the additive fields still deserializes.
    let snapshot: ConfigurationSnapshot = serde_json::from_value(serde_json::json!({
        "provider": "ollama",
        "model": "gpt-oss:20b",
        "authenticated": true,
        "credentialSetupCommand": "vtcode login ollama",
    }))?;
    assert_eq!(snapshot.sandbox, None);
    assert_eq!(snapshot.context_window, None);
    assert_eq!(snapshot.shared_ui, None);
    assert_eq!(snapshot.secret_store, None);
    assert_eq!(snapshot.bundled_skills_consent, None);

    // Shared UI preferences without the style projection (older services)
    // fall back to the balanced default.
    let legacy_prefs: SharedUiPreferences = serde_json::from_value(serde_json::json!({
        "theme": "ciapre",
    }))?;
    assert_eq!(legacy_prefs.communication_style, "balanced");
    let current_prefs: SharedUiPreferences = serde_json::from_value(serde_json::json!({
        "theme": "ciapre",
        "communicationStyle": "verbose",
    }))?;
    assert_eq!(current_prefs.communication_style, "verbose");

    let legacy_options: SessionOptionsSnapshot = serde_json::from_value(serde_json::json!({
        "permissionMode": "ask",
        "mode": "build",
        "reasoningEffort": "medium",
        "supportedEfforts": ["low", "medium", "high"],
        "speed": null
    }))?;
    assert!(!legacy_options.fast_mode_supported);
    assert!(!legacy_options.fast_mode_enabled);
    assert_eq!(legacy_options.fast_mode_label, None);
    assert!(legacy_options.available_modes.is_empty());

    let value = serde_json::to_value(ConfigurationSnapshot {
        provider: "ollama".to_string(),
        model: "gpt-oss:20b".to_string(),
        authenticated: true,
        credential_setup_command: "vtcode login ollama".to_string(),
        sandbox: Some("Ask before protected actions".to_string()),
        context_window: Some(131_072),
        shared_ui: None,
        session_options: None,
        secret_store: None,
        bundled_skills_consent: Some(BundledSkillsConsent::Unasked),
        workspace_trust: WorkspaceTrustSnapshot::default(),
        setup_completed: false,
    })?;
    assert_eq!(value["sandbox"], "Ask before protected actions");
    assert_eq!(value["contextWindow"], 131_072);
    assert_eq!(value["bundledSkillsConsent"], "unasked");

    let submit: TurnSubmitParams = serde_json::from_value(serde_json::json!({
        "sessionId": "s",
        "prompt": "hi",
    }))?;
    assert!(submit.attachments.is_empty(), "attachments default for 1.0 clients");
    assert!(!submit.batchable, "batchable defaults for pre-queue clients");

    let value = serde_json::to_value(TurnSubmitParams {
        session_id: "s".to_string(),
        prompt: "hi".to_string(),
        attachments: vec![TurnAttachment {
            path: "src/a.rs".to_string(),
            text: "fn a() {}".to_string(),
        }],
        batchable: true,
    })?;
    assert_eq!(value["attachments"][0]["path"], "src/a.rs");
    assert_eq!(value["batchable"], true);

    let model = serde_json::to_value(ModelInfo {
        provider: "openai".to_string(),
        id: "gpt-6-sol".to_string(),
        display_name: "GPT-6 Sol".to_string(),
        context_window: Some(400_000),
        current: true,
        recommended_rank: Some(2),
        capabilities: Some(ModelCapabilities {
            reasoning: true,
            vision: true,
            tool_call: true,
            structured_output: false,
            is_pro: false,
            input_modalities: vec!["text".into(), "image".into()],
        }),
    })?;
    assert_eq!(model["displayName"], "GPT-6 Sol");
    assert_eq!(model["contextWindow"], 400_000);
    assert_eq!(model["current"], true);
    assert_eq!(model["recommendedRank"], 2);
    assert_eq!(model["capabilities"]["reasoning"], true);
    assert_eq!(model["capabilities"]["inputModalities"], serde_json::json!(["text", "image"]));
    let legacy_model: ModelInfo = serde_json::from_value(serde_json::json!({
        "provider": "openai",
        "id": "gpt-6-sol",
        "displayName": "GPT-6 Sol",
        "current": true
    }))?;
    assert_eq!(legacy_model.capabilities, None);
    assert_eq!(legacy_model.recommended_rank, None);
    assert_eq!(method::CONFIG_MODELS, "config/models");
    assert_eq!(method::CONFIG_SELECT, "config/select");
    Ok(())
}

fn item_update(id: &str, text: &str) -> VersionedThreadEvent {
    use vtcode_exec_events::{AgentMessageItem, ItemUpdatedEvent, ThreadItem, ThreadItemDetails};
    VersionedThreadEvent::new(vtcode_exec_events::ThreadEvent::ItemUpdated(ItemUpdatedEvent {
        item: ThreadItem {
            context: None,
            id: id.to_string(),
            details: ThreadItemDetails::AgentMessage(AgentMessageItem { text: text.to_string() }),
        },
    }))
}

fn plan_delta(item_id: &str, delta: &str) -> VersionedThreadEvent {
    use vtcode_exec_events::PlanDeltaEvent;
    VersionedThreadEvent::new(vtcode_exec_events::ThreadEvent::PlanDelta(Box::new(PlanDeltaEvent {
        thread_id: "thread".to_string(),
        turn_id: "turn".to_string(),
        item_id: item_id.to_string(),
        delta: delta.to_string(),
        recovery: None,
    })))
}

fn turn_completed() -> VersionedThreadEvent {
    use vtcode_exec_events::{TurnCompletedEvent, Usage};
    VersionedThreadEvent::new(vtcode_exec_events::ThreadEvent::TurnCompleted(TurnCompletedEvent {
        final_response_item_id: None,
        completed_at: None,
        usage: Usage {
            input_tokens: 0,
            cached_input_tokens: 0,
            cache_creation_tokens: 0,
            output_tokens: 0,
        },
        in_progress_exec_sessions: Vec::new(),
    }))
}

fn thread_started(id: &str) -> VersionedThreadEvent {
    use vtcode_exec_events::ThreadStartedEvent;
    VersionedThreadEvent::new(vtcode_exec_events::ThreadEvent::ThreadStarted(ThreadStartedEvent {
        thread_id: id.to_string(),
    }))
}

#[test]
fn secret_store_types_round_trip_with_camel_case_and_redacted_debug() {
    let params = SecretStoreParams {
        provider: "meta".into(),
        api_key: "sentinel-key".into(),
    };
    let wire = serde_json::to_value(&params).unwrap();
    assert_eq!(wire["provider"], "meta");
    assert_eq!(wire["apiKey"], "sentinel-key");
    let decoded: SecretStoreParams = serde_json::from_value(wire).unwrap();
    assert_eq!(decoded, params);
    let rendered = format!("{params:?}");
    assert!(rendered.contains("meta"), "provider stays visible: {rendered}");
    assert!(!rendered.contains("sentinel-key"), "key must not leak through Debug: {rendered}");

    let snapshot: ConfigurationSnapshot = serde_json::from_value(serde_json::json!({
        "provider": "meta",
        "model": "muse-spark-1.3",
        "authenticated": false,
        "credentialSetupCommand": "vtcode secret add meta",
        "secretStore": {"provider": "meta", "envVar": "META_API_KEY"},
    }))
    .unwrap();
    assert_eq!(
        snapshot.secret_store,
        Some(SecretStoreInfo {
            provider: "meta".into(),
            env_var: "META_API_KEY".into()
        })
    );
    let result = SecretStoreResult {
        configuration: snapshot.clone(),
        session_reset: true,
    };
    let decoded: SecretStoreResult = serde_json::from_value(serde_json::to_value(&result).unwrap()).unwrap();
    assert_eq!(decoded, result);
    assert_eq!(method::CONFIG_SECRET_STORE, "config/secret/store");
}

#[test]
fn storage_dtos_round_trip_with_camel_case_keys() {
    let summary = StorageSummary {
        state_dir: "/state".into(),
        workspace: "/workspace".into(),
        sessions_bytes: 10,
        sessions_count: 2,
        worktrees_bytes: 20,
        worktrees_count: 1,
        memory_bytes: 30,
        other_bytes: 40,
        total_bytes: 100,
    };
    let value = serde_json::to_value(&summary).unwrap();
    assert_eq!(value.get("sessionsBytes").and_then(|v| v.as_u64()), Some(10));
    assert_eq!(value.get("totalBytes").and_then(|v| v.as_u64()), Some(100));
    let decoded: StorageSummary = serde_json::from_value(value).unwrap();
    assert_eq!(decoded, summary);

    let entry = WorktreeEntry {
        name: "loop-1".into(),
        head: Some("abc123".into()),
        is_dirty: true,
    };
    let decoded: WorktreeEntry = serde_json::from_value(serde_json::to_value(&entry).unwrap()).unwrap();
    assert_eq!(decoded, entry);

    assert_eq!(method::STORAGE_SUMMARY, "storage/summary");
    assert_eq!(method::SESSION_DELETE, "session/delete");
    assert_eq!(method::WORKTREE_LIST, "worktree/list");
    assert_eq!(method::WORKTREE_REMOVE, "worktree/remove");
    // The release-notes acknowledgement rides beside the cached status read.
    assert_eq!(method::UPDATE_STATUS, "update/status");
    assert_eq!(method::UPDATE_ACKNOWLEDGE, "update/acknowledge");
    // In-app update flow: a live check, an install that streams progress, and
    // the progress notification itself (protocol 1.34).
    assert_eq!(method::UPDATE_CHECK, "update/check");
    assert_eq!(method::UPDATE_INSTALL, "update/install");
    assert_eq!(method::UPDATE_INSTALL_PROGRESS, "update/installProgress");
}

#[tokio::test]
async fn cloned_senders_keep_the_stream_alive_until_the_last_one_drops() {
    let (sender, receiver) = live_event_channel(4);
    let clone = sender.clone();
    drop(sender);
    // A second sender keeps the stream reachable.
    clone.publish(item_update("item", "text")).expect("publish with live clone");
    drop(clone);
    assert!(receiver.recv().await.is_some());
    assert_eq!(receiver.recv().await, None, "drained queue with no senders ends the stream");
}

#[test]
fn turn_queue_types_round_trip_with_camel_case_and_legacy_defaults() -> Result<(), Box<dyn Error>> {
    assert_eq!(method::TURN_QUEUE_TAKE_LATEST, "turn/queue/take-latest");
    assert_eq!(method::TURN_QUEUE_STATUS, "turn/queue-status");
    assert_eq!(method::TURN_QUEUE_REMOVE, "turn/queue/remove");

    let legacy_accepted: TurnAccepted = serde_json::from_value(serde_json::json!({
        "sessionId": "s",
        "turnId": "t",
    }))?;
    assert!(!legacy_accepted.queued, "queued defaults for pre-queue services");
    assert_eq!(legacy_accepted.queue_depth, 0);
    assert_eq!(legacy_accepted.dropped, 0);

    let accepted = TurnAccepted {
        session_id: "s".to_string(),
        turn_id: "t".to_string(),
        queued: true,
        queue_depth: 2,
        dropped: 1,
        entry_id: Some("qe-3".into()),
        discarded_entry_ids: vec!["qe-1".into()],
    };
    let value = serde_json::to_value(&accepted)?;
    assert_eq!(value["queued"], true);
    assert_eq!(value["queueDepth"], 2);
    assert_eq!(value["dropped"], 1);
    assert_eq!(value["entryId"], "qe-3");
    assert_eq!(serde_json::from_value::<TurnAccepted>(value)?, accepted);

    let empty_take = TurnQueueTakeLatestResult {
        session_id: "s".to_string(),
        text: None,
        entry_id: None,
        queue_depth: 0,
    };
    let value = serde_json::to_value(&empty_take)?;
    assert_eq!(value["text"], Value::Null);
    assert_eq!(serde_json::from_value::<TurnQueueTakeLatestResult>(value)?, empty_take);
    let legacy_status: TurnQueueStatus = serde_json::from_value(serde_json::json!({
        "sessionId": "s", "queueDepth": 3,
    }))?;
    assert!(
        legacy_status.previews.is_empty()
            && legacy_status.entry_ids.is_empty()
            && legacy_status.queued_for_secs.is_empty()
            && legacy_status.dropped_total == 0,
        "optional queue fields default for legacy services"
    );

    let status = TurnQueueStatus {
        session_id: "s".to_string(),
        queue_depth: 3,
        previews: vec!["first".to_string(), "second".to_string()],
        entry_ids: vec!["qe-1".to_string(), "qe-2".to_string()],
        queued_for_secs: vec![5, 90],
        dispatched_entry_ids: Some(vec!["qe-ran".into()]),
        discarded_entry_ids: vec!["qe-dropped".into()],
        dropped_total: 4,
    };
    let value = serde_json::to_value(&status)?;
    assert_eq!(value["queueDepth"], 3);
    assert_eq!(value["previews"], serde_json::json!(["first", "second"]));
    assert_eq!(value["entryIds"], serde_json::json!(["qe-1", "qe-2"]));
    assert_eq!(value["queuedForSecs"], serde_json::json!([5, 90]));
    assert_eq!(value["droppedTotal"], 4);
    assert_eq!(value["dispatchedEntryIds"], serde_json::json!(["qe-ran"]));
    assert_eq!(value["discardedEntryIds"], serde_json::json!(["qe-dropped"]));
    assert_eq!(serde_json::from_value::<TurnQueueStatus>(value)?, status);
    let remove_json = serde_json::json!({ "sessionId": "s", "removed": true, "queueDepth": 2 });
    let remove = serde_json::from_value::<TurnQueueRemoveResult>(remove_json)?;
    assert_eq!((remove.session_id.as_str(), remove.removed, remove.queue_depth), ("s", true, 2));
    let undone = TurnUndoResult {
        session_id: "s".to_string(),
        turn_id: "t".to_string(),
        undone: true,
        files: vec![TurnUndoFile {
            path: "src/main.rs".to_string(),
            kind: vtcode_exec_events::PatchChangeKind::Update,
            additions: 2,
            deletions: 1,
        }],
        reason: String::new(),
    };
    let value = serde_json::to_value(&undone)?;
    assert_eq!(value["sessionId"], "s");
    assert_eq!(value["undone"], true);
    assert_eq!(value["files"][0]["kind"], "update");
    assert_eq!(value["files"][0]["path"], "src/main.rs");
    assert_eq!(serde_json::from_value::<TurnUndoResult>(value)?, undone);

    let legacy_refusal: TurnUndoResult = serde_json::from_value(serde_json::json!({
        "sessionId": "s",
        "turnId": "t",
        "undone": false,
        "reason": "no recorded changes",
    }))?;
    assert!(legacy_refusal.files.is_empty());
    Ok(())
}

#[test]
fn queue_preview_label_truncates_at_char_boundaries() {
    assert_eq!(queue_preview_label(""), "");
    assert_eq!(queue_preview_label("short"), "short");

    let exact = "a".repeat(MAX_QUEUE_PREVIEW_CHARS);
    assert_eq!(queue_preview_label(&exact), exact, "exact fit keeps the full text");

    let over = "b".repeat(MAX_QUEUE_PREVIEW_CHARS + 1);
    let expected = format!("{}…", "b".repeat(MAX_QUEUE_PREVIEW_CHARS));
    assert_eq!(queue_preview_label(&over), expected, "one over truncates with ellipsis");

    let emoji = "\u{1F600}".repeat(MAX_QUEUE_PREVIEW_CHARS + 5);
    let preview = queue_preview_label(&emoji);
    assert_eq!(
        preview.chars().count(),
        MAX_QUEUE_PREVIEW_CHARS + 1,
        "multi-byte truncation counts chars, not bytes"
    );
    assert!(preview.ends_with('…'));
    assert!(preview.is_char_boundary(preview.len() - '…'.len_utf8()));

    assert_eq!(queue_preview_label("line one\nline two"), "line one\nline two", "short multiline text is preserved");
}

#[test]
fn recent_prompts_params_default_to_project_scope_and_round_trip() {
    let defaulted: RecentPromptsParams = serde_json::from_value(serde_json::json!({})).unwrap();
    assert_eq!(defaulted.scope, vtcode_commons::history_scope::HistoryScope::Project);

    let params = RecentPromptsParams {
        scope: vtcode_commons::history_scope::HistoryScope::Everywhere,
    };
    let encoded = serde_json::to_value(&params).unwrap();
    assert_eq!(encoded, serde_json::json!({ "scope": "everywhere" }));
    let decoded: RecentPromptsParams = serde_json::from_value(encoded).unwrap();
    assert_eq!(decoded, params);

    assert!(serde_json::from_value::<RecentPromptsParams>(serde_json::json!({ "scope": "galaxy" })).is_err());
    assert!(
        serde_json::from_value::<RecentPromptsParams>(serde_json::json!({ "scope": "project", "other": 1 })).is_err()
    );

    let prompt = RecentPrompt {
        content: "Fix the login bug".into(),
        session_id: "session-1".into(),
    };
    let decoded: RecentPrompt = serde_json::from_value(serde_json::to_value(&prompt).unwrap()).unwrap();
    assert_eq!(decoded, prompt);
}

#[test]
fn session_list_params_default_to_max_and_clamp() {
    let defaulted: SessionListParams = serde_json::from_value(serde_json::json!({})).unwrap();
    assert_eq!(defaulted.limit, None);
    assert_eq!(defaulted.effective_limit(), MAX_SESSION_LIST_LIMIT);

    for (limit, expected) in [
        (Some(0), 1),
        (Some(1), 1),
        (Some(50), 50),
        (Some(10_000), MAX_SESSION_LIST_LIMIT),
    ] {
        let params = SessionListParams { limit };
        assert_eq!(params.effective_limit(), expected, "limit {limit:?}");
        let decoded: SessionListParams = serde_json::from_value(serde_json::to_value(&params).unwrap()).unwrap();
        assert_eq!(decoded, params);
    }

    // Lenient shape: old clients send `{}`, future fields must not break old servers.
    assert!(serde_json::from_value::<SessionListParams>(serde_json::json!({ "limit": 50, "other": 1 })).is_ok());
}

#[test]
fn interaction_hotkey_signal_round_trips_and_defaults_to_none() -> Result<(), Box<dyn Error>> {
    let with_hotkey = InteractionResponse {
        session_id: "s".to_string(),
        turn_id: "t".to_string(),
        interaction_id: "i".to_string(),
        choice_id: None,
        choice_ids: Vec::new(),
        choice_id_groups: Vec::new(),
        text: None,
        answer_texts: Vec::new(),
        cancelled: false,
        hotkey: Some(InteractionHotkey::LaunchEditor),
    };
    let value = serde_json::to_value(&with_hotkey)?;
    assert_eq!(value["hotkey"], "launch_editor");
    assert_eq!(serde_json::from_value::<InteractionResponse>(value)?, with_hotkey);

    // Legacy shape: old clients omit the field entirely.
    let legacy: InteractionResponse = serde_json::from_value(serde_json::json!({
        "sessionId": "s",
        "turnId": "t",
        "interactionId": "i",
        "choiceId": "choice-opaque",
        "choiceIds": [],
        "text": null,
        "answerTexts": [],
        "cancelled": false,
    }))?;
    assert_eq!(legacy.hotkey, None);
    Ok(())
}

#[test]
fn permission_wording_preserves_wire_values() {
    for (mode, wire, label) in [
        (PermissionMode::Ask, "ask", "Ask before protected actions"),
        (PermissionMode::AutoApproveCommands, "autoApproveCommands", "Auto-approve commands"),
        (PermissionMode::FullAccess, "fullAccess", "Full access"),
    ] {
        assert_eq!(serde_json::to_value(mode).unwrap(), wire);
        assert_eq!(mode.label(), label);
        assert_eq!(serde_json::from_value::<PermissionMode>(serde_json::json!(wire)).unwrap(), mode);
    }
    assert!(
        PermissionMode::AutoApproveCommands
            .description()
            .contains("Sandbox and tool authorization still apply")
    );
    assert!(PermissionMode::FullAccess.description().contains("Explicit denies still apply"));
}

#[test]
fn interaction_selection_fields_default_and_round_trip() {
    let old = serde_json::json!({"title":"Scope", "question":"Choose scope?", "choices":[], "selectedChoiceId":null, "allowFreeform":true});
    let mut step: InteractionStep = serde_json::from_value(old).unwrap();
    assert!(!step.multi_select);
    assert!(step.selected_choice_ids.is_empty());
    step.multi_select = true;
    step.selected_choice_ids = vec!["third".into(), "first".into()];
    let value = serde_json::to_value(&step).unwrap();
    assert_eq!(value["multiSelect"], true);
    assert_eq!(serde_json::from_value::<InteractionStep>(value).unwrap(), step);
    let old = serde_json::json!({"sessionId":"s", "turnId":"t", "interactionId":"i", "choiceId":null, "text":null});
    let mut response: InteractionResponse = serde_json::from_value(old).unwrap();
    assert!(response.choice_id_groups.is_empty());
    response.choice_id_groups = vec![vec!["a".into(), "c".into()], vec!["b".into()]];
    assert_eq!(
        serde_json::from_value::<InteractionResponse>(serde_json::to_value(&response).unwrap()).unwrap(),
        response
    );
}

#[test]
fn diagnostics_repairs_round_trip_with_wire_names() {
    let repair = DiagnosticsRepair {
        id: "reset_invalid_config".to_string(),
        title: "Reset broken workspace config".to_string(),
        subtitle: "Back it up and write fresh defaults.".to_string(),
        kind: DiagnosticsRepairKind::Apply,
        destructive: true,
        preview: DiagnosticsPreview {
            target_display: "vtcode.toml (workspace)".to_string(),
            changes: Vec::new(),
            creates: Vec::new(),
            note: Some("Backed up first.".to_string()),
        },
    };
    let value = serde_json::to_value(&repair).unwrap();
    assert_eq!(value["id"], "reset_invalid_config");
    assert_eq!(value["kind"], "apply");
    assert_eq!(value["destructive"], true);
    assert_eq!(value["preview"]["targetDisplay"], "vtcode.toml (workspace)");
    assert_eq!(serde_json::from_value::<DiagnosticsRepair>(value).unwrap(), repair);

    // Older services omit the preview: it must default, not fail to decode.
    let legacy = serde_json::json!({
        "id": "allow_bundled_skills",
        "title": "Allow",
        "subtitle": "Install.",
        "kind": "apply",
        "destructive": false,
    });
    assert_eq!(serde_json::from_value::<DiagnosticsRepair>(legacy).unwrap().preview, DiagnosticsPreview::default());

    let picker = DiagnosticsRepair {
        id: "pick_provider_model".to_string(),
        title: "Choose provider & model".to_string(),
        subtitle: "Unknown provider.".to_string(),
        kind: DiagnosticsRepairKind::ModelPicker,
        destructive: false,
        preview: DiagnosticsPreview::default(),
    };
    assert_eq!(serde_json::to_value(&picker).unwrap()["kind"], "model_picker");

    let result = DiagnosticsCheckupResult { repairs: Vec::from([repair, picker]) };
    let round_tripped: DiagnosticsCheckupResult =
        serde_json::from_value(serde_json::to_value(&result).unwrap()).unwrap();
    assert_eq!(round_tripped, result);

    let params = DiagnosticsApplyParams { repair_id: "allow_bundled_skills".to_string() };
    assert_eq!(serde_json::to_value(&params).unwrap()["repairId"], "allow_bundled_skills");
    let applied = DiagnosticsApplyResult { applied: true, message: "Applied.".to_string() };
    let round_tripped: DiagnosticsApplyResult =
        serde_json::from_value(serde_json::to_value(&applied).unwrap()).unwrap();
    assert_eq!(round_tripped, applied);
}

#[test]
fn protocol_error_messages_are_stable() {
    assert_eq!(ProtocolError::FrameTooLarge { limit: 42 }.to_string(), "JSON-RPC frame exceeds 42 bytes");
    let client = ProtocolRange {
        minimum: ProtocolVersion { major: 1, minor: 2 },
        maximum: ProtocolVersion { major: 1, minor: 5 },
    };
    let server = ProtocolVersion { major: 2, minor: 0 };
    assert_eq!(
        ProtocolError::IncompatibleVersion { client, server }.to_string(),
        "incompatible desktop protocol versions: client 1.2..=1.5, server 2.0"
    );
    assert_eq!(
        ProtocolError::StaleInteraction.to_string(),
        "interaction response does not match the active session and turn"
    );
    assert_eq!(ProtocolError::UnknownInteraction.to_string(), "interaction is no longer pending");
}

#[test]
fn quit_assessment_round_trips_and_unknown_defaults() {
    let work = QuitAssessmentResult {
        session_id: "s1".into(),
        state: QuitWorkState::Work,
        reason: None,
        active_turn: true,
        delegated_agents: 2,
        background_agents: 1,
        exec_sessions: 64,
        exec_truncated: true,
        queued_inputs: 3,
    };
    let value = serde_json::to_value(&work).unwrap();
    assert_eq!(value["state"], "work");
    assert_eq!(value["sessionId"], "s1");
    assert_eq!(value["execTruncated"], true);
    let decoded: QuitAssessmentResult = serde_json::from_value(value).unwrap();
    assert_eq!(decoded, work);
    assert!(decoded.needs_confirmation());

    let idle = QuitAssessmentResult { state: QuitWorkState::Idle, ..work.clone() };
    assert!(!idle.needs_confirmation());

    let unknown = QuitAssessmentResult::unknown("s9", "service unavailable");
    let value = serde_json::to_value(&unknown).unwrap();
    assert_eq!(value["state"], "unknown");
    assert_eq!(value["reason"], "service unavailable");
    assert!(unknown.needs_confirmation());
    // Legacy payloads without the assessment fields still decode.
    let legacy: QuitAssessmentResult =
        serde_json::from_value(serde_json::json!({"sessionId":"s","state":"idle","activeTurn":false,"delegatedAgents":0,"backgroundAgents":0,"execSessions":0,"execTruncated":false,"queuedInputs":0})).unwrap();
    assert_eq!(legacy.state, QuitWorkState::Idle);
}
