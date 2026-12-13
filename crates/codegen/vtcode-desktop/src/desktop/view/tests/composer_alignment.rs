use super::*;
use crate::desktop::preferences::ChatWidth;
use gpui_kit::component::theme::Theme;

/// Zen without a workspace (the reported screenshot): the context row above
/// the input and the button row below it must share one leading spine with
/// the input text, which itself sits on the transcript spine. Button frames
/// sit on the spine; same-size ghost buttons carry identical internal
/// padding, so their labels follow.
#[gpui_kit::test]
fn composer_rows_share_one_leading_spine_in_zen_without_workspace(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.workspace = None;
    });
    cx.update_window(window, |_, window, cx| {
        window.press("ctrl-cmd-z", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("composer-context").is_some(),
            "zen without a workspace shows the context row above the input"
        );
    })
    .unwrap();

    // Asymmetric extremes: the spine must hold at the smallest and largest
    // UI base sizes, where rem-based wrapper insets and fixed-px Kit text
    // metrics diverge most.
    for base_size in [14., 24.] {
        cx.update(|cx| {
            Theme::update(cx, |theme| {
                theme.font_size = px(base_size);
            });
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let context = window.find("composer-context").bounds();
            let frame = window.find("message-composer-frame").bounds();
            let cluster = window.find("composer-secondary-options").bounds();
            let workspace_button = window.find("composer-workspace").bounds();
            let attach_button = window.find("attach-files").bounds();
            let model_button = window.find("pick-model").bounds();
            let mode_button = window.find("composer-mode").bounds();
            let policy_button = window.find("composer-policy").bounds();
            let policy_label = window.find("composer-policy-label").bounds();
            let send = window.find("send-prompt").bounds();
            assert_eq!(send.size.width, send.size.height, "Send stays circular at {base_size}px");

            // The frame carries no horizontal inset, so the context row
            // starts on the frame edge and its buttons land on the input
            // spine directly.
            assert!(
                (context.origin.x - frame.origin.x).abs() <= px(1.),
                "context row starts on the frame edge at {base_size}px: context={context:?} frame={frame:?}"
            );
            assert!(
                (workspace_button.origin.x - attach_button.origin.x).abs() <= px(1.),
                "context-row buttons start on the button-row spine at {base_size}px: workspace={workspace_button:?} attach={attach_button:?}"
            );
            // The leading group and the trailing send cluster share one row
            // at typical sizes. At larger zoom the row wraps: both lines then
            // restart on the leading spine and send rides the model's line.
            let frame_right = frame.origin.x + frame.size.width;
            if (model_button.origin.y - attach_button.origin.y).abs() <= px(1.) {
                let leading = cluster.origin.x - frame.origin.x;
                let trailing = frame_right - (send.origin.x + send.size.width);
                assert!(
                    (trailing - leading).abs() <= px(1.),
                    "send keeps a symmetric trailing lane at {base_size}px: leading={leading:?} trailing={trailing:?} frame={frame:?} send={send:?}"
                );
                for (name, button) in
                    [("mode", mode_button), ("policy", policy_button), ("send", send)]
                {
                    let drift = (button.center().y - model_button.center().y).abs();
                    assert!(
                        drift <= px(1.),
                        "button row shares one center line at {base_size}px: {name} drifts {drift:?} from model: model={model_button:?} other={button:?}"
                    );
                }
            } else {
                assert!(
                    (model_button.origin.x - attach_button.origin.x).abs() <= px(1.),
                    "wrapped lines share the leading spine at {base_size}px: attach={attach_button:?} model={model_button:?}"
                );
                assert!(
                    (send.center().y - model_button.center().y).abs() <= px(1.),
                    "send rides the model's wrapped line at {base_size}px: send={send:?} model={model_button:?}"
                );
                for (name, button) in
                    [("attach", attach_button), ("mode", mode_button), ("policy", policy_button), ("send", send)]
                {
                    assert!(
                        button.origin.x + button.size.width <= frame_right + px(1.),
                        "{name} stays inside the frame at {base_size}px: button={button:?} frame={frame:?}"
                    );
                }
            }
            let ghost_pad = policy_label.origin.x - policy_button.origin.x;
            assert!(
                ghost_pad >= px(0.),
                "policy label sits inside its button frame at {base_size}px: pad={ghost_pad:?} label={policy_label:?} button={policy_button:?}"
            );
        })
        .unwrap();
    }
}

/// The reported screenshot: the pending `Running` label and the composer
/// input sat right of the transcript body. Borderless text across the
/// transcript body, pending row, thread header, and composer frame must
/// share one leading spine in both modes. The assistant body is Kit-owned
/// geometry this change does not touch, so it is the independent
/// reference; ghost button labels intentionally stay inset by button
/// padding (matching transcript tool rows), only frames join the spine.
#[gpui_kit::test]
fn transcript_text_and_chrome_hold_their_spines(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    running_turn_without_content(cx, &view);
    view.update(cx, |view, _| {
        view.transcript.push(TranscriptItem::new(
            "spine-answer".into(),
            "assistant".into(),
            "VT Code".into(),
            "Sharing the spine.".into(),
        ));
        view.transcript.push(TranscriptItem::new(
            "spine-tool".into(),
            "tool".into(),
            "Read Cargo.toml".into(),
            "completed\nmanifest".into(),
        ));
    });

    // Asymmetric extremes: rem-based Kit insets scale with the base size
    // while the column caps stay fixed, so drift shows most at the ends.
    for base_size in [14., 24.] {
        cx.update(|cx| {
            Theme::update(cx, |theme| {
                theme.font_size = px(base_size);
            });
        });
        // Each zoom level re-arms the running turn the idle assertions
        // below complete, so the pending row is up in both iterations.
        // Clearing the finished id keeps the repeat completion below
        // from tripping the stale-turn guard.
        view.update(cx, |view, _| {
            view.running = true;
            view.turn_content_seen = false;
            view.turn_lifecycle.finished_turn_id = None;
        });
        // Normal mode: header, pending row, and full button row visible.
        // While the turn runs, the header row starts with the running
        // indicator on the spine and the title follows after it; once
        // idle, the title itself starts on the spine.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let body = window.find("message-body-spine-answer").bounds();
            let tool_title = window.find("tool-title-spine-tool").bounds();
            let pending = window.find("turn-pending-label").bounds();
            let running_mark = window.find("thread-header-running").bounds();
            let frame = window.find("message-composer-frame").bounds();
            let attach = window.find("attach-files").bounds();
            let policy = window.find("composer-policy").bounds();
            let policy_label = window.find("composer-policy-label").bounds();
            // Chrome shares one leading edge; transcript text insets to the
            // header title spine. Only the row-leading button joins the
            // chrome spine; siblings follow after it with row gaps (center
            // line pinned below by the button-row test).
            for (name, other) in [("pending", pending), ("running", running_mark), ("attach", attach)] {
                assert!(
                    (other.origin.x - frame.origin.x).abs() <= px(1.),
                    "{name} starts on the chrome spine at {base_size}px: frame={frame:?} other={other:?}"
                );
            }
            assert!(
                (body.origin.x - tool_title.origin.x).abs() <= px(1.),
                "assistant text starts on the header title spine at {base_size}px: body={body:?} title={tool_title:?}"
            );
            assert!(
                (frame.center().x - body.center().x).abs() <= px(1.),
                "composer stays centered on the transcript column at {base_size}px: frame={frame:?} body={body:?}"
            );
            assert!(
                policy_label.origin.x > policy.origin.x,
                "ghost labels stay inset by button padding at {base_size}px: label={policy_label:?} button={policy:?}"
            );

            view.update(cx, |view, cx| {
                view.handle_backend_event(turn_completed_event("session", "turn-1"), cx);
                assert!(!view.running);
            });
            window.render_frame(cx);
            assert!(window.try_find("turn-pending").is_none());
            assert!(window.try_find("thread-header-running").is_none());
            let idle_frame = window.find("message-composer-frame").bounds();
            let idle_title = window.find("thread-title").bounds();
            assert!(
                (idle_title.origin.x - idle_frame.origin.x).abs() <= px(1.),
                "idle title starts on the chrome spine at {base_size}px: frame={idle_frame:?} title={idle_title:?}"
            );
        })
        .unwrap();

        // Zen mode: narrower column, header and attach action hidden.
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, _| {
                view.running = true;
                view.turn_content_seen = false;
                view.turn_lifecycle.finished_turn_id = None;
            });
            window.press("ctrl-cmd-z", cx);
            window.render_frame(cx);
            assert!(window.try_find("thread-header").is_none());
            let body = window.find("message-body-spine-answer").bounds();
            let tool_title = window.find("tool-title-spine-tool").bounds();
            let pending = window.find("turn-pending-label").bounds();
            let frame = window.find("message-composer-frame").bounds();
            assert!(
                (pending.origin.x - frame.origin.x).abs() <= px(1.),
                "zen pending starts on the chrome spine at {base_size}px: frame={frame:?} pending={pending:?}"
            );
            assert!(
                (body.origin.x - tool_title.origin.x).abs() <= px(1.),
                "zen assistant text starts on the header title spine at {base_size}px: body={body:?} title={tool_title:?}"
            );
            assert!(
                (frame.center().x - body.center().x).abs() <= px(1.),
                "zen composer stays centered on the transcript column at {base_size}px: frame={frame:?} body={body:?}"
            );
            window.press("ctrl-cmd-z", cx);
            window.render_frame(cx);
            assert!(window.try_find("thread-header").is_some());
        })
        .unwrap();
    }
}

/// Normal mode with a workspace: the option group, model cluster, and send
/// action share one center line, and the send action keeps a symmetric
/// trailing lane against the leading option group. Sidebar and inspector
/// stay closed (their production defaults), so the column fits the row
/// without wrapping even at the largest zoom; the wrapped narrow-column
/// layout is responsive fallback, not the aligned state pinned here.
#[gpui_kit::test]
fn composer_button_row_stays_aligned_in_normal_mode(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.pane_layout.sidebar_open = false;
        view.inspector.inspector_open = false;
    });
    for base_size in [14., 24.] {
        cx.update(|cx| {
            Theme::update(cx, |theme| {
                theme.font_size = px(base_size);
            });
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let frame = window.find("message-composer-frame").bounds();
            let attach = window.find("attach-files").bounds();
            let model_button = window.find("pick-model").bounds();
            let mode_button = window.find("composer-mode").bounds();
            let policy_button = window.find("composer-policy").bounds();
            let send = window.find("send-prompt").bounds();
            let frame_right = frame.origin.x + frame.size.width;

            if (model_button.origin.y - attach.origin.y).abs() <= px(1.) {
                for (name, button) in
                    [("attach", attach), ("mode", mode_button), ("policy", policy_button), ("send", send)]
                {
                    let drift = (button.center().y - model_button.center().y).abs();
                    assert!(
                        drift <= px(1.),
                        "button row shares one center line at {base_size}px: {name} drifts {drift:?} from model: frame={frame:?} attach={attach:?} mode={mode_button:?} policy={policy_button:?} model={model_button:?} send={send:?}"
                    );
                }
                let leading = attach.origin.x - frame.origin.x;
                let trailing = frame_right - (send.origin.x + send.size.width);
                assert!(
                    (trailing - leading).abs() <= px(1.),
                    "send keeps a symmetric trailing lane at {base_size}px: leading={leading:?} trailing={trailing:?} frame={frame:?} send={send:?}"
                );
            } else {
                // Wrapped fallback (largest zoom): both lines restart on the
                // leading spine, send rides the model's line, and nothing
                // escapes the frame.
                assert!(
                    (model_button.origin.x - attach.origin.x).abs() <= px(1.),
                    "wrapped lines share the leading spine at {base_size}px: frame={frame:?} attach={attach:?} model={model_button:?}"
                );
                let send_drift = (send.center().y - model_button.center().y).abs();
                assert!(
                    send_drift <= px(1.),
                    "send rides the model's wrapped line at {base_size}px: drift={send_drift:?} model={model_button:?} send={send:?}"
                );
                for (name, button) in
                    [("attach", attach), ("mode", mode_button), ("policy", policy_button), ("send", send)]
                {
                    let right = button.origin.x + button.size.width;
                    assert!(
                        right <= frame_right + px(1.),
                        "{name} stays inside the frame at {base_size}px: right={right:?} frame={frame:?} button={button:?}"
                    );
                }
            }
        })
        .unwrap();
    }
}

/// Regression for the reported screenshot: in a wide column the flexible
/// model pill stretched to its 336px cap, and the Kit button's
/// `justify_between` caret layout pushed the caret to the far edge of the
/// stretched box, leaving a dead gap between the model label and its caret
/// while every other pill kept its caret beside its label. The pill must
/// shrink-wrap its label (caret included) in a wide column and still pack
/// against effort/send with the row gap; `justify_end` on the trailing
/// cluster, not a growing model button, owns the trailing edge.
#[gpui_kit::test]
fn model_button_shrink_wraps_in_a_wide_column(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.pane_layout.sidebar_open = false;
        view.inspector.inspector_open = false;
        view.configuration = Some(runtime_options_config());
        view.set_chat_width(ChatWidth::FullExtend, cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let frame = window.find("message-composer-frame").bounds();
        let model = window.find("pick-model").bounds();
        let effort = window.find("composer-effort").bounds();
        let send = window.find("send-prompt").bounds();
        assert!(
            model.size.width < px(260.),
            "model pill shrink-wraps its short label instead of stretching toward the cap: {model:?}"
        );
        let effort_gap = effort.left() - model.right();
        assert!(
            effort_gap >= px(0.) && effort_gap <= px(12.),
            "effort packs against the model pill with the row gap: gap={effort_gap:?} model={model:?} effort={effort:?}"
        );
        assert!(
            (send.right() - frame.right()).abs() <= px(1.),
            "send still owns the trailing edge: send={send:?} frame={frame:?}"
        );
        assert!(
            (model.center().y - effort.center().y).abs() <= px(1.),
            "model and effort share the row: model={model:?} effort={effort:?}"
        );
    })
    .unwrap();
}

/// The accent ring is a real edge. While it is painted the draft group and
/// its action row inset from the ring instead of hugging the border (the
/// reported screenshot had text ~4px and the send button ~2px from it). The
/// borderless idle composer keeps the transcript spine, so the inset is
/// conditional and scales with the UI font.
#[gpui_kit::test]
fn composer_highlight_insets_content_from_the_ring(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    // Match the reported screenshot: a wide column keeps the action row on
    // one line, so the send button really does own the trailing edge.
    view.update(cx, |view, cx| {
        view.pane_layout.sidebar_open = false;
        view.inspector.inspector_open = false;
        view.set_chat_width(ChatWidth::FullExtend, cx);
    });
    for base_size in [14., 24.] {
        cx.update(|cx| {
            Theme::update(cx, |theme| {
                theme.font_size = px(base_size);
            });
        });
        cx.update_window(window, |_, window, cx| {
            // Reset to the borderless surface before each zoom pass.
            view.update(cx, |view, cx| {
                view.composer_panel
                    .composer
                    .update(cx, |input, cx| input.set_value("", window, cx));
            });
            window.render_frame(cx);
            let (_, auto) = view.read(cx).composer_expansion(cx);
            assert!(!auto, "empty draft must not engage the accent ring");
            let group = window.find("message-composer").bounds();
            let attach = window.find("attach-files").bounds();
            let addon = window.find("composer-actions").bounds();
            assert!(
                (attach.left() - group.left()).abs() <= px(1.),
                "idle content starts on the spine at {base_size}px: attach={attach:?} group={group:?}"
            );
            assert!(
                (addon.left() - group.left()).abs() <= px(1.),
                "idle action row starts on the group edge at {base_size}px: addon={addon:?} group={group:?}"
            );
            assert!(
                (group.right() - addon.right()).abs() <= px(1.),
                "idle action row ends on the frame edge at {base_size}px: addon={addon:?} group={group:?}"
            );

            // A long draft auto-expands and paints the accent ring.
            let long = (1..=8).map(|line| format!("line {line}")).collect::<Vec<_>>().join("\n");
            view.update(cx, |view, cx| {
                view.composer_panel
                    .composer
                    .update(cx, |input, cx| input.set_value(long.as_str(), window, cx));
            });
            window.render_frame(cx);
            let (expanded, auto) = view.read(cx).composer_expansion(cx);
            assert!(expanded && auto, "long draft engages the accent ring");
            let frame = window.find("message-composer-frame").bounds();
            let group = window.find("message-composer").bounds();
            let attach = window.find("attach-files").bounds();
            let addon = window.find("composer-actions").bounds();
            let send = window.find("send-prompt").bounds();
            // `px_3()` = 0.75rem of inner padding owned by the framed surface.
            // The group fills the ring's content box (inside its 1px border),
            // so both group edges are inset by the border plus that padding.
            let inset = px(window.rem_size().as_f32() * 0.75 + 1.);
            assert!(
                (group.left() - frame.left() - inset).abs() <= px(1.),
                "ring insets the leading edge at {base_size}px: group={group:?} frame={frame:?} inset={inset:?}"
            );
            assert!(
                (frame.right() - group.right() - inset).abs() <= px(1.),
                "ring insets the trailing edge at {base_size}px: group={group:?} frame={frame:?} inset={inset:?}"
            );
            assert!(
                (addon.left() - group.left()).abs() <= px(1.),
                "action row fills the inset group at {base_size}px: addon={addon:?} group={group:?}"
            );
            assert!(
                (group.right() - addon.right()).abs() <= px(1.),
                "action row ends on the inset group edge at {base_size}px: addon={addon:?} group={group:?}"
            );
            assert!(
                (attach.left() - addon.left()).abs() <= px(1.),
                "leading action follows the inset spine at {base_size}px: attach={attach:?} addon={addon:?}"
            );
            assert!(
                (send.right() - addon.right()).abs() <= px(1.),
                "send owns the inset trailing edge at {base_size}px: send={send:?} addon={addon:?}"
            );
            // Both ends clear the ring itself.
            assert!(
                attach.left() - frame.left() >= inset,
                "leading action clears the ring at {base_size}px: attach={attach:?} frame={frame:?}"
            );
            assert!(
                frame.right() - send.right() >= inset,
                "send clears the ring at {base_size}px: send={send:?} frame={frame:?}"
            );
            // The frame adds `pb_1()` on top of the group's `pb_1()`; the
            // action row clears the bottom border instead of sitting against it.
            let bottom_gap = frame.bottom() - addon.bottom();
            assert!(
                (bottom_gap - (px(window.rem_size().as_f32() * 0.5) + px(1.))).abs() <= px(2.),
                "action row clears the bottom ring at {base_size}px: gap={bottom_gap:?} frame={frame:?} addon={addon:?}"
            );
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn zen_connection_actions_keep_order_wrap_and_visibility(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let ids = ["composer-workspace", "composer-cli-webmcp", "composer-connect-cli"];
    view.update(cx, |view, cx| {
        view.pane_layout.zen_mode = true;
        view.workspace = None;
        cx.notify();
    });
    cx.simulate_window_resize(window, size(px(960.), px(720.)));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let [workspace, webmcp, cli] = ids.map(|id| window.find(id));
        assert_eq!(workspace.label(), Some("Workspace"));
        assert_eq!(webmcp.label(), Some("WebMCP"));
        assert_eq!(cli.label(), Some("VT Code CLI"));
        assert_eq!(cli.description(), Some("Open Settings → Connections"));
        assert!(workspace.bounds().right() <= webmcp.bounds().left());
        assert!(webmcp.bounds().right() <= cli.bounds().left());
        assert_eq!(workspace.bounds().top(), cli.bounds().top());
        assert!(window.try_find("composer-webmcp-connected-dot").is_none());
    })
    .unwrap();

    cx.simulate_window_resize(window, size(px(360.), px(720.)));
    view.update(cx, |view, cx| {
        view.webmcp_panel.webmcp_status = Some(vtcode_desktop_protocol::webmcp::WebmcpBridgeStatus {
            running: true,
            endpoint: None,
            allowed_origins: vec![],
            session_id: None,
            turns_available: false,
            workspace: String::new(),
        });
        cx.notify();
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let row = window.find("composer-context").bounds();
        let [workspace, webmcp, cli] = ids.map(|id| window.find(id));
        assert_eq!(webmcp.label(), Some("WebMCP connected"));
        assert!(window.try_find("composer-webmcp-connected-dot").is_some());
        assert!(cli.bounds().top() > workspace.bounds().top(), "narrow composer should wrap");
        for action in [workspace, webmcp, cli] {
            assert!(action.bounds().left() >= row.left() && action.bounds().right() <= row.right());
        }
    })
    .unwrap();

    for (zen, workspace, pending) in [
        (false, None, false),
        (true, Some(PathBuf::from("/project/selected")), false),
        (true, None, true),
    ] {
        view.update(cx, |view, cx| {
            view.pane_layout.zen_mode = zen;
            view.workspace = workspace;
            view.workspace_selection.workspace_selection_pending = pending;
            cx.notify();
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(ids.into_iter().all(|id| window.try_find(id).is_none()));
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn zen_cli_action_opens_connections_settings(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.pane_layout.zen_mode = true;
        view.workspace = None;
        cx.notify();
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("composer-connect-cli", cx);
        window.render_frame(cx);
        assert!(view.read(cx).current_route() == Route::Settings);
        assert!(window.try_find("connections-settings").is_some());
    })
    .unwrap();
}
