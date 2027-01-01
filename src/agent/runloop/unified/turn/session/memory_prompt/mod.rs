use crate::agent::runloop::unified::turn::session::ask::TextQuestion;
use anyhow::{Context, Result};
use vtcode_core::llm::provider as uni;
use vtcode_core::persistent_memory::{
    MemoryMissingField, MemoryOpCandidate, MemoryOpKind, MemoryOpPlan, cleanup_persistent_memory,
    forget_planned_persistent_memory_matches, list_persistent_memory_candidates, normalize_whitespace,
    persist_remembered_memory_plan, persistent_memory_status, plan_forget_persistent_memory,
    plan_remember_persistent_memory, truncate_for_fact,
};
use vtcode_core::session::SessionId;
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use crate::agent::runloop::slash_commands::SlashCommandOutcome;
use crate::agent::runloop::unified::display::{display_user_message, reset_inline_input};
use crate::agent::runloop::unified::turn::Session;
use crate::agent::runloop::unified::turn::session::interaction_loop::InteractionOutcome;
use crate::agent::runloop::unified::turn::session::slash_commands::{SlashCommandControl, handle_outcome};
use crate::agent::runloop::unified::ui_interaction::start_loading_status;

const MEMORY_MATCH_PREVIEW_LIMIT: usize = 5;
const MEMORY_DISABLED_HINT: &str = "Persistent memory is disabled. Use `/config memory` to enable it.";

fn persistent_memory_enabled(s: &Session<'_>) -> bool {
    s.vt_cfg
        .as_ref()
        .map(vtcode_core::config::loader::VTCodeConfig::persistent_memory_enabled)
        .unwrap_or(true)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MemoryPromptIntent {
    Remember { request: String },
    Forget { request: String },
    Show,
}

enum MemoryPromptConfirmation {
    Confirmed,
    Cancelled,
    Unavailable,
}

fn memory_operation_notice(intent: &MemoryPromptIntent) -> &'static str {
    match intent {
        MemoryPromptIntent::Remember { .. } => "Memory save requested. VT Code is preparing a normalized note.",
        MemoryPromptIntent::Forget { .. } => "Memory removal requested. VT Code is matching normalized notes.",
        MemoryPromptIntent::Show => "Opening persistent memory view.",
    }
}

fn start_memory_loading(
    s: &mut Session<'_>,
    message: impl Into<String>,
) -> crate::agent::runloop::unified::ui_interaction::PlaceholderSpinner {
    start_loading_status(&s.handle, &s.input_status_state, message)
}

fn cleanup_fingerprint(status: &vtcode_core::persistent_memory::PersistentMemoryStatus) -> (usize, usize) {
    (status.cleanup_status.suspicious_facts, status.cleanup_status.suspicious_summary_lines)
}

fn should_suppress_cleanup_confirmation(
    dismissed_fingerprint: Option<(usize, usize)>,
    status: &vtcode_core::persistent_memory::PersistentMemoryStatus,
) -> bool {
    dismissed_fingerprint == Some(cleanup_fingerprint(status))
}

pub(crate) async fn handle_memory_prompt(input: &str, s: &mut Session<'_>) -> Result<Option<InteractionOutcome>> {
    let Some(intent) = detect_memory_prompt_intent(input) else {
        return Ok(None);
    };

    s.renderer.line(MessageStyle::Info, memory_operation_notice(&intent))?;

    match intent {
        MemoryPromptIntent::Show => handle_show_memory_intent(s).await,
        MemoryPromptIntent::Remember { request } => {
            let prior_assistant_reply = prior_assistant_reply_for_memory_request(&request, &s.runtime.state.messages);
            if !persistent_memory_enabled(s) {
                respond_to_memory_prompt(s, input, MEMORY_DISABLED_HINT)?;
                return Ok(Some(InteractionOutcome::DirectToolHandled));
            }

            if !maybe_cleanup_before_memory_mutation(s, input).await? {
                return Ok(Some(InteractionOutcome::DirectToolHandled));
            }

            let Some(plan) = resolve_remember_plan(s, input, &request, prior_assistant_reply.as_deref()).await? else {
                return Ok(Some(InteractionOutcome::DirectToolHandled));
            };
            if plan.kind == MemoryOpKind::Noop {
                respond_to_memory_prompt(
                    s,
                    input,
                    plan.message
                        .as_deref()
                        .unwrap_or("No durable memory note was identified, so nothing changed."),
                )?;
                return Ok(Some(InteractionOutcome::DirectToolHandled));
            }

            match confirm_memory_plan(s, "Save Memory Note", "save", &describe_memory_plan(&plan)).await? {
                MemoryPromptConfirmation::Confirmed => {}
                MemoryPromptConfirmation::Cancelled => {
                    respond_to_memory_prompt(s, input, "Cancelled memory save.")?;
                    return Ok(Some(InteractionOutcome::DirectToolHandled));
                }
                MemoryPromptConfirmation::Unavailable => {
                    respond_to_memory_prompt(
                        s,
                        input,
                        "Memory updates require the inline confirmation UI. Open `/config memory` in inline UI to continue.",
                    )?;
                    return Ok(Some(InteractionOutcome::DirectToolHandled));
                }
            }

            let save_spinner = start_memory_loading(s, "Saving memory note...");
            let reply = match persist_remembered_memory_plan(s.config, s.vt_cfg.as_ref(), &plan).await {
                Ok(Some(report)) if report.added_facts > 0 => match verify_saved_memory_plan(s, &plan).await {
                    Ok(true) => format!(
                        "Saved and verified {} normalized memory note(s) under {}.",
                        report.added_facts,
                        report.directory.display()
                    ),
                    Ok(false) => format!(
                        "Saved {} normalized memory note(s) under {}, but verification failed. Open `/config memory` to inspect the saved note.",
                        report.added_facts,
                        report.directory.display()
                    ),
                    Err(err) => format!(
                        "Saved {} normalized memory note(s) under {}, but verification failed: {err}. Open `/config memory` to inspect the saved note.",
                        report.added_facts,
                        report.directory.display()
                    ),
                },
                Ok(Some(report)) => format!(
                    "No new memory note was added. The normalized fact may already exist in {}.",
                    report.directory.display()
                ),
                Ok(None) => "No memory note was added.".to_string(),
                Err(err) => {
                    format!("Couldn't save memory. VT Code blocks memory writes unless the LLM planner succeeds: {err}")
                }
            };
            drop(save_spinner);
            respond_to_memory_prompt(s, input, &reply)?;
            Ok(Some(InteractionOutcome::DirectToolHandled))
        }
        MemoryPromptIntent::Forget { request } => {
            if !persistent_memory_enabled(s) {
                respond_to_memory_prompt(s, input, MEMORY_DISABLED_HINT)?;
                return Ok(Some(InteractionOutcome::DirectToolHandled));
            }

            if !maybe_cleanup_before_memory_mutation(s, input).await? {
                return Ok(Some(InteractionOutcome::DirectToolHandled));
            }

            let candidates = load_memory_candidates(s).await?;
            if candidates.is_empty() {
                respond_to_memory_prompt(s, input, "No persistent memory notes are available to forget.")?;
                return Ok(Some(InteractionOutcome::DirectToolHandled));
            }

            let plan_spinner = start_memory_loading(s, "Planning memory removal...");
            let plan = match plan_forget_persistent_memory(s.config, s.vt_cfg.as_ref(), &request, &candidates).await {
                Ok(Some(plan)) => plan,
                Ok(None) => {
                    drop(plan_spinner);
                    respond_to_memory_prompt(s, input, "Persistent memory is disabled.")?;
                    return Ok(Some(InteractionOutcome::DirectToolHandled));
                }
                Err(err) => {
                    drop(plan_spinner);
                    respond_to_memory_prompt(
                        s,
                        input,
                        &format!(
                            "Couldn't remove memory. VT Code blocks memory writes unless the LLM planner succeeds: {err}"
                        ),
                    )?;
                    return Ok(Some(InteractionOutcome::DirectToolHandled));
                }
            };
            drop(plan_spinner);
            if plan.kind == MemoryOpKind::Noop || plan.selected_ids.is_empty() {
                respond_to_memory_prompt(
                    s,
                    input,
                    plan.message
                        .as_deref()
                        .unwrap_or("No matching persistent memory notes were found."),
                )?;
                return Ok(Some(InteractionOutcome::DirectToolHandled));
            }

            match confirm_memory_plan(s, "Forget Memory Note", "forget", &describe_forget_selection(&candidates, &plan))
                .await?
            {
                MemoryPromptConfirmation::Confirmed => {}
                MemoryPromptConfirmation::Cancelled => {
                    respond_to_memory_prompt(s, input, "Cancelled memory removal.")?;
                    return Ok(Some(InteractionOutcome::DirectToolHandled));
                }
                MemoryPromptConfirmation::Unavailable => {
                    respond_to_memory_prompt(
                        s,
                        input,
                        "Memory removals require the inline confirmation UI. Open `/config memory` in inline UI to continue.",
                    )?;
                    return Ok(Some(InteractionOutcome::DirectToolHandled));
                }
            }

            let remove_spinner = start_memory_loading(s, "Removing memory note...");
            let reply =
                match forget_planned_persistent_memory_matches(s.config, s.vt_cfg.as_ref(), &candidates, &plan).await {
                    Ok(Some(report)) if report.removed_facts > 0 => format!(
                        "Removed {} matching memory note(s) from {}.",
                        report.removed_facts,
                        report.directory.display()
                    ),
                    Ok(Some(_)) | Ok(None) => "No matching persistent memory notes were removed.".to_string(),
                    Err(err) => format!(
                        "Couldn't remove memory. VT Code blocks memory writes unless the LLM planner succeeds: {err}"
                    ),
                };
            drop(remove_spinner);
            respond_to_memory_prompt(s, input, &reply)?;
            Ok(Some(InteractionOutcome::DirectToolHandled))
        }
    }
}

async fn handle_show_memory_intent(s: &mut Session<'_>) -> Result<Option<InteractionOutcome>> {
    let control = handle_outcome(SlashCommandOutcome::ShowMemoryConfig, s).await?;

    match control {
        SlashCommandControl::Continue => Ok(Some(InteractionOutcome::DirectToolHandled)),
        SlashCommandControl::BackgroundCompletionHandled { completion_identity } => {
            Ok(Some(InteractionOutcome::DirectBackgroundToolHandled { completion_identity }))
        }
        SlashCommandControl::SubmitPrompt(prompt) => Ok(Some(InteractionOutcome::Continue {
            input: prompt,
            prompt_message_index: None,
            turn_id: SessionId::generate().into_inner(),
        })),
        SlashCommandControl::ReplaceInput(content) => {
            s.handle.set_input(content);
            Ok(Some(InteractionOutcome::DirectToolHandled))
        }
        SlashCommandControl::BreakWithReason(reason) => Ok(Some(InteractionOutcome::Exit { reason })),
        SlashCommandControl::SelectAgent(name) => {
            crate::agent::runloop::unified::turn::primary_agent_switch::select_primary_agent(s, Some(&name)).await?;
            Ok(Some(InteractionOutcome::DirectToolHandled))
        }
    }
}

async fn maybe_cleanup_before_memory_mutation(s: &mut Session<'_>, input: &str) -> Result<bool> {
    let memory_config = s
        .vt_cfg
        .as_ref()
        .map(|cfg| cfg.agent.persistent_memory.clone())
        .unwrap_or_default();
    let cfg = memory_config.clone();
    let ws = s.config.workspace.clone();
    let status = tokio::task::spawn_blocking(move || persistent_memory_status(&cfg, &ws))
        .await
        .context("Persistent memory status task panicked")??;
    if !status.cleanup_status.needed {
        s.dismissed_memory_cleanup_fingerprint = None;
        return Ok(true);
    }

    let fingerprint = cleanup_fingerprint(&status);
    if should_suppress_cleanup_confirmation(s.dismissed_memory_cleanup_fingerprint, &status) {
        respond_to_memory_prompt(
            s,
            input,
            "Persistent memory still needs one-time cleanup before VT Code can change it. Use `/config memory` to run cleanup when you're ready.",
        )?;
        return Ok(false);
    }

    s.renderer.line(
        MessageStyle::Info,
        "Persistent memory needs one-time cleanup. VT Code is asking for confirmation before continuing.",
    )?;
    match confirm_memory_cleanup(s, &status).await? {
        MemoryPromptConfirmation::Confirmed => {
            s.dismissed_memory_cleanup_fingerprint = None;
        }
        MemoryPromptConfirmation::Cancelled => {
            s.dismissed_memory_cleanup_fingerprint = Some(fingerprint);
            respond_to_memory_prompt(
                s,
                input,
                "Persistent memory needs one-time cleanup before VT Code can change it. Use `/config memory` to run cleanup when you're ready.",
            )?;
            return Ok(false);
        }
        MemoryPromptConfirmation::Unavailable => {
            respond_to_memory_prompt(
                s,
                input,
                "Persistent memory needs one-time cleanup. Open `/config memory` in inline UI to confirm cleanup before changing memory.",
            )?;
            return Ok(false);
        }
    }

    let cleanup_spinner = start_memory_loading(s, "Cleaning persistent memory...");
    match cleanup_persistent_memory(s.config, s.vt_cfg.as_ref()).await {
        Ok(Some(report)) => {
            drop(cleanup_spinner);
            s.renderer.line(
                MessageStyle::Info,
                &format!(
                    "Cleaned persistent memory under {} and rebuilt the normalized files.",
                    report.directory.display()
                ),
            )?;
            Ok(true)
        }
        Ok(None) => {
            drop(cleanup_spinner);
            Ok(true)
        }
        Err(err) => {
            s.dismissed_memory_cleanup_fingerprint = Some(fingerprint);
            drop(cleanup_spinner);
            respond_to_memory_prompt(
                s,
                input,
                &format!("Persistent memory cleanup failed, so VT Code did not change memory: {err}"),
            )?;
            Ok(false)
        }
    }
}

fn prior_assistant_reply_for_memory_request(request: &str, history: &[uni::Message]) -> Option<String> {
    if !is_deictic_remember_request(request) {
        return None;
    }
    latest_non_empty_assistant_reply(history)
}

fn is_deictic_remember_request(request: &str) -> bool {
    let Some(normalized) = normalize_prompt_clause(request) else {
        return false;
    };
    let lowered = normalized.to_ascii_lowercase();
    let Some(clause) = extract_memory_clause(&lowered, &normalized, remember_markers()) else {
        return false;
    };
    let clause = clause.trim_end_matches(['.', '!', ',']).trim().to_ascii_lowercase();
    matches!(
        clause.as_str(),
        "it" | "this" | "that" | "this answer" | "that answer" | "this response" | "that response"
    )
}

fn latest_non_empty_assistant_reply(history: &[uni::Message]) -> Option<String> {
    history.iter().rev().find_map(|message| {
        if message.role != uni::MessageRole::Assistant
            || crate::agent::runloop::unified::planning_workflow::recovery_state::is_harness_retained_context(message)
            || message.tool_calls.as_ref().is_some_and(|calls| !calls.is_empty())
        {
            return None;
        }
        let text = message.content.as_text();
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}

async fn resolve_remember_plan(
    s: &mut Session<'_>,
    input: &str,
    request: &str,
    prior_assistant_reply: Option<&str>,
) -> Result<Option<MemoryOpPlan>> {
    let mut supplemental: Option<String> = None;
    let mut final_missing = None;
    for _ in 0..2 {
        let plan_spinner = start_memory_loading(s, "Planning memory save...");
        let plan = match plan_remember_persistent_memory(
            s.config,
            s.vt_cfg.as_ref(),
            request,
            supplemental.as_deref(),
            prior_assistant_reply,
        )
        .await
        {
            Ok(Some(plan)) => plan,
            Ok(None) => {
                drop(plan_spinner);
                return Ok(None);
            }
            Err(err) => {
                drop(plan_spinner);
                respond_to_memory_prompt(
                    s,
                    input,
                    &format!(
                        "Couldn't save memory. VT Code blocks memory writes unless the LLM planner succeeds: {err}"
                    ),
                )?;
                return Ok(None);
            }
        };
        drop(plan_spinner);

        if plan.kind != MemoryOpKind::AskMissing {
            return Ok(Some(plan));
        }

        let Some(missing) = plan.missing.clone() else {
            respond_to_memory_prompt(
                s,
                input,
                "Couldn't save memory because the LLM planner did not return the missing information prompt.",
            )?;
            return Ok(None);
        };
        final_missing = Some(missing.clone());
        let Some(answer) = prompt_missing_memory_value(s, &missing.field, &missing.prompt).await? else {
            respond_to_memory_prompt(s, input, "Cancelled memory save.")?;
            return Ok(None);
        };
        if is_empty_memory_answer(&answer) {
            respond_to_memory_prompt(s, input, "Cancelled memory save.")?;
            return Ok(None);
        }
        supplemental = Some(format_supplemental_for_missing(supplemental.take(), &missing.field, &answer));
    }

    let Some(missing) = final_missing else {
        respond_to_memory_prompt(
            s,
            input,
            "Couldn't save memory because the LLM planner did not return the missing information prompt.",
        )?;
        return Ok(None);
    };
    respond_to_memory_prompt(s, input, &exhausted_missing_details_message(&missing))?;
    Ok(None)
}

async fn verify_saved_memory_plan(s: &Session<'_>, plan: &MemoryOpPlan) -> Result<bool> {
    let candidates = load_memory_candidates(s).await?;
    Ok(memory_plan_facts_are_present(plan, &candidates))
}

fn memory_plan_facts_are_present(plan: &MemoryOpPlan, candidates: &[MemoryOpCandidate]) -> bool {
    plan.facts.iter().all(|planned| {
        let normalized_fact = truncate_for_fact(&normalize_whitespace(&planned.fact), 180).to_ascii_lowercase();
        !normalized_fact.is_empty()
            && candidates
                .iter()
                .any(|candidate| normalize_whitespace(&candidate.fact).to_ascii_lowercase() == normalized_fact)
    })
}

fn exhausted_missing_details_message(missing: &MemoryMissingField) -> String {
    let field = normalize_whitespace(&missing.field);
    let prompt = normalize_whitespace(&missing.prompt);
    format!(
        "Couldn't save memory yet. The planner still needs `{field}`: {prompt}\nPlease submit the complete fact directly in a new `remember ...` request, e.g. `remember that <your complete fact here>`."
    )
}

fn is_empty_memory_answer(answer: &str) -> bool {
    answer.trim().is_empty()
}

fn format_supplemental_for_missing(previous: Option<String>, field: &str, answer: &str) -> String {
    let labeled = format!("For missing field '{}': {}", field.trim(), answer.trim());
    match previous {
        Some(prev) => format!("{prev}\n{labeled}"),
        None => labeled,
    }
}

async fn load_memory_candidates(s: &Session<'_>) -> Result<Vec<MemoryOpCandidate>> {
    let memory_config = s
        .vt_cfg
        .as_ref()
        .map(|cfg| cfg.agent.persistent_memory.clone())
        .unwrap_or_default();
    let matches = list_persistent_memory_candidates(&memory_config, &s.config.workspace)
        .await?
        .unwrap_or_default();
    Ok(matches
        .into_iter()
        .enumerate()
        .map(|(index, entry)| MemoryOpCandidate { id: index, source: entry.source, fact: entry.fact })
        .collect())
}

fn describe_memory_plan(plan: &MemoryOpPlan) -> String {
    plan.facts
        .iter()
        .map(|fact| {
            let topic = match fact.topic {
                vtcode_core::persistent_memory::MemoryPlannedTopic::Preferences => "preferences",
                vtcode_core::persistent_memory::MemoryPlannedTopic::RepositoryFacts => "repository facts",
            };
            format!("- [{}] {}", topic, fact.fact)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn describe_forget_selection(candidates: &[MemoryOpCandidate], plan: &MemoryOpPlan) -> String {
    let selected = plan
        .selected_ids
        .iter()
        .filter_map(|id| candidates.iter().find(|candidate| candidate.id == *id))
        .take(MEMORY_MATCH_PREVIEW_LIMIT)
        .map(|candidate| format!("- [{}] {}", candidate.source, candidate.fact))
        .collect::<Vec<_>>();
    if selected.is_empty() {
        "- No matching notes selected.".to_string()
    } else {
        selected.join("\n")
    }
}

/// Memory questions need the inline UI with no other picker open.
fn can_ask_about_memory(s: &mut Session<'_>, purpose: &str) -> Result<bool> {
    if !s.renderer.supports_inline_ui() {
        return Ok(false);
    }
    if s.model_picker_state.is_some() || s.palette_state.is_some() {
        s.renderer
            .line(MessageStyle::Info, &format!("Close the active picker before {purpose}."))?;
        return Ok(false);
    }
    Ok(true)
}

async fn confirm_memory_action(
    s: &mut Session<'_>,
    title: &str,
    question: String,
    accept: &str,
    accept_detail: &str,
) -> Result<MemoryPromptConfirmation> {
    if !can_ask_about_memory(s, "confirming a memory action")? {
        return Ok(MemoryPromptConfirmation::Unavailable);
    }
    Ok(if s.confirm(title, question, accept, accept_detail).await? {
        MemoryPromptConfirmation::Confirmed
    } else {
        MemoryPromptConfirmation::Cancelled
    })
}

async fn confirm_memory_plan(
    s: &mut Session<'_>,
    title: &str,
    action_label: &str,
    body: &str,
) -> Result<MemoryPromptConfirmation> {
    confirm_memory_action(
        s,
        title,
        format!("Review the normalized memory action below, then confirm.\n\n{body}"),
        &format!("Confirm {action_label}"),
        "Apply the memory change now.",
    )
    .await
}

async fn confirm_memory_cleanup(
    s: &mut Session<'_>,
    status: &vtcode_core::persistent_memory::PersistentMemoryStatus,
) -> Result<MemoryPromptConfirmation> {
    confirm_memory_action(
        s,
        "Cleanup Persistent Memory",
        format!(
            "Persistent memory contains legacy raw prompts or serialized payloads.\n\n- Suspicious facts: {}\n- Suspicious summary lines: {}\n\nRun the one-time cleanup now?",
            status.cleanup_status.suspicious_facts, status.cleanup_status.suspicious_summary_lines
        ),
        "Run cleanup now",
        "Rewrite durable memory through the LLM-assisted normalization path.",
    )
    .await
}

async fn prompt_missing_memory_value(s: &mut Session<'_>, field: &str, prompt: &str) -> Result<Option<String>> {
    if !can_ask_about_memory(s, "entering missing memory details")? {
        return Ok(None);
    }
    s.renderer
        .line(MessageStyle::Info, "VT Code needs one more detail before it can save this memory.")?;
    s.ask_text(TextQuestion {
        title: "Complete Memory Detail",
        question: prompt,
        label: field,
        placeholder: "",
        default: None,
    })
    .await
}

fn respond_to_memory_prompt(s: &mut Session<'_>, input: &str, reply: &str) -> Result<()> {
    display_user_message(&mut s.renderer, input)?;
    s.runtime.state.messages_mut().push(uni::Message::user(input.to_string()));
    s.renderer.line(MessageStyle::Response, reply)?;
    s.runtime
        .state
        .messages_mut()
        .push(uni::Message::assistant(reply.to_string()).with_phase(Some(uni::AssistantPhase::FinalAnswer)));
    reset_inline_input(&s.handle, s.default_placeholder.clone());
    Ok(())
}

mod intent;

use intent::{detect_memory_prompt_intent, extract_memory_clause, normalize_prompt_clause, remember_markers};

#[cfg(test)]
mod tests;
