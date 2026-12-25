//! Composer footer actions row: secondary options, model/effort
//! triggers, and the running cluster (send, queue, cancel).

use super::*;

impl DesktopView {
    pub(super) fn composer_footer(
        &self,
        cx: &mut Context<Self>,
        composer_expanded: bool,
        can_submit: bool,
        can_queue: bool,
        draft_ready: bool,
        single_row_footer: bool,
    ) -> AnyElement {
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
                    .when(self.session_options_expected(), |options| {
                        options.child(self.composer_trigger_pill(ComposerPill::Mode, self.render_mode_button(cx), cx))
                    })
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
        // The model pill shrink-wraps its label in every layout. Growing it
        // to fill the row stretched the Kit button, whose caret layout is
        // `justify_between`, and detached the caret from the label by the
        // whole surplus; the trailing cluster's `justify_end` below already
        // owns the right edge, and the shrinkable wrapper still truncates
        // long labels when the row is tight.
        let model_button = self.render_model_button(cx).max_w(px(COMPOSER_MODEL_MAX_WIDTH_PX));
        let model_trigger =
            self.composer_trigger_pill(ComposerPill::Model, model_button.fade_in("pick-model-fade", cx.theme()), cx);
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
            .when(self.session_options_expected(), |actions| {
                actions.child(self.composer_trigger_pill(ComposerPill::Effort, self.render_effort_button(cx), cx))
            });
        if !single_row_footer {
            // A wrapped cluster restarts on the leading spine, but send keeps
            // the corner where every other width puts it.
            model_actions = model_actions.flex_grow(1.).child(div().flex_1());
        }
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
        // out for the explicit queue commit: the send look (ArrowUp) with
        // queue copy, distinct from Enter's live-steering intent.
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
        buttons.into_any_element()
    }
}
