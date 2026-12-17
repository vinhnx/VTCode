//! Runtime interaction prompts: question stepper, freeform answers, and choice rows.
use super::*;
use gpui_kit::base::ElementExt as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::kbd::Kbd;

/// Highest 1-based digit shortcut. Panels carry at most a handful of rows
/// (tool-loop grants show four); rows past 9 stay clickable and Tab-reachable.
const MAX_DIGIT_SHORTCUT: usize = 9;

/// Clamped wizard step for the current interaction state.
fn visible_step_index(interaction: &InteractionRequest, step_index: usize) -> usize {
    step_index.min(interaction.steps.len().saturating_sub(1))
}

/// Rows the user actually sees: the active wizard step's options for
/// multi-step questions, else the first step's (or top-level) choice list.
/// Render, the digit shortcuts, and the immediate Confirm path share this so
/// numbers, highlight, and submission always agree on the same rows.
pub(super) fn visible_choices(interaction: &InteractionRequest, step_index: usize) -> &[InteractionChoice] {
    if interaction.kind == protocol::InteractionKind::Question && !interaction.steps.is_empty() {
        let step_index = visible_step_index(interaction, step_index);
        match interaction.steps.get(step_index) {
            Some(step) => &step.choices,
            None => &[],
        }
    } else if let Some(step) = interaction.steps.first() {
        &step.choices
    } else {
        &interaction.choices
    }
}

/// Multi-step question prompts render the wizard (stepper + Previous/Next);
/// every other prompt is an immediate select-then-confirm panel.
pub(super) fn is_wizard_interaction(interaction: &InteractionRequest) -> bool {
    interaction.kind == protocol::InteractionKind::Question && !interaction.steps.is_empty()
}

/// 1-based digit chip for rows inside the shortcut range.
fn digit_shortcut(choice_index: usize) -> Option<usize> {
    (choice_index < MAX_DIGIT_SHORTCUT).then_some(choice_index + 1)
}

/// A detail that is exactly one `` `$ ...` `` span is the tool call under
/// review: return the shell source so it renders highlighted. Anything else
/// (prose, mixed spans) stays on its own path.
fn shell_command_span(detail: &str) -> Option<&str> {
    let inner = detail.trim().strip_prefix("`$")?.strip_suffix('`')?;
    let command = inner.trim_start();
    (!command.is_empty()).then_some(command)
}

/// One supporting line under the title.
///
/// Prose keeps the plain themed paragraph (first-line hierarchy intact); a
/// lone `` `$ ...` `` span renders as a highlighted `sh` block and any other
/// backtick content as inline Markdown, so tool calls never show raw ticks.
/// Parsing goes through [`prepared_markdown`], whose
/// content key keeps repeated frames over an unchanged detail parse-free
/// (unlike the transcript, which prepares streaming rows at ingestion).
/// Every wrapper clamps to the panel width: `min_w_0` breaks the flex
/// min-content chain that otherwise shoves trailing content past the card
/// edge, and `overflow_x_hidden` clips unbreakable paint instead of the
/// layout. Clipping only the horizontal axis matters: `overflow_hidden` made
/// the wrapper a zero-height flex item inside the capped, height-constrained
/// interaction body, so wrapped prose (and whole details on a crowded panel)
/// got sliced off at the top. `flex_shrink_0` keeps every detail at its
/// natural height; overflow scrolls the body instead of hiding the message.
/// Markdown details use [`interaction_markdown_style`], whose code blocks grow
/// to their natural height as well: the body owns the only vertical scroll, so
/// a long command never nests a second scroll region taller than the body's
/// cap, which the body mask would slice mid-line above its bottom border.
fn render_interaction_detail(detail: &str, detail_index: usize, first: bool, cx: &App) -> AnyElement {
    let colors = cx.theme().colors;
    let wrapper = div()
        .id(format!("interaction-detail-{detail_index}"))
        .test_support()
        .w_full()
        .min_w_0()
        .max_w_full()
        .flex_shrink_0()
        .overflow_x_hidden();
    if let Some(command) = shell_command_span(detail) {
        let mut fenced = String::with_capacity(command.len().saturating_add(8));
        fenced.push_str("```sh\n");
        fenced.push_str(command);
        fenced.push_str("\n```");
        let prepared = prepared_markdown(&gpui_kit::SharedString::from(fenced));
        return wrapper
            .role(gpui_kit::Role::Label)
            .aria_label(format!("Command: {}", prepared.accessible_text))
            .child(render_markdown_with_style(
                format!("interaction-detail-code-{detail_index}"),
                prepared.markdown,
                false,
                interaction_markdown_style(cx),
            ))
            .into_any_element();
    }
    if detail.contains('`') {
        let prepared = prepared_markdown(&gpui_kit::SharedString::from(detail));
        return wrapper
            .role(gpui_kit::Role::Label)
            .aria_label(prepared.accessible_text.clone())
            .child(render_markdown_with_style(
                format!("interaction-detail-md-{detail_index}"),
                prepared.markdown,
                false,
                interaction_markdown_style(cx),
            ))
            .into_any_element();
    }
    wrapper
        .text_sm()
        .text_color(if first {
            colors.foreground
        } else {
            themes::muted_text(&colors)
        })
        .child(detail.to_string())
        .into_any_element()
}

/// One selectable option card: label, inline description, digit chip.
struct ChoiceCard<'a> {
    element_id: String,
    choice: &'a InteractionChoice,
    /// 1-based position for assistive technology.
    position: usize,
    total: usize,
    checked: bool,
    /// 1-based digit shortcut chip; `None` past [`MAX_DIGIT_SHORTCUT`] or
    /// while a freeform answer owns the panel's keys.
    digit: Option<usize>,
    step_index: usize,
}

impl DesktopView {
    pub(super) fn render_interaction(
        &self,
        interaction: &InteractionRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = cx.theme().colors;
        let submitting =
            self.interaction_panel.pending_interaction_response.as_deref() == Some(interaction.interaction_id.as_str());
        let is_question = interaction.kind == protocol::InteractionKind::Question;
        let is_wizard = is_wizard_interaction(interaction);
        let step_index = visible_step_index(interaction, self.interaction_panel.interaction_step_index);
        // A visible freeform answer owns every keystroke: typing digits must
        // never commit a row, so panel shortcuts stay off while it renders.
        let freeform_visible = is_question && interaction.steps.get(step_index).is_some_and(|step| step.allow_freeform);
        // Approvals keep the marker icon; plain choices stay neutral so the
        // marker keeps meaning "review carefully".
        let is_approval =
            matches!(interaction.kind, protocol::InteractionKind::Approval | protocol::InteractionKind::PlanApproval);
        let mut panel = div()
            .id("runtime-interaction")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(interaction.title.clone())
            .track_focus(&self.interaction_panel.interaction_focus)
            .w_full()
            .max_w(px(self.content_width()))
            .flex()
            .flex_col()
            .gap_2()
            .rounded_lg()
            .bg(colors.popover)
            .border_1()
            .border_color(themes::soft_edge_color(&colors))
            .p_4();
        // Questionnaire order: progress eyebrow, title, description. The
        // panel is one framed card; approvals keep the marker icon so the
        // severity never rests on color alone, but no longer wash the
        // whole surface in warning tint. Choice rows stay borderless
        // inside the frame (no nested cards): selection reads through
        // the checked wash. A one-item counter restates the title
        // without aiding navigation, so the eyebrow renders only for
        // genuine multi-step flows.
        if is_wizard && interaction.steps.len() > 1 {
            let counter =
                rust_i18n::t!("app.interaction.step_counter", n = step_index + 1, total = interaction.steps.len())
                    .to_string();
            panel = panel.child(
                div()
                    .id("question-step-counter")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(counter.clone())
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(counter),
            );
        }
        // No title-row dismiss: Cancel request and Esc own cancellation,
        // matching the consent modals (full-access, running-switch).
        panel = panel.child(
            div()
                .id("interaction-title-row")
                .test_support()
                .flex()
                .items_center()
                .gap_2()
                .when(is_approval, |row| {
                    row.child(
                        div()
                            .id("interaction-approval-marker")
                            .test_support()
                            .flex_shrink_0()
                            .child(Icon::new(IconName::TriangleAlert).text_color(colors.warning)),
                    )
                })
                .child(div().flex_1().min_w_0().child(panel_title(interaction.title.clone(), &colors))),
        );
        // The first detail line carries the decision facts; the rest recede as
        // supporting metadata. Details, plan proposal, live status, stepper,
        // and choice rows all live in one scroll region capped below the
        // palette list height: a long interaction scrolls inside its frame
        // instead of stretching the composer, while the header and the
        // decision row stay pinned. Details nest no vertical scroll of their
        // own, so wheel input and the only scrollbar belong to this region.
        let mut body = div()
            .id("interaction-body")
            .w_full()
            .min_h_0()
            .lock_scroll_axis()
            .test_support()
            .max_h(px(360.))
            .flex()
            .flex_col()
            .gap_2()
            .track_scroll(&self.interaction_panel.interaction_scroll)
            .overflow_y_scroll()
            .vertical_scrollbar(&self.interaction_panel.interaction_scroll)
            .pr_1();
        for (detail_index, detail) in interaction.details.iter().enumerate() {
            body = body.child(render_interaction_detail(detail, detail_index, detail_index == 0, cx));
        }
        // The details are the collapsed preview; the toggle below reveals the
        // full proposal in the shared viewer before the choice rows, Edit plan
        // signals the service to open its editor, and the icon button opens
        // the same viewer in the inspector side panel.
        if has_viewable_plan_markdown(interaction.plan_markdown.as_deref()) {
            let expanded = self.interaction_panel.interaction_plan_expanded;
            let toggle_label = if expanded {
                rust_i18n::t!("app.interaction.hide_full_plan").to_string()
            } else {
                rust_i18n::t!("app.interaction.show_full_plan").to_string()
            };
            let open_label = rust_i18n::t!("app.interaction.open_in_inspector").to_string();
            let edit_label = rust_i18n::t!("app.interaction.edit_plan").to_string();
            body = body.child(
                div()
                    .id("interaction-plan-row")
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .child(
                        desktop_ghost_button("interaction-plan-toggle")
                            .label(toggle_label.clone())
                            .accessibility_label(toggle_label)
                            .toggled(expanded)
                            .child(transcript_chevron_lane(expanded))
                            .small()
                            .desktop_disabled(submitting)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.interaction_panel.interaction_plan_expanded.toggle();
                                cx.notify();
                            })),
                    )
                    .child(
                        desktop_ghost_button("interaction-plan-edit")
                            .label(edit_label.clone())
                            .accessibility_label(edit_label)
                            .icon(IconName::Pencil)
                            .small()
                            .desktop_disabled(submitting)
                            .on_click(cx.listener(|view, _, _, cx| view.submit_interaction_hotkey(cx))),
                    )
                    .child(
                        desktop_ghost_button("interaction-plan-open-inspector")
                            .icon(IconName::PanelRight)
                            .accessibility_label(open_label.clone())
                            .tooltip(open_label)
                            .small()
                            .desktop_disabled(submitting)
                            .on_click(cx.listener(|view, _, _, cx| view.open_inspector_tab(InspectorTab::Plan, cx))),
                    ),
            );
            if expanded && let Some(markdown) = interaction.plan_markdown.as_deref() {
                body = body.child(render_markdown_view(
                    "interaction-plan-proposal".to_string(),
                    markdown.into(),
                    MarkdownViewHeight::Panel,
                    cx,
                ));
            }
        }
        if submitting {
            let (status_aria, status_text) = if self.interaction_panel.interaction_edit_pending {
                (
                    rust_i18n::t!("app.interaction.editing_plan_aria").to_string(),
                    rust_i18n::t!("app.interaction.editing_plan").to_string(),
                )
            } else {
                (
                    rust_i18n::t!("app.interaction.sending_aria").to_string(),
                    rust_i18n::t!(i18n::COMPOSER_SENDING_DECISION).to_string(),
                )
            };
            body = body.child(
                div()
                    .id("interaction-response-status")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(status_aria)
                    .text_sm()
                    .child(status_text),
            );
        }
        if !freeform_visible {
            panel = panel.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let modifiers = &event.keystroke.modifiers;
                if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
                    return;
                }
                let Some(interaction) = this.interaction_panel.interaction.clone() else {
                    return;
                };
                if this.interaction_panel.pending_interaction_response.as_deref()
                    == Some(interaction.interaction_id.as_str())
                {
                    return;
                }
                let pressed = event.keystroke.key.as_str();
                if pressed == key::ESCAPE {
                    cx.stop_propagation();
                    this.submit_interaction(Vec::new(), true, window, cx);
                    return;
                }
                // Up/Down move the highlight over the visible choices. They
                // reuse the pointer-selection state, so the checked row and
                // the Confirm button always agree; digits still commit at once.
                if matches!(key::Named::parse(pressed), Some(key::Named::Up | key::Named::Down))
                    && !interaction
                        .steps
                        .get(this.interaction_panel.interaction_step_index)
                        .is_some_and(|step| step.multi_select)
                {
                    cx.stop_propagation();
                    this.move_interaction_choice(pressed == key::DOWN, window, cx);
                    return;
                }
                if pressed.len() != 1 {
                    return;
                }
                let Some(digit @ b'1'..=b'9') = pressed.as_bytes().first().copied() else {
                    return;
                };
                let choice_index = (digit - b'1') as usize;
                let step_index = visible_step_index(&interaction, this.interaction_panel.interaction_step_index);
                if let Some(choice) = visible_choices(&interaction, step_index).get(choice_index) {
                    let choice_id = choice.id.clone();
                    cx.stop_propagation();
                    if is_wizard_interaction(&interaction) {
                        this.choose_interaction_option(step_index, choice_id, window, cx);
                    } else {
                        // Digits keep their immediate-commit contract; only
                        // mouse clicks became select-then-confirm.
                        this.submit_interaction(vec![choice_id], false, window, cx);
                    }
                }
            }));
        }

        let step_choices = visible_choices(interaction, step_index);
        // A one-item stepper restates the title and counter without aiding
        // navigation, so progress renders only for genuine multi-step flows.
        if is_wizard && interaction.steps.len() > 1 {
            let steps = interaction.steps.iter().enumerate().map(|(index, step)| {
                let title = if step.title.trim().is_empty() {
                    rust_i18n::t!("app.interaction.step_fallback", n = index + 1).to_string()
                } else {
                    step.title.clone()
                };
                StepperItem::new().child(div().min_w_0().max_w_full().truncate().child(title))
            });
            body = body.child(
                div()
                    .id("interaction-question-progress")
                    .test_support()
                    .role(gpui_kit::Role::Group)
                    .aria_label(rust_i18n::t!("app.interaction.progress_aria").to_string())
                    .w_full()
                    .child(
                        div()
                            .id("interaction-question-stepper")
                            .test_support()
                            .role(gpui_kit::Role::List)
                            .aria_label(rust_i18n::t!("app.interaction.steps_aria").to_string())
                            .w_full()
                            .child(
                                Stepper::new("interaction-question-steps")
                                    .small()
                                    .w_full()
                                    .selected_index(step_index)
                                    .disabled(true)
                                    .items(steps),
                            ),
                    ),
            );
        }

        if is_wizard {
            if let Some(step) = interaction.steps.get(step_index) {
                body = body.child(self.render_question_step(step, step_index, window, cx));
            }
        } else {
            let choices = step_choices;
            // The highlight is the mouse selection when set, else the service
            // default — the same row Confirm submits.
            let effective_id = self.effective_immediate_choice_id();
            let effective_index = effective_id
                .as_deref()
                .and_then(|id| choices.iter().position(|choice| choice.id == id));
            let total = choices.len();
            *self.interaction_panel.interaction_choice_bounds.borrow_mut() = vec![None; total];
            let mut options = div()
                .id("interaction-choice-options")
                .test_support()
                .role(gpui_kit::Role::RadioGroup)
                .aria_label(interaction.title.clone())
                .w_full()
                .flex()
                .flex_col()
                .gap_2();
            for (choice_index, choice) in choices.iter().enumerate() {
                options = options.child(self.interaction_choice_row(
                    choice_index,
                    self.render_choice(choice, choice_index, total, effective_index, cx),
                ));
            }
            body = body.child(options);
        }
        panel = panel.child(body);

        // The hint promises digit shortcuts, so it renders only where rows
        // exist to choose and no freeform answer owns the keys.
        if !freeform_visible && !step_choices.is_empty() {
            panel = panel.child(
                div()
                    .id("interaction-keyboard-hint")
                    .test_support()
                    .text_xs()
                    .text_color(themes::muted_text(&colors))
                    .child(rust_i18n::t!("app.interaction.choice_hint").to_string()),
            );
        }

        panel.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                // The decision row is its own group, not another option:
                // one extra step over the panel gap lands it on the lg rung.
                .mt_2()
                .child(
                    desktop_secondary_button("cancel-interaction")
                        .label(rust_i18n::t!("app.interaction.cancel_request").to_string())
                        .desktop_disabled(submitting)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.submit_interaction(Vec::new(), true, window, cx)),
                        ),
                )
                .when(!is_wizard && !step_choices.is_empty(), |row| {
                    // Immediate choices commit nothing on their own: activating
                    // the checked card is a no-op, so the highlighted row
                    // needs an explicit default commitment next to Cancel.
                    row.child(
                        desktop_primary_button("confirm-interaction")
                            .desktop_disabled(submitting)
                            .label(rust_i18n::t!("app.interaction.confirm").to_string())
                            .on_click(cx.listener(|this, _, window, cx| this.confirm_immediate_choice(window, cx))),
                    )
                })
                .when(is_wizard, |row| {
                    row.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .when(self.interaction_panel.interaction_step_index > 0, |row| {
                                row.child(
                                    desktop_secondary_button("previous-question")
                                        .label(rust_i18n::t!("app.interaction.previous").to_string())
                                        .icon(IconName::ChevronLeft)
                                        .desktop_disabled(submitting)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.show_interaction_step(
                                                this.interaction_panel.interaction_step_index.saturating_sub(1),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                            })
                            .child(
                                desktop_primary_button("continue-question")
                                    .desktop_disabled(submitting)
                                    .label(
                                        if self.interaction_panel.interaction_step_index + 1 == interaction.steps.len()
                                        {
                                            rust_i18n::t!("app.interaction.submit_answers").to_string()
                                        } else {
                                            rust_i18n::t!("app.interaction.next_question").to_string()
                                        },
                                    )
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.advance_interaction_step(window, cx)),
                                    ),
                            ),
                    )
                }),
        )
    }

    /// Wraps one choice row with paint-time bounds capture, keyed by its
    /// index in `visible_choices` (render, digit shortcuts, and the Up/Down
    /// highlight all share that list, so indices always agree). Keyboard
    /// Up/Down reads the captured bounds to keep the highlighted row inside
    /// the capped scroll region — see `DesktopView::reveal_interaction_choice`.
    fn interaction_choice_row(&self, index: usize, row: impl IntoElement) -> AnyElement {
        let rows = self.interaction_panel.interaction_choice_bounds.clone();
        div()
            .w_full()
            .min_w_0()
            .on_prepaint(move |bounds, _, _| {
                if let Some(slot) = rows.borrow_mut().get_mut(index) {
                    *slot = Some(bounds);
                }
            })
            .child(row)
            .into_any_element()
    }
}

mod choices;

#[cfg(test)]
mod tests;
