//! Desktop layout tokens: one source of truth for transcript row geometry.
//!
//! Lives beside the color and radius tokens in `themes/` so every desktop
//! design-system value has one home, while staying native to GPUI (`Rems`).
//!
//! Tool rows, activity groups, notices, and assistant prose all sit on the
//! same 32px title spine. That number used to be recomputed in three places
//! (an assistant inset constant, the shared icon slot, and the notice row), so
//! each file carried its own copy of the same arithmetic. The tokens here name
//! the relationship instead, and are `Rems` so they zoom with the base font.
//!
//! Base corner tiers stay theme-owned ([`super::apply_desktop_radii`] sets
//! `cx.theme().radius` / `radius_lg` from the UI font size, so Kit surfaces
//! and named `.rounded_*()` helpers zoom together), but the concentric
//! derivation for nested pairs lives in [`radius`] below: one owner computes
//! `inner = max(0, outer − gap)` in rem so the band stays even at every zoom.
//! Margins are not used between
//! transcript rows — the scroller owns row spacing and padding owns insets —
//! so there is no margin token to scatter. Font weights come from the Kit
//! helpers (`font_semibold` for a title, plain for a body); only the size steps
//! need naming, because the same two sizes are restated across every row.

use gpui_kit::{Rems, rems};

/// Gap and padding are the two spacing roles transcript rows use.
pub(in crate::desktop) mod gap {
    use super::*;

    /// 8px: between the leading slot and the title, and before a trailing
    /// action. Matches the `gap_2` tier used by every disclosure row.
    pub(in crate::desktop) const TITLE: Rems = rems(0.5);

    /// 4px: within one control (action label to chevron) and between a title
    /// and its details row. Matches the `gap_1` tier used by tool rows.
    pub(in crate::desktop) const COMPACT: Rems = rems(0.25);
}

pub(in crate::desktop) mod padding {
    use super::*;

    /// 8px: the small-button inset that starts every title lane. The notice
    /// row is not a button, so it restates this inset explicitly.
    pub(in crate::desktop) const ROW_INSET: Rems = rems(0.5);

    /// 4px: the changed-files card's outer horizontal inset. The header and
    /// file-row buttons add `ROW_INSET`, so visible content lands on the
    /// shared `CHANGE_CARD_SPINE` instead of double-padding the rows.
    pub(in crate::desktop) const CARD_INSET: Rems = rems(0.25);

    /// 12px: `CARD_INSET + ROW_INSET`, the leading/trailing content spine of
    /// the changed-files card.
    pub(in crate::desktop) const CHANGE_CARD_SPINE: Rems = rems(0.75);

    /// 24px: completes `ROW_INSET + ICON_SLOT + gap::TITLE` so a body under a
    /// title starts on the same spine as the title itself.
    pub(in crate::desktop) const BODY_INSET: Rems = rems(1.5);

    /// 32px: the shared title spine, `ROW_INSET + ICON_SLOT + gap::TITLE`.
    /// Assistant prose uses this as its horizontal inset; the notice row uses
    /// the three component tokens so the relationship stays explicit.
    pub(in crate::desktop) const TITLE_SPINE: Rems = rems(2.);
}

/// The panels that sit on the window chrome.
pub(in crate::desktop) mod canvas {
    use super::*;

    /// 8px: the gap on every side of a panel, and between two panels.
    pub(in crate::desktop) const GAP: Rems = rems(0.5);
}

/// Conversation column insets. The layout and the width arithmetic in
/// `root_render` both read these, so the pixel width reported to fixed-width
/// popups cannot drift from the column the user sees.
pub(in crate::desktop) mod conversation {
    use super::*;

    /// 12px: the gutter on each side of the centered column. This is the
    /// only horizontal inset inside the canvas.
    pub(in crate::desktop) const GUTTER: Rems = rems(0.75);

    /// 16px: clearance under the composer.
    pub(in crate::desktop) const BOTTOM_INSET: Rems = rems(1.);

    /// 40px: the brand V over the start screen's question.
    pub(in crate::desktop) const START_MARK_REMS: f32 = 2.5;
}

/// Settings page geometry.
pub(in crate::desktop) mod settings {
    use super::*;

    /// 832px: the widest a page of settings rows may grow, so a label and its
    /// control stay within one glance of each other on a wide display.
    pub(in crate::desktop) const PAGE_MAX_WIDTH: Rems = rems(52.);
    /// 288px: the navigation column, wide enough for every page name in every
    /// language beside its icon.
    pub(in crate::desktop) const NAV_WIDTH: Rems = rems(18.);
    /// 144px: stacked above the page, the search and a few rows stay in view
    /// however short the window is.
    pub(in crate::desktop) const NAV_STACKED_MIN_HEIGHT: Rems = rems(9.);
    /// 32px: where a navigation row's label starts (inset, glyph, gap), so
    /// nested rows without a glyph line up with it.
    pub(in crate::desktop) const NAV_LABEL_INSET: Rems = rems(2.);
    /// At large font sizes the navigation stops here, so the page keeps two
    /// thirds of the window.
    pub(in crate::desktop) const NAV_MAX_SHARE: f32 = 1. / 3.;
    /// 40px between groups. Rows sit 25px apart, so the larger step is what
    /// says a new group starts.
    pub(in crate::desktop) const GROUP_GAP: Rems = rems(2.5);
    /// 160px: a row's text narrower than this sends the control to a new line.
    pub(in crate::desktop) const ROW_TEXT_MIN_WIDTH: Rems = rems(10.);
}

/// Fixed 16px lane that holds a tool indicator, a chevron, or a notice marker.
/// Kept beside the spacing tokens because every title spine is measured from
/// it and an accidental tier change would move all rows at once.
pub(in crate::desktop) const ICON_SLOT: Rems = rems(1.);

/// Type sizes shared by transcript rows. Weights stay as the Kit helpers
/// (`font_semibold` for titles, none for bodies) because they are already
/// named; only the repeated size literals are centralized here.
pub(in crate::desktop) mod typography {
    use super::*;

    /// 14px: disclosure titles, status labels, and row bodies (`text_sm`).
    pub(in crate::desktop) const ROW: Rems = rems(0.875);

    /// 12px: quiet trailing action labels (`text_xs`).
    pub(in crate::desktop) const ACTION: Rems = rems(0.75);
}

/// Concentric corner derivation for nested surfaces.
///
/// When a filled inner surface sits inside a rounded outer surface, the
/// corners share one center exactly when `outer = inner + gap`, where the
/// gap is the distance from the outer edge to the inner fill edge. The
/// helpers here name the app `.rounded_*()` tiers (GPUI's rem corner scale)
/// once, so an inner derivation cannot drift from the helper its outer
/// surface actually uses. Base tiers remain theme-owned; this module owns
/// only paired derivations. At a 16px rem the app tiers resolve to sm 4px,
/// md 6px, lg 8px, xl 12px, and 2xl 16px — note Kit's theme tokens sit one
/// tier higher (md 8px, lg 12px, xl 16px), so never pair by tier name.
pub(in crate::desktop) mod radius {
    use super::*;

    /// `max(0, outer − gap)`: the inner radius that keeps both corner arcs
    /// on one center inside an outer radius inset by `gap`.
    pub(in crate::desktop) const fn inner(outer: Rems, gap: Rems) -> Rems {
        if outer.0 > gap.0 {
            Rems(outer.0 - gap.0)
        } else {
            Rems(0.)
        }
    }

    /// 8px at a 16px rem: the app `rounded_lg` tier changed-files cards use.
    pub(in crate::desktop) const CARD: Rems = rems(0.5);

    /// 4px at a 16px rem: `CARD − CARD_INSET`, the radius full-width row
    /// buttons inside a changed-files card must carry so their hover fill
    /// stays concentric with the card corners.
    pub(in crate::desktop) const CHANGE_CARD_ROW: Rems = inner(CARD, padding::CARD_INSET);
}

// The title spine is a derived value, not an independent constant. Pin both
// relationships so changing one tier fails the build instead of silently
// moving notice, tool, and assistant rows off the same line. The chosen rem
// values are exactly representable, so equality is safe here. The lint cannot
// see that these particular rem values are exact, so silence it per assertion.
#[allow(
    clippy::float_cmp_const,
    reason = "these rem values are exact binary fractions, so exact equality is the invariant"
)]
const _: () = assert!(padding::ROW_INSET.0 + ICON_SLOT.0 + gap::TITLE.0 == padding::TITLE_SPINE.0);
#[allow(
    clippy::float_cmp_const,
    reason = "these rem values are exact binary fractions, so exact equality is the invariant"
)]
const _: () = assert!(padding::ROW_INSET.0 + padding::BODY_INSET.0 == padding::TITLE_SPINE.0);
#[allow(
    clippy::float_cmp_const,
    reason = "these rem values are exact binary fractions, so exact equality is the invariant"
)]
const _: () = assert!(padding::CARD_INSET.0 + padding::ROW_INSET.0 == padding::CHANGE_CARD_SPINE.0);
// Concentric pairs: inner + gap must rebuild the outer tier exactly, so a
// tier or inset change fails the build instead of silently de-centering arcs.
#[allow(
    clippy::float_cmp_const,
    reason = "these rem values are exact binary fractions, so exact equality is the invariant"
)]
const _: () = assert!(radius::CHANGE_CARD_ROW.0 + padding::CARD_INSET.0 == radius::CARD.0);
#[allow(
    clippy::float_cmp_const,
    reason = "these rem values are exact binary fractions, so exact equality is the invariant"
)]
const _: () = assert!(radius::inner(radius::CARD, rems(1.)).0 == 0.);
