//! Application-quit confirmation: assess VT Code-owned unfinished work
//! through the backend before quitting, with Stay as the safe default.
//!
//! Every ordinary quit route (app menu Quit, Cmd+Q, Dock/status menu,
//! and non-hide window close) funnels here. Hide-to-menu-bar window
//! close never reaches this module. The assessment is an on-demand
//! backend read correlated by session id and workspace; the cached
//! `session/subagents` notification is never treated as the answer.
//! Missing/disconnected/stale state is `Unknown` and still asks.
use super::*;
use gpui_kit::AnyWindowHandle;

/// Where a guarded quit was requested from; decides what confirming
/// (or an idle assessment) terminates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum QuitOrigin {
    /// Whole-application quit (menu, Cmd+Q, Dock/status menu).
    App,
    /// One window's close that would terminate it (not hide).
    Window,
}

/// Quit intent awaiting its backend assessment.
#[derive(Clone, Debug)]
pub(super) struct QuitAssessmentPending {
    session_id: String,
    workspace: Option<PathBuf>,
    origin: QuitOrigin,
    window_handle: Option<AnyWindowHandle>,
}

/// Confirmation dialog state: the assessment snapshot plus the
/// workspace it was taken from, so a switch cannot misroute the quit.
#[derive(Clone, Debug)]
pub(super) struct QuitConfirmState {
    assessment: protocol::QuitAssessmentResult,
    origin: QuitOrigin,
    workspace: Option<PathBuf>,
    window_handle: Option<AnyWindowHandle>,
}

impl DesktopView {
    /// Entry point for every ordinary application/window quit. Repeat
    /// requests coalesce: while an assessment is in flight or the
    /// dialog stands open, focus returns to the owned surface.
    pub(super) fn request_app_quit(&mut self, origin: QuitOrigin, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm_dialogs.quit_confirm.is_some() {
            self.confirm_dialogs.quit_confirm_focus.focus(window, cx);
            cx.notify();
            return;
        }
        if self.confirm_dialogs.quit_assessment_pending.is_some() {
            cx.notify();
            return;
        }
        self.disarm_double_escape();
        let window_handle = Some(window.window_handle());
        let Some(session_id) = self.selected_session_id.clone() else {
            self.open_quit_confirm(
                protocol::QuitAssessmentResult::unknown("", "no session is selected"),
                origin,
                window_handle,
                window,
                cx,
            );
            return;
        };
        if self.backend.is_none()
            || !self.request(protocol::method::SESSION_QUIT_ASSESSMENT, json!({ keys::SESSION_ID: session_id }))
        {
            self.open_quit_confirm(
                protocol::QuitAssessmentResult::unknown(session_id, "session service unavailable"),
                origin,
                window_handle,
                window,
                cx,
            );
            return;
        }
        self.confirm_dialogs.quit_assessment_pending = Some(QuitAssessmentPending {
            session_id,
            workspace: self.workspace.clone(),
            origin,
            window_handle,
        });
        cx.notify();
    }

    fn open_quit_confirm(
        &mut self,
        assessment: protocol::QuitAssessmentResult,
        origin: QuitOrigin,
        window_handle: Option<AnyWindowHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_dialogs.quit_confirm = Some(QuitConfirmState {
            assessment,
            origin,
            workspace: self.workspace.clone(),
            window_handle,
        });
        self.confirm_dialogs.quit_confirm_focus.focus(window, cx);
        cx.notify();
    }

    /// Open from a backend response, which carries no `Window`: focus
    /// lands through the pending request's window handle instead.
    fn open_quit_confirm_async(
        &mut self,
        assessment: protocol::QuitAssessmentResult,
        origin: QuitOrigin,
        window_handle: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        self.confirm_dialogs.quit_confirm = Some(QuitConfirmState {
            assessment,
            origin,
            workspace: self.workspace.clone(),
            window_handle,
        });
        if let Some(handle) = window_handle {
            let _updated = handle.update(cx, |root, window, cx| {
                if let Ok(view) = root.downcast::<DesktopView>() {
                    view.update(cx, |view, cx| {
                        view.confirm_dialogs.quit_confirm_focus.focus(window, cx);
                    });
                }
            });
        }
        cx.notify();
    }

    /// Apply the backend assessment. Stale answers (different session
    /// or workspace than the pending request) are dropped, never acted
    /// on. Idle executes the quit; work/unknown opens the dialog.
    pub(super) fn apply_quit_assessment(&mut self, result: protocol::QuitAssessmentResult, cx: &mut Context<Self>) {
        let Some(pending) = self.confirm_dialogs.quit_assessment_pending.take() else {
            return;
        };
        if pending.session_id != result.session_id
            || pending.workspace != self.workspace
            || self.selected_session_id.as_deref() != Some(result.session_id.as_str())
        {
            cx.notify();
            return;
        }
        if !result.needs_confirmation() && self.busy_parked_threads() == 0 {
            self.execute_quit_async(&pending.origin, pending.window_handle, cx);
            return;
        }
        self.open_quit_confirm_async(result, pending.origin, pending.window_handle, cx);
    }

    /// Assessment RPC failed: the state is unknown, so warn with the
    /// same choices instead of banner-and-forget.
    pub(super) fn fail_quit_assessment(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.confirm_dialogs.quit_assessment_pending.take() else {
            return;
        };
        let assessment = protocol::QuitAssessmentResult::unknown(pending.session_id, "session service unavailable");
        self.open_quit_confirm_async(assessment, pending.origin, pending.window_handle, cx);
    }

    pub(super) fn cancel_quit_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.disarm_double_escape();
        self.confirm_dialogs.quit_confirm = None;
        self.focus_route(self.current_route(), window, cx);
        cx.notify();
    }

    /// Explicit destructive choice. A dialog whose workspace drifted
    /// (switch raced the interrupt) is stale: it cancels instead of
    /// quitting a workspace it never assessed.
    pub(super) fn confirm_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(confirm) = self.confirm_dialogs.quit_confirm.take() else {
            return;
        };
        self.disarm_double_escape();
        if confirm.workspace != self.workspace {
            self.focus_route(self.current_route(), window, cx);
            cx.notify();
            return;
        }
        // Existing service shutdown runs on transport drop; do not
        // promise its cleanup succeeded from here.
        self.execute_quit(&confirm.origin, confirm.window_handle, Some(window), cx);
    }

    fn execute_quit(
        &self,
        origin: &QuitOrigin,
        window_handle: Option<AnyWindowHandle>,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        match origin {
            QuitOrigin::App => cx.quit(),
            QuitOrigin::Window => match (window, window_handle) {
                (Some(window), _) => window.remove_window(),
                (None, Some(handle)) => {
                    let _updated = handle.update(cx, |_, window, _| window.remove_window());
                }
                (None, None) => cx.quit(),
            },
        }
    }

    fn execute_quit_async(&self, origin: &QuitOrigin, window_handle: Option<AnyWindowHandle>, cx: &mut Context<Self>) {
        self.execute_quit(origin, window_handle, None, cx);
    }

    /// Window-close action entry: hide-to-menu-bar stays a hide (never
    /// a quit); only a close that would terminate the window is
    /// guarded.
    pub(super) fn request_close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if menu_bar::should_hide(cx) {
            menu_bar::close_or_hide(window, cx);
        } else {
            self.request_app_quit(QuitOrigin::Window, window, cx);
        }
    }

    /// Drop the dialog and any in-flight assessment: the service is
    /// gone or the session/workspace reset, so neither has a valid
    /// target. Called beside every running-switch interrupt.
    pub(super) fn interrupt_quit_confirm(&mut self) {
        self.confirm_dialogs.quit_confirm = None;
        self.confirm_dialogs.quit_assessment_pending = None;
    }
}

impl DesktopView {
    /// Centered quit card over the shared modal scrim. Stay is the
    /// safe default: pre-selected focus stays on the container, Esc
    /// and click-away cancel through the Stay path, and only the
    /// destructive button confirms.
    pub(super) fn render_quit_confirm(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let Some(confirm) = self.confirm_dialogs.quit_confirm.as_ref() else {
            return div().into_any_element();
        };
        let body_lines = quit_confirm_body_lines(&confirm.assessment, self.busy_parked_threads());
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .bg(modal_scrim(&colors))
            .child(
                div()
                    .id("quit-confirm-dialog")
                    .test_support()
                    .track_focus(&self.confirm_dialogs.quit_confirm_focus)
                    .focus_trap("quit-confirm-dialog", &self.confirm_dialogs.quit_confirm_focus)
                    .on_mouse_down_out(move |_, window, cx| {
                        let _updated = weak.update(cx, |view, cx| {
                            view.cancel_quit_confirm(window, cx);
                        });
                    })
                    .role(gpui_kit::Role::Dialog)
                    .accessibility_id("quit-confirm-dialog")
                    .aria_label(rust_i18n::t!("app.session.quit_confirm_title").to_string())
                    .w(px(480.))
                    .max_w_full()
                    .max_h_full()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .rounded_md()
                    .bg(colors.popover)
                    .border_1()
                    .border_color(themes::soft_edge_color(&colors))
                    .shadow_md()
                    .p_5()
                    .child(consent_title_row(rust_i18n::t!("app.session.quit_confirm_title").to_string(), &colors))
                    .child(
                        div()
                            .id("quit-confirm-body")
                            .test_support()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .text_sm()
                            .text_color(colors.muted_foreground)
                            .children(body_lines.into_iter().map(|line| div().child(line)).collect::<Vec<_>>()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                desktop_secondary_button("quit-confirm-stay")
                                    .label(rust_i18n::t!("app.session.quit_confirm_stay").to_string())
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.cancel_quit_confirm(window, cx);
                                    })),
                            )
                            .child(
                                desktop_danger_button("quit-confirm-stop")
                                    .label(rust_i18n::t!("app.session.quit_confirm_stop").to_string())
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.confirm_quit(window, cx);
                                    })),
                            ),
                    ),
            )
            .navigation_fade("quit-confirm-fade", true, false, cx.theme())
            .into_any_element()
    }
}

/// Localized confirmation lines for one assessment. Pure so unit tests
/// pin the kind/count interpolation without rendering.
fn quit_confirm_body_lines(assessment: &protocol::QuitAssessmentResult, other_threads: usize) -> Vec<String> {
    let mut lines = vec![rust_i18n::t!("app.session.quit_confirm_lost").to_string()];
    match assessment.state {
        protocol::QuitWorkState::Unknown => {
            lines.push(rust_i18n::t!("app.session.quit_confirm_unknown").to_string());
        }
        protocol::QuitWorkState::Work | protocol::QuitWorkState::Idle => {
            if assessment.active_turn {
                lines.push(rust_i18n::t!("app.session.quit_confirm_active_turn").to_string());
            }
            if assessment.delegated_agents > 0 {
                lines.push(count_line(
                    "app.session.quit_confirm_delegated_one",
                    "app.session.quit_confirm_delegated_other",
                    assessment.delegated_agents,
                ));
            }
            if assessment.background_agents > 0 {
                lines.push(count_line(
                    "app.session.quit_confirm_background_one",
                    "app.session.quit_confirm_background_other",
                    assessment.background_agents,
                ));
            }
            if assessment.exec_sessions > 0 {
                let mut line = count_line(
                    "app.session.quit_confirm_exec_one",
                    "app.session.quit_confirm_exec_other",
                    assessment.exec_sessions,
                );
                if assessment.exec_truncated {
                    if line.ends_with('.') {
                        let _ = line.pop();
                    }
                    line.push('+');
                }
                lines.push(line);
            }
            if assessment.queued_inputs > 0 {
                lines.push(count_line(
                    "app.session.quit_confirm_queued_one",
                    "app.session.quit_confirm_queued_other",
                    assessment.queued_inputs,
                ));
            }
        }
    }
    if other_threads > 0 {
        let count = u32::try_from(other_threads).unwrap_or(u32::MAX);
        lines.push(count_line("app.session.quit_confirm_threads_one", "app.session.quit_confirm_threads_other", count));
    }
    lines
}

fn count_line(one_key: &str, other_key: &str, count: u32) -> String {
    if count == 1 {
        rust_i18n::t!(one_key).to_string()
    } else {
        rust_i18n::t!(other_key, count = count).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assessment(state: protocol::QuitWorkState) -> protocol::QuitAssessmentResult {
        protocol::QuitAssessmentResult {
            session_id: "s1".into(),
            state,
            reason: None,
            active_turn: true,
            delegated_agents: 1,
            background_agents: 2,
            exec_sessions: 3,
            exec_truncated: true,
            queued_inputs: 1,
        }
    }

    #[test]
    fn quit_body_names_mixed_kinds_with_counts() {
        crate::desktop::localization::initialize(crate::desktop::localization::UiLanguage::English);
        let lines = quit_confirm_body_lines(&assessment(protocol::QuitWorkState::Work), 2);
        let body = lines.join("\n");
        assert!(body.contains("active turn"), "{body}");
        assert!(body.contains("1 delegated agent"), "{body}");
        assert!(body.contains("2 background agents"), "{body}");
        assert!(body.contains("3 command sessions") && body.lines().any(|l| l.ends_with("+")), "{body}");
        assert!(body.contains("1 queued input"), "{body}");
        assert!(body.contains("2 other threads are still working."), "{body}");
    }

    #[test]
    fn quit_body_unknown_warns_without_claiming_idle() {
        crate::desktop::localization::initialize(crate::desktop::localization::UiLanguage::English);
        let unknown = protocol::QuitAssessmentResult::unknown("s1", "boom");
        let body = quit_confirm_body_lines(&unknown, 0).join("\n");
        assert!(body.contains("could not confirm"), "{body}");
        assert!(!body.contains("active turn"), "{body}");
        assert!(!body.contains("other thread"), "{body}");
    }
}
