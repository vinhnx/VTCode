# GPUI-Kit vendored component patch

Vendored `gpui-component` 1.0.0 (Apache-2.0), re-exported through
`gpui-kit` 1.0.0 (`gpui_kit::component`). Original copyright notices and
`LICENSE-APACHE` are retained. The 1.0.0 re-vendor carries forward all
0.12.0 deltas; `tab.rs`/`tab_bar.rs`/`select.rs`/`sidebar/menu.rs`/
`radio.rs`/`message_scroller.rs` had rejects under fuzz and were applied
manually (1.0 tab metrics are `Rems`, so the capsule px scale factor is
retired; 1.0 splits `SelectState` from `SelectOptions`, so
`trigger_bounds` lives on `SelectState`). Two deltas are new in 1.0.0:
the command first-row height seed and the sidebar leaf-row key rule
(below). `Editor::into_input` forwards `gutter_style` (since 0.11.0).

Changes are in `src/icon.rs` and `src/spinner.rs`:

- `Icon::resolved` and `Icon::into_svg` are crate-visible so `Spinner` can use
  the existing resolution, sizing, and color path without adding animation
  state to every icon.
- Default spinners use GPUI's scene-level SVG rotation at 30 FPS, so animation
  frames update the retained scene instead of repainting through an
  `AnimationElement`. This also removes the default path's boxed easing
  allocation. `Spinner::ease` keeps the element-animation path for arbitrary
  custom closures that GPUI's `Easing` enum cannot represent.

And in `src/shimmer.rs`:

- Repeating loading animations are capped at 30 FPS. One-shot appearances keep
  their existing timing and display-rate behavior.

And in `src/message_scroller.rs`:

- `MessageScrollerState::pause_following_tail()` — exposes gpui's
  `ListState::pause_following_tail` (the inner `ListState` field is
  private, so downstream crates could not reach it).

And in `src/sidebar/menu.rs`:

- `SidebarMenuItem` rows now set a pointing-hand cursor when clickable and
  keep the default arrow when disabled. Kit's Settings sidebar renders
  its selectable section rows as `SidebarMenuItem`s, which previously
  showed the arrow cursor on hover unlike the app's `Button`-based rows.
- `navigate_menu` leaves Left/Right unconsumed on rows with no submenu to
  open (and, for Left, no parent to ascend to): a flat leaf has nothing to
  open, so the keys fall through to the host's own bindings (VT Code's
  settings panel cycles pages on Right/Left). Rows with submenus keep
  Kit's tree keyboard behavior. New in the 1.0.0 re-vendor.

And in `src/tab/tab.rs`:

- `Tab` rows now set a pointing-hand cursor when clickable (enabled with a
  click handler) and keep the default arrow otherwise. VT Code's thread
  tabs, attachment-picker tabs, and inspector tabs select via `TabBar`'s
  `on_click`, so they previously hovered with the arrow.

And in `src/select.rs` (dropdown trigger contract):

- The popup anchors to the trigger pill itself: `SelectState` captures the
  `#input` trigger bounds at prepaint (`trigger_bounds`) and uses them for
  the `dropdown_popup` anchor, falling back to the wrapper bounds. With the
  default `Length::Auto` menu width the menu is `min_w(trigger_width)` —
  never narrower than the pill, content-driven beyond — instead of
  stretching to the wrapper (which filled its parent and rendered a
  full-window-wide menu).
- The trigger's outline/ring only shows for keyboard focus while closed:
  an open menu is its own state indicator, so `outline_visible` excludes
  the `open` state.

And in `src/button/button.rs` (same contract, Button side):

- `shows_selected_style()` is `self.selected` only: `Selectable::open`
  keeps storing/reading open state (a11y, call-site tests) but no longer
  paints the selected/pressed fill, so dropdown trigger pills stay quiet
  while their popup is up.
  `check_caller_active_style` expects the ordinary pressed fill there.
- `Button::press_when_clipped(bool)` (default off, upstream behavior) runs the
  click handler directly for an accessibility press. GPUI's fallback clicks
  the middle of the element, which misses a row scrolled out of view.

And in `src/resizable.rs`:

- `resize_handle_pill_appearance()` exposes the existing no-hairline handle, for
  an edge that the neighbouring surface draws itself.

And in `src/tab/tab_bar.rs` (application-owned keyboard contract):

- `TabBar::keyboard_navigation(bool)` (default `true`, upstream behavior).
  With `false` the bar renders its tabs in a plain container carrying the
  bar id, `tab-bar` group and `TabList` role instead of Kit's roving-focus
  list, so inner tabs stay pointer-only as before Kit 0.10.0. VT Code sets
  it on every bar: the thread strip and inspector tabs keep their single
  tab stop and shared highlight memory, and segmented choices keep their
  radio-like direct-select wrapper. Upstream request to carry instead: a
  focus/roving opt-out on `TabBar`; when published, drop this delta and
  flip the shared builders to it.
- `TabBar::segmented_capsule(bool)` opts into a capsule-shaped segmented
  track and foreground-leaning selected fill. It propagates the same fill
  and radius to `Tab`'s initial, disabled, and animated indicator paths.
  Pre-1.0 px metrics needed a rem scale factor to track UI font zoom; 1.0
  metrics are `Rems`, so the factor is retired and spacing scales
  automatically. The default leaves upstream styling unchanged. VT Code
  supplies the recessed track through the bar's normal styled background.

And in `src/input/editor.rs`, `src/input/textarea.rs`, and
`src/input/input.rs` (composer input framing):

- `Textarea::into_input()` is public (upstream keeps it `pub(crate)`) so
  the desktop composer can frame its `TextareaState` in an `InputGroup`.
- `Editor::into_input()` — renders the editor as an [`Input`], mirroring
  `Textarea::into_input` (upstream has no editor form). Forwards every
  `Editor` presentation field; upstream 0.10.0 added `accessibility_id`
  forwarding to the textarea form only, and `Editor` has no such field,
  so there is no drift to mirror.
- `Input::editor_paddings(Edges<Pixels>)` — overrides Kit's size-derived
  multiline text padding for this element. The desktop composer passes a
  zero bottom inset (and the standard top/side inset) so the draft sits
  directly above the action row instead of leaving Kit's `input_py()` gap.

VT Code's transcript pauses tail-following when the reader interacts with
a row (expanding a tool call or diff) while the runloop streams. The
pause-only operation freezes the viewport at its exact item and pixel
offset; the previous workaround re-anchored with `scroll_to_item`, which
dropped the pixel offset (viewport shifted by up to a row height) and
stranded short transcripts at their top row.

Upstream request to carry this in the next release: add a pause-only
method to `MessageScrollerState`; when published, drop this vendored
patch and bump `gpui-kit`.

And in `src/input/input.rs`, `src/input/editor.rs`, `src/input/textarea.rs`,
and `src/input/group.rs` (cursor fade contract):

- `Input`, `Editor`, `Textarea`, and `InputGroup` accept an optional
  `caret_opacity` multiplier on the theme caret alpha through a new
  `.caret_opacity(f32)` builder (clamped to `0.0..=1.0`, `None` keeps Kit's
  solid caret). `Editor` and `Textarea` forward it when they build the shared
  `Input`; `InputGroup` applies it to its framed control. VT Code drives this
  with a bounded GPUI animation for a soft caret fade; the framework still
  owns caret geometry, focus gating, and the actual paint.

And in `src/command/state.rs` (palette selection timing):

- `CommandState` remembers a `set_selected_index` request that arrives
  before the model is installed (`pending_selection_index`) and applies
  it in `install_model` once rows exist. GPUI runs host `on_next_frame`
  callbacks before the first draw, when `matched` is still empty; without
  this a palette that selects its current item on open loses the request.
- `seed_row_sizes` seeds item heights from the first row's measured
  height instead of the single-line template height. Hosts with taller
  custom rows (VT Code's two-line palette rows) otherwise paint frame
  one at template offsets — overlapping rows and a popup that jumps when
  prepaint refinement lands a frame later. New in the 1.0.0 re-vendor.

And in `src/radio.rs` (content column sizing):

- The label/children column is `flex_1().min_w_0()` instead of `w_full()`.
  GPUI 0.12's flex sizing resolves a `w_full()` row item at full container
  width without yielding to the indicator sibling, so long unbreakable
  content escapes the radio's right edge. Flexing with a zero minimum lets
  the column take the remaining space and shrink for long content.

And in `src/highlighter/language_name.rs` / `src/highlighter/mod.rs`
(fence-header naming contract):

- `language_name` is `pub` (upstream keeps it `pub(crate)`). The desktop
  fenced-code header resolves its language tag through the same alias map
  the highlighter uses, so the tag and the highlighted grammar cannot
  disagree. Re-exported through `highlighter::language_name`.

And in `src/diff/mod.rs` (text on a background of the application's own):

- `Diff::muted_foreground` colors line numbers, hunk labels, and other quiet
  text, and `Diff::change_sign_colors` colors the `+`/`−` signs. Both default to
  the theme tokens upstream uses. The desktop gives a Diff the background of the
  chosen code theme, on which the app theme's own tones can be unreadable.

And in `src/highlighter/wasm_stub.rs` / `src/highlighter/syntect_backend.rs`
(patches as code):

- `SyntaxColors` has `diff.plus` and `diff.minus`, tree-sitter's names, for the
  `markup.inserted` and `markup.deleted` scopes. Upstream drops both scopes, so
  a fenced `diff` block had no colors. Unset, they change nothing.

And in `src/diff/document.rs` / `src/diff/mod.rs` (one entry per file):

- `DiffFile::join_sections` puts the sections of one path into one file, in
  order. A record of successive edits repeats a path, and Diff keys collapse
  state by path, so one click folded every copy. Joined lines keep unique,
  ordered keys, and the gutter shows `patch_line_number`, the number the patch
  gave the line.

And in `src/styled.rs` / `src/menu/popup_menu.rs` (menu depth):

- `menu_shadow` replaces `popover_shadow` on `PopupMenu`, so a context menu
  stands out from the text it opens over. Other popups keep upstream's shadow.

Re-vendor procedure (per `=1.0.0` bump): copy the new registry source
over `src/`, `locales/`, `tests/`, `build.rs`, `Cargo.toml`,
`LICENSE-APACHE`, and `README.md`, drop `Cargo.lock`, `Cargo.toml.orig`,
and `.cargo_vcs_info.json`, remove the `[package.metadata.cargo-machete]`
stanza from `Cargo.toml` (unused-dep checks moved to Cargo's built-in
lint), re-apply the crate-visible `Icon::resolved`/`into_svg` helpers, the
default scene-timed 30 FPS `Spinner` rotation with the custom-easing fallback,
the 30 FPS repeating-shimmer cap, the `pause_following_tail` addition and `reset`
tail-preserve, the
`SidebarMenuItem` / `Tab` cursor changes, the sidebar leaf-row key rule, the `Select` trigger
anchoring/width/outline contract, the `Button` open/selected paint
separation, `press_when_clipped` opt-in, and disabled caret color, the `TabBar::keyboard_navigation` opt-out, the
`segmented_capsule` tab/bar styling opt-in, the `Editor::into_input` addition (forwarding `gutter_style` on 0.11.0+),
the `caret_opacity` builder on `Input`/`Editor`/`Textarea`/`InputGroup`,
the `CommandState::pending_selection_index` timing fix, the
first-row height seed, the `Radio` content-column flex fix, the
`language_name` visibility lift, the two `Diff` text colors, the two
patch-line syntax colors, the joined diff sections, and the menu shadow; then diff
`src/icon.rs`, `src/spinner.rs`, `src/shimmer.rs`,
`src/message_scroller.rs`, `src/sidebar/menu.rs`, `src/tab/tab.rs`,
`src/tab/tab_bar.rs`, `src/select.rs`, `src/button/button.rs`,
`src/command/state.rs`, `src/input/input.rs`, `src/input/textarea.rs`,
`src/input/editor.rs`, `src/input/group.rs`,
`src/highlighter/language_name.rs`, `src/highlighter/mod.rs`,
`src/highlighter/wasm_stub.rs`, `src/highlighter/syntect_backend.rs`,
`src/diff/mod.rs`, `src/diff/document.rs`, `src/styled.rs`,
`src/menu/popup_menu.rs`, and `src/radio.rs` against the registry copy to confirm the deltas contain
only these changes
(`diff -u` each file; `Cargo.toml` must differ only by the machete
stanza). See `.vtcode/memory/gotchas.md` for the general re-vendor
checklist.

The spinner file comparison should show only the scene-timed default,
custom-easing fallback, and their regression test.
