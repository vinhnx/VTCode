use super::*;

pub(super) fn spawn_session_pump(
    session_id: String,
    mut commands: mpsc::Receiver<InlineCommand>,
    events: protocol::LiveEventReceiver,
    state: std::sync::Arc<Mutex<ServerState>>,
    notifications: mpsc::Sender<OutboundNotification>,
    turn_finished: std::sync::Arc<Notify>,
    generation: Option<uuid::Uuid>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut commands_open = true;
        let mut events_open = true;
        let mut progress = vtcode_commons::ui_protocol::ProgressTracker::default();
        let mut background_active = false;
        let mut activity_active = false;
        let mut activity_blocked = false;
        // The runloop refreshes local agents every ~2s; publish only changes.
        let mut command_output = command_output::CommandOutput::default();
        let mut text_stream = protocol::TextStreamCursor::default();
        let mut published_subagents: Option<protocol::SubagentsChanged> = None;
        // An older client knows only whole snapshots, so it gets every one.
        let client_reads_deltas = state
            .lock()
            .await
            .client_protocol
            .is_none_or(|version| version >= protocol::TEXT_DELTA_PROTOCOL_VERSION);
        while commands_open || events_open {
            tokio::select! {
                command = commands.recv(), if commands_open => match command {
                    Some(command) => {
                        let changed = match &command {
                            InlineCommand::UpdateProgress(update) => progress.apply(*update),
                            InlineCommand::SetLocalAgents { entries } => {
                                let active = entries.iter().any(|entry| entry.is_loading());
                                let changed = background_active != active;
                                background_active = active;
                                changed
                            }
                            InlineCommand::SetActivityState(activity) => {
                                let active = activity.is_busy();
                                let blocked = matches!(activity, vtcode_commons::ui_protocol::ActivityState::Blocked);
                                let changed = activity_active != active || activity_blocked != blocked;
                                activity_active = active;
                                activity_blocked = blocked;
                                changed
                            }
                            _ => false,
                        };
                        if changed && runtime_is_current(&*state.lock().await, &session_id, generation) {
                            let phase = progress.phase();
                            if let Err(error) = send_runtime_notification(&notifications, protocol::method::UI_PROGRESS, json!({
                                "sessionId": session_id,
                                "active": vtcode_commons::ui_protocol::LoadingActivity {
                                    blocked: activity_blocked,
                                    turn: activity_active,
                                    progress: phase.is_some_and(|phase| phase.is_animated()),
                                    background: background_active,
                                    // Thinking is derived client-side from the awaiting-content
                                    // window; the pump owns turn/activity/progress/background only.
                                    thinking: false,
                                }.is_active(),
                            }), generation).await {
                                tracing::warn!(target: "vtcode.desktop", %error, "failed to publish progress");
                            }
                        }
                        if let InlineCommand::SetPrimaryAgent { name, .. } = &command
                            && let Err(error) = publish_primary_agent_changed_for_runtime(
                                &session_id,
                                name.as_deref(),
                                &state,
                                &notifications,
                                generation,
                            )
                            .await
                        {
                            tracing::warn!(target: "vtcode.desktop", error = %error, "failed to publish active primary agent");
                        }
                        if let InlineCommand::SetLocalAgents { entries } = &command {
                            let changed = subagents::subagents_changed(&session_id, entries);
                            if published_subagents.as_ref() != Some(&changed)
                                && runtime_is_current(&*state.lock().await, &session_id, generation)
                            {
                                match serde_json::to_value(&changed) {
                                    Ok(params) => {
                                        if let Err(error) = send_runtime_notification(
                                            &notifications,
                                            protocol::method::SUBAGENTS_CHANGED,
                                            params,
                                            generation,
                                        ).await {
                                            tracing::warn!(target: "vtcode.desktop", %error, "failed to publish subagents");
                                        } else {
                                            published_subagents = Some(changed);
                                        }
                                    }
                                    Err(error) => tracing::warn!(target: "vtcode.desktop", %error, "failed to encode subagents"),
                                }
                            }
                        }
                        if let InlineCommand::SetContextUsage { used_tokens, limit_tokens } = &command
                            && let Err(error) = publish_context_usage_for_runtime(
                                &session_id,
                                (*used_tokens, *limit_tokens),
                                &state,
                                &notifications,
                                generation,
                            )
                            .await
                        {
                            tracing::warn!(target: "vtcode.desktop", %error, "failed to publish context usage");
                        }
                        if let Some(settled) = command_output.apply(&command)
                            && let Err(error) = command_output::publish_settled_submission(
                                &session_id,
                                settled,
                                &state,
                                &notifications,
                                &turn_finished,
                                generation,
                            )
                            .await
                        {
                            tracing::warn!(target: "vtcode.desktop", %error, "failed to publish a settled submission");
                        }
                        if let Some(view) = host_interaction_from_command(&command) {
                            if let Err(error) = publish_interaction_for_runtime(
                                &session_id,
                                view,
                                &state,
                                &notifications,
                                generation,
                            ).await {
                                tracing::warn!(target: "vtcode.desktop", error = %error, "failed to publish runtime interaction");
                            }
                        }
                    }
                    None => commands_open = false,
                },
                event = events.recv_live(), if events_open => {
                    report_dropped_events(&events);
                    match event {
                        Some(protocol::LiveEvent::TextDelta { item_id, offset, delta }) => {
                            if client_reads_deltas
                                && let Some((offset, delta)) = text_stream.extend(&item_id, offset, &delta)
                                && let Err(error) = publish_text_delta_for_runtime(
                                    &session_id,
                                    (&item_id, offset, delta),
                                    &state,
                                    &notifications,
                                    generation,
                                ).await
                            {
                                tracing::warn!(target: "vtcode.desktop", %error, "failed to publish streamed text");
                            }
                        }
                        Some(protocol::LiveEvent::Thread(event)) => {
                            let delivery = if client_reads_deltas {
                                text_stream.observe(event.event())
                            } else {
                                protocol::TextDelivery::Event
                            };
                            let audience = match delivery {
                                protocol::TextDelivery::Event => EventAudience::All,
                                protocol::TextDelivery::Suffix { item_id, offset, text } => {
                                    if !text.is_empty()
                                        && let Err(error) = publish_text_delta_for_runtime(
                                            &session_id,
                                            (item_id, offset, text),
                                            &state,
                                            &notifications,
                                            generation,
                                        ).await
                                    {
                                        tracing::warn!(target: "vtcode.desktop", %error, "failed to publish streamed text");
                                    }
                                    EventAudience::WebMcp
                                }
                            };
                            if let Err(error) = publish_thread_event_for_runtime(
                                &session_id,
                                event,
                                audience,
                                &state,
                                &notifications,
                                &turn_finished,
                                generation,
                            ).await {
                                tracing::warn!(target: "vtcode.desktop", error = %error, "failed to publish runtime event");
                            }
                        }
                        None => events_open = false,
                    }
                },
            }
        }

        let completed_turn = {
            let mut state = state.lock().await;
            if runtime_is_current(&state, &session_id, generation) {
                state.take_active_turn(&session_id)
            } else {
                None
            }
        };
        if completed_turn.is_some() {
            turn_finished.notify_waiters();
        }
        if (activity_active || background_active || progress.phase().is_some())
            && runtime_is_current(&*state.lock().await, &session_id, generation)
            && let Err(error) = send_runtime_notification(
                &notifications,
                protocol::method::UI_PROGRESS,
                json!({"sessionId": session_id, "active": false}),
                generation,
            )
            .await
        {
            tracing::warn!(target: "vtcode.desktop", %error, "failed to clear progress on runtime shutdown");
        }
        if let Some(turn_id) = completed_turn {
            let _ = send_runtime_notification(
                &notifications,
                protocol::method::TURN_STATUS,
                json!({ "sessionId": session_id, "turnId": turn_id, "status": "failed" }),
                generation,
            )
            .await;
        }
    })
}

fn runtime_is_current(state: &ServerState, session_id: &str, generation: Option<uuid::Uuid>) -> bool {
    state.session_id.as_deref() == Some(session_id) && state.runtime_generation == generation
}

pub(super) async fn send_runtime_notification(
    sender: &mpsc::Sender<OutboundNotification>,
    method: &str,
    params: Value,
    generation: Option<uuid::Uuid>,
) -> Result<()> {
    sender
        .send(runtime_notification(method, params, generation)?)
        .await
        .map_err(|_error| anyhow!("desktop client disconnected"))
}

/// Build a notification tagged with the runtime it belongs to, so the writer
/// can drop it once that runtime was replaced.
pub(super) fn runtime_notification(
    method: &str,
    mut params: Value,
    generation: Option<uuid::Uuid>,
) -> Result<OutboundNotification> {
    if let Some(generation) = generation {
        let object = params
            .as_object_mut()
            .ok_or_else(|| anyhow!("runtime notification parameters must be an object"))?;
        object.insert(INTERNAL_RUNTIME_GENERATION.to_owned(), json!(generation.to_string()));
    }
    Ok(OutboundNotification::Value(protocol::Notification {
        jsonrpc: "2.0".to_string(),
        method: method.to_string(),
        params,
    }))
}

async fn publish_context_usage_for_runtime(
    session_id: &str,
    (used_tokens, limit_tokens): (u64, u64),
    state: &Mutex<ServerState>,
    notifications: &mpsc::Sender<OutboundNotification>,
    generation: Option<uuid::Uuid>,
) -> Result<()> {
    if !runtime_is_current(&*state.lock().await, session_id, generation) {
        return Ok(());
    }
    let usage = protocol::ContextUsageChanged {
        session_id: session_id.to_owned(),
        used_tokens,
        limit_tokens,
    };
    send_runtime_notification(
        notifications,
        protocol::method::CONTEXT_USAGE_CHANGED,
        serde_json::to_value(usage)?,
        generation,
    )
    .await
}

async fn publish_primary_agent_changed_for_runtime(
    session_id: &str,
    display_name: Option<&str>,
    state: &Mutex<ServerState>,
    notifications: &mpsc::Sender<OutboundNotification>,
    generation: Option<uuid::Uuid>,
) -> Result<()> {
    if !runtime_is_current(&*state.lock().await, session_id, generation) {
        return Ok(());
    }

    let notification = protocol::PrimaryAgentChanged {
        session_id: session_id.to_string(),
        display_name: sanitize_primary_agent_display(display_name),
    };
    send_runtime_notification(
        notifications,
        protocol::method::PRIMARY_AGENT_CHANGED,
        serde_json::to_value(notification)?,
        generation,
    )
    .await
}

pub(super) fn sanitize_primary_agent_display(display_name: Option<&str>) -> Option<String> {
    let sanitized = display_name?
        .trim()
        .chars()
        .filter(|character| !character.is_control())
        .take(128)
        .collect::<String>();
    (!sanitized.trim().is_empty()).then_some(sanitized)
}

/// Surface live-stream degradation from a saturated coalescing queue.
///
/// Displaced snapshots are best-effort previews; dropped ordered events are a
/// transcript gap the client can heal by reloading the session, so both are
/// logged rather than failing the producing turn.
fn report_dropped_events(events: &protocol::LiveEventReceiver) {
    let stale = events.take_dropped_stale();
    if stale > 0 {
        tracing::debug!(target: "vtcode.desktop", stale, "displaced stale streaming snapshots under saturation");
    }
    let ordered = events.take_dropped_ordered();
    if ordered > 0 {
        tracing::warn!(target: "vtcode.desktop", ordered, "dropped ordered runtime events under saturation; reload the session to resync");
    }
}

/// Borrowed wire shape of a `thread/event` frame: serializes in one typed
/// pass with no `Value` DOM and no owned copies of the event payload.
#[derive(serde::Serialize)]
struct ThreadEventFrame<'a> {
    jsonrpc: &'a str,
    method: &'a str,
    params: ThreadEventParams<'a>,
}

#[derive(serde::Serialize)]
struct ThreadEventParams<'a> {
    #[serde(rename = "sessionId")]
    session_id: &'a str,
    #[serde(rename = "turnId")]
    turn_id: Option<&'a str>,
    event: &'a vtcode_core::exec::events::VersionedThreadEvent,
}

/// Borrowed wire shape of an `item/textDelta` frame; see
/// [`protocol::ItemTextDelta`] for the fields.
#[derive(serde::Serialize)]
struct TextDeltaFrame<'a> {
    jsonrpc: &'a str,
    method: &'a str,
    params: TextDeltaParams<'a>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct TextDeltaParams<'a> {
    session_id: &'a str,
    turn_id: Option<&'a str>,
    item_id: &'a str,
    offset: usize,
    delta: &'a str,
}

/// Who receives a runtime event.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EventAudience {
    /// The desktop client and the WebMCP hub.
    All,
    /// Only the WebMCP hub: the client got this text as deltas.
    WebMcp,
}

async fn publish_text_delta_for_runtime(
    session_id: &str,
    (item_id, offset, delta): (&str, usize, &str),
    state: &Mutex<ServerState>,
    notifications: &mpsc::Sender<OutboundNotification>,
    generation: Option<uuid::Uuid>,
) -> Result<()> {
    let turn_id = {
        let state = state.lock().await;
        if !runtime_is_current(&state, session_id, generation) {
            return Ok(());
        }
        state.active_turn_id.clone()
    };
    let method = protocol::method::ITEM_TEXT_DELTA;
    let frame = serde_json::to_vec(&TextDeltaFrame {
        jsonrpc: "2.0",
        method,
        params: TextDeltaParams {
            session_id,
            turn_id: turn_id.as_deref(),
            item_id,
            offset,
            delta,
        },
    })?;
    if frame.len() > protocol::MAX_FRAME_BYTES {
        bail!("streamed text exceeds the frame limit");
    }
    notifications
        .send(OutboundNotification::Frame { method, frame, generation })
        .await
        .map_err(|_error| anyhow!("desktop client disconnected"))
}

async fn publish_thread_event_for_runtime(
    session_id: &str,
    event: vtcode_core::exec::events::VersionedThreadEvent,
    audience: EventAudience,
    state: &Mutex<ServerState>,
    notifications: &mpsc::Sender<OutboundNotification>,
    turn_finished: &Notify,
    generation: Option<uuid::Uuid>,
) -> Result<()> {
    use vtcode_core::exec::events::{ThreadEvent, ThreadItemDetails};

    let terminal_status = match event.event() {
        ThreadEvent::TurnCompleted(_) => Some("completed"),
        ThreadEvent::TurnFailed(_) => Some("failed"),
        ThreadEvent::TurnBlocked(_) => Some("blocked"),
        _ => None,
    };
    let (turn_id, terminal_status, webmcp_event_hub, drained) = {
        let mut state = state.lock().await;
        if !runtime_is_current(&state, session_id, generation) {
            return Ok(());
        }
        if let ThreadEvent::ItemCompleted(completed) = event.event()
            && let ThreadItemDetails::ToolOutput(output) = &completed.item.details
        {
            // A later completion without a spool must not retain an older reference.
            state.live_output_spools.remove(&completed.item.id);
            if let (Some(generation), Some(path)) = (generation, output.spool_path.as_ref()) {
                state.live_output_spools.insert(
                    completed.item.id.clone(),
                    LiveOutputSpool {
                        session_id: session_id.to_owned(),
                        generation,
                        path: path.clone(),
                    },
                );
            }
        }
        let failed_turn = match event.event() {
            ThreadEvent::TurnBlocked(_) => state.failed_turn_id.take(),
            ThreadEvent::TurnStarted(_) => {
                state.failed_turn_id = None;
                None
            }
            _ => None,
        };
        // The reason of a stop already reported: it ends nothing further.
        let terminal_status = terminal_status.filter(|_| failed_turn.is_none());
        let turn_id = failed_turn.or_else(|| state.active_turn_id.clone());
        let mut drained = None;
        if terminal_status.is_some() && turn_id.is_some() && state.session_id.as_deref() == Some(session_id) {
            let taken = state.take_active_turn(session_id);
            debug_assert!(taken.is_some(), "terminal gate cloned a live turn id under the same lock");
            // Atomically with the release: pop the next queued batch (if any)
            // so a concurrent submit cannot slip an immediate turn ahead of it.
            drained = state.pop_next_queued_turn();
            if matches!(event.event(), ThreadEvent::TurnFailed(_)) {
                state.failed_turn_id = taken;
            }
        }
        (turn_id, terminal_status, state.webmcp_event_hub.clone(), drained)
    };

    // Cleanup depends on the state transition, not on a potentially full or
    // disconnected UI notification queue.
    if terminal_status.is_some() && turn_id.is_some() {
        turn_finished.notify_waiters();
    }

    if let Some(event_hub) = webmcp_event_hub
        && let Err(error) = event_hub.publish(event.clone())
    {
        tracing::warn!(target: "vtcode.desktop", error = %error, "failed to publish canonical runtime event to WebMCP");
    }

    if audience == EventAudience::WebMcp {
        return Ok(());
    }

    // Notification delivery is advisory: the queue slot and the drained batch
    // were already committed under the state lock above. A disconnected client
    // must never cost the user a queued prompt — it reconciles from history on
    // reconnect. Dispatch the batch even when publishing fails.
    //
    // Fast path: serialize the frame once, typed, and queue the bytes — no
    // `Value` DOM is built at publish or write time. Oversized frames fall
    // back to the tagged `Value` path so the writer keeps its historical
    // fail-closed behavior for them.
    let frame = ThreadEventFrame {
        jsonrpc: "2.0",
        method: protocol::method::THREAD_EVENT,
        params: ThreadEventParams {
            session_id,
            turn_id: turn_id.as_deref(),
            event: &event,
        },
    };
    match serde_json::to_vec(&frame) {
        Ok(frame) if frame.len() <= protocol::MAX_FRAME_BYTES => {
            if let Err(error) = notifications
                .send(OutboundNotification::Frame {
                    method: protocol::method::THREAD_EVENT,
                    frame,
                    generation,
                })
                .await
            {
                tracing::warn!(target: "vtcode.desktop", %error, "terminal thread event could not be published; draining queue anyway");
            }
        }
        Ok(_) | Err(_) => {
            let notification = ThreadEventNotification {
                session_id: session_id.to_string(),
                turn_id: turn_id.clone(),
                event,
            };
            let serialized = serde_json::to_value(notification)?;
            if let Err(error) =
                send_runtime_notification(notifications, protocol::method::THREAD_EVENT, serialized, generation).await
            {
                tracing::warn!(target: "vtcode.desktop", %error, "terminal thread event could not be published; draining queue anyway");
            }
        }
    }
    if let (Some(status), Some(turn_id)) = (terminal_status, turn_id) {
        if let Err(error) = send_runtime_notification(
            notifications,
            protocol::method::TURN_STATUS,
            json!({ "sessionId": session_id, "turnId": turn_id, "status": status }),
            generation,
        )
        .await
        {
            tracing::warn!(target: "vtcode.desktop", %error, "terminal turn status could not be published; draining queue anyway");
        }
    }
    if let Some(drained) = drained
        && let Err(error) = dispatch_drained_turn(state, notifications, turn_finished, session_id, drained).await
    {
        tracing::warn!(target: "vtcode.desktop", %error, "failed to dispatch queued turn after terminal event");
    }
    Ok(())
}

async fn publish_interaction_for_runtime(
    session_id: &str,
    view: HostInteraction,
    state: &Mutex<ServerState>,
    notifications: &mpsc::Sender<OutboundNotification>,
    generation: Option<uuid::Uuid>,
) -> Result<()> {
    let interaction_id = uuid::Uuid::new_v4().to_string();
    let mut state = state.lock().await;
    if !runtime_is_current(&state, session_id, generation) {
        return Ok(());
    }
    let turn_id = state
        .active_turn_id
        .clone()
        .unwrap_or_else(|| protocol::SESSION_START_TURN_ID.to_string());
    let steps = view
        .steps
        .iter()
        .map(|step| InteractionStep {
            multi_select: step.multi_select,
            selected_choice_ids: step.selected_choice_ids.clone(),
            title: step.title.clone(),
            question: step.question.clone(),
            choices: step
                .choices
                .iter()
                .map(|choice| {
                    let (label, recommended) = split_recommended_marker(&choice.label);
                    InteractionChoice {
                        id: choice.id.clone(),
                        label,
                        description: choice.description.clone(),
                        recommended,
                    }
                })
                .collect(),
            selected_choice_id: step.selected_choice_id.clone(),
            allow_freeform: step.freeform.is_some(),
            freeform_label: step.freeform.as_ref().and_then(|freeform| freeform.label.clone()),
            freeform_placeholder: step.freeform.as_ref().and_then(|freeform| freeform.placeholder.clone()),
            freeform_default: step.freeform.as_ref().and_then(|freeform| freeform.default.clone()),
            mask_input: step.freeform.as_ref().is_some_and(|freeform| freeform.mask),
        })
        .collect::<Vec<_>>();
    let choices = steps.first().map(|step| step.choices.clone()).unwrap_or_default();
    let request = InteractionRequest {
        session_id: session_id.to_string(),
        turn_id: turn_id.clone(),
        interaction_id: interaction_id.clone(),
        kind: protocol_interaction_kind(view.kind),
        wizard: view.wizard,
        title: view.title.clone(),
        details: view.details.clone(),
        choices,
        steps,
        selected_choice_id: view.selected_choice_ids.first().cloned(),
        selected_choice_ids: view.selected_choice_ids.clone(),
        plan_markdown: view.plan_markdown.clone(),
    };
    state.interaction_registry.insert(&request)?;
    state
        .pending_interactions
        .insert(interaction_id, PendingInteraction { session_id: session_id.to_string(), turn_id, view });
    drop(state);
    send_runtime_notification(
        notifications,
        protocol::method::INTERACTION_REQUESTED,
        serde_json::to_value(request)?,
        generation,
    )
    .await
}

#[cfg(test)]
pub(super) async fn publish_thread_event(
    session_id: &str,
    event: vtcode_core::exec::events::VersionedThreadEvent,
    state: &Mutex<ServerState>,
    notifications: &mpsc::Sender<OutboundNotification>,
    turn_finished: &Notify,
) -> Result<()> {
    publish_thread_event_for_runtime(session_id, event, EventAudience::All, state, notifications, turn_finished, None)
        .await
}

#[cfg(test)]
pub(super) async fn publish_primary_agent_changed(
    session_id: &str,
    display_name: Option<&str>,
    state: &Mutex<ServerState>,
    notifications: &mpsc::Sender<OutboundNotification>,
) -> Result<()> {
    publish_primary_agent_changed_for_runtime(session_id, display_name, state, notifications, None).await
}

#[cfg(test)]
pub(super) async fn publish_interaction(
    session_id: &str,
    view: HostInteraction,
    state: &Mutex<ServerState>,
    notifications: &mpsc::Sender<OutboundNotification>,
) -> Result<()> {
    publish_interaction_for_runtime(session_id, view, state, notifications, None).await
}

pub(super) async fn respond_to_interaction(
    context: &ServiceContext,
    response: protocol::InteractionResponse,
) -> Result<()> {
    let mut choice_ids = response.choice_ids.clone();
    if choice_ids.is_empty()
        && let Some(choice_id) = response.choice_id.as_ref()
    {
        choice_ids.push(choice_id.clone());
    }
    let mut answer_texts = response.answer_texts.clone();
    if answer_texts.is_empty() && response.text.is_some() {
        answer_texts.push(response.text.clone());
    }
    let mut state = context.state.lock().await;
    let runtime = state
        .runtime
        .as_ref()
        .ok_or_else(|| anyhow!("selected session is not running"))?;
    if runtime.session_id != response.session_id {
        bail!("interaction response is stale");
    }
    let input = runtime.input.clone();
    dispatch_interaction_response(&mut state, &response, &choice_ids, &answer_texts, &input)?;
    drop(state);
    context.turn_finished.notify_waiters();
    Ok(())
}

/// Split a service choice label into display text plus the recommended flag.
///
/// TUI rows embed the marker in the title (`Opt (Recommended)`); the desktop
/// client renders its own localized marker from the flag, so the embedded
/// copy is stripped to avoid showing it twice. Matching is
/// case-insensitive, but only an exact trailing marker is stripped — a label
/// that merely mentions the word keeps its full text.
fn split_recommended_marker(label: &str) -> (String, bool) {
    const MARKER: &str = " (recommended)";
    let lower = label.to_ascii_lowercase();
    let recommended = lower.contains("recommended");
    if lower.ends_with(MARKER) {
        // `to_ascii_lowercase` preserves byte length and the cut point
        // precedes ASCII bytes, so it is always a char boundary.
        let mut display = label.to_string();
        display.truncate(label.len() - MARKER.len());
        (display, true)
    } else {
        (label.to_string(), recommended)
    }
}

#[cfg(test)]
mod tests {
    use super::split_recommended_marker;

    #[test]
    fn recommended_marker_splits_suffix_and_flag() {
        assert_eq!(
            split_recommended_marker("Dependency-first slices (Recommended)"),
            ("Dependency-first slices".to_string(), true)
        );
        assert_eq!(split_recommended_marker("1. Guided setup (recommended)"), ("1. Guided setup".to_string(), true));
        assert_eq!(split_recommended_marker("Scope (RECOMMENDED)"), ("Scope".to_string(), true));
    }

    #[test]
    fn recommended_marker_keeps_unmarked_and_mid_string_labels() {
        assert_eq!(split_recommended_marker("User-flow slices"), ("User-flow slices".to_string(), false));
        assert_eq!(
            split_recommended_marker("Recommended actions overview"),
            ("Recommended actions overview".to_string(), true)
        );
        assert_eq!(split_recommended_marker(""), ("".to_string(), false));
    }

    #[test]
    fn recommended_marker_strip_is_char_boundary_safe() {
        assert_eq!(split_recommended_marker("Tùy chọn phạm vi (Recommended)"), ("Tùy chọn phạm vi".to_string(), true));
    }
}
