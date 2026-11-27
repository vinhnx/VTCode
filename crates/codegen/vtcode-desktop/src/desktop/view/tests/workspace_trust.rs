use super::*;
use vtcode_desktop_protocol::{WorkspaceTrustEntryWire, WorkspaceTrustLevelWire, WorkspaceTrustSnapshot};

fn trust_config(entries: Vec<WorkspaceTrustEntryWire>) -> vtcode_desktop_protocol::ConfigurationSnapshot {
    let mut config = runtime_options_config();
    config.workspace_trust = WorkspaceTrustSnapshot { current: None, entries };
    config
}

fn entry(path: &str) -> WorkspaceTrustEntryWire {
    WorkspaceTrustEntryWire {
        workspace: path.to_owned(),
        level: WorkspaceTrustLevelWire::FullAuto,
        trusted_at: 1,
    }
}

fn seed_trust(
    view: &Entity<DesktopView>,
    cx: &mut TestAppContext,
    commands: tokio::sync::mpsc::Sender<BackendCommand>,
) {
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.service_info = Some(vtcode_desktop_protocol::InitializeResult {
            protocol: vtcode_desktop_protocol::PROTOCOL_VERSION,
            workspace: "/workspace".into(),
            server_version: "test".into(),
            slash_commands: Vec::new(),
        });
        view.configuration = Some(trust_config(vec![entry("/trusted/project")]));
        view.session_list_received = true;
        cx.notify();
    });
}

#[gpui_kit::test]
fn restricted_mode_renders_banner_wizard_and_trusted_entries(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-banner").is_some(), "banner is visible");
        assert!(window.try_find("workspace-trust-wizard").is_some(), "wizard replaces setup");
        assert!(window.try_find("onboarding-panel").is_none(), "setup panel stays hidden");
        assert!(window.try_find("workspace-trust-card-restricted").is_some());
        assert!(window.try_find("workspace-trust-current-badge").is_some(), "current mode is marked");
        let row_id = opaque_path_element_id("workspace-trust-row", "/trusted/project");
        assert!(window.try_find(row_id.clone()).is_some(), "persisted trust entries render");
    })
    .unwrap();
}

#[gpui_kit::test]
fn trust_grant_requires_acknowledgement_before_sending(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-grant").is_some());
        // The welcome prelude sits in a scroll region whose bottom actions are
        // not always inside the headless viewport; drive the same handler the
        // button calls and cover real pointer input in the centered modal.
        view.update(cx, |view, cx| view.open_trust_consent(window, cx));
        window.render_frame(cx);
        assert!(view.read(cx).workspace_trust_confirm.is_some());
        assert!(window.try_find("workspace-trust-confirm-dialog").is_some());
        // Disabled confirm must not send an attested request.
        window.click("workspace-trust-confirm", cx);
        window.render_frame(cx);
        assert!(view.read(cx).workspace_trust_confirm.is_some());
    })
    .unwrap();
    cx.run_until_parked();
    assert!(requests.try_recv().is_err(), "unacknowledged grant sends nothing");

    cx.update_window(window, |_, window, cx| {
        window.click("workspace-trust-acknowledge", cx);
        window.render_frame(cx);
        window.click("workspace-trust-confirm", cx);
        window.render_frame(cx);
        assert!(view.read(cx).workspace_trust_confirm.is_none());
    })
    .unwrap();
    cx.run_until_parked();
    let BackendCommand::Request { method, params } = requests.try_recv().expect("attested grant request") else {
        panic!("a request is expected");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::WORKSPACE_TRUST_UPDATE);
    assert_eq!(params["level"], "full_auto");
    assert_eq!(params["confirmed"], true);
    assert!(params.get("workspace").is_none(), "grants always target the active workspace");
    assert!(requests.try_recv().is_err(), "exactly one request is sent");
}

#[gpui_kit::test]
fn stay_restricted_retires_wizard_and_manage_reopens_it(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-stay").is_some());
        view.update(cx, |view, cx| view.stay_restricted(cx));
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-wizard").is_none());
        assert!(window.try_find("workspace-trust-banner").is_some(), "banner survives dismissal");
        assert!(view.read(cx).preferences.trust_ui("/workspace").wizard_dismissed);
        // Manage is the documented way back into the wizard.
        assert!(window.try_find("workspace-trust-manage").is_some());
        view.update(cx, |view, cx| view.manage_workspace_trust(window, cx));
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-wizard").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn escaping_the_trust_consent_modal_restores_the_composer(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        view.update(cx, |view, cx| view.open_trust_consent(window, cx));
        window.render_frame(cx);
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(view.read(cx).workspace_trust_confirm.is_none());
        assert!(window.try_find("workspace-trust-confirm-dialog").is_none());
        assert!(view.read(cx).composer.read(cx).focus_handle(cx).is_focused(window));
    })
    .unwrap();
    cx.run_until_parked();
    assert!(requests.try_recv().is_err(), "Escape must not grant trust");
}

#[gpui_kit::test]
fn trust_response_hides_restricted_ui_and_notices_grant(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    let result = serde_json::json!({
        "current": "full_auto",
        "entries": [{ "workspace": "/workspace", "level": "full_auto", "trustedAt": 7 }]
    });
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.apply_workspace_trust_response(result, cx));
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-banner").is_none(), "banner retires after trust");
        assert!(window.try_find("workspace-trust-wizard").is_none(), "wizard retires after trust");
        assert_eq!(
            view.read(cx).status.as_str(),
            "Workspace trusted with full auto.",
            "the grant is reported in the quiet status row"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn revoking_a_trusted_entry_sends_its_exact_key(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let revoke_id = opaque_path_element_id("workspace-trust-revoke", "/trusted/project");
        assert!(window.try_find(revoke_id).is_some(), "each entry has its own keyed Remove action");
        view.update(cx, |view, cx| {
            view.request_workspace_trust(Some("/trusted/project".to_owned()), None, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    let BackendCommand::Request { method, params } = requests.try_recv().expect("revoke request") else {
        panic!("a request is expected");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::WORKSPACE_TRUST_UPDATE);
    assert_eq!(params["workspace"], "/trusted/project");
    assert!(params.get("level").is_none(), "revoke omits the level");
    assert_eq!(params["confirmed"], true);
}

#[gpui_kit::test]
fn failed_trust_write_keeps_the_wizard_available(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        view.update(cx, |view, cx| view.fail_workspace_trust("boom".to_owned(), cx));
        window.render_frame(cx);
        assert!(!view.read(cx).workspace_trust_pending);
        assert!(view.read(cx).error.as_deref().is_some_and(|error| error.contains("boom")));
        assert!(window.try_find("workspace-trust-wizard").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn manage_reopens_the_wizard_while_a_thread_is_selected(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    running_turn_without_content(cx, &view);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-banner").is_some());
        assert!(window.try_find("workspace-trust-wizard").is_none(), "no welcome wizard over a thread");
        view.update(cx, |view, cx| view.manage_workspace_trust(window, cx));
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-wizard").is_some(), "Manage opens the wizard in place");
        assert_eq!(view.read(cx).selected_session_id.as_deref(), Some("session"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn trust_chip_persists_after_both_notices_are_dismissed(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let chip = window.find("workspace-trust-chip");
        assert_eq!(chip.role(), Some(gpui_kit::Role::Button));
        assert_eq!(chip.label(), Some("This workspace is restricted. Trust it to enable all VT Code features."));

        view.update(cx, |view, cx| {
            view.stay_restricted(cx);
            view.dismiss_trust_banner(cx);
        });
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-wizard").is_none());
        assert!(window.try_find("workspace-trust-banner").is_none());
        assert!(window.try_find("workspace-trust-chip").is_some(), "the CTA outlives both notices");
    })
    .unwrap();
}

#[gpui_kit::test]
fn trust_chip_opens_the_wizard_from_another_route(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    view.update(cx, |view, cx| view.stay_restricted(cx));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        assert_eq!(view.read(cx).current_route(), Route::Settings);
        assert!(window.try_find("workspace-trust-chip").is_some(), "the CTA is cross-route");
        window.click("workspace-trust-chip", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).current_route(), Route::Workspace);
        assert!(window.try_find("workspace-trust-wizard").is_some(), "Manage reopens the wizard");
    })
    .unwrap();
}

#[gpui_kit::test]
fn trust_chip_hides_once_the_workspace_is_trusted(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    view.update(cx, |view, _| {
        if let Some(config) = view.configuration.as_mut() {
            config.workspace_trust.current = Some(WorkspaceTrustLevelWire::FullAuto);
        }
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-chip").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn trust_chip_stays_reachable_in_zen(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    view.update(cx, |view, cx| {
        view.zen_mode = true;
        cx.notify();
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-chip").is_some(), "Zen must not hide the safety CTA");
        let zen_toggle = window.find(super::super::ZEN_MODE_TOGGLE_ELEMENT_ID).bounds();
        let chip = window.find("workspace-trust-chip").bounds();
        assert!(chip.origin.x + chip.size.width <= zen_toggle.origin.x, "the zen toggle stays trailing");
    })
    .unwrap();
}
