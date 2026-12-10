use super::*;
use vtcode_desktop_protocol as protocol;

/// The setup panel owns the welcome slot only after the Restricted Mode
/// wizard retires; these fixtures describe an already-trusted workspace.
fn trusted_config() -> vtcode_desktop_protocol::ConfigurationSnapshot {
    let mut config = runtime_options_config();
    config.workspace_trust.current = Some(vtcode_desktop_protocol::WorkspaceTrustLevelWire::FullAuto);
    config
}

fn prepared_workspace(cx: &mut gpui_kit::App, view: &Entity<DesktopView>) {
    let (commands, _requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, _| {
        view.workspace = Some(PathBuf::from("/work/first-project"));
        view.session_list.session_list_received = true;
        view.session_list.sessions = Vec::new();
        view.configuration = Some(trusted_config());
        view.backend = Some(BackendHandle { commands });
    });
}

fn session_fixture(id: &str) -> protocol::SessionSummary {
    protocol::SessionSummary {
        session_id: id.into(),
        title: Some(format!("Thread {id}")),
        workspace: "/work/first-project".into(),
        completed: true,
        resumable: true,
        size_bytes: 0,
        updated_at: None,
        needs_attention: None,
    }
}

fn select_permission(view: &Entity<DesktopView>, cx: &mut gpui_kit::App, mode: protocol::PermissionMode) {
    view.update(cx, |view, cx| {
        assert!(view.select_session_options(
            protocol::SessionOptionsSelectParams { permission_mode: Some(mode), ..Default::default() },
            cx,
        ));
    });
}

fn select_agent_mode(view: &Entity<DesktopView>, cx: &mut gpui_kit::App, mode: &str) {
    view.update(cx, |view, cx| {
        assert!(view.select_session_options(
            protocol::SessionOptionsSelectParams { mode: Some(mode.into()), ..Default::default() },
            cx,
        ));
    });
}

/// Mirror the panel's `dispatches_desktop_action`: fire from the view's own
/// focus handle, the same path a real button click takes.
fn click_ready(view: &Entity<DesktopView>, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    let focus = view.read(cx).focus_handle.clone();
    focus.dispatch_action(&super::super::OnboardingReady, window, cx);
}

#[gpui_kit::test]
fn onboarding_panel_stays_open_after_a_single_action(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        prepared_workspace(cx, &view);
        window.render_frame(cx);
        assert!(window.try_find("onboarding-panel").is_some());
        assert!(window.try_find("onboarding-permissions-button").is_some());
        assert!(window.try_find("onboarding-agent-button").is_some());
        assert!(window.try_find("onboarding-auth").is_some());
        assert!(window.try_find("onboarding-ready-button").is_some());

        select_permission(&view, cx, protocol::PermissionMode::Ask);
        window.render_frame(cx);
        assert!(
            window.try_find("onboarding-panel").is_some(),
            "one recommendation must not retire the remaining setup guidance"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn onboarding_panel_closes_after_all_recommended_actions(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        prepared_workspace(cx, &view);
        window.render_frame(cx);
        assert!(window.try_find("onboarding-panel").is_some());

        select_permission(&view, cx, protocol::PermissionMode::Ask);
        window.render_frame(cx);
        assert!(window.try_find("onboarding-panel").is_some());

        select_agent_mode(&view, cx, "build");
        window.render_frame(cx);
        assert!(window.try_find("onboarding-panel").is_none());
        assert!(view.read(cx).preferences.onboarding_done("/work/first-project"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn onboarding_panel_closes_when_user_is_ready(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        prepared_workspace(cx, &view);
        window.render_frame(cx);
        assert!(window.try_find("onboarding-panel").is_some());

        click_ready(&view, window, cx);
        window.render_frame(cx);
        assert!(window.try_find("onboarding-panel").is_none());
        assert!(view.read(cx).preferences.onboarding_done("/work/first-project"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn onboarding_panel_shows_for_new_workspace_with_existing_sessions(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        prepared_workspace(cx, &view);
        view.update(cx, |view, _| {
            view.workspace = Some(PathBuf::from("/work/new-folder"));
            view.session_list.sessions = vec![session_fixture("thread-a")];
        });
        window.render_frame(cx);
        assert!(
            window.try_find("onboarding-panel").is_some(),
            "a newly opened folder must show setup even when it already has threads"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn onboarding_panel_survives_a_failed_option_change(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        prepared_workspace(cx, &view);
        window.render_frame(cx);
        assert!(window.try_find("onboarding-panel").is_some());

        // A non-current mode needs a service round-trip. The prepared channel
        // has no live receiver, so the send fails and nothing was confirmed.
        view.update(cx, |view, cx| {
            assert!(!view.select_session_options(
                protocol::SessionOptionsSelectParams { mode: Some("plan".into()), ..Default::default() },
                cx,
            ));
        });
        window.render_frame(cx);
        assert!(window.try_find("onboarding-panel").is_some());
        assert!(!view.read(cx).preferences.onboarding_done("/work/first-project"));
        assert!(
            !view
                .read(cx)
                .preferences
                .workspace_onboarding
                .contains_key("/work/first-project")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn onboarding_panel_hidden_until_session_list_loads(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.workspace = Some(PathBuf::from("/work/first-project"));
            view.session_list.session_list_received = false;
            view.session_list.sessions = Vec::new();
        });
        window.render_frame(cx);
        assert!(window.try_find("onboarding-panel").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn onboarding_panel_follows_trust_wizard_for_untrusted_workspace(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        prepared_workspace(cx, &view);
        // A newly opened folder starts restricted (no trust entry): the
        // trust wizard owns the welcome slot and the setup panel waits.
        view.update(cx, |view, _| {
            let mut config = trusted_config();
            config.workspace_trust.current = None;
            view.configuration = Some(config);
        });
        window.render_frame(cx);
        assert!(window.try_find("onboarding-panel").is_none(), "setup panel waits behind the trust wizard");
        assert!(window.try_find("workspace-trust-wizard").is_some());

        // Granting trust retires the wizard and surfaces the setup panel in
        // the same welcome prelude, without another workspace selection.
        view.update(cx, |view, _| {
            let mut config = trusted_config();
            config.workspace_trust.current = Some(vtcode_desktop_protocol::WorkspaceTrustLevelWire::FullAuto);
            view.configuration = Some(config);
        });
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-wizard").is_none());
        assert!(
            window.try_find("onboarding-panel").is_some(),
            "the setup panel must appear once the trust decision is made"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn onboarding_panel_stays_hidden_for_completed_workspace_but_shows_for_another(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        prepared_workspace(cx, &view);
        click_ready(&view, window, cx);
        view.update(cx, |view, _| {
            view.workspace = Some(PathBuf::from("/work/first-project"));
        });
        window.render_frame(cx);
        assert!(window.try_find("onboarding-panel").is_none());

        view.update(cx, |view, _| {
            view.workspace = Some(PathBuf::from("/work/second-project"));
        });
        window.render_frame(cx);
        assert!(window.try_find("onboarding-panel").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn cli_completed_setup_retires_the_local_panel(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        prepared_workspace(cx, &view);
        window.render_frame(cx);
        assert!(window.try_find("onboarding-panel").is_some());

        view.update(cx, |view, cx| {
            let mut config = trusted_config();
            config.setup_completed = true;
            view.configuration = Some(config);
            view.sync_onboarding_with_cli_setup(cx);
        });
        window.render_frame(cx);
        assert!(window.try_find("onboarding-panel").is_none());
        assert!(view.read(cx).preferences.onboarding_done("/work/first-project"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn onboarding_progress_tracks_each_confirmation(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        prepared_workspace(cx, &view);
        window.render_frame(cx);
        assert_eq!(window.find("onboarding-progress").label(), Some("0 of 2 recommendations chosen"));

        select_permission(&view, cx, protocol::PermissionMode::Ask);
        window.render_frame(cx);
        assert_eq!(window.find("onboarding-progress").label(), Some("1 of 2 recommendations chosen"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn onboarding_auth_row_falls_back_to_setup_command(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        prepared_workspace(cx, &view);
        view.update(cx, |view, _| {
            let mut configuration = trusted_config();
            configuration.authenticated = false;
            configuration.credential_setup_command = "vtcode login openai".to_string();
            view.configuration = Some(configuration);
        });
        window.render_frame(cx);
        assert!(window.try_find("onboarding-auth").is_some());

        view.update(cx, |view, _| {
            view.configuration = None;
        });
        window.render_frame(cx);
        assert!(window.try_find("onboarding-auth").is_none());
        assert!(window.try_find("onboarding-panel").is_some());
    })
    .unwrap();
}
