//! Synchronous drivers for Kit 1.0's asynchronous window opening.
//!
//! Split out of `mod.rs` to keep the shared test module under the
//! file-length budget.

use super::{AnyWindowHandle, Entity, TestAppContext, WindowOptions};

type OpenWindowResult<V> = std::rc::Rc<std::cell::RefCell<Option<(AnyWindowHandle, Entity<V>)>>>;

/// Drive Kit 1.0's asynchronous `open_window` to completion on the test
/// platform: spawn it, then park the executor until the window exists.
pub(crate) fn open_window_sync<V>(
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
pub(crate) fn open_main_window_sync(
    cx: &mut TestAppContext,
    preferences: Option<crate::desktop::preferences::Preferences>,
    startup_link: Option<vtcode_desktop_protocol::handoff_url::HandoffLink>,
) -> AnyWindowHandle {
    let result: std::rc::Rc<std::cell::RefCell<Option<anyhow::Result<AnyWindowHandle>>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    let captured = result.clone();
    cx.update(|cx| {
        super::super::open_or_activate_main_window(cx, preferences, startup_link, move |opened, _cx| {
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
