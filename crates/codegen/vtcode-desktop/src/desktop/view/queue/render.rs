//! Queued-prompt panel rendering.

use super::super::composer_stack::{STACK_LINE, stack_frame, stack_label, stack_lane};
use super::*;

impl DesktopView {
    /// Render the queue row of the composer stack, in the frame of the goal row:
    /// the count, the actions on the whole queue, and below them one line per
    /// entry, oldest first, with edit, steer, and remove. Collapsed, the first
    /// line names the prompt that runs next. When local entries are missing but the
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
        let collapsed = self.prompt_queue.collapsed;
        let next = rows.first().filter(|_| collapsed).map(|(.., prompt)| prompt.clone());
        let (toggle_label, toggle_icon) = if collapsed {
            ("Expand queue", IconName::Maximize2)
        } else {
            ("Collapse queue", IconName::Minimize2)
        };
        let header = div()
            .w_full()
            .flex()
            .items_start()
            .gap_2()
            .child(stack_lane().child(Icon::new(IconName::Clock).size_4().text_color(muted)))
            .child(stack_label("queued-messages-title", title.clone(), &colors))
            .child(
                div()
                    .id("queued-messages-next")
                    .test_support()
                    .min_w_0()
                    .flex_1()
                    .text_sm()
                    .text_color(muted)
                    .children(next.map(|next| stack_lane().w_full().child(div().truncate().child(next)))),
            )
            .child(
                stack_lane().child(
                    desktop_danger_button("queued-clear")
                        .icon(IconName::Trash)
                        .accessibility_label("Clear queue")
                        .tooltip("Clear queue")
                        .xsmall()
                        .on_click(cx.listener(|view, _, _, cx| view.clear_queue(cx))),
                ),
            )
            .when(paused, |header| {
                header.child(
                    stack_lane().child(
                        desktop_ghost_button("queued-resume")
                            .icon(IconName::Play)
                            .accessibility_label("Run the queued prompts")
                            .tooltip("Run the queued prompts")
                            .xsmall()
                            .on_click(cx.listener(|view, _, _, cx| view.resume_queue(cx))),
                    ),
                )
            })
            .child(
                stack_lane().child(
                    desktop_ghost_button("queued-collapse")
                        .icon(toggle_icon)
                        .accessibility_label(toggle_label)
                        .aria_expanded(!collapsed)
                        .tooltip(toggle_label)
                        .xsmall()
                        .on_click(cx.listener(|view, _, _, cx| view.toggle_queue_collapsed(cx))),
                ),
            );
        let rows = if collapsed { Vec::new() } else { rows };
        stack_frame("queued-messages", title, &colors)
            .flex()
            .flex_col()
            .child(header)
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
                // Entries hang under the count: their text starts where the
                // label does, and their actions end where the row's do.
                let line = || {
                    div()
                        .id(queued_row_element_id(row_index, echo_id.as_deref()))
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_h(STACK_LINE)
                        .child(div().flex_none().size_4())
                };

                // Inline editor for the selected row. Enter commits through
                // the shared input's subscription; Save/Cancel expose the
                // same actions to pointer and keyboard users.
                if self.prompt_queue.editing_queue_echo_id.as_deref() == echo_id.as_deref() {
                    return line()
                        .child(
                            Input::new(&self.queue_edit_input)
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

                let row = line().child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_sm()
                        .text_color(muted)
                        .child(prompt.clone()),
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
                                .gap_2()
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
