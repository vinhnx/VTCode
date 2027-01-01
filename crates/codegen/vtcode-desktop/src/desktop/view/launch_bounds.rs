//! Launch-window geometry: base options plus system-environment probes.
//!
//! A launch fills the visible frame of the screen in use explicitly (see
//! `active_screen_frame`): AppKit `zoom:` targets the content-derived
//! standard frame, which leaves gaps and never satisfies `is_maximized`.
//! `reduced_transparency_requested` probes the macOS accessibility setting
//! that asks apps to keep surfaces opaque.
use super::{TRAFFIC_LIGHT_X, TRAFFIC_LIGHT_Y};
use gpui_kit::component::TitleBar;
use gpui_kit::{Bounds, DisplayId, Pixels, WindowOptions, point, px, size};
use objc2_foundation::NSRect;

pub(super) fn desktop_window_options(translucent: bool) -> WindowOptions {
    let mut options = TitleBar::window_options();
    if let Some(titlebar) = options.titlebar.as_mut() {
        titlebar.traffic_light_position = Some(point(px(TRAFFIC_LIGHT_X), px(TRAFFIC_LIGHT_Y)));
    }
    // Translucent glass is the launch appearance, not a post-open flip: the
    // vibrancy layer mounts with the window so the first frame already
    // composes over the desktop instead of flashing opaque.
    if translucent {
        options.window_background = gpui_kit::WindowBackgroundAppearance::Blurred;
    }
    // Smallest geometry that keeps every surface non-degenerate: 600x560 is
    // the smallest headless-tested size with all suites green, while 400px
    // tall provably starves flex content (the config header plus rail alone
    // exceed the row). The platform enforces this; headless tests may still
    // open smaller windows to stress overflow paths.
    options.window_min_size = Some(size(px(600.), px(560.)));
    options
}

/// Where the main window opens. GPUI reads `bounds` relative to `display` and
/// takes the primary display without one, so the two always travel together.
pub(super) struct LaunchFrame {
    pub(super) display: DisplayId,
    pub(super) bounds: Bounds<Pixels>,
}

/// Visible frame of the screen under the pointer, main or external, in GPUI's top-left-origin coordinates, or `None` when AppKit has no answer. `None` keeps the zoom fallback, so
/// every probe failure degrades to the previous launch behavior instead of
/// a broken window. The headless test platform has no screens, so tests
/// take the stub below.
#[cfg(not(test))]
pub(super) fn active_screen_frame() -> Option<LaunchFrame> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSScreen};
    use objc2_foundation::{NSNumber, ns_string};

    let mtm = MainThreadMarker::new()?;
    // `mainScreen` names the primary display until the app is active, so the
    // pointer says where the launch came from.
    let pointer = NSEvent::mouseLocation();
    let screen = NSScreen::screens(mtm)
        .into_iter()
        .find(|screen| {
            let frame = screen.frame();
            (frame.min().x..=frame.max().x).contains(&pointer.x) && (frame.min().y..=frame.max().y).contains(&pointer.y)
        })
        .or_else(|| NSScreen::mainScreen(mtm))?;
    let number = screen
        .deviceDescription()
        .objectForKey(ns_string!("NSScreenNumber"))?
        .downcast::<NSNumber>()
        .ok()?;
    Some(LaunchFrame {
        display: DisplayId::new(number.as_u64()),
        bounds: visible_bounds_from_frames(screen.frame(), screen.visibleFrame())?,
    })
}

#[cfg(test)]
pub(super) fn active_screen_frame() -> Option<LaunchFrame> {
    None
}

/// Whether macOS Reduce Transparency asks apps to keep surfaces opaque
/// (HIG accessibility). Uncached: the probe is a cheap property read and the
/// system setting can change while the app runs. The headless test platform
/// has no workspace, so tests take the stub below.
#[cfg(not(test))]
pub(super) fn reduced_transparency_requested() -> bool {
    use objc2_app_kit::NSWorkspace;

    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency()
}

#[cfg(test)]
pub(super) fn reduced_transparency_requested() -> bool {
    false
}

/// Convert AppKit's bottom-left-origin screen frames to GPUI bounds. Pure
/// so headless tests pin the flip without AppKit; degenerate or escaped
/// visible frames fall back to zoom.
#[expect(
    clippy::cast_possible_truncation,
    reason = "screen coordinates are far below f32 precision limits"
)]
pub(super) fn visible_bounds_from_frames(frame: NSRect, visible: NSRect) -> Option<Bounds<Pixels>> {
    let width = visible.size.width;
    let height = visible.size.height;
    if !(width > 0.0 && height > 0.0) {
        return None;
    }
    let origin_x = visible.origin.x - frame.origin.x;
    let origin_y = (frame.origin.y + frame.size.height) - (visible.origin.y + visible.size.height);
    if !(origin_x >= 0.0 && origin_y >= 0.0) {
        return None;
    }
    Some(Bounds::new(
        point(px(origin_x as f32), px(origin_y as f32)),
        size(px(width as f32), px(height as f32)),
    ))
}
