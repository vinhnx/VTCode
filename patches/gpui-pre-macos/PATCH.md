# GPUI macOS cursor refresh

Vendored `gpui-pre-macos` 0.3.15 (Apache-2.0), based on Zed commit
`d2a4fb6`. Original copyright notices and `LICENSE-APACHE` are retained.
Changes are in `src/window.rs`. The 0.3.15 re-vendor re-applies the
0.3.14 delta unchanged (upstream drift is `display_link.rs` plus
window-method adjustments). The 0.3.14 re-vendor re-applies the cursor
refresh fix and the two-finger swipe removal (the swipe feature was dropped
in favor of mouse back/forward navigation actions). Upstream 0.3.14 already
carries the `native_cursor` helper refactor, so only the refresh logic,
`cursor_contains_point`, its test, and the swipe removal are re-applied;
0.3.12 to 0.3.14 drift is native views, fullscreen titlebar, and window
methods. The 0.3.12 re-vendor re-applies the same fix
unchanged (upstream `window.rs` is byte-identical; 0.3.11 to 0.3.12 drift is
`events.rs` and `platform.rs` only). The 0.3.11 re-vendor likewise re-applied
it unchanged (0.3.10 to 0.3.11 drift was Metal frame pacing, display link,
keyboard, and platform code). The 0.3.10
re-vendor ported the fix to the objc2-migrated backend; the 0.3.9
`#![allow(deprecated)]` shim in `src/gpui_macos.rs` is obsolete (the upstream
objc2 migration it awaited has landed) and was dropped.

GPUI resolves hover cursors per element, while this backend registers one
AppKit cursor rectangle over its content view. Invalidating that rectangle
alone can leave the visible cursor unchanged until a later tracking event.

The patch immediately sets the resolved cursor when the pointer is inside the
key window's content view. It also reapplies an unchanged style, covering
AppKit menu dismissal. Cursor mapping is shared with `resetCursorRects`.
Window state is unlocked before invalidation, because AppKit can synchronously
invoke `resetCursorRects`, which takes the same lock. Background windows and
native title-bar controls retain AppKit's cursor behavior.

Reference: [AppKit cursor rectangles](https://developer.apple.com/documentation/appkit/nswindow/invalidatecursorrects(for:)).
This is a local backend fix, not a change to GPUI's hit testing or focus policy.
