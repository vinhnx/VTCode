//! Composer panel: draft input, attachments, model/policy actions, send/cancel.

use super::*;
use gpui_kit::base::ElementExt as _;

/// Minimum rows the composer always gives the draft. A draft that needs more
/// engages the tall surface instead of squeezing the text.
pub(super) const COMPOSER_MIN_LINES: usize = 5;
/// Row count of the tall editing surface, regardless of draft length.
pub(super) const COMPOSER_EXPANDED_LINES: usize = 16;
/// Conversation-column width at which all composer action labels fit on one
/// row. Below this rem-scaled budget the footer keeps its wrapped fallback.
const SINGLE_ROW_FOOTER_MIN_REMS: f32 = 40.;
/// Minimum trailing cluster width: model label, effort, and send/cancel.
const FOOTER_TRAILING_MIN_REMS: f32 = 15.;
/// Cap for the shrink-wrapped model button: long labels truncate at this
/// width instead of pushing effort/send off the row. The button never grows
/// past its label — its caret layout is `justify_between`, so a stretched
/// pill would detach the caret from the label.
const COMPOSER_MODEL_MAX_WIDTH_PX: f32 = 336.;

/// The composer trigger pills whose popups anchor to them. Each pill
/// records its window-space bounds at prepaint (see
/// [`DesktopView::composer_trigger_pill`]); the popup renderer reads the
/// entry for the open palette kind.
#[derive(Clone, Copy, Default)]
pub(in crate::desktop::view) struct ComposerPillBounds {
    attach: Option<gpui_kit::Bounds<Pixels>>,
    model: Option<gpui_kit::Bounds<Pixels>>,
    effort: Option<gpui_kit::Bounds<Pixels>>,
    mode: Option<gpui_kit::Bounds<Pixels>>,
    policy: Option<gpui_kit::Bounds<Pixels>>,
}

/// Identifies a composer trigger pill for bounds capture.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::desktop::view) enum ComposerPill {
    Attach,
    Model,
    Effort,
    Mode,
    Policy,
}

impl ComposerPillBounds {
    fn set(&mut self, pill: ComposerPill, bounds: gpui_kit::Bounds<Pixels>) {
        match pill {
            ComposerPill::Attach => self.attach = Some(bounds),
            ComposerPill::Model => self.model = Some(bounds),
            ComposerPill::Effort => self.effort = Some(bounds),
            ComposerPill::Mode => self.mode = Some(bounds),
            ComposerPill::Policy => self.policy = Some(bounds),
        }
    }

    /// Bounds of the attachment trigger, whose picker is not a palette kind.
    pub(in crate::desktop::view) fn attach(&self) -> Option<gpui_kit::Bounds<Pixels>> {
        self.attach
    }

    /// Bounds for the open palette kind, when that kind is pill-owned.
    pub(in crate::desktop::view) fn for_kind(&self, kind: &PaletteKind) -> Option<gpui_kit::Bounds<Pixels>> {
        match kind {
            PaletteKind::Models => self.model,
            PaletteKind::ModelOptions => self.effort,
            PaletteKind::Modes => self.mode,
            PaletteKind::Permissions => self.policy,
            _ => None,
        }
    }
}

impl DesktopView {
    pub(super) fn render_composer(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        // Expansion is derived from the live draft, not from an edit event:
        // programmatic drafts and width changes take the same path as typing.
        let (composer_expanded, composer_auto_expanded) = self.composer_expansion(cx);
        // The accent ring turns the otherwise borderless composer into a
        // contained surface. Its content must then inset from the ring so the
        // draft and the action row clear the border and its rounded corners.
        let composer_highlighted = self.computer_use_running() || composer_auto_expanded;
        // Borderless on the transcript spine: the panel carries no horizontal
        // pad of its own, so the draft starts exactly where assistant body
        // text starts. The outer centering wrapper below owns the narrow-
        // window edge inset (mirroring the scroller's row wrapper).
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            // Keep the bottom inset tight: the block addon and the group add
            // their own padding below the button row, so a roomy panel pad
            // here reads as dead space under the composer.
            .pb_2()
            .pt_2()
            // Zen tightens the bottom pad by the step the composer group
            // loosens below, so the bottom inset matches normal mode
            // instead of shrinking with the column.
            .when(self.pane_layout.zen_mode, |panel| panel.pb_3());
        if let Some(attachments) = self.composer_attachments(cx) {
            panel = panel.child(attachments);
        }
        if let Some(card) = self.composer_first_submission_card(colors, cx) {
            panel = panel.child(card);
        }
        let composer_size = gpui_kit::component::Size::default();
        let input = self.composer_input(window, cx, composer_expanded);

        if let Some(card) = self.composer_retained_draft(colors, cx) {
            panel = panel.child(card);
        }

        // Hide a card left over from a previous selection: reopening via the
        // button, `/cli`, or the palette refreshes it for the current thread.
        if let Some(handoff) = self.cli_handoff.as_ref()
            && self.selected_session_id.as_deref() == Some(handoff.session_id.as_str())
        {
            panel = panel.child(self.render_cli_handoff_card(handoff, cx));
        }
        if self.queue_panel_state() == QueuePanelState::Entries {
            panel = panel.child(self.render_queued_messages(cx));
        }
        if let Some(error) = self.error.as_ref() {
            panel = panel.child(error_alert("composer-error", error.clone(), &colors));
        }
        if let Some(interaction) = self.interaction_panel.interaction.clone() {
            panel = panel.child(self.render_interaction(&interaction, window, cx));
        }

        let draft_ready = !self.composer_panel.composer.read(cx).value().trim().is_empty();
        let composer_gates_open = self.workspace_permission_ready()
            && !self.attachment_panel.attachments_picker_open
            && self.submissions.retained_submission.is_none();
        let can_submit = self.session_change_idle() && composer_gates_open && draft_ready;
        // The running-tolerant twin of `can_submit`: a running turn queues
        // behind it instead of blocking, so the queue commit enables under
        // the same gates that let a submit through mid-turn.
        let can_queue = self.submit_allowed() && composer_gates_open && draft_ready;
        // Below this rem-scaled budget the fixed labels and model suffix cannot
        // all stay legible on one line. Keep the original wrapped fallback for
        // narrow windows and large accessibility text sizes.
        let single_row_footer =
            self.conversation_column_width(window) >= SINGLE_ROW_FOOTER_MIN_REMS * window.rem_size().as_f32();
        let buttons =
            self.composer_footer(cx, composer_expanded, can_submit, can_queue, draft_ready, single_row_footer);
        // Composer popups mount at the panel level (mounting inside a
        // trigger pill's subtree detaches the popup's focus trap) and anchor
        // to their trigger pill's recorded bounds — see palette_render's
        // `attach` placement and `composer_trigger_pill`.
        if self.palette_panel.palette_kind.is_composer_popup()
            && let Some(state) = self.palette_panel.palette.clone()
        {
            panel = panel.child(self.render_command_palette(state, window, cx));
        }
        // The attachment picker is a composer-anchored popover, sibling to
        // the palette popups so it docks above the input the same way.
        if self.attachment_panel.attachment_picker.is_some() {
            panel = panel.child(self.render_attachment_picker(cx));
        }
        // Normal mode folds workspace, connection, and mode controls into the
        // sidebar, Settings, and the button row; only the zen no-workspace
        // state keeps this row, where the picker is the only visible path to
        // choose one (the zen empty state has no workspace link). The frame
        // carries no horizontal inset, so the row needs none either: its
        // button frames start on the input spine directly.
        if let Some(row) = self.composer_zen_context_row(colors, cx) {
            panel = panel.child(row);
        }
        if let Some(goal_bar) = self.render_goal_bar(cx) {
            panel = panel.child(goal_bar);
        }
        // One stable handle for the COMPOSER key-context region, retained in
        // window keyed state across renders (Kit Button uses this pattern).
        // Reusing the composer input's Tab-stop handle here would add a second
        // Tab stop, so keep a dedicated non-Tab-stop anchor.
        let context_focus = window
            .use_keyed_state("composer-focus-region", cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        self.conversation_content_column(
            panel.child(
                div()
                    .id("composer-focus-region")
                    .test_support()
                    .w_full()
                    .key_context(key_context::COMPOSER)
                    // Anchor the context region with a stable, non-Tab-stop
                    // handle: a focused child that stops rendering restores
                    // here instead of to the root DESKTOP node, so composer
                    // bindings keep working (focus guide: lost-focus restore).
                    .track_focus(&context_focus)
                    .on_action(
                        cx.listener(|view, action: &Enter, window, cx| view.handle_composer_enter(action, window, cx)),
                    )
                    .on_action(cx.listener(|view, _: &QueueBatched, window, cx| {
                        view.submit_batched_prompt(window, cx);
                    }))
                    .on_action(cx.listener(|view, _: &HistoryPrevious, window, cx| {
                        // Same suggestion-first priority as the arrow captures:
                        // history must not clobber the draft under an open picker.
                        if !view.move_composer_suggestion(false, window, cx) {
                            let _recalled = view.recall_history(true, false, window, cx);
                        }
                    }))
                    .on_action(cx.listener(|view, _: &HistoryNext, window, cx| {
                        if !view.move_composer_suggestion(true, window, cx) {
                            let _recalled = view.recall_history(false, false, window, cx);
                        }
                    }))
                    .capture_action(cx.listener(|view, _: &MoveUp, window, cx| {
                        if view.move_composer_suggestion(false, window, cx)
                            || view.recall_history(true, true, window, cx)
                        {
                            cx.stop_propagation();
                        } else {
                            cx.propagate();
                        }
                    }))
                    .capture_action(cx.listener(|view, _: &MoveDown, window, cx| {
                        if view.move_composer_suggestion(true, window, cx)
                            || view.recall_history(false, true, window, cx)
                        {
                            cx.stop_propagation();
                        } else {
                            cx.propagate();
                        }
                    }))
                    .capture_action(cx.listener(|view, _: &IndentInline, window, cx| {
                        // Suggestion-first priority (CLI parity): the
                        // history palette cycles matches on Tab, and
                        // file-mention and slash suggestions keep the
                        // accept-on-Tab convention. With no suggestion
                        // to take, a submittable draft enqueues behind
                        // the turn (TUI Tab-to-queue parity: batchable
                        // while running, immediate while idle) instead
                        // of moving focus. Anything else keeps native
                        // Tab navigation so keyboard focus never wedges.
                        if view.palette_panel.palette_kind == PaletteKind::PromptHistory
                            && view.palette_panel.palette.is_some()
                        {
                            let _cycled = view.move_composer_suggestion(true, window, cx);
                        } else if !view.accept_composer_suggestion(window, cx) {
                            if view.tab_enqueue_allowed(cx) {
                                view.submit_batched_prompt(window, cx);
                            } else {
                                window.focus_next(cx);
                            }
                        }
                        cx.stop_propagation();
                    }))
                    .capture_action(cx.listener(|view, _: &OutdentInline, window, cx| {
                        if view.move_composer_suggestion(false, window, cx) {
                            cx.stop_propagation();
                        } else if view.composer_panel.composer.read(cx).value().contains('\n') {
                            // Multiline drafts keep Kit's native outdent; agent
                            // cycling is a single-line affordance (CLI parity).
                            cx.propagate();
                        } else {
                            view.cycle_primary_agent(cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_key_up(cx.listener(|view, event: &KeyUpEvent, window, cx| {
                        if key::is_navigation(event.keystroke.key.as_str()) {
                            view.refresh_composer_suggestions_after_input_navigation(window, cx);
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|view, _: &MouseUpEvent, window, cx| {
                            view.refresh_composer_suggestions_after_input_navigation(window, cx);
                        }),
                    )
                    .child({
                        // Borderless while idle; computer use layers its badge and
                        // accent ring on top only while armed.
                        div()
                            .id("message-composer-frame")
                            .test_support()
                            .w_full()
                            .min_w_0()
                            .when(self.computer_use_enabled(), |frame| {
                                frame.child(self.computer_use_composer_badges(cx))
                            })
                            // The accent marks both the computer-use armed
                            // state and an auto-expanded draft: the tall
                            // surface must announce itself without relying on
                            // the tiny toggle glyph alone.
                            .when(composer_highlighted, |frame| {
                                frame
                                    .border_1()
                                    .border_color(cx.theme().colors.primary)
                                    .rounded(cx.theme().radius_lg)
                                    // One inset for every framed child: the
                                    // draft group and the computer-use badge
                                    // row above it both clear the ring.
                                    .px_3()
                                    .pb_1()
                            })
                            .child({
                                let group = InputGroup::new("message-composer")
                                    .with_size(composer_size)
                                    .aria_label(rust_i18n::t!("app.composer.input_group_label").to_string())
                                    .w_full()
                                    .border_0()
                                    .bg(cx.theme().transparent)
                                    .focus_ring(false)
                                    .py_2()
                                    // Kit's block-end addon carries 8px of its
                                    // own bottom padding; trim the group's
                                    // share so the gap below the buttons stays
                                    // a few pixels instead of a visible band.
                                    .pb_1()
                                    .when(self.pane_layout.zen_mode, |group| group.py_3().pb_1())
                                    .input(input)
                                    .addon(
                                        InputGroupAddon::new("composer-actions")
                                            .align(InputGroupAddonAlignment::BlockEnd)
                                            // Block addons inset by the size input
                                            // token; zero it so button frames start
                                            // on the transcript spine like the draft.
                                            // Kit also applies `pb_2()` to block-end
                                            // addons; cancel it here so the panel
                                            // does not stack three bottom gaps.
                                            .px_0()
                                            .pb_0()
                                            .child(buttons),
                                    );
                                group.into_any_element()
                            })
                    }),
            ),
        )
    }
}

mod attachments;
mod first_submission;
mod footer;
mod input;
mod pills;
mod retained_draft;
mod zen_row;

// The run cluster shares `desktop_button`'s Large baseline directly; no
// local radius override, so idle and running states cannot drift.
