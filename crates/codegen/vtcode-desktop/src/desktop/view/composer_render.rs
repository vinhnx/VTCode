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
/// Shared cap for the model button and its flexible wrapper. Capping both
/// keeps the wrapped trailing cluster grouped instead of leaving dead space
/// between the model label and effort/send.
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
        if !self.attachment_panel.attachments.is_empty() {
            panel = panel.child(div().w_full().flex().flex_wrap().gap_2().children(
                self.attachment_panel.attachments.iter().map(|attachment| {
                    let path = attachment.path.clone();
                    let is_image = files::is_image_path(&attachment.path);
                    let thumbnail = self.attachment_panel.attachment_thumbnails.get(&path).cloned();
                    attachment_cards::base_attachment_card(&attachment.path, attachment.text.len(), is_image, thumbnail)
                        .actions(
                            AttachmentActions::new()
                                // In-app viewing is images-only now; text
                                // attachments open through Open below.
                                .when(is_image, |actions| {
                                    actions.child({
                                        let view_path = path.clone();
                                        desktop_ghost_button(opaque_path_element_id("view-attachment", &path))
                                            .icon(IconName::Eye)
                                            .accessibility_label(
                                                rust_i18n::t!("app.composer.view_attachment").to_string(),
                                            )
                                            .xsmall()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_image_viewer(view_path.clone(), window, cx);
                                            }))
                                    })
                                })
                                .child({
                                    let open_path = path.clone();
                                    let editor = self.preferences.file_open_destination().external_editor();
                                    desktop_ghost_button(opaque_path_element_id("open-attachment", &path))
                                        .icon(IconName::ExternalLink)
                                        .accessibility_label(rust_i18n::t!("app.composer.open_attachment").to_string())
                                        .xsmall()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_file_in_editor(&open_path, editor, window, cx);
                                        }))
                                })
                                .child(
                                    desktop_ghost_button(opaque_path_element_id("remove-attachment", &path))
                                        .icon(IconName::X)
                                        .accessibility_label(
                                            rust_i18n::t!(
                                                "app.composer.remove_attachment",
                                                path = attachment.path.as_str()
                                            )
                                            .to_string(),
                                        )
                                        .xsmall()
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| this.remove_attachment(path.clone(), cx)),
                                        ),
                                ),
                        )
                }),
            ));
        }
        if self.submissions.first_submission.is_some() && self.session_load.session_request.is_none() {
            let waiting_label = rust_i18n::t!("app.session.waiting_to_send").to_string();
            panel = panel.child(
                div()
                    .w_full()
                    .rounded_md()
                    .border_1()
                    .border_color(themes::hairline(colors.popover, colors.foreground))
                    .bg(colors.popover)
                    .px_3()
                    .py_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .id("startup-send-status")
                            .test_support()
                            .role(gpui_kit::Role::Status)
                            .aria_label(waiting_label.clone())
                            .child(waiting_label),
                    )
                    .child(
                        desktop_ghost_button("cancel-startup-send")
                            .label(rust_i18n::t!("app.session.keep_as_draft").to_string())
                            .small()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.submissions.retained_submission = view.submissions.first_submission.take();
                                view.status = rust_i18n::t!(i18n::COMPOSER_MESSAGE_NOT_SUBMITTED).to_string();
                                cx.notify();
                            })),
                    ),
            );
        }
        let weak_view = cx.entity().downgrade();
        // One size owns the composer geometry. The borderless input carries
        // no horizontal inset: the draft starts on the transcript spine,
        // while the button frames below start on it too and their ghost
        // labels inset by button padding (matching transcript tool rows).
        let composer_size = gpui_kit::component::Size::default();
        // Two fixed surfaces: five rows while compact, sixteen while tall.
        // Deriving the height from the wrapped row count clipped drafts whose
        // measured rows lagged the painted text, and made the toggle appear to
        // do nothing whenever the draft was shorter than the cap. Long drafts
        // switch surfaces instead of fighting for more rows; the sampled
        // motion interpolates between the two heights on every toggle.
        let target_lines = if composer_expanded {
            COMPOSER_EXPANDED_LINES
        } else {
            COMPOSER_MIN_LINES
        } as f32;
        let lines = self
            .composer_panel
            .composer_height_motion
            .sample(target_lines, cx.theme(), window, cx);
        let line_height = self
            .composer_panel
            .composer
            .read(cx)
            .line_height()
            .filter(|height| height.as_f32() > 0.)
            // Before first layout, match the `rems(1.25)` line height set on the
            // element instead of guessing from the UI font size.
            .unwrap_or(gpui_kit::rems(1.25).to_pixels(window.rem_size()));
        let composer_height = px(line_height.as_f32() * lines);
        // Strip the editor's code-editor chrome (border, background, mono font,
        // taller leading) so it renders like the Textarea it replaced.
        let input = Editor::new(&self.composer_panel.composer)
            .bordered(false)
            .appearance(false)
            .h(composer_height)
            .font_family(cx.theme().font_family.clone())
            .text_size(cx.theme().font_size)
            .line_height(gpui_kit::rems(1.25))
            .aria_label(rust_i18n::t!("app.composer.input_label").to_string())
            // Kit insets multiline editor text by the size input token
            // with no override (`set_editor_paddings` is crate-private
            // and unconditional), so shift the element back by that same
            // public token: the draft starts on the transcript spine.
            // Pinned with Kit =0.9.0 (verified: set_editor_paddings still crate-private); recheck the formula on upgrade.
            .ml(-composer_size.input_px())
            .cursor_text()
            // Files copied in Finder arrive on the clipboard as
            // `ExternalPaths`; pasting them attaches instead of letting the
            // input insert raw paths. Plain text pastes fall through.
            .on_paste(move |item, _, app| {
                let paths: Vec<PathBuf> = item
                    .entries()
                    .iter()
                    .filter_map(|entry| match entry {
                        gpui_kit::ClipboardEntry::ExternalPaths(paths) => Some(paths.0.to_vec()),
                        _ => None,
                    })
                    .flatten()
                    .collect();
                if paths.is_empty() {
                    return false;
                }
                if let Some(view) = weak_view.upgrade() {
                    view.update(app, |view, cx| view.attach_dropped_files(&paths, cx));
                }
                true
            })
            .min_h(px(32.))
            .into_input()
            .accessibility_id("composer");

        if let Some(draft) = self.submissions.retained_submission.as_ref() {
            let prompt = draft.prompt.clone();
            let explanation = if draft.delivery_uncertain {
                rust_i18n::t!("app.composer.delivery_unconfirmed").to_string()
            } else {
                rust_i18n::t!("app.composer.draft_not_submitted").to_string()
            };
            panel = panel.child(
                div()
                    .w_full()
                    .rounded_md()
                    .border_1()
                    .border_color(themes::hairline(colors.popover, colors.foreground))
                    .bg(colors.popover)
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(row_title(explanation, &colors))
                    .child(rust_i18n::t!("app.composer.clear_draft_hint").to_string())
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                desktop_primary_button("restore-submission")
                                    .label(rust_i18n::t!("app.composer.restore_draft").to_string())
                                    .desktop_disabled(
                                        !self.composer_panel.composer.read(cx).value().is_empty()
                                            || !self.attachment_panel.attachments.is_empty()
                                            || self.attachment_panel.attachments_picker_open
                                            || self.session_load.session_request.is_some(),
                                    )
                                    .on_click(cx.listener(|view, _, window, cx| view.restore_submission(window, cx))),
                            )
                            .child(
                                desktop_ghost_button("copy-retained-prompt")
                                    .label(rust_i18n::t!("app.composer.copy_prompt").to_string())
                                    .on_click(move |_, window, cx| {
                                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(prompt.clone()));
                                        super::super::notifications::copied_to_clipboard(window, cx);
                                    }),
                            )
                            .child(
                                desktop_ghost_button("dismiss-retained-prompt")
                                    .label(rust_i18n::t!("app.composer.dismiss").to_string())
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.submissions.retained_submission = None;
                                        view.prune_attachment_thumbnails();
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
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
        let buttons = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            // One layout for every mode: attach, policy, and mode lead; the
            // model/effort options join send in the trailing cluster below.
            .child(
                div()
                    .id("composer-secondary-options")
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .when(single_row_footer, |options| options.flex_shrink_0())
                    .fade_in("composer-secondary-fade", cx.theme())
                    .child(self.composer_trigger_pill(ComposerPill::Attach, self.render_attach_button(cx), cx))
                    .child(self.composer_trigger_pill(ComposerPill::Policy, self.render_policy_button(cx), cx))
                    .child(self.composer_trigger_pill(ComposerPill::Mode, self.render_mode_button(cx), cx))
                    .when(self.cli_handoff_available(), |options| {
                        let label = rust_i18n::t!(i18n::SETTINGS_CONNECTIONS_TERMINAL).to_string();
                        options.child(
                            desktop_ghost_button("composer-cli-handoff")
                                .icon(IconName::Terminal)
                                .xsmall()
                                .accessibility_label(label.clone())
                                .tooltip_with_action(label, &OpenCliHandoff, Some(key_context::DESKTOP))
                                .dispatches_desktop_action(OpenCliHandoff, self.focus_handle.clone()),
                        )
                    })
                    .child(
                        desktop_ghost_button("composer-expand")
                            .icon(if composer_expanded {
                                IconName::Minimize2
                            } else {
                                IconName::Maximize2
                            })
                            .accessibility_label(
                                rust_i18n::t!(if composer_expanded {
                                    "app.composer.composer_collapse"
                                } else {
                                    "app.composer.composer_expand"
                                })
                                .to_string(),
                            )
                            .tooltip(
                                rust_i18n::t!(if composer_expanded {
                                    "app.composer.composer_collapse"
                                } else {
                                    "app.composer.composer_expand"
                                })
                                .to_string(),
                            )
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_composer_expanded(cx))),
                    ),
            );
        let model_button = self.render_model_button(cx).max_w(px(COMPOSER_MODEL_MAX_WIDTH_PX));
        let model_trigger = if single_row_footer {
            self.composer_flexible_trigger_pill(
                ComposerPill::Model,
                model_button.flex_1().w_full().fade_in("pick-model-fade", cx.theme()),
                cx,
            )
        } else {
            self.composer_trigger_pill(ComposerPill::Model, model_button.fade_in("pick-model-fade", cx.theme()), cx)
        };
        let mut model_actions = div()
            .min_w_0()
            .max_w_full()
            .flex()
            .flex_wrap()
            .when(single_row_footer, |actions| {
                actions
                    // Reserve enough room for a recognizable model label plus
                    // effort and send. If the leading controls need more space,
                    // the whole trailing cluster wraps instead of collapsing
                    // the model to a caret or splitting send onto a third row.
                    .min_w(gpui_kit::rems(FOOTER_TRAILING_MIN_REMS))
                    .flex_1()
                    .flex_nowrap()
                    .justify_end()
            })
            .items_center()
            .gap_2()
            .child(model_trigger)
            .child(self.composer_trigger_pill(ComposerPill::Effort, self.render_effort_button(cx), cx));
        // Running cluster: the main action owns the one filled primary pill
        // in the composer while the option triggers stay quiet ghosts, so
        // the next action is unmistakable in every mode. Force-cancel is a
        // ghost that appears only once a stop is outstanding and the turn
        // still runs — the stuck-process moment, when hammering the exec
        // kill without re-sending the turn cancel is actually useful. Every
        // delivered stop already kills foreground exec sessions, so a
        // visible-by-default kill would duplicate Stop on every run. The
        // background action stays reachable from the running-session
        // surfaces (sidebar/tab strip) rather than the composer, which
        // keeps the run cluster to its moment-relevant choices. Glyphs
        // stay minimal bare strokes (no enclosing container shapes): the
        // filled cancel button uses a plain square — the universal stop
        // mark — while its ghost neighbor uses an X. The buttons stay on
        // the Medium tier for their icon: Kit derives an icon-only button's
        // glyph from its own size tier (Large paints a 24px icon, Medium
        // 16px, same 32px frame) and its `ButtonIcon` wrapper overwrites any
        // size set on the inner `Icon`. A non-empty draft swaps the stop
        // out for the queue commit: the send look (ArrowUp) with queue
        // copy, since Enter would queue behind the turn from this state.
        // Clearing the draft swaps the stop back in; force-cancel is
        // independent of the swap.
        if self.running {
            model_actions = model_actions.when(self.turn_lifecycle.cancel_requested, |actions| {
                actions.child(
                    desktop_ghost_button("force-cancel-exec")
                        .tooltip(rust_i18n::t!("app.composer.force_cancel_tooltip").to_string())
                        .accessibility_label(rust_i18n::t!("app.composer.force_cancel").to_string())
                        .icon(IconName::X)
                        .shadow_xs()
                        .on_click(cx.listener(|this, _, _, cx| this.force_cancel_foreground_sessions(cx))),
                )
            });
            if draft_ready {
                model_actions = model_actions.child(
                    desktop_primary_button("queue-prompt")
                        .desktop_disabled(!can_queue)
                        .rounded(cx.theme().radius_full())
                        .accessibility_label(rust_i18n::t!("app.composer.queue").to_string())
                        .tooltip(rust_i18n::t!("app.composer.queue_tooltip").to_string())
                        .icon(IconName::ArrowUp)
                        .on_click(cx.listener(|this, _, window, cx| this.submit_prompt(window, cx))),
                );
            } else {
                model_actions = model_actions.child(
                    desktop_primary_button("cancel-turn")
                        .rounded(cx.theme().radius_full())
                        .tooltip_with_action(
                            rust_i18n::t!("app.composer.cancel_tooltip").to_string(),
                            &CancelRun,
                            Some(key_context::DESKTOP),
                        )
                        .accessibility_label(rust_i18n::t!("app.composer.cancel").to_string())
                        .icon(IconName::Square)
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_turn(cx))),
                );
            }
        } else {
            model_actions = model_actions.child(
                desktop_primary_button("send-prompt")
                    .desktop_disabled(!can_submit)
                    .rounded(cx.theme().radius_full())
                    .accessibility_label(rust_i18n::t!("app.composer.send").to_string())
                    .tooltip(rust_i18n::t!("app.composer.send_tooltip").to_string())
                    .icon(IconName::ArrowUp)
                    .on_click(cx.listener(|this, _, window, cx| this.submit_prompt(window, cx))),
            );
        }
        let buttons = buttons.child(model_actions);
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
        if self.pane_layout.zen_mode
            && self.workspace.is_none()
            && !self.workspace_selection.workspace_selection_pending
        {
            // Premium landing action bar: one raised, softly edged surface
            // gathers the three quiet ghost actions. The card keeps the
            // composer's leading spine — its hairline is the only inset — so
            // every button still lands on the input spine below it.
            panel = panel.child(
                div().w_full().child(
                    div()
                        .id("composer-context")
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .py_2()
                        .bg(colors.group_box)
                        .border_1()
                        .border_color(themes::soft_edge_color(&colors))
                        .rounded(cx.theme().radius_lg)
                        .shadow(themes::elevated_card_shadows())
                        .fade_in("composer-context-fade", cx.theme())
                        .child(self.render_workspace_picker(cx))
                        .child(self.render_webmcp_connection_pill(cx))
                        .child(
                            desktop_ghost_button("composer-connect-cli")
                                .icon(IconName::Terminal)
                                .label(rust_i18n::t!(i18n::COMPOSER_CONTEXT_CLI).to_string())
                                .tooltip(rust_i18n::t!(i18n::COMPOSER_CONNECT_CLI_TOOLTIP).to_string())
                                .small()
                                .on_click(cx.listener(|view, _, window, cx| view.open_cli_settings(window, cx))),
                        ),
                ),
            );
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

mod pills;

// The run cluster shares `desktop_button`'s Large baseline directly; no
// local radius override, so idle and running states cannot drift.
