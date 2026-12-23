use super::interaction_choices::tool_loop_interaction;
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
        view.session_list.session_list_received = true;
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

/// The wizard must stay on the same spine as the banner and the approval
/// card at every chat-width preset, not just the comfortable default: a
/// wide preset widens the shared column, but the wizard root must never
/// escape it (the reported full-bleed layout).
#[gpui_kit::test]
fn trust_wizard_shares_the_banner_column_at_wide_chat_width(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    view.update(cx, |view, cx| view.set_chat_width(crate::desktop::preferences::ChatWidth::Wide, cx));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let wizard = window.find("workspace-trust-wizard").bounds();
        let banner = window.find("workspace-trust-banner").bounds();
        assert_eq!(
            (wizard.left(), wizard.right()),
            (banner.left(), banner.right()),
            "wizard and banner share one column at the wide preset"
        );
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
        assert!(view.read(cx).trust_panel.workspace_trust_confirm.is_some());
        assert!(window.try_find("workspace-trust-confirm-dialog").is_some());
        // Disabled confirm must not send an attested request.
        window.click("workspace-trust-confirm", cx);
        window.render_frame(cx);
        assert!(view.read(cx).trust_panel.workspace_trust_confirm.is_some());
    })
    .unwrap();
    cx.run_until_parked();
    assert!(requests.try_recv().is_err(), "unacknowledged grant sends nothing");

    cx.update_window(window, |_, window, cx| {
        window.click("workspace-trust-acknowledge", cx);
        window.render_frame(cx);
        window.click("workspace-trust-confirm", cx);
        window.render_frame(cx);
        assert!(view.read(cx).trust_panel.workspace_trust_confirm.is_none());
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
        let wizard = window.find("workspace-trust-wizard").bounds();
        let banner = window.find("workspace-trust-banner").bounds();
        assert_eq!((wizard.left(), wizard.right()), (banner.left(), banner.right()), "one column");
    })
    .unwrap();
}

/// At a common laptop height the approval alone nearly fills the column, so
/// the page only fits when the request gives way to it.
#[gpui_kit::test]
fn manage_opens_beside_a_waiting_approval_and_closes_again(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1100., 760.);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.stay_restricted(cx);
            view.manage_workspace_trust(window, cx);
            view.running = true;
            view.selected_session_id = Some("session".into());
            view.handle_backend_event(BackendEvent::Interaction(tool_loop_interaction(None)), cx);
        });
        window.render_frame(cx);
        assert!(window.try_find("runtime-interaction").is_some());
        assert!(window.try_find("workspace-trust-wizard").is_none(), "the arriving request takes the room");

        window.click("workspace-trust-manage", cx);
        window.render_frame(cx);
        let approval = window.find("runtime-interaction").bounds();
        let panel = window.find("workspace-trust-panel").bounds();
        assert!(window.find("workspace-trust-body").bounds().size.height > px(60.), "{panel:?}");
        assert!(panel.bottom() <= approval.top(), "{panel:?} above {approval:?}");
        assert!(approval.bottom() <= window.viewport_size().height, "{approval:?}");
        for action in ["workspace-trust-grant", "workspace-trust-stay"] {
            let button = window.find(action).bounds();
            assert!(button.bottom() <= panel.bottom(), "{action} {button:?} is cut off by {panel:?}");
        }

        window.click("workspace-trust-stay", cx);
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-wizard").is_none());
        assert!(window.find("runtime-interaction").bounds().size.height > approval.size.height);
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
        assert!(view.read(cx).trust_panel.workspace_trust_confirm.is_none());
        assert!(window.try_find("workspace-trust-confirm-dialog").is_none());
        assert!(
            !view.read(cx).preferences.trust_ui("/workspace").wizard_dismissed,
            "a manual cancel is not a Stay restricted decision"
        );
        assert!(
            view.read(cx)
                .composer_panel
                .composer
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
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
        assert!(!view.read(cx).trust_panel.workspace_trust_pending);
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
        view.pane_layout.zen_mode = true;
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

fn trigger_first_trust_prompt(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<DesktopView>) {
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.maybe_open_workspace_trust_consent(window, cx));
        window.render_frame(cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn config_discover_snapshot_triggers_the_first_open_trust_prompt(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    let snapshot = serde_json::to_value(trust_config(Vec::new())).expect("snapshot json");

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.event_tx
                .send(BackendEvent::Response {
                    method: vtcode_desktop_protocol::method::CONFIG_DISCOVER.into(),
                    result: Some(snapshot),
                    error: None,
                })
                .expect("event channel open");
            let _batch_full = view.drain_events(window, cx);
        });
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-confirm-dialog").is_some());
        assert_eq!(view.read(cx).trust_panel.workspace_trust_prompted_for.as_deref(), Some("/workspace"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn first_open_trust_prompt_opens_once_without_granting(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);

    trigger_first_trust_prompt(cx, window, &view);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("workspace-trust-confirm-dialog").is_some());
        assert_eq!(window.find("workspace-trust-cancel").label(), Some("Stay restricted"));
        assert_eq!(view.read(cx).trust_panel.workspace_trust_prompted_for.as_deref(), Some("/workspace"));
        // A second snapshot must not re-arm or stack the same dialog.
        view.update(cx, |view, cx| view.maybe_open_workspace_trust_consent(window, cx));
        assert!(view.read(cx).trust_panel.workspace_trust_confirm.is_some());
    })
    .unwrap();
    cx.run_until_parked();
    assert!(requests.try_recv().is_err(), "no trust write without acknowledgement");
}

#[gpui_kit::test]
fn first_open_trust_prompt_stay_restricted_persists_and_suppresses(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    trigger_first_trust_prompt(cx, window, &view);

    cx.update_window(window, |_, window, cx| {
        window.click("workspace-trust-cancel", cx);
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-confirm-dialog").is_none());
        assert!(view.read(cx).preferences.trust_ui("/workspace").wizard_dismissed);
        // A later configuration refresh in the same launch stays dismissed.
        view.update(cx, |view, cx| view.maybe_open_workspace_trust_consent(window, cx));
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-confirm-dialog").is_none());
    })
    .unwrap();
    cx.run_until_parked();
    assert!(requests.try_recv().is_err(), "declining must not write trust");
}

#[gpui_kit::test]
fn first_open_trust_prompt_escape_counts_as_stay_restricted(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    trigger_first_trust_prompt(cx, window, &view);

    cx.update_window(window, |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(view.read(cx).trust_panel.workspace_trust_confirm.is_none());
        assert!(view.read(cx).preferences.trust_ui("/workspace").wizard_dismissed);
        assert!(window.try_find("workspace-trust-banner").is_some(), "restricted UI remains discoverable");
    })
    .unwrap();
    cx.run_until_parked();
    assert!(requests.try_recv().is_err());
}

#[gpui_kit::test]
fn first_open_trust_prompt_grant_sends_one_attested_request(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    trigger_first_trust_prompt(cx, window, &view);

    cx.update_window(window, |_, window, cx| {
        window.click("workspace-trust-confirm", cx);
        window.render_frame(cx);
        assert!(view.read(cx).trust_panel.workspace_trust_confirm.is_some(), "checkbox gates the grant");
    })
    .unwrap();
    cx.run_until_parked();
    assert!(requests.try_recv().is_err());

    cx.update_window(window, |_, window, cx| {
        window.click("workspace-trust-acknowledge", cx);
        window.render_frame(cx);
        window.click("workspace-trust-confirm", cx);
        window.render_frame(cx);
        assert!(view.read(cx).trust_panel.workspace_trust_confirm.is_none());
    })
    .unwrap();
    cx.run_until_parked();
    let BackendCommand::Request { method, params } = requests.try_recv().expect("attested grant") else {
        panic!("a request is expected");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::WORKSPACE_TRUST_UPDATE);
    assert_eq!(params["level"], "full_auto");
    assert_eq!(params["confirmed"], true);
    assert!(params.get("workspace").is_none(), "grants target the active workspace");
    assert!(requests.try_recv().is_err(), "exactly one request");
}

#[gpui_kit::test]
fn first_open_trust_prompt_defers_while_a_turn_is_active(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    running_turn_without_content(cx, &view);

    trigger_first_trust_prompt(cx, window, &view);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("workspace-trust-confirm-dialog").is_none());
        assert!(view.read(cx).trust_panel.workspace_trust_prompted_for.is_none(), "the prompt stays armed");
    })
    .unwrap();
}

#[gpui_kit::test]
fn first_open_trust_prompt_skips_an_already_trusted_workspace(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    view.update(cx, |view, _| {
        if let Some(config) = view.configuration.as_mut() {
            config.workspace_trust.current = Some(WorkspaceTrustLevelWire::FullAuto);
        }
    });

    trigger_first_trust_prompt(cx, window, &view);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("workspace-trust-confirm-dialog").is_none());
        assert!(view.read(cx).trust_panel.workspace_trust_prompted_for.is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn another_restricted_folder_gets_its_own_first_open_prompt(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    trigger_first_trust_prompt(cx, window, &view);
    cx.update_window(window, |_, window, cx| {
        window.click("workspace-trust-cancel", cx);
        window.render_frame(cx);
    })
    .unwrap();
    view.update(cx, |view, cx| {
        view.workspace = Some(PathBuf::from("/other/project"));
        if let Some(info) = view.service_info.as_mut() {
            info.workspace = "/other/project".to_owned();
        }
        cx.notify();
    });

    trigger_first_trust_prompt(cx, window, &view);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("workspace-trust-confirm-dialog").is_some());
        assert_eq!(view.read(cx).trust_panel.workspace_trust_prompted_for.as_deref(), Some("/other/project"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn revocation_rearms_the_first_open_prompt(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    trigger_first_trust_prompt(cx, window, &view);
    cx.update_window(window, |_, window, cx| {
        window.click("workspace-trust-confirm", cx);
        let granted = serde_json::json!({
            "current": "full_auto",
            "entries": [{ "workspace": "/workspace", "level": "full_auto", "trustedAt": 7 }]
        });
        view.update(cx, |view, cx| view.apply_workspace_trust_response(granted, cx));
        assert!(view.read(cx).trust_panel.workspace_trust_prompted_for.is_none());
        // A revocation reported by a later snapshot returns this folder to
        // Restricted Mode, where the first-open prompt applies again.
        view.update(cx, |view, cx| {
            if let Some(config) = view.configuration.as_mut() {
                config.workspace_trust.current = None;
            }
            cx.notify();
        });
    })
    .unwrap();

    trigger_first_trust_prompt(cx, window, &view);
    cx.update_window(window, |_, window, _cx| {
        assert!(window.try_find("workspace-trust-confirm-dialog").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn first_open_trust_prompt_defers_while_a_paint_above_overlay_is_open(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    view.update(cx, |view, cx| {
        view.tag_panel.tag_manager_open = true;
        cx.notify();
    });

    trigger_first_trust_prompt(cx, window, &view);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("workspace-trust-confirm-dialog").is_none());
        assert!(view.read(cx).trust_panel.workspace_trust_prompted_for.is_none(), "the prompt is still armed");
    })
    .unwrap();
}

#[gpui_kit::test]
fn declining_after_a_workspace_change_does_not_record_the_old_folder(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    trigger_first_trust_prompt(cx, window, &view);
    view.update(cx, |view, cx| {
        view.workspace = Some(PathBuf::from("/other/project"));
        cx.notify();
    });

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.cancel_trust_consent(window, cx));
        window.render_frame(cx);
        assert!(view.read(cx).trust_panel.workspace_trust_confirm.is_none());
        assert!(
            !view.read(cx).preferences.trust_ui("/workspace").wizard_dismissed,
            "a stale prompt cannot decline a different folder"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn skills_consent_retries_after_a_rejected_grant(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    view.update(cx, |view, _| {
        if let Some(config) = view.configuration.as_mut() {
            config.bundled_skills_consent = Some(vtcode_desktop_protocol::BundledSkillsConsent::Unasked);
        }
    });
    trigger_first_trust_prompt(cx, window, &view);

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.confirm_trust_consent(window, cx));
        window.render_frame(cx);
        assert!(view.read(cx).trust_panel.workspace_trust_confirm.is_none());
        assert!(window.try_find("skills-consent-dialog").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn skills_consent_waits_for_the_trust_prompt(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_trust(&view, cx, commands);
    view.update(cx, |view, _| {
        if let Some(config) = view.configuration.as_mut() {
            config.bundled_skills_consent = Some(vtcode_desktop_protocol::BundledSkillsConsent::Unasked);
        }
    });

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.maybe_open_workspace_trust_consent(window, cx);
            view.maybe_open_skills_consent(window, cx);
        });
        window.render_frame(cx);
        assert!(window.try_find("workspace-trust-confirm-dialog").is_some());
        assert!(window.try_find("skills-consent-dialog").is_none(), "overlays must not stack");

        view.update(cx, |view, cx| view.cancel_trust_consent(window, cx));
        window.render_frame(cx);
        assert!(window.try_find("skills-consent-dialog").is_some(), "the deferred card opens after trust");
    })
    .unwrap();
}
