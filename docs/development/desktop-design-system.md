# Desktop Design System

This is the contributor checklist for VT Code's GPUI Kit desktop. The normative upstream guidance remains the
`gpui-kit-design-guides` skill; this document records the local geometry and type decisions that screens must share.

## Start from the spine

A repeated row needs one content inset, one type size, and fixed icon lanes. Decide those before styling a child. If two
siblings describe the same level, their visible text edges must match exactly; a one-rendered-pixel drift is a defect.

Transcript tokens live in `crates/codegen/vtcode-desktop/src/desktop/themes/layout.rs`:

- `padding::ROW_INSET` (8px): the small ghost button's horizontal inset.
- `padding::CARD_INSET` (4px): the change-summary card's outer horizontal inset.
- `padding::CHANGE_CARD_SPINE` (12px): `CARD_INSET + ROW_INSET`, shared by both change-summary cards.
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

## Transcript disclosure rows

Tool, activity, notice, and turn headers share this structure:

1. A `.small()` ghost button keeps the 24px control height and 14px label.
2. Its first child is `transcript_icon_slot(...)`, never a bare icon.
3. The title follows at `gap::TITLE`; it must land on `TITLE_SPINE`.
4. The chevron occupies the same fixed `ICON_SLOT` at the trailing edge.

Shrinking a glyph does not mean shrinking the button. Tool indicators, disclosure chevrons, and running spinners use Kit
`xsmall` (12px) glyphs inside the unchanged 16px slot. Do not change a row to `.xsmall()` to make its icon smaller: that
changes the button height, moves the title, and breaks the shared spine.

## Change-summary cards

The inline diff card and the turn-files card are peers. They share the `secondary` fill, hairline border, and one content
inset. The button owns its horizontal padding, so do not add the same padding again at every wrapper level.

For the inline diff card:

- The card has `padding::CARD_INSET` (4px).
- The header has `padding::ROW_INSET` (8px), so its title starts on `CHANGE_CARD_SPINE` (12px).
- File rows are full-width `.small()` ghost buttons. Their own `px_2` makes the path start on the same 12px spine.
- The file-kind label adds `pr(ROW_INSET)` so its right edge meets the header action's content edge. Without that inset,
  the trailing labels look misaligned even though their buttons share a frame.

The header uses `typography::ROW` for the title, counts, and status. The title is semibold; counts and status use color
and weight for hierarchy, not a larger font. Both header actions use `.small()`. A lone default-size button beside a
`.small()` button is a type-scale error.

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

Every badge, pill, and fill must communicate a state or guide an action; decoration that only announces itself is removed.

- Badges and status pills appear only for non-default or in-flight states. A perpetual normal state — a local-model route, an enabled
  feature, a processing tier — takes the neutral treatment (`status_pill`, `desktop_secondary_button`): no primary or semantic fill,
  no sparkle glyph, no pulse, and no per-tier promotion of a marketing name. Semantic colors (`warning`, `success`, `danger`) are never
  decoration.
- The `primary` button variant is reserved for the one default commit in a decision area (see `desktop_primary_button`); a control that
  merely reports an enabled state is a secondary button, however prominent its placement.
- The welcome signature heading is the constant `VT Code` wordmark. Workspace identity lives in the chip/shimmer row below it, so the
  signature bounds stay identical across validating, connecting, and ready states; there is no day-period greeting.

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
cannot de-center the arcs. Change-summary card rows derive `CHANGE_CARD_ROW` from the card tier minus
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
- `view/tests/diff_card_alignment.rs` pins the inline card's leading/trailing spines, type scale, action sizes, hover
  stability, 24px font zoom, and the fixed icon slot around xsmall glyphs.
- `view/tests/change_card_alignment.rs` pins the turn-files card's shared spine and 14px partial-status label.
- `view/tests/design_system.rs` pins the compact-tag 12px type floor and segmented label/indicator geometry at font zoom.
- `view/tests/flat_shell.rs` and `side_pane.rs` pin the single header row and the conversation width with the pane
  closed, open, resized, and maximized.
- `view/tests/turn_work_summary.rs` pins the turn completion header's shared label spine, one type tier for prose and
  counts, the Changes action tier, and stable control positions across disclosure.
- `view/tests/queue_render.rs` pins the queue header to the entry-card content inset.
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

Run `cargo nextest run -p vtcode-desktop` after changing a shared lane or card recipe. A focused filter is for iteration,
not the final gate.
