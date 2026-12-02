use crate::agent::runloop::ui_list;
use crate::agent::runloop::ui_list::Tone;
use anyhow::{Context, Result};
use hashbrown::HashMap;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::Notify;
use vtcode_ui::tui::app::{
    InlineHandle, InlineListItem, InlineListSelection, InlineMessageKind, InlineSegment, InlineSession,
    InlineTextStyle, WizardStep,
};

use super::super::state::CtrlCState;
use super::super::wizard_modal::{WizardModalOutcome, show_wizard_modal_and_wait};
use super::options::{ensure_recommended_first, resolve_question_options};
use super::schema::{
    NormalizedRequestUserInput, RequestUserInputAnswer, RequestUserInputOption, RequestUserInputQuestion,
    RequestUserInputResponse, normalize_request_user_input_args,
};
#[cfg(test)]
use super::suggestions::generate_suggested_options;

#[cfg_attr(feature = "profiling", hotpath::measure)]
pub(crate) async fn execute_request_user_input_tool(
    handle: &InlineHandle,
    session: &mut InlineSession,
    args: &Value,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
) -> Result<Value> {
    let NormalizedRequestUserInput {
        args: parsed,
        wizard_mode,
        current_step,
        title_override,
        allow_freeform,
        freeform_label,
        freeform_placeholder,
    } = normalize_request_user_input_args(args).context("Invalid request_user_input arguments")?;

    if parsed.questions.is_empty() {
        return Ok(json!({
            "cancelled": true,
            "error": "No questions provided"
        }));
    }

    let resolved_options = resolve_question_options(&parsed.questions);
    let steps: Vec<WizardStep> = parsed
        .questions
        .iter()
        .zip(resolved_options)
        .map(|(q, options)| {
            let items = build_question_items_with_options(q, options);

            WizardStep {
                multi_select: q.multi_select,
                title: q.header.clone(),
                question: q.question.clone(),
                items,
                completed: false,
                answer: None,
                allow_freeform,
                freeform_label: freeform_label.clone(),
                freeform_placeholder: freeform_placeholder.clone(),
                mask_input: false,
                freeform_default: None,
            }
        })
        .collect();

    let title = title_override.unwrap_or_else(|| {
        if steps.len() == 1 {
            steps[0].title.clone()
        } else {
            "Questions".to_string()
        }
    });

    let safe_current_step = current_step.min(steps.len().saturating_sub(1));
    let _status_wait = handle.program_status_wait(vtcode_commons::program_status::InteractionKind::Question);
    match show_wizard_modal_and_wait(
        handle,
        session,
        title,
        steps,
        safe_current_step,
        None,
        wizard_mode,
        ctrl_c_state,
        ctrl_c_notify,
    )
    .await?
    {
        WizardModalOutcome::Submitted(selections) => {
            let mut answers: HashMap<String, RequestUserInputAnswer> = HashMap::new();

            for selection in selections {
                if let InlineListSelection::RequestUserInputAnswer { question_id, selected, other } = selection {
                    answers.insert(question_id, RequestUserInputAnswer { selected, other });
                }
            }

            append_summary_lines(handle, &parsed.questions, &answers, wizard_mode);

            let response = RequestUserInputResponse { answers };
            serde_json::to_value(response).map_err(|e| anyhow::anyhow!("Failed to serialize response: {e}"))
        }
        WizardModalOutcome::Cancelled { signal } => {
            // User-visible trace: without it an interrupted question ends the
            // turn silently and reads as a hang, inviting a second Ctrl+C that
            // exits the session and drops queued input.
            let reason = match signal {
                Some("cancel") => "interrupted",
                Some("exit") => "exit requested",
                _ => "dismissed",
            };
            append_info_line(handle, &format!("• Question skipped ({reason})"));
            if let Some(signal) = signal {
                Ok(json!({"cancelled": true, "signal": signal}))
            } else {
                Ok(json!({"cancelled": true}))
            }
        }
    }
}

#[cfg(test)]
pub(super) fn build_question_items(question: &RequestUserInputQuestion) -> Vec<InlineListItem> {
    let options = question.options.clone().or_else(|| generate_suggested_options(question));
    build_question_items_with_options(question, options)
}

pub(super) fn build_question_items_with_options(
    question: &RequestUserInputQuestion,
    options: Option<Vec<RequestUserInputOption>>,
) -> Vec<InlineListItem> {
    if let Some(options) = options {
        // Recommendation markers belong to presentation. Echo the producer's
        // original label so runtime actions retain their stable identity.
        let displayed_options = ensure_recommended_first(options.clone());
        let mut items: Vec<InlineListItem> = options
            .iter()
            .zip(displayed_options)
            .enumerate()
            .map(|(index, (opt, displayed))| InlineListItem {
                title: format!("{}. {}", index + 1, displayed.label),
                subtitle: Some(opt.description.clone()),
                badge: None,
                indent: 0,
                selection: Some(InlineListSelection::RequestUserInputAnswer {
                    question_id: question.id.clone(),
                    selected: vec![opt.label.clone()],
                    other: None,
                }),
                search_value: Some(format!("{} {}", displayed.label, opt.description)),
                ..Default::default()
            })
            .collect();

        items.push(InlineListItem {
            title: format!("{}. Custom note (inline)", options.len() + 1),
            subtitle: Some("Type your custom response inline, then press Enter to continue".to_string()),
            badge: None,
            indent: 0,
            selection: Some(InlineListSelection::RequestUserInputAnswer {
                question_id: question.id.clone(),
                selected: vec![],
                other: Some(String::new()),
            }),
            search_value: Some("custom note other custom response free text".to_string()),
            ..Default::default()
        });
        items
    } else {
        vec![ui_list::action(
            "Enter your response...",
            "Type your answer in the input field".to_string(),
            None,
            Tone::Neutral,
            Some(InlineListSelection::RequestUserInputAnswer {
                question_id: question.id.clone(),
                selected: vec![],
                other: Some(String::new()),
            }),
        )]
    }
}

fn append_info_line(handle: &InlineHandle, text: &str) {
    let style = Arc::new(InlineTextStyle::default());
    handle.append_line(InlineMessageKind::Info, vec![InlineSegment { text: text.to_string(), style }]);
    // Mirror UI-only appends into the shared transcript log so tracker
    // replace decisions do not treat a stale TRANSCRIPT tail as current.
    vtcode_tui_runtime::utils::transcript::append(text);
}

fn append_summary_lines(
    handle: &InlineHandle,
    questions: &[RequestUserInputQuestion],
    answers: &HashMap<String, RequestUserInputAnswer>,
    wizard_mode: vtcode_ui::tui::app::WizardModalMode,
) {
    if wizard_mode == vtcode_ui::tui::app::WizardModalMode::TabbedList {
        append_info_line(handle, "• Selection captured");
        return;
    }

    let answered_count = answers.len();
    let total_count = questions.len();
    append_info_line(handle, &format!("• Questions {answered_count}/{total_count} answered"));

    for question in questions {
        append_info_line(handle, &format!("  • {}", question.question));
        let answer_text = answers
            .get(&question.id)
            .map(|answer| {
                let mut parts = Vec::new();
                if !answer.selected.is_empty() {
                    parts.push(answer.selected.join(", "));
                }
                if let Some(other) = answer.other.as_ref().map(|text| text.trim()).filter(|text| !text.is_empty()) {
                    if parts.is_empty() {
                        parts.push(other.to_string());
                    } else {
                        parts.push(format!("notes: {other}"));
                    }
                }
                if parts.is_empty() {
                    "(unanswered)".to_string()
                } else {
                    parts.join(" — ")
                }
            })
            .unwrap_or_else(|| "(unanswered)".to_string());
        append_info_line(handle, &format!("    answer: {answer_text}"));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use tokio::sync::{Notify, mpsc};

    use super::execute_request_user_input_tool;
    use crate::agent::runloop::unified::state::CtrlCState;
    use vtcode_ui::tui::app::{
        InlineCommand, InlineEvent, InlineHandle, InlineListSelection, InlineSession, TransientEvent, TransientRequest,
        TransientSubmission,
    };

    fn next_transient_request(command_rx: &mut mpsc::UnboundedReceiver<InlineCommand>) -> TransientRequest {
        loop {
            match command_rx.try_recv() {
                Ok(InlineCommand::ShowTransient { request }) => return *request,
                Ok(_) => {}
                Err(error) => panic!("expected a transient request, got {error:?}"),
            }
        }
    }

    fn test_handles() -> (
        InlineHandle,
        mpsc::UnboundedReceiver<InlineCommand>,
        mpsc::UnboundedSender<InlineEvent>,
        InlineSession,
    ) {
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let handle = InlineHandle::new_for_tests(command_tx);
        let session = InlineSession {
            handle: handle.clone(),
            events: event_rx,
            worker: None,
        };
        (handle, command_rx, event_tx, session)
    }

    #[tokio::test]
    async fn request_user_input_shows_wizard_and_returns_selected_answer() {
        let (handle, mut command_rx, event_tx, mut session) = test_handles();
        let ctrl_c_state = Arc::new(CtrlCState::new());
        let ctrl_c_notify = Arc::new(Notify::new());
        let args = json!({
            "questions": [{
                "id": "goal",
                "header": "Goal",
                "question": "What should this change deliver?",
                "options": [{
                    "label": "Small scope",
                    "description": "Keep the implementation focused."
                }, {
                    "label": "Broader scope",
                    "description": "Cover adjacent behavior in the same change."
                }]
            }]
        });

        event_tx
            .send(InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Wizard(vec![
                InlineListSelection::RequestUserInputAnswer {
                    question_id: "goal".to_string(),
                    selected: vec!["Small scope".to_string()],
                    other: None,
                },
            ]))))
            .expect("send wizard answer");

        let output = execute_request_user_input_tool(&handle, &mut session, &args, &ctrl_c_state, &ctrl_c_notify)
            .await
            .expect("request_user_input result");

        assert_eq!(output["answers"]["goal"]["selected"], json!(["Small scope"]));
        match next_transient_request(&mut command_rx) {
            TransientRequest::Wizard(request) => {
                assert_eq!(request.title, "Goal");
                assert_eq!(request.steps.len(), 1);
                assert_eq!(request.steps[0].question, "What should this change deliver?");
                assert!(request.steps[0].items.iter().any(|item| {
                    item.title.contains("Small scope")
                        && matches!(
                            item.selection.as_ref(),
                            Some(InlineListSelection::RequestUserInputAnswer { question_id, .. })
                                if question_id == "goal"
                        )
                }));
            }
            other => panic!("expected wizard request, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn request_user_input_cancellation_returns_cancelled_without_answers() {
        let (handle, mut command_rx, event_tx, mut session) = test_handles();
        let ctrl_c_state = Arc::new(CtrlCState::new());
        let ctrl_c_notify = Arc::new(Notify::new());
        let args = json!({
            "questions": [{
                "id": "goal",
                "header": "Goal",
                "question": "What should this change deliver?"
            }]
        });

        event_tx
            .send(InlineEvent::Transient(TransientEvent::Cancelled))
            .expect("send wizard cancellation");

        let output = execute_request_user_input_tool(&handle, &mut session, &args, &ctrl_c_state, &ctrl_c_notify)
            .await
            .expect("cancelled request_user_input result");

        assert_eq!(output["cancelled"], json!(true));
        assert!(output.get("answers").is_none());
        assert!(matches!(next_transient_request(&mut command_rx), TransientRequest::Wizard(_)));
        loop {
            match command_rx.try_recv() {
                Ok(InlineCommand::CloseTransient) => break,
                Ok(_) => {}
                Err(error) => panic!("expected close command, got {error:?}"),
            }
        }
    }

    fn appended_line_texts(command_rx: &mut mpsc::UnboundedReceiver<InlineCommand>) -> Vec<String> {
        let mut texts = Vec::new();
        while let Ok(command) = command_rx.try_recv() {
            if let InlineCommand::AppendLine { segments, .. } = command {
                texts.push(segments.iter().map(|segment| segment.text.as_str()).collect::<String>());
            }
        }
        texts
    }

    #[tokio::test]
    async fn request_user_input_dismissal_appends_skipped_line() {
        let (handle, mut command_rx, event_tx, mut session) = test_handles();
        let ctrl_c_state = Arc::new(CtrlCState::new());
        let ctrl_c_notify = Arc::new(Notify::new());
        let args = json!({
            "questions": [{
                "id": "goal",
                "header": "Goal",
                "question": "What should this change deliver?"
            }]
        });

        event_tx
            .send(InlineEvent::Transient(TransientEvent::Cancelled))
            .expect("send wizard cancellation");

        let output = execute_request_user_input_tool(&handle, &mut session, &args, &ctrl_c_state, &ctrl_c_notify)
            .await
            .expect("cancelled request_user_input result");

        assert_eq!(output["cancelled"], json!(true));
        assert!(output.get("signal").is_none());
        let texts = appended_line_texts(&mut command_rx);
        assert!(
            texts.iter().any(|text| text.contains("skipped") && text.contains("dismissed")),
            "dismissed question must leave a visible trace, got: {texts:?}"
        );
    }

    #[tokio::test]
    async fn request_user_input_interrupt_appends_interrupted_line_and_keeps_signal() {
        let (handle, mut command_rx, event_tx, mut session) = test_handles();
        let ctrl_c_state = Arc::new(CtrlCState::new());
        let ctrl_c_notify = Arc::new(Notify::new());
        let args = json!({
            "questions": [{
                "id": "goal",
                "header": "Goal",
                "question": "What should this change deliver?"
            }]
        });

        ctrl_c_state.request_local_cancel();
        event_tx
            .send(InlineEvent::Transient(TransientEvent::Cancelled))
            .expect("send wizard cancellation");

        let output = execute_request_user_input_tool(&handle, &mut session, &args, &ctrl_c_state, &ctrl_c_notify)
            .await
            .expect("interrupted request_user_input result");

        assert_eq!(output["cancelled"], json!(true));
        assert_eq!(output["signal"], json!("cancel"));
        let texts = appended_line_texts(&mut command_rx);
        assert!(
            texts
                .iter()
                .any(|text| text.contains("skipped") && text.contains("interrupted")),
            "interrupted question must explain the stop, got: {texts:?}"
        );
    }
}
