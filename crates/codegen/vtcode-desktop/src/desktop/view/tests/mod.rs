pub(super) use gpui_kit::Focusable;
pub(super) use gpui_kit::Styled;
pub(super) use gpui_kit::component::theme::ActiveTheme;
pub(super) use std::path::{Path, PathBuf};
pub(super) use std::time::Duration;

pub(super) use gpui_kit::component::WindowExt as _;
pub(super) use gpui_kit::component::select::SelectEvent;
pub(super) use gpui_kit::test::{TestEventExt as _, TestWindowExt};
pub(super) use gpui_kit::{
    AnyWindowHandle, AppContext, Bounds, CursorStyle, Entity, InputEvent, MouseButton, TestAppContext, WindowBounds,
    WindowOptions, point, px, size,
};
pub(super) use serde_json::json;

pub(super) use super::login_items::LoginItemStatus;
pub(super) use super::navigation_history::{NavigationLocation, PendingNavigation};
pub(super) use super::terminal_panel::{
    terminal_cols_for_width, terminal_content_rows, terminal_row_height, terminal_rows_for_height,
};
pub(super) use super::{
    ActivityState, DesktopButtonExt, DesktopView, DiscardIntent, ExternalLaunchCall, FixedRowSizeCache,
    HandoffScriptCall, MAX_UI_EVENTS_PER_TICK, Route, SESSION_LIST_PAGE_SIZE, TestLaunchIntercept, ThemeMode,
    WorkspacePickerSurface, append_restored_output_page, content_page_title, eyebrow_label, group_box_title,
    opaque_path_element_id, panel_title, restored_output_for_copy, row_description, row_title,
    scale_row_height_for_ui_font, section_label, workspace_picker_options,
};
pub(super) use crate::desktop::files::{ExternalEditor, FileEntry};
pub(super) use crate::desktop::option_element_id;
pub(super) use crate::desktop::preferences::{CliTerminal, FileOpenDestination};
pub(super) use crate::desktop::transcript::MAX_TRANSCRIPT_ITEMS;
pub(super) use crate::desktop::transcript::TranscriptItem;
pub(super) use crate::desktop::transport::{BackendCommand, BackendEvent, BackendHandle};

/// Redirect preference writes away from the real user home for GUI tests.
fn isolate_preferences() -> PathBuf {
    crate::desktop::preferences::install_test_preferences_path()
}

/// Settles Kit fade animations (e.g. `pick-model-fade`, 180ms) by moving the
/// executor clock. Since gpui-kit 0.9.0, `Animation` follows the test clock,
/// so a fade stays at opacity 0 — and its controls fail click visibility —
/// until the clock advances. Call after the last fade-triggering state
/// change and before clicking faded controls; the next `render_frame`
/// samples the settled opacity.
fn settle_fade_animations(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(250));
}

/// Snapshot observed elements (path, role, label, value, rounded bounds,
/// visibility, and state flags) against a named, committed `.snap` file in
/// `view/tests/snapshots/`. Labels are accessibility names, not rendered
/// text, so pair this layout oracle with interaction assertions. Adapted
/// from openai/codex `assert_chatwidget_snapshot!`
/// (`codex-rs/tui/src/chatwidget/tests.rs` @ 817abdd01dd3, Apache-2.0):
/// explicit names in a fixed snapshot directory.
pub(super) fn assert_element_snapshot(name: &str, elements: &[gpui_kit::test::ElementSnapshot]) {
    let dump = elements
        .iter()
        .map(|element| {
            let bounds = element.bounds();
            // Leaf readable id only: full paths carry entity counters and
            // code locations that churn on unrelated edits.
            let leaf_id = element
                .path()
                .iter()
                .rev()
                .find_map(|segment| match segment {
                    gpui_kit::ElementId::Name(name) => Some(name.to_string()),
                    gpui_kit::ElementId::NamedInteger(name, _) => Some(name.to_string()),
                    _ => None,
                })
                .unwrap_or_else(|| "element".to_string());
            format!(
                "{leaf_id} role={:?} label={:?} value={:?} bounds=({:.0},{:.0},{:.0},{:.0}) visible={} \
                 checked={:?} selected={:?} expanded={:?} focused={:?} disabled={:?}",
                element.role(),
                element.label(),
                element.value(),
                f32::from(bounds.origin.x),
                f32::from(bounds.origin.y),
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
                element.visible(),
                element.checked(),
                element.selected(),
                element.expanded(),
                element.focused(),
                element.disabled(),
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut settings = insta::Settings::clone_current();
    settings.set_prepend_module_to_snapshot(false);
    settings.set_snapshot_path(concat!(env!("CARGO_MANIFEST_DIR"), "/src/desktop/view/tests/snapshots"));
    settings.bind(|| {
        insta::assert_snapshot!(name, dump);
    });
}

/// A real 1x1 PNG so the renderer can decode image fixtures and thumbnails.
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49,
    0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0xFC, 0xFF, 0xFF, 0x3F, 0x03, 0x00, 0x05, 0xFE, 0x02, 0xFE, 0xA7, 0x2D, 0x1E,
    0x48, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

/// A decoded-ready thumbnail for attachment-map fixtures that seed the cache
/// directly instead of driving the workspace drop flow.
fn test_thumbnail_image() -> std::sync::Arc<gpui_kit::Image> {
    std::sync::Arc::new(gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, TINY_PNG.to_vec()))
}

/// Assert one chord resolves to the expected action in the given context.
/// Keymaps append, so a reinstalled table leaves identical duplicates behind;
/// dispatch tries the highest-precedence hit first, which is what this pins.
pub(super) fn assert_chord_resolves_to(
    cx: &gpui_kit::App,
    chord: &str,
    context: &str,
    expected: &dyn gpui_kit::Action,
) {
    let resolved = live_chord_bindings(cx, chord, context);
    assert!(!resolved.is_empty(), "chord {chord} must stay live in {context}");
    assert!(
        gpui_kit::Action::partial_eq(resolved[0].action(), expected),
        "chord {chord} resolved to the wrong action in {context}"
    );
}

/// Assert one chord resolves exactly once to the expected action: the fresh
/// binding with no lingering stale copy beneath it.
pub(super) fn assert_chord_resolves_once_to(
    cx: &gpui_kit::App,
    chord: &str,
    context: &str,
    expected: &dyn gpui_kit::Action,
) {
    let resolved = live_chord_bindings(cx, chord, context);
    assert_eq!(resolved.len(), 1, "chord {chord} must resolve exactly once in {context}");
    assert!(
        gpui_kit::Action::partial_eq(resolved[0].action(), expected),
        "chord {chord} resolved to the wrong action in {context}"
    );
}

/// Assert one chord resolves to nothing in the given context: unbound, or
/// retired by a `NoAction` shadow after a rebind.
pub(super) fn assert_chord_dead(cx: &gpui_kit::App, chord: &str, context: &str) {
    let resolved = live_chord_bindings(cx, chord, context);
    assert!(resolved.is_empty(), "chord {chord} must stay dead in {context}");
}

fn live_chord_bindings(cx: &gpui_kit::App, chord: &str, context: &str) -> Vec<gpui_kit::KeyBinding> {
    // `parse` needs a `'static` source; none of these chords use `secondary-`,
    // so the host-OS parse resolves them identically.
    let keystroke = gpui_kit::Keystroke::parse_with_os(chord, super::shortcuts::host_operating_system()).unwrap();
    let context = gpui_kit::KeyContext::parse(context).unwrap();
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let (resolved, _) = keymap.bindings_for_input(&[keystroke], &[context]);
    resolved.into_iter().collect()
}

/// Deliver an interaction event as the selected session, the shared arrange
/// step for interaction panel tests.
fn deliver(
    view: &Entity<DesktopView>,
    interaction: vtcode_desktop_protocol::InteractionRequest,
    cx: &mut TestAppContext,
) {
    view.update(cx, |view, cx| {
        view.selected_session_id = Some(interaction.session_id.clone());
        view.handle_backend_event(BackendEvent::Interaction(interaction), cx);
    });
}

fn focus_panel(view: &Entity<DesktopView>, window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        view.update(cx, |view, cx| view.interaction_panel.interaction_focus.focus(window, cx));
        window.render_frame(cx);
    })
    .unwrap();
}

/// Drive Kit 1.0's asynchronous `open_window` to completion on the test
/// platform: spawn it, then park the executor until the window exists.
type OpenWindowResult<V> = std::rc::Rc<std::cell::RefCell<Option<(AnyWindowHandle, Entity<V>)>>>;

pub(super) fn open_window_sync<V>(
    cx: &mut TestAppContext,
    options: WindowOptions,
    build: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> Entity<V> + 'static,
) -> (AnyWindowHandle, Entity<V>)
where
    V: gpui_kit::Render + 'static,
{
    let result: OpenWindowResult<V> = std::rc::Rc::new(std::cell::RefCell::new(None));
    let captured = result.clone();
    cx.update(|cx| {
        let task = gpui_kit::open_window(options, cx, build);
        cx.spawn(async move |cx| {
            let opened = task.await.expect("open test window");
            cx.update(|_| *captured.borrow_mut() = Some(opened));
        })
        .detach();
    });
    cx.run_until_parked();
    result.borrow_mut().take().expect("open window task completed")
}

/// Synchronous test wrapper over the async main-window activation.
pub(super) fn open_main_window_sync(
    cx: &mut TestAppContext,
    preferences: Option<crate::desktop::preferences::Preferences>,
    startup_link: Option<vtcode_desktop_protocol::handoff_url::HandoffLink>,
) -> AnyWindowHandle {
    let result: std::rc::Rc<std::cell::RefCell<Option<anyhow::Result<AnyWindowHandle>>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    let captured = result.clone();
    cx.update(|cx| {
        super::open_or_activate_main_window(cx, preferences, startup_link, move |opened, _cx| {
            *captured.borrow_mut() = Some(opened);
        });
    });
    cx.run_until_parked();
    result
        .borrow_mut()
        .take()
        .expect("main window callback fired")
        .expect("open main window")
}

pub(super) fn open_desktop(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<DesktopView>) {
    open_desktop_sized(cx, 1280., 900.)
}

/// The `update/status` / `update/check` snapshot body. Shared by the
/// notification fixture, the About-row tests, and the install-progress
/// tests, which apply it directly.
fn update_status_json(current: &str, latest: Option<&str>, available: bool) -> serde_json::Value {
    json!({
        "currentVersion": current,
        "latestVersion": latest,
        "updateAvailable": available,
        "releaseUrl": latest.map(|version| format!("https://github.com/vinhnx/vtcode/releases/tag/v{version}")),
        "channel": "stable",
        "checkDue": false,
    })
}

/// Open the desktop, prepare a real workspace, and toggle the terminal on.
/// Returns the tempdir so the shell's cwd outlives the test.
pub(super) fn open_workspace_terminal(
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<DesktopView>, tempfile::TempDir) {
    let (window, view) = open_desktop(cx);
    let dir = tempfile::tempdir().unwrap();
    view.update(cx, |view, cx| {
        view.prepare_workspace(dir.path(), cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::ToggleTerminal), cx);
    })
    .unwrap();
    cx.run_until_parked();
    (window, view, dir)
}

fn open_desktop_sized(cx: &mut TestAppContext, width: f32, height: f32) -> (AnyWindowHandle, Entity<DesktopView>) {
    open_desktop_sized_with_preferences_path(cx, width, height, isolate_preferences(), true)
}

fn open_desktop_with_preferences_path(
    cx: &mut TestAppContext,
    preferences_path: PathBuf,
) -> (AnyWindowHandle, Entity<DesktopView>) {
    open_desktop_sized_with_preferences_path(cx, 1280., 900., preferences_path, true)
}

fn open_desktop_sized_with_preferences_path(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
    preferences_path: PathBuf,
    normal_baseline: bool,
) -> (AnyWindowHandle, Entity<DesktopView>) {
    crate::desktop::preferences::set_test_preferences_path(preferences_path);
    crate::desktop::localization::initialize(crate::desktop::localization::UiLanguage::English);
    cx.update(gpui_kit::init);
    cx.update(super::super::notifications::initialize);
    let preferences = crate::desktop::preferences::Preferences::load();
    cx.update(|cx| super::init_keybindings(cx, &preferences));
    cx.update(super::menu_bar::init_native_menus);
    open_window_sync(
        cx,
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                size(px(width), px(height)),
            ))),
            ..super::desktop_window_options(false)
        },
        move |window, cx| {
            cx.new(move |cx| {
                let mut view = DesktopView::new(window, cx, ThemeMode::Light);
                if normal_baseline {
                    view.workspace = Some(std::env::temp_dir());
                    view.pane_layout.sidebar_open = true;
                    view.inspector.inspector_open = true;
                    // Suite baseline is normal mode; zen-by-default is pinned
                    // by zen_mode_is_active_on_fresh_launch below.
                    view.pane_layout.zen_mode = false;
                }
                view
            })
        },
    )
}

fn connected_webmcp_status() -> vtcode_desktop_protocol::WebmcpBridgeStatus {
    vtcode_desktop_protocol::WebmcpBridgeStatus {
        running: true,
        endpoint: Some("ws://127.0.0.1:4000/webmcp".into()),
        allowed_origins: vec!["https://example.test".into()],
        session_id: Some("session-old".into()),
        turns_available: true,
        workspace: "/workspace-old".into(),
    }
}

fn pending_webmcp_pairing() -> vtcode_desktop_protocol::WebmcpPairResult {
    vtcode_desktop_protocol::WebmcpPairResult {
        endpoint: "ws://127.0.0.1:4000/webmcp".into(),
        origin: "https://example.test".into(),
        pairing_code: "one-time-code".into(),
        expires_in_secs: 60,
    }
}

fn palette_action_id(action: &super::PaletteAction) -> String {
    super::palette_render::palette_entry_element_id(action)
}

/// Opening prompt history fetches cross-thread recents exactly once (an
/// in-flight guard dedups reopens); drain and pin that request so channel
/// assertions observe the submit under test, not the fetch.
pub(super) fn expect_recent_prompts_request(
    requests: &mut tokio::sync::mpsc::Receiver<BackendCommand>,
    scope: super::HistoryScope,
) {
    let BackendCommand::Request { method, params } =
        requests.try_recv().expect("history open fetches cross-thread recents")
    else {
        panic!("expected a backend request");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::SESSION_RECENT_PROMPTS);
    let decoded: vtcode_desktop_protocol::RecentPromptsParams =
        serde_json::from_value(params).expect("typed scope params");
    assert_eq!(decoded.scope, scope);
}

fn agent_message_update_event(session_id: &str, turn_id: &str, item_id: &str, text: &str) -> BackendEvent {
    use vtcode_exec_events::{AgentMessageItem, ItemUpdatedEvent, ThreadEvent, ThreadItem, ThreadItemDetails};

    BackendEvent::ThreadEvent(vtcode_desktop_protocol::ThreadEventNotification {
        session_id: session_id.into(),
        turn_id: Some(turn_id.into()),
        event: vtcode_exec_events::VersionedThreadEvent::new(ThreadEvent::ItemUpdated(ItemUpdatedEvent {
            item: ThreadItem {
                context: None,
                id: item_id.into(),
                details: ThreadItemDetails::AgentMessage(AgentMessageItem { text: text.into() }),
            },
        })),
    })
}

fn tool_invocation_started_event(session_id: &str, turn_id: &str, item_id: &str, tool_name: &str) -> BackendEvent {
    tool_invocation_started_event_with_args(session_id, turn_id, item_id, tool_name, None)
}

fn tool_invocation_started_event_with_args(
    session_id: &str,
    turn_id: &str,
    item_id: &str,
    tool_name: &str,
    arguments: Option<serde_json::Value>,
) -> BackendEvent {
    use vtcode_exec_events::{
        ItemStartedEvent, ThreadEvent, ThreadItem, ThreadItemDetails, ToolCallStatus, ToolInvocationItem,
    };

    BackendEvent::ThreadEvent(vtcode_desktop_protocol::ThreadEventNotification {
        session_id: session_id.into(),
        turn_id: Some(turn_id.into()),
        event: vtcode_exec_events::VersionedThreadEvent::new(ThreadEvent::ItemStarted(ItemStartedEvent {
            item: ThreadItem {
                context: None,
                id: item_id.into(),
                details: ThreadItemDetails::ToolInvocation(Box::new(ToolInvocationItem {
                    tool_name: tool_name.into(),
                    arguments,
                    tool_call_id: None,
                    status: ToolCallStatus::InProgress,
                    outcome: None,
                })),
            },
        })),
    })
}

fn mcp_tool_call_started_event(session_id: &str, turn_id: &str, item_id: &str, tool_name: &str) -> BackendEvent {
    use vtcode_exec_events::{ItemStartedEvent, McpToolCallItem, ThreadEvent, ThreadItem, ThreadItemDetails};

    BackendEvent::ThreadEvent(vtcode_desktop_protocol::ThreadEventNotification {
        session_id: session_id.into(),
        turn_id: Some(turn_id.into()),
        event: vtcode_exec_events::VersionedThreadEvent::new(ThreadEvent::ItemStarted(ItemStartedEvent {
            item: ThreadItem {
                context: None,
                id: item_id.into(),
                details: ThreadItemDetails::McpToolCall(Box::new(McpToolCallItem {
                    tool_name: tool_name.into(),
                    arguments: None,
                    result: None,
                    status: None,
                })),
            },
        })),
    })
}

fn command_execution_started_event(session_id: &str, turn_id: &str, item_id: &str, command: &str) -> BackendEvent {
    use vtcode_exec_events::{
        CommandExecutionItem, CommandExecutionStatus, ItemStartedEvent, ThreadEvent, ThreadItem, ThreadItemDetails,
    };

    BackendEvent::ThreadEvent(vtcode_desktop_protocol::ThreadEventNotification {
        session_id: session_id.into(),
        turn_id: Some(turn_id.into()),
        event: vtcode_exec_events::VersionedThreadEvent::new(ThreadEvent::ItemStarted(ItemStartedEvent {
            item: ThreadItem {
                context: None,
                id: item_id.into(),
                details: ThreadItemDetails::CommandExecution(Box::new(CommandExecutionItem {
                    command: command.into(),
                    arguments: None,
                    aggregated_output: String::new(),
                    exit_code: None,
                    status: CommandExecutionStatus::InProgress,
                })),
            },
        })),
    })
}

fn plan_delta_notification(
    session_id: &str,
    turn_id: &str,
    item_id: &str,
    delta: &str,
    include_checkpoint: bool,
) -> vtcode_desktop_protocol::ThreadEventNotification {
    use vtcode_exec_events::{PlanDeltaEvent, ThreadEvent};

    vtcode_desktop_protocol::ThreadEventNotification {
        session_id: session_id.into(),
        turn_id: Some(turn_id.into()),
        event: vtcode_exec_events::VersionedThreadEvent::new(ThreadEvent::PlanDelta(Box::new(PlanDeltaEvent {
            thread_id: session_id.into(),
            turn_id: turn_id.into(),
            item_id: item_id.into(),
            delta: delta.into(),
            recovery: include_checkpoint.then(Box::default),
        }))),
    }
}

fn file_tree_paths(view: &Entity<DesktopView>, cx: &gpui_kit::App) -> Vec<String> {
    let files_count = view.read(cx).workspace_files.files.len();
    let tree = view.read(cx).workspace_files.file_tree.clone();
    let tree = tree.read(cx);
    (0..files_count)
        .map_while(|index| tree.entry(index).map(|entry| entry.item().id.to_string()))
        .collect()
}

fn file_tree_item_snapshot(window: &mut gpui_kit::Window, index: usize) -> gpui_kit::test::ElementSnapshot {
    window
        .within("file-list")
        .find_all(index)
        .into_iter()
        .find(|item| item.role() == Some(gpui_kit::Role::TreeItem))
        .expect("tree item exposes its semantic role")
}

fn focus_element_by_tab(window: &mut gpui_kit::Window, id: &'static str, cx: &mut gpui_kit::App) {
    for _ in 0..128 {
        if window.try_find(id).is_some_and(|element| element.focused() == Some(true)) {
            return;
        }
        window.press("tab", cx);
        window.render_frame(cx);
    }
    panic!("Tab did not reach focusable element {id}");
}

/// Modal-trap contract: Tab from the last stop wraps to the first, and
/// Shift-Tab from the first wraps to the last — focus never escapes the
/// dialog in either direction.
fn assert_tab_trapped_within_dialog(
    window: &mut gpui_kit::Window,
    first_id: &'static str,
    last_id: &'static str,
    cx: &mut gpui_kit::App,
) {
    focus_element_by_tab(window, last_id, cx);
    window.press("tab", cx);
    window.render_frame(cx);
    assert_eq!(window.find(first_id).focused(), Some(true), "tab from the last stop must wrap to the first");
    window.press("shift-tab", cx);
    window.render_frame(cx);
    assert_eq!(window.find(last_id).focused(), Some(true), "shift-tab from the first stop must wrap to the last");
}

/// Click one thread tab's close button, revealing it first. Folder tabs keep
/// their natural width and the strip scrolls, so the button can sit outside
/// the viewport (and outside hit-testing) until revealed — the same scroll a
/// native pointer user performs. Two frames: the first binds the scroll
/// handle, the second applies the reveal.
pub(super) fn click_thread_tab_close(
    window: &mut gpui_kit::Window,
    view: &Entity<DesktopView>,
    session_id: &str,
    cx: &mut gpui_kit::App,
) {
    if let Some(index) = view.read(cx).session_list.open_tabs.iter().position(|tab| tab == session_id) {
        view.update(cx, |view, _| view.session_list.tab_strip_scroll.scroll_to_item(index));
        window.render_frame(cx);
        window.render_frame(cx);
    }
    window.click(format!("thread-tab-close-{session_id}"), cx);
}

/// Tab until focus leaves `scope`, then keep tabbing until it cycles back in.
/// Route panels do not trap focus, so a fixed tab count breaks whenever any
/// window control is added, removed, or reordered. Bounded; panics naming the
/// scope when the cycle never leaves or never returns. The bound is headroom
/// over the stop count, not a contract: raise it when controls are added.
fn tab_out_and_back_into_scope(
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::App,
    scope: &'static str,
    mut in_scope: impl FnMut(&mut gpui_kit::Window, &mut gpui_kit::App) -> bool,
) {
    for _ in 0..256 {
        if !in_scope(window, cx) {
            break;
        }
        window.press("tab", cx);
        window.render_frame(cx);
    }
    assert!(!in_scope(window, cx), "tab never left {scope}");
    for _ in 0..256 {
        if in_scope(window, cx) {
            return;
        }
        window.press("tab", cx);
        window.render_frame(cx);
    }
    panic!("tab never cycled back into {scope}");
}

/// Embedded-panel contract: the toolbar persists above every panel, visible
/// navigation sits beside it, and the panel stays inside the viewport.
fn assert_panel_embeds(window: &mut gpui_kit::Window, panel_id: &'static str) {
    let panel = window.find(panel_id).bounds();
    let viewport = window.viewport_size();
    let toolbar = window.find("title-bar").bounds();
    assert!(
        panel.origin.y >= toolbar.bottom(),
        "{panel_id} sits below the persistent toolbar: panel={panel:?}, toolbar={toolbar:?}"
    );
    if let Some(navigation) = window.try_find("primary-navigation") {
        let rail = navigation.bounds();
        assert!(
            panel.origin.x >= rail.right() || panel.right() <= rail.left(),
            "{panel_id} sits beside the persistent navigation: panel={panel:?}, rail={rail:?}"
        );
    }
    assert!(
        panel.origin.x + panel.size.width <= viewport.width && panel.origin.y + panel.size.height <= viewport.height,
        "{panel_id} stays inside the viewport: panel={panel:?}, viewport={viewport:?}"
    );
    let chrome = window
        .try_find("primary-navigation")
        .map(|navigation| navigation.bounds().size.width)
        .unwrap_or(px(0.));
    assert!(
        panel.size.width >= viewport.width - chrome - px(100.),
        "{panel_id} fills the content slot: panel={panel:?}, viewport={viewport:?}"
    );
}

/// Press the editor scrim at the panel's top-left corner: inside the
/// scrim, outside the centered dialog card in every layout. (Nav-center
/// clicks can land inside the card and stop there, which is correct
/// product behavior but a useless test target.)
fn click_editor_scrim(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    window.click_at("settings-panel", point(px(2.), px(2.)), cx);
}

fn select_settings_category(window: &mut gpui_kit::Window, index: usize, cx: &mut gpui_kit::App) {
    window.press("home", cx);
    window.render_frame(cx);
    for _ in 0..index {
        window.press("right", cx);
        window.render_frame(cx);
    }
}

fn assert_button_fill(window: &gpui_kit::Window, id: &'static str, fill: gpui_kit::Hsla) {
    let bounds = window.find(id).bounds().scale(window.scale_factor());
    assert!(
        window.painted_quads().iter().any(|quad| {
            quad.background == fill.into()
                && quad.bounds.contains(&bounds.center())
                && (quad.bounds.size.width.0 - bounds.size.width.0).abs() <= 1.0
                && (quad.bounds.size.height.0 - bounds.size.height.0).abs() <= 1.0
        }),
        "{id} should paint its expected resting fill {fill:?}"
    );
}

/// Center a settings-content target in the panel viewport before clicking it.
/// Geometry-driven, so a group added above the target cannot silently push the
/// click out of view (Kit rejects clicks on clipped elements).
fn scroll_settings_into_view(
    window: &mut gpui_kit::Window,
    target: impl Into<gpui_kit::ElementId>,
    cx: &mut gpui_kit::App,
) {
    window.render_frame(cx);
    let target = target.into();
    // Wide viewports host the Kit container (no legacy scroller): center
    // against the panel and scroll from the visible host, whose center
    // sits over the content list (a below-fold target cannot anchor a
    // scroll: test scrolls dispatch at the anchor's position).
    let legacy = window.try_find("settings-content").is_some();
    let viewport = window.find(if legacy { "settings-content" } else { "settings-panel" }).bounds();
    let viewport_center = viewport.origin.y + viewport.size.height / 2.;
    let tb = window.find(target).bounds();
    let target_center = tb.origin.y + tb.size.height / 2.;
    let delta = gpui_kit::ScrollDelta::Pixels(point(px(0.), viewport_center - target_center));
    if legacy {
        window.scroll("settings-content", delta, cx);
    } else {
        // The Kit host id is a state scope, not an element: scroll from
        // the panel, whose center sits over the content list.
        window.scroll("settings-panel", delta, cx);
    }
    window.render_frame(cx);
}

/// Scroll the settings content by a fixed vertical delta. Wide viewports
/// host the Kit container (no legacy scroller), so the scroll anchors on
/// the panel, whose center sits over the content list.
fn scroll_settings_by(window: &mut gpui_kit::Window, dy: gpui_kit::Pixels, cx: &mut gpui_kit::App) {
    let anchor = if window.try_find("settings-content").is_some() {
        "settings-content"
    } else {
        "settings-panel"
    };
    window.scroll(anchor, gpui_kit::ScrollDelta::Pixels(point(px(0.), dy)), cx);
}

/// Scroll a theme row until `id` sits fully inside its viewport. The rows
/// virtualize, so an off-screen swatch is not mounted: resolve its index
/// from the grid order (built-ins plus saved customs) and jump the retained
/// handle there.
fn scroll_theme_into_view(
    window: &mut gpui_kit::Window,
    view: &Entity<DesktopView>,
    id: &'static str,
    cx: &mut gpui_kit::App,
) {
    let theme_id = id.trim_prefix("theme-");
    let customs = view.read(cx).preferences.custom_themes.clone();
    let mode = super::themes::mode_for_selection(theme_id, &customs).unwrap_or(ThemeMode::Light);
    let light = mode == ThemeMode::Light;
    let viewport_id = if light { "theme-list-light" } else { "theme-list-dark" };
    if let Some(item) = window.try_find(id) {
        let viewport = window.find(viewport_id).bounds();
        let bounds = item.bounds();
        if bounds.left() >= viewport.left() - px(1.) && bounds.right() <= viewport.right() + px(1.) {
            return;
        }
    }
    let entries = super::themes::grid_entries_for(mode, &customs);
    let index = entries
        .iter()
        .position(|entry| entry.id() == theme_id)
        .unwrap_or_else(|| panic!("theme swatch {id} is not in the {mode:?} row"));
    view.update(cx, |view, cx| {
        let scroll = if light {
            &view.theme_picker.theme_scroll_light
        } else {
            &view.theme_picker.theme_scroll_dark
        };
        scroll.scroll_to_item(index, gpui_kit::ScrollStrategy::Center);
        cx.notify();
    });
    window.render_frame(cx);
    let viewport = window.find(viewport_id).bounds();
    let item = window.find(id).bounds();
    assert!(
        item.left() >= viewport.left() - px(1.) && item.right() <= viewport.right() + px(1.),
        "theme swatch {id} did not scroll into view: viewport={viewport:?}, item={item:?}"
    );
}

fn horizontal_scroll_item_is_visible(scroll: &gpui_kit::ScrollHandle, index: usize) -> bool {
    let viewport = scroll.bounds();
    let Some(item) = scroll.bounds_for_item(index) else {
        return false;
    };
    let offset = scroll.offset().x;
    item.left() + offset >= viewport.left() - px(1.) && item.right() + offset <= viewport.right() + px(1.)
}

fn menu_action(cx: &gpui_kit::App, menu_name: &str, item_name: &str) -> Box<dyn gpui_kit::Action> {
    cx.get_menus()
        .unwrap()
        .into_iter()
        .find(|menu| menu.name == menu_name)
        .unwrap()
        .items
        .into_iter()
        .find_map(|item| match item {
            gpui_kit::OwnedMenuItem::Action { name, action, .. } if name == item_name => Some(action),
            _ => None,
        })
        .unwrap()
}

fn config_page_setting(path: &str, value: serde_json::Value, group: &str) -> vtcode_desktop_protocol::ConfigSetting {
    vtcode_desktop_protocol::ConfigSetting {
        path: path.into(),
        value,
        origin: Some("workspace".into()),
        label: None,
        type_name: None,
        default_value: None,
        description: None,
        options: Vec::new(),
        group: Some(group.into()),
        group_description: None,
        editable: true,
    }
}

fn runtime_options_config() -> vtcode_desktop_protocol::ConfigurationSnapshot {
    serde_json::from_value(json!({
        "provider": "openai", "model": "gpt-5.6-sol", "authenticated": true, "credentialSetupCommand": "",
        "sandbox": "Ask before protected actions",
        // Common fixture: a trusted workspace. Trust-specific UI tests seed
        // their own restricted snapshot instead of inheriting a CTA globally.
        "workspaceTrust": {"current": "full_auto"},
        "sessionOptions": {"permissionMode": "ask", "mode": "build", "availableModes": [
            {"name":"build", "displayName":"build", "description":"Implementation"},
            {"name":"plan", "displayName":"plan", "description":"Planning"},
            {"name":"auto", "displayName":"auto", "description":"Autonomous implementation"},
            {"name":"duck", "displayName":"duck", "description":"Read-only discussion"},
            {"name":"coordinator", "displayName":"coordinator", "description":"Orchestration"},
            {"name":"custom-reviewer", "displayName":"Custom reviewer", "description":"Workspace primary agent"}
        ], "reasoningEffort": "medium", "supportedEfforts": ["low", "medium", "high"], "speed": "ultrafast", "fastModeSupported": true, "fastModeEnabled": true, "fastModeLabel": "Ultrafast"}
    })).unwrap()
}

/// Mirror of `submit()`: user echo present, turn running, no content yet.
fn running_turn_without_content(cx: &mut TestAppContext, view: &Entity<DesktopView>) {
    use crate::desktop::transcript::TranscriptRole;

    view.update(cx, |view, _| {
        view.selected_session_id = Some("session".into());
        view.transcript.push(TranscriptItem::new(
            "echo-1".into(),
            TranscriptRole::User.as_str().into(),
            "You".into(),
            "hello".into(),
        ));
        view.running = true;
        view.turn_content_seen = false;
        view.turn_lifecycle.active_turn_id = None;
        view.status = rust_i18n::t!("app.composer.submitting_turn").to_string();
    });
}

fn turn_started_event(session_id: &str, turn_id: &str) -> BackendEvent {
    use vtcode_exec_events::{ThreadEvent, TurnStartedEvent, VersionedThreadEvent};

    BackendEvent::ThreadEvent(vtcode_desktop_protocol::ThreadEventNotification {
        session_id: session_id.into(),
        turn_id: Some(turn_id.into()),
        event: VersionedThreadEvent::new(ThreadEvent::TurnStarted(TurnStartedEvent::default())),
    })
}

fn turn_completed_event(session_id: &str, turn_id: &str) -> BackendEvent {
    use vtcode_exec_events::{ThreadEvent, TurnCompletedEvent, Usage, VersionedThreadEvent};

    BackendEvent::ThreadEvent(vtcode_desktop_protocol::ThreadEventNotification {
        session_id: session_id.into(),
        turn_id: Some(turn_id.into()),
        event: VersionedThreadEvent::new(ThreadEvent::TurnCompleted(TurnCompletedEvent {
            final_response_item_id: None,
            completed_at: None,
            usage: Usage {
                input_tokens: 10,
                output_tokens: 5,
                cached_input_tokens: 0,
                cache_creation_tokens: 0,
            },
            in_progress_exec_sessions: Vec::new(),
        })),
    })
}

mod about_dialog;
mod accessibility_controls;
mod activity_labels;
mod activity_navigation;
mod activity_settings;
mod activity_summary;
mod attachment_picker;
mod backend_drain_notify;
mod browser_navigation;
mod change_card_alignment;
mod changelog_viewer;
mod chat_width;
mod cli_handoff;
mod command_output_view;
mod composer_alignment;
mod composer_font_scale;
mod composer_highlight;
mod composer_keys;
mod computer_preview;
mod config_catalog;
mod config_deep_links;
mod config_sessions;
mod curated_config;
mod custom_themes;
mod deeplinks;
mod design_system;
mod diagnostic_notice;
mod diagnostics;
mod diff_card_alignment;
mod diff_settings;
mod edit_stats_rows;
mod effort_rail;
mod exec_controls;
mod file_drop;
mod file_mutations;
mod files_destination;
mod files_preview;
mod files_webmcp;
mod full_access_confirm;
mod go_home;
mod goal_bar;
mod handoff_notification;
mod heading_tiers;
mod history_paging;
mod inspector_appearance;
mod inspector_chrome;
mod inspector_file_tree;
mod inspector_files;
mod inspector_layout;
mod interaction_choices;
mod interaction_overflow;
mod licenses_viewer;
mod loading_lifecycle;
mod login_items;
mod mcp_app;
mod menu_bar_actions;
mod model_palette;
mod nav_track;
mod notice_callouts;
mod notifications;
mod notifications_install;
mod onboarding;
mod option_popups;
mod options_misc;
mod options_search;
mod output_load;
mod output_surfaces;
mod output_viewer_tests;
mod overlay_toggles;
mod palette_icons;
mod panel_dismiss;
mod pinned;
mod plan_proposal;
mod primary_agent_cycle;
mod project_tags;
mod prompt_history;
mod prompt_history_palette;
mod queue_drain;
mod queue_reconcile;
mod queue_render;
mod restored_output_pages;
mod review_changes;
mod review_diff_mode;
mod review_output;
mod review_output_a11y;
mod running_confirm;
mod search_config;
mod search_config_conversation;
mod secret_store;
mod select_option_identity;
mod service_navigation;
mod session_link;
mod session_navigation;
mod session_poll_coalesce;
mod sessions_startup;
mod sessions_startup_catalog;
mod settings_kit_host;
mod settings_kit_spike;
mod settings_navigation;
mod settings_panes;
mod settings_spacing;
mod shortcuts_editor;
mod sidebar_organization;
mod skills_consent;
mod slash_options;
mod startup_interactions;
mod steer_result;
mod storage_settings;
mod subagents_tab;
mod tab_queue;
mod take_latest;
mod tasks_viewer;
mod terminal_chrome;
mod terminal_font;
mod terminal_input;
mod terminal_mouse;
mod terminal_resize;
mod terminal_rows;
mod terminal_scroll;
mod terminal_theme;
mod terminal_toggle;
mod theme_picker;
mod themes_transcript;
mod thread_tabs;
mod toolbar_glass;
mod transcript_follow;
mod transcript_inspector_ctas;
mod transcript_navigation;
mod transcript_readability;
mod turn_group;
mod turn_queue;
mod turn_undo;
mod turn_work_summary;
mod turns_transcript;
mod turns_transcript_notify;
mod user_attachments;
mod welcome_window;
mod workspace_picker;
mod workspace_trust;
mod worktree_a11y;
mod zen_chrome;
mod zen_options;
mod zen_thread_transitions;
mod zen_workspace;

#[test]
fn navigation_motion_tracks_visits_and_keeps_direction_on_redraw() {
    let mut motion = super::NavigationMotion::default();
    let start = std::time::Instant::now();
    let next = start + Duration::from_millis(16);
    assert!(!motion.update(Route::Workspace, false, false, start));
    assert_eq!(motion.started_at, None);
    assert!(motion.update(Route::Settings, false, false, start));
    assert_eq!(motion.started_at, Some(start));
    assert!(!motion.returning);
    assert!(motion.update(Route::Browser, false, false, next));
    assert_eq!(motion.started_at, Some(next));
    assert!(motion.update(Route::Workspace, true, false, start));
    assert!(!motion.update(Route::Workspace, false, false, next));
    assert!(motion.returning);
    assert_eq!(motion.started_at, Some(start));
    assert!(motion.update(Route::Workspace, true, true, next));
    assert_eq!(motion.started_at, Some(next));
}

#[gpui_kit::test]
fn root_render_workspace_snapshot(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(view.read(cx).palette_panel.palette.is_none(), "default desktop opens without a palette popup");
        // Root assembly: the workspace surface sits inside the pane root,
        // with the composer frame at its foot.
        let pane = window.find("pane-root").bounds();
        let workspace = window.find("workspace-surface").bounds();
        let composer = window.find("message-composer-frame").bounds();
        assert!(pane.contains(&workspace.center()), "workspace surface must sit inside the pane root");
        assert!(workspace.contains(&composer.center()), "composer must sit inside the workspace surface");
        assert_element_snapshot("root_render_workspace", &window.within("workspace-surface").elements());
    })
    .unwrap();
}
