//! Queued-prompt panel rendering.

use super::*;

impl DesktopView {
    /// Render the queued-message panel: one compact row per entry (oldest
    /// first) with a leading clock icon, the message preview, the wait time,
    /// and per-row actions — pop-to-composer for the newest and remove for
    /// every service-addressed entry. When local entries are missing but the
    /// service reports depth, the authoritative previews render instead so a
    /// non-empty queue is never hidden.
    pub(in crate::desktop::view) fn render_queued_messages(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let count = self.visible_queue_depth();
        let paused = self.queue_is_paused();
        let mut title = rust_i18n::t!("app.composer.queued_count", count = count).to_string();
        if paused {
            title.push_str(" · Paused");
        }
        // (row index, echo id, entry id, prompt) per row, oldest first.
        // Authoritative previews (no local entries) carry no ids: their rows
        // render without actions rather than guessing identity the service
        // has not confirmed.
        let rows: Vec<(usize, Option<String>, Option<String>, String)> =
            if self.prompt_queue.queued_submissions.is_empty() {
                self.prompt_queue
                    .queue_previews
                    .iter()
                    .enumerate()
                    .map(|(index, preview)| (index, None, None, protocol::queue_preview_label(preview)))
                    .collect()
            } else {
                self.prompt_queue
                    .queued_submissions
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| {
                        (
                            index,
                            Some(entry.echo_id.clone()),
                            entry.entry_id.clone(),
                            protocol::queue_preview_label(&entry.prompt),
                        )
                    })
                    .collect()
            };
        let muted = themes::muted_text(&colors);
        let hairline = themes::hairline(colors.popover, colors.foreground);
        div()
            .id("queued-messages")
            .test_support()
            .role(gpui_kit::Role::Status)
            .aria_label(title.clone())
            .w_full()
            .rounded_md()
            .border_1()
            .border_color(hairline)
            .bg(colors.popover)
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            // Header row: the count, plus Resume after a stop. Editing moved inline to each entry
            // so any queued prompt can be changed without popping it to the
            // composer; the count matches the entry cards' content inset
            // (panel px_2 + row px_2), not an intermediate half-step.
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .child(
                        div()
                            .id("queued-messages-title")
                            .test_support()
                            .child(row_title(title, &colors)),
                    )
                    .when(paused, |header| {
                        header.child(
                            desktop_ghost_button("queued-resume")
                                .label("Resume")
                                .tooltip("Run the queued prompts".to_string())
                                .xsmall()
                                .on_click(cx.listener(|view, _, _, cx| view.resume_queue(cx))),
                        )
                    }),
            )
            .children(rows.into_iter().map(|(row_index, echo_id, entry_id, prompt)| {
                let steer_pending = echo_id
                    .as_ref()
                    .is_some_and(|id| self.prompt_queue.steer_pending.contains_key(id));
                let steer_available = self
                    .prompt_queue
                    .queued_submissions
                    .get(row_index)
                    .is_some_and(|entry| !entry.prompt.trim().is_empty() && entry.attachments.is_empty());
                let remove_label = rust_i18n::t!("app.composer.remove_queued").to_string();
                // Each entry reads as one card in a compact stack: its own
                // surface, a hairline boundary, and stable icon/text/action
                // lanes. No age column — the count is the state that matters.
                let card = || {
                    div()
                        .id(queued_row_element_id(row_index, echo_id.as_deref()))
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(hairline)
                        .bg(colors.background)
                };

                // Inline editor for the selected row. Enter commits through
                // the shared input's subscription; Save/Cancel expose the
                // same actions to pointer and keyboard users.
                if self.prompt_queue.editing_queue_echo_id.as_deref() == echo_id.as_deref() {
                    return card()
                        .child(Icon::new(IconName::Pencil).size_3().text_color(muted).into_any_element())
                        .child(
                            Input::new(&self.prompt_queue.queue_edit_input)
                                .id(queued_edit_input_id(row_index, echo_id.as_deref()))
                                .accessibility_id("queued-edit-input")
                                .aria_label("Edit queued prompt".to_string())
                                .flex_1(),
                        )
                        .child(
                            desktop_ghost_button(queued_edit_save_id(row_index, echo_id.as_deref()))
                                .icon(IconName::Check)
                                .accessibility_label("Save prompt".to_string())
                                .tooltip("Save prompt".to_string())
                                .xsmall()
                                .on_click(cx.listener(|view, _, window, cx| view.commit_queue_edit(window, cx))),
                        )
                        .child(
                            desktop_ghost_button(queued_edit_cancel_id(row_index, echo_id.as_deref()))
                                .icon(IconName::X)
                                .accessibility_label("Cancel edit".to_string())
                                .tooltip("Cancel edit".to_string())
                                .xsmall()
                                .on_click(cx.listener(|view, _, window, cx| view.cancel_queue_edit(window, cx))),
                        )
                        .into_any_element();
                }

                let row = card()
                    .child(
                        // Leading status icon: the clock marks the waiting
                        // state without encoding it by color alone.
                        Icon::new(IconName::Clock).size_3().text_color(muted).into_any_element(),
                    )
                    .child(
                        div().min_w_0().flex_1().flex().items_baseline().gap_2().child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_sm()
                                .text_color(colors.foreground)
                                .child(prompt.clone()),
                        ),
                    );

                // Trailing action lane: edit, steer, and remove are icon-only
                // with hover labels. Only service-addressed entries (those
                // with a bound entry id) offer actions: an optimistic row has
                // no wire identity for the service to address yet.
                match (&echo_id, &entry_id) {
                    (_, Some(_)) => row
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    desktop_ghost_button(queued_edit_element_id(row_index, echo_id.as_deref()))
                                        .icon(IconName::Pencil)
                                        .desktop_disabled(steer_pending)
                                        .accessibility_label("Edit prompt".to_string())
                                        .tooltip("Edit prompt".to_string())
                                        .xsmall()
                                        .on_click({
                                            let echo_id = echo_id.clone();
                                            cx.listener(move |view, _, window, cx| {
                                                let Some(echo_id) = echo_id.as_deref() else {
                                                    return;
                                                };
                                                view.start_queue_edit(echo_id, window, cx);
                                            })
                                        }),
                                )
                                .child(
                                    desktop_ghost_button(queued_steer_element_id(row_index, echo_id.as_deref()))
                                        .icon(IconName::ArrowRight)
                                        .loading(steer_pending)
                                        .desktop_disabled(
                                            !steer_available
                                                || !self.running
                                                || !self.prompt_queue.steer_pending.is_empty(),
                                        )
                                        .accessibility_label(if steer_pending {
                                            STEERING_QUEUED_LABEL.clone()
                                        } else {
                                            STEER_INTO_RUNNING_TURN_LABEL.clone()
                                        })
                                        .tooltip(STEER_INTO_RUNNING_TURN_LABEL.clone())
                                        .xsmall()
                                        .on_click({
                                            let echo_id = echo_id.clone();
                                            cx.listener(move |view, _, _, cx| {
                                                let Some(echo_id) = echo_id.as_deref() else {
                                                    return;
                                                };
                                                view.steer_queued_submission(echo_id, cx);
                                            })
                                        }),
                                )
                                .child(
                                    desktop_danger_button(queued_remove_element_id(row_index, echo_id.as_deref()))
                                        .icon(IconName::Trash)
                                        .desktop_disabled(steer_pending)
                                        .accessibility_label(remove_label.clone())
                                        .tooltip(remove_label)
                                        .xsmall()
                                        .on_click({
                                            let echo_id = echo_id.clone();
                                            cx.listener(move |view, _, _, cx| {
                                                let Some(echo_id) = echo_id.as_deref() else {
                                                    return;
                                                };
                                                view.remove_queued_submission(echo_id, cx);
                                            })
                                        }),
                                ),
                        )
                        .into_any_element(),
                    _ => row.into_any_element(),
                }
            }))
    }
}

/// Stable id for the inline editor's input, scoped to its row.
fn queued_edit_input_id(row_index: usize, echo_id: Option<&str>) -> gpui_kit::ElementId {
    gpui_kit::ElementId::named_usize("queued-edit-input", queued_row_discriminator(row_index, echo_id))
}

/// Stable id for the inline editor's Save action.
fn queued_edit_save_id(row_index: usize, echo_id: Option<&str>) -> gpui_kit::ElementId {
    gpui_kit::ElementId::named_usize("queued-edit-save", queued_row_discriminator(row_index, echo_id))
}

/// Stable id for the inline editor's Cancel action.
fn queued_edit_cancel_id(row_index: usize, echo_id: Option<&str>) -> gpui_kit::ElementId {
    gpui_kit::ElementId::named_usize("queued-edit-cancel", queued_row_discriminator(row_index, echo_id))
}

/// Hash the row's stable identity (echo id when bound, slot index fallback)
/// into a bounded usize discriminator, matching `opaque_path_element_id`.
#[expect(
    clippy::cast_possible_truncation,
    reason = "all supported targets are 64-bit, so the u64 hash never truncates"
)]
fn queued_row_discriminator(row_index: usize, echo_id: Option<&str>) -> usize {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    echo_id.map_or(row_index, |echo_id| {
        echo_id.hash(&mut hasher);
        hasher.finish() as usize
    })
}

/// Bounded row element id: local rows echo the client transcript id,
/// authoritative preview rows fall back to their slot index.
fn queued_row_element_id(row_index: usize, echo_id: Option<&str>) -> gpui_kit::ElementId {
    gpui_kit::ElementId::named_usize("queued-row", queued_row_discriminator(row_index, echo_id))
}

/// Bounded remove-action element id, paired with its row.
fn queued_remove_element_id(row_index: usize, echo_id: Option<&str>) -> gpui_kit::ElementId {
    gpui_kit::ElementId::named_usize("queued-remove", queued_row_discriminator(row_index, echo_id))
}

/// Bounded steer-action element id, paired with its row.
pub(in crate::desktop::view) fn queued_steer_element_id(
    row_index: usize,
    echo_id: Option<&str>,
) -> gpui_kit::ElementId {
    gpui_kit::ElementId::named_usize("queued-steer", queued_row_discriminator(row_index, echo_id))
}

/// Bounded edit-action element id, paired with its row.
fn queued_edit_element_id(row_index: usize, echo_id: Option<&str>) -> gpui_kit::ElementId {
    gpui_kit::ElementId::named_usize("queued-edit", queued_row_discriminator(row_index, echo_id))
}
