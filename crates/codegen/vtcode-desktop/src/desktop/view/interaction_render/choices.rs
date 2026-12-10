//! Question-step and choice-card rendering for the interaction panel.

use super::*;

impl DesktopView {
    pub(super) fn render_question_step(
        &self,
        step: &InteractionStep,
        index: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let selected_choice_id = self
            .interaction_panel
            .interaction_choice_ids
            .get(index)
            .and_then(Option::as_deref);
        let selected_choice_index =
            selected_choice_id.and_then(|selected| step.choices.iter().position(|choice| choice.id == selected));
        *self.interaction_panel.interaction_choice_bounds.borrow_mut() = vec![None; step.choices.len()];
        let choice_radios = step.choices.iter().enumerate().map(|(choice_index, choice)| {
            if step.multi_select {
                let id = choice.id.clone();
                let checked = self
                    .interaction_panel
                    .interaction_choice_groups
                    .get(index)
                    .is_some_and(|ids| ids.contains(&id));
                return div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        Checkbox::new(format!("interaction-checkbox-{id}"))
                            .label(choice.label.clone())
                            .checked(checked)
                            .disabled(self.interaction_panel.pending_interaction_response.is_some())
                            .on_change(cx.listener(move |this, _: &bool, window, cx| {
                                this.choose_interaction_option(index, id.clone(), window, cx)
                            })),
                    )
                    .when_some(choice.description.clone(), |row, description| {
                        row.child(div().text_sm().child(description))
                    })
                    .into_any_element();
            }
            self.interaction_choice_row(
                choice_index,
                self.render_choice_card(
                    ChoiceCard {
                        // Element identity follows the choice id, not its slot:
                        // steps can swap/reorder choices, and keyed row state
                        // (hover) must follow the choice. Position/digit/bounds
                        // stay positional by design (aria set position, digit
                        // shortcut, prepaint bounds) — see `interaction_choice_row`.
                        element_id: format!("interaction-question-choice-{}", choice.id),
                        choice,
                        position: choice_index + 1,
                        total: step.choices.len(),
                        checked: selected_choice_index == Some(choice_index),
                        digit: if step.allow_freeform {
                            None
                        } else {
                            digit_shortcut(choice_index)
                        },
                        step_index: index,
                    },
                    cx,
                ),
            )
        });
        let options = div()
            .id("interaction-question-options")
            .test_support()
            .role(if step.multi_select {
                gpui_kit::Role::Group
            } else {
                gpui_kit::Role::RadioGroup
            })
            .aria_label(step.question.clone())
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .children(choice_radios);
        // The step counter lives in the panel header eyebrow now; the step
        // itself starts at its question.
        let mut content = div().w_full().flex().flex_col().gap_2();
        content = content.child(div().font_medium().child(step.question.clone()));
        if !step.choices.is_empty() {
            content = content.child(options);
        }
        if step.allow_freeform {
            // The panel owns the popover surface, so the answer box drops to
            // the base background to stay distinct. The wrapper stays
            // borderless: the Textarea already paints its own input border,
            // and disabling that would also drop its focus ring.
            content = content.child(
                div().w_full().rounded_md().bg(colors.background).p_2().child(
                    Textarea::new(&self.question_answer)
                        .accessibility_id("question-answer")
                        .aria_label(
                            step.freeform_label
                                .as_deref()
                                .map(str::trim)
                                .filter(|label| !label.is_empty())
                                .map(ToString::to_string)
                                .unwrap_or_else(|| rust_i18n::t!("app.interaction.your_answer").to_string()),
                        )
                        .when(self.interaction_panel.pending_interaction_response.is_some(), |input| {
                            input.cursor_default()
                        })
                        .when(self.interaction_panel.pending_interaction_response.is_none(), |input| {
                            input.cursor_text()
                        })
                        .disabled(self.interaction_panel.pending_interaction_response.is_some())
                        .bg(colors.background)
                        .h(gpui_kit::rems(4.5)),
                ),
            );
        }
        content.into_any_element()
    }

    /// One selectable option row shared by question steps and immediate
    /// choices: plain label, Recommended pill, inline description,
    /// trailing digit chip.
    pub(super) fn render_choice_card(&self, card: ChoiceCard<'_>, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        // The visual label stays plain: the recommendation becomes a pill
        // below it, while screen readers keep hearing the combined
        // announcement on the row itself.
        let accessible_label = if card.choice.recommended {
            rust_i18n::t!("app.interaction.recommended", label = card.choice.label.as_str()).to_string()
        } else {
            card.choice.label.clone()
        };
        let disabled = self.interaction_panel.pending_interaction_response.is_some();
        let mut radio = Radio::new(card.element_id)
            .label(card.choice.label.clone())
            .accessibility_label(accessible_label)
            .checked(card.checked)
            .disabled(disabled)
            .w_full()
            .p_3()
            .rounded_md()
            // Borderless rows inside the framed panel: rest is transparent
            // and checked keeps the primary wash. Kit Radio owns no hover
            // state, so unchecked rows borrow a lighter cut of that wash:
            // rest, hover, and checked still read as three distinct rungs.
            // Disabled and checked rows stay put — selection and
            // submission already speak.
            .when(card.checked, |radio| radio.bg(colors.primary.opacity(0.08)))
            .when(!disabled && !card.checked, |radio| radio.hover(|hover| hover.bg(colors.primary.opacity(0.04))));
        let choice_id = card.choice.id.clone();
        let step_index = card.step_index;
        radio = radio
            .aria_position_in_set(card.position)
            .aria_size_of_set(card.total)
            .on_change(cx.listener(move |this, checked: &bool, window, cx| {
                if *checked {
                    this.choose_interaction_option(step_index, choice_id.clone(), window, cx);
                }
            }));
        if card.choice.recommended {
            // Tag is RenderOnce and cannot carry `.test_support()`, so the
            // wrapper owns the test identity (domain-derived choice id).
            // The pill sits on the checked/hover wash seats, where the
            // outline default (`muted_foreground`) drops below AA — like
            // every other row copy, it uses `muted_text` instead (pinned
            // by recommended_pill_holds_contrast_on_washed_rows).
            radio = radio.child(
                div()
                    .id(format!("choice-recommended-{}", card.choice.id))
                    .test_support()
                    .w_full()
                    .flex()
                    .items_center()
                    .child(
                        Tag::secondary()
                            .outline()
                            .small_floor()
                            .text_color(themes::muted_text(&colors))
                            .child(rust_i18n::t!("app.interaction.recommended_badge").to_string()),
                    ),
            );
        }
        // Decision-critical descriptions stay fully visible (never truncated,
        // never tooltip-only); the digit chip trails in its own lane. The row
        // breaks the flex min-content chain (`min_w_0`) so a long command in
        // the description cannot shove the chip past the card edge; the chip
        // itself never shrinks and unbreakable paint clips inside the text
        // instead of escaping the layout.
        if card.choice.description.is_some() || card.digit.is_some() {
            let mut row = div()
                .id(format!("choice-desc-{}", card.choice.id))
                .test_support()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .gap_2();
            match card.choice.description.as_ref() {
                Some(description) => {
                    row = row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .max_w_full()
                            .flex_shrink_0()
                            .overflow_x_hidden()
                            .text_sm()
                            .text_color(themes::muted_text(&colors))
                            .child(description.clone()),
                    );
                }
                None => {
                    row = row.child(div().flex_1());
                }
            }
            if let Some(digit) = card.digit
                && let Ok(keystroke) = gpui_kit::Keystroke::parse_with_os(&digit.to_string(), cx.platform_info().os)
            {
                row = row.child(
                    div()
                        .id(format!("choice-digit-{}", card.choice.id))
                        .test_support()
                        .flex_shrink_0()
                        .child(Kbd::new(keystroke).outline()),
                );
            }
            radio = radio.child(row);
        }
        radio.into_any_element()
    }

    pub(super) fn render_choice(
        &self,
        choice: &InteractionChoice,
        choice_index: usize,
        total_choices: usize,
        selected_index: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_choice_card(
            ChoiceCard {
                element_id: format!("choice-{}", choice.id),
                choice,
                position: choice_index + 1,
                total: total_choices,
                checked: selected_index == Some(choice_index),
                digit: digit_shortcut(choice_index),
                step_index: 0,
            },
            cx,
        )
    }
}
