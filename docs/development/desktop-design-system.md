# Desktop Design System

This is the contributor checklist for VT Code's GPUI Kit desktop. The normative upstream guidance remains the
`gpui-kit-design-guides` skill; this document records the local geometry and type decisions that screens must share.

## Start from the spine

A repeated row needs one content inset, one type size, and fixed icon lanes. Decide those before styling a child. If two
siblings describe the same level, their visible text edges must match exactly; a one-rendered-pixel drift is a defect.

Transcript tokens live in `crates/codegen/vtcode-desktop/src/desktop/themes/layout.rs`:

- `padding::ROW_INSET` (8px): the small ghost button's horizontal inset.
- `padding::CARD_INSET` (4px): the changed-files card's outer horizontal inset.
- `padding::CHANGE_CARD_SPINE` (12px): `CARD_INSET + ROW_INSET`, the content spine of the changed-files card.
- `ICON_SLOT` (16px): the fixed leading/trailing lane for an indicator, marker, or chevron.
- `gap::TITLE` (8px): the gap between the icon lane and the title.
- `padding::TITLE_SPINE` (32px): `ROW_INSET + ICON_SLOT + TITLE`; assistant prose and body copy start here.
- `padding::BODY_INSET` (24px): the body inset inside the title lane.
- `gap::COMPACT` (4px): parts of one control and a title/details pair.
- `typography::ROW` (14px): disclosure titles, row bodies, status labels, and small-button labels.
- `typography::ACTION` (12px): quiet metadata and xsmall action labels.

- `conversation::GUTTER` (12px): the only horizontal inset beside the centered conversation column. Layout and the
  wrapping arithmetic in `conversation_column_width` both read it, so they cannot drift.
- `conversation::BOTTOM_INSET` (16px): clearance under the composer.

Use the tokens or their Kit equivalents (`px_2`, `text_sm`, `size_4`). Do not restate the arithmetic in feature code.

## Window shell widths

- The sidebar sections above the threads scroll on a short window, so three thread rows and the status line stay visible
  down to the 560px minimum height.
- The window is one blended surface. The root body paints the canvas fill, and the title bar, navigation, conversation,
  side pane, and route pages meet on it with no gap or second fill. One hairline, `content-frame`, separates the chrome
  from the content: it runs under the title bar and turns a `radius_lg` corner into the navigation edge. The side pane's
  edge starts at that line. Do not add another divider, and do not let a line enter the title-bar band.
- A fill that reaches the rounded corner uses `round_content_corner`, because GPUI does not clip children to a radius.
- On macOS the window buttons start on the rail's glyph spine (`TRAFFIC_LIGHT_X`) and title-bar content waits for
  `TRAFFIC_LIGHTS_CLEARANCE`, less what the navigation already covers. Elsewhere Kit draws the buttons inside the bar,
  so `title_bar_leading_inset` adds only the normal inset. A splitter shows its pill only on hover, drag, or focus.
- What floats is raised: the sidebar preview takes the popover fill and a hairline edge below the title bar, and
  a modal's scrim covers the whole window.
- `brand_seal` marks the bottom corner of the navigation side, at the foot of the rail, so it stays put when the sidebar
  opens. Zen hides the rail and carries the seal at the start of its top-right chrome. Never show two at once.
- A menu opens over arbitrary content, so it takes `menu_shadow` (vendored Kit): a stronger ring, a contact shadow, and
  an ambient one that is deeper on dark themes. Popovers beside their trigger keep Kit's `popover_shadow`.
- Do not animate an appearance, a route change, or a height. Only Kit's own motion and the agent cursor move.
- A sidebar on the left starts below the title bar, and `LEFT_NAVIGATION_TOP_INSET` keeps Home and New thread on a line.
- Translucent chrome is one sheet: the root body paints `translucent_chrome_surface`, and the rail and toolbar stay
  unpainted over it. GPUI strips the macOS material tint, so contrast is proven against a white and a black window.
- `effective_sidebar_width` is the only sidebar width that layout may use. It caps docked navigation at 50% of the
  viewport and clamps the saved width so the conversation keeps `CONVERSATION_MIN_WIDTH`; the saved preference does not
  change. On compact viewports the rail remains, while a hover/focus peek floats over the conversation at up to 90% of
  the viewport. `Ctrl+B` toggles that peek, Home and clicks inside keep it open, and none of them changes the saved
  sidebar preference. `uncover_conversation` closes it, so opening or starting a thread shows the conversation.
- A hover peek floats over the conversation as an opaque, occluding overlay. It never changes the main column width;
  it opens at least the default sidebar width and scales with `PEEK_SIDEBAR_WIDTH_SHARE`, capped at `MAX_PANE_WIDTH`,
  so a narrowly pinned sidebar does not shrink the preview.
- The thread list keeps room for `MIN_VISIBLE_THREAD_ROWS`; projects beyond `MAX_INLINE_PROJECT_ROWS` move to the picker.
- The sidebar lists each thing once. A project shown under Pinned is left out of Projects until Pinned is folded, and a
  group heading appears only when there are two or more groups. The folder opener and the tag filter are icon buttons in
  the Projects heading; the opener becomes a labelled row when there are no projects to list.
- Thread rows have no icon. They show a muted age from 220px of sidebar width, and a running or attention marker takes
  its place.
- `RevealedRowAction` holds a row's secondary button, such as a pin. It keeps its space and shows on row hover, on
  keyboard focus, or while it carries state, so rows never shift.
- Settings groups are flat. `SettingsGroup` puts a hairline between rows, with no card, outline or inset, so a page never
  reads as boxes inside boxes. Text and toolbars for the whole group go in `.intro(...)`, small print in `.footer(...)`,
  and `settings::GROUP_GAP` separates groups.
- `settings_row` centers its control on the text block and holds it at the trailing edge; switches use
  `settings_switch_row`. Tiers are page title, semibold group title, medium row title, muted help text.
- A group has a title only when it says more than the page title or its one row. The danger button is for a confirmation
  or for deleting data, not for a reset.
- Chart colors come from `chart_series`: accent, secondary, then two neutrals, each kept clear of the others.
- Settings pages cap their content at `settings::PAGE_MAX_WIDTH` and center it in the pane. Configuration uses
  the same column.
- Settings has one navigation at every width, in `SettingsPage::ALL` order under an App and an Agent heading, with About
  after a rule. It is `settings::NAV_WIDTH` wide and at most a third of the window, and stacks above the page below the
  shared breakpoint, never shorter than `settings::NAV_STACKED_MIN_HEIGHT`. Its title, search glyph, headings and page
  glyphs share one `px_2` spine.
- Configuration groups are text-only rows nested under the open Configuration row, on the page labels' spine. Only the
  open group is filled, so one row marks the place. In a narrow window they become a strip above the rows.
- A navigation row uses `Button::press_when_clipped`, so an assistive press works while the row is scrolled out of view.
  Pass `false` while a modal is open, because that press skips hit testing.
- Navigation glyphs are muted and labels are not; the selected row alone is filled, medium weight and full strength. The
  brand V is drawn from `vtcode-glyph.svg` so it matches the Lucide glyphs beside it.

## Layers and labels

`themes/fills.rs` derives every fill from the palette's background and foreground. Each layer takes the weakest step that
meets its floor, so palettes stay quiet but the planes never merge:

- `SEPARATION_FLOOR` (1.10): a filled panel, such as the composer, against the canvas.
- `LAYER_GAP` (1.08): a popover or menu against the panel below it.
- `STATE_GAP` (1.04): hover past the raised layer it sits on, and press past hover.

Text on every fill keeps 4.5:1. `layers_hold_their_separation_floors_in_every_theme` checks the floors in each theme.

Section labels use `eyebrow_label`: sentence case, medium weight, muted color. A label must read quieter than the rows it
names, so never set it in capitals or at full foreground.

## Composer box

`message-composer-frame` is one raised box in every state: panel fill, 1px border, `radius_lg`, and a 12px inset. Its edge
meets the conversation column; the draft and both button rows start on the inset. Focus brightens the border, and the
full accent border is reserved for computer use and an auto-expanded draft. The border width never changes, so nothing moves
on focus. The Zen context row above it is a second box with the same inset.

`composer-light` is the box's signature: a 1px accent gradient on the top edge that is brightest in the middle and fades
out evenly to both sides. It is dim at rest and full while the draft is focused. A box paints its border over its own
children, so the light is a sibling drawn after the frame, outside layout.

The draft rests at one row and grows with the text to five, one row at a time and without easing, so the row being typed
is never clipped. A longer draft moves to the sixteen-row surface, and only that switch eases.
The draft and placeholder use `typography::ROW`, the same size as the controls beneath them.

## Transcript disclosure rows

Tool, activity, notice, and turn headers share this structure:

1. A `.small()` ghost button keeps the 24px control height and 14px label.
2. Its first child is the 16px lane. Tool, activity, and turn rows leave it empty and use it only for the spinner of
   live work (`transcript_tool_lane`); a notice puts its tone marker there. Never put a kind or status icon in it.
3. The title follows at `gap::TITLE`; it must land on `TITLE_SPINE`.
4. The chevron follows the text in a fixed `ICON_SLOT`, so it stays beside a short sentence. Only the sentence truncates.

Shrinking a glyph does not mean shrinking the button. Tool indicators, disclosure chevrons, and running spinners use Kit
`xsmall` (12px) glyphs inside the unchanged 16px slot. Do not change a row to `.xsmall()` to make its icon smaller: that
changes the button height, moves the title, and breaks the shared spine.

Words carry status. A row leads with its verb in the tense of its state: `Running cargo test`, then `Ran cargo test`. A
finished row shows no spinner. Failed and interrupted rows spell out the status in its semantic color, and the
accessibility label announces every state.

Activity groups and finished turns are one component, `render_activity_callout`: a sentence, `Tests failed` in the
danger color when the latest test command failed, the line counts, and the chevron. The sentence comes from
`vtcode_commons::activity_summary`, for example `Edited 12 files, ran 10 commands, 1 failed`. Work in progress leads, as
in `Running a command, edited 2 files`. A command that outlived its call reads `Running a command in background`. A
finished turn adds its duration after ` · `.

Command cards are inset by `padding::TITLE_SPINE`, so the card
edge meets the title text. "Edited" rows use the same `gap::TITLE` rhythm and mono file name as other tool rows.

## Changed-files card

One renderer, `view/transcript_changes_card.rs`, draws the one card that sums up a turn once it ends. A running
turn draws no card for its applied edits; only a failed patch shows its own at once. The card has a canvas fill, a
hairline border, `rounded_lg` corners, and one content inset:

- The header has `padding::CHANGE_CARD_SPINE` (12px). The rows sit `padding::CARD_INSET` (4px) inside the card and their
  `.small()` ghost buttons add `ROW_INSET`, so the title and the file icons share the same spine.
- File names and the "Show N more" label start after the fixed `ICON_SLOT` and `gap::TITLE`.
- Rows carry `radius::CHANGE_CARD_ROW`, so the hover fill stays concentric with the card.
- The trailing lane shows a bar at rest and the counts on row hover. The hidden counts hold their width, so the swap
  never moves the row. The row's accessibility label always has the path, the status letter, and the counts.

The header uses `typography::ROW` for the title, counts, status, and actions. **View changes** is a quiet ghost button
beside the counts; Undo stays at the trailing edge.

Outside the card, line counts are links. The counts of an edit row, an activity group, and a finished turn open exactly
the edits they count in the Changes tab. They are a button beside the row's toggle, never inside it, and the space after
them still toggles the row. An expanded edit row offers **View changes** where other tools offer their output.

## Typography

- Use the platform UI font for interface text. Use monospace only for code, identifiers, paths, commands, and aligned
  numeric data.
- Keep one font size in a horizontal header/action row. Different weights are fine; different sizes require deliberate
  baseline alignment, not `items_center` over unequal boxes. A vertical title/description stack may intentionally use
  different tiers (commonly 14px/12px).
- Use sentence case. Weights carry emphasis; all-caps, color, bold, and boxes must not compete in the same region.
- Localized copy can expand. Preserve the spine with truncation or wrapping, never by shifting a sibling's inset.

## Icons and actions

- One icon family: Kit `IconName`.
- A transcript icon is a glyph inside a fixed lane, not an independent layout item.
- Compact tags use `DesktopTagExt::small_floor()`. Kit's raw `Tag::small()` sets a 10px label, below the desktop's
  12px minimum type tier.
- A labeled in-app command is a `Button` (usually ghost/outline/small), never a `Link`.
- Labeled actions in one group share one size tier. If one is `.small()`, its siblings are `.small()` too; reserve
  `.xsmall()` for a group whose whole role is quiet metadata.
- An icon-only control needs an accessible name and a tooltip when its scope is not obvious.

## Motivated decoration

Every badge, pill, and fill must communicate a state or guide an action; decoration that only announces itself is
removed.

- Badges and status pills appear only for non-default or in-flight states. A perpetual normal state — a local-model
  route, an enabled feature, a processing tier — takes the neutral treatment (`status_pill`,
  `desktop_secondary_button`): no primary or semantic fill, no sparkle glyph, no pulse, and no per-tier promotion of a
  marketing name. Semantic colors (`warning`, `success`, `danger`) are never decoration.
- The `primary` button variant is reserved for the one default commit in a decision area (see `desktop_primary_button`);
  a control that merely reports an enabled state is a secondary button, however prominent its placement.
- The start screen stacks the brand mark over one constant heading. Workspace identity lives in the chip/shimmer row
  below it, so the heading stays put across validating, connecting, and ready states; there is no day-period greeting.
  The composer stays at the bottom of the window.

## Segmented choices

Mutually exclusive choices use `desktop_segmented_tab_bar` and `segmented_choice_wrapper`. The shared bar uses a
recessed, theme-derived capsule track and a contrasting rounded selection; the wrapper retains the single keyboard
focus stop and arrow, Home, and End navigation. Document tabs remain folder tabs; the side pane uses compact chips so
they center on its header row. Check both ends of a choice and font zoom when changing this recipe. Capsule height,
selection height, padding, and gap scale with the UI font so the clipped label container retains a full line box; the
selected indicator must match that container.

## Padding and nesting

- Before adding `px`/`py`, compute the final visible inset including every child button's own padding.
- Compare against the sibling card/row. The common owner, not an arbitrary negative margin, fixes the drift.
- A panel header may use a wider chrome inset (currently `px_3`) than a nested card's content spine. Align siblings
  within the same surface; do not force equal insets across different hierarchy levels.
- A side pane tab body owns its inset. Nested chart headers and list rows must not add another horizontal pad.
- Keep leading and trailing insets symmetric unless a trailing lane deliberately owns more space.
- Rounded parents do not clip children in GPUI. Give nested surfaces their own radius or clip only when the design
  needs it.

## Corner radius

Nested surfaces are concentric: `outer r = inner r + padding`, with both corner arcs on one center. The rule
binds only when a filled inner surface's corner sits inside the outer surface's corner band. Compute the gap
from the outer edge to the inner fill edge, including any padding the inner control owns. If the gap is at least
the outer radius, the inner corner is past the arc and any tier reads correctly.

Two scales coexist and are offset by one tier at the same name. App named helpers at a 16px rem resolve to sm
4px, md 6px, lg 8px, xl 12px, and 2xl 16px. Kit theme tokens resolve to sm 4px, md 8px, lg 12px, and xl 16px,
and `ButtonRounded` Small, Medium, and Large resolve to 4px, 8px, and 16px. Never pair surfaces by tier name;
pair by pixel value through `themes/layout.rs` `radius` derivations, which are const-asserted in rem so zoom
cannot de-center the arcs. Changed-files card rows derive `CHANGE_CARD_ROW` from the card tier minus
`CARD_INSET`; the settings diff group instead sits `p_1` inside `rounded_xl` so Medium buttons land exactly on
tier.

Exemptions: intentional pills and dots (`rounded_full`), flush zen surfaces (`rounded_none`), containers that
clip with `overflow_hidden`, flush pairs at gap zero where inner equals outer, square middle segments of a
segmented control, and same-fill insets that merge into the outer silhouette. GPUI parents do not clip children,
so an unclipped inner fill always needs its own concentric radius.

## Automated guards

These checks are part of the design system, not optional polish:

- `themes/layout.rs` const-asserts the title-spine and change-card-spine arithmetic at compile time.
- `themes/layout.rs` const-asserts the concentric radius pairs, and `themes/tests.rs`
  `concentric_radii_hold_at_every_font_size` pins the same derivations at 14px, 16px, and 24px font sizes.
- `view/tests/transcript_icon_slots.rs` pins the fixed icon slot around xsmall glyphs.
- `view/tests/change_card_alignment.rs` pins the changed-files card's spine and type scale at 16px and 24px, and
  `change_cards.rs` pins its hover stability.
- `view/tests/design_system.rs` pins the compact-tag 12px type floor and segmented label/indicator geometry at font
  zoom.
- `view/tests/flat_shell.rs` and `side_pane.rs` pin the single header row and the conversation width with the pane
  closed, open, resized, and maximized.
- `view/tests/turn_work_summary.rs` pins the turn completion header's shared label spine, one type tier for prose and
  counts, the Changes action tier, and stable control positions across disclosure.
- `view/tests/queue_render.rs` pins the goal and queue rows to one frame: same edges, label column, and action column
  (`view/composer_stack.rs`).
- `view/tests/output_surfaces.rs` pins standalone output text to the tool-title spine.
- `view/tests/transcript_readability.rs` checks turn-files card geometry at 16px and 24px in normal and zen modes.

When a shared recipe changes, update its token or helper first, then update the corresponding geometry test in the same
change. A screenshot alone is not evidence that a one-pixel drift is fixed.

## Verification checklist

A UI geometry change is not complete until headless geometry assertions pass. Add stable `.id(...).test_support()`
anchors to the elements whose edges matter, then assert resolved bounds rather than approving a screenshot:

1. Sibling text edges share the leading or trailing spine within 1px.
2. A fixed slot keeps its size while the glyph changes; the title does not move.
3. Hover, reveal, and expansion do not reflow unrelated controls.
4. The test fails when the fix is reverted (mutation check).
5. Existing spine tests still pass: `turn_group`, `welcome_window`, and `transcript_inspector_ctas`.
6. Light/dark themes, reduced motion, localized long labels, and font zoom remain usable.

Run `cargo nextest run -p vtcode-desktop` after changing a shared lane or card recipe. A focused filter is for
iteration,
not the final gate.
