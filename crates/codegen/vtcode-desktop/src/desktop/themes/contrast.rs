//! WCAG contrast and glass-alpha color math shared by all derived tokens.

use super::fills::{LAYER_GAP, SEPARATION_FLOOR};
use gpui_kit::Hsla;

use super::*;

/// The softest text color that stays crisp against `background`: the palette
/// foreground blended toward the background just until a 5.0:1 floor holds
/// (one half-point above WCAG AA — small text at the 4.5 floor reads washed).
/// Returns the foreground untouched when even it cannot reach the floor (the
/// contrast test then flags the theme).
pub(crate) fn aa_muted(background: Hsla, foreground: Hsla) -> Hsla {
    const MUTED_RATIO: f32 = 5.0;
    text_at_contrast(background, foreground, MUTED_RATIO)
}

/// The 3:1 floor for non-text marks and for text that is deliberately quiet
/// (WCAG 2.1 SC 1.4.11). Shared so quiet chrome and shimmer resting text cannot
/// drift apart.
const NON_TEXT_RATIO: f32 = 3.0;

/// Faintest chrome-icon tone on `background` that still meets the 3:1
/// non-text contrast floor (WCAG 2.1 SC 1.4.11) for meaningful icons.
/// Quiet controls (the Zen entry) tint their icon with this instead of using
/// element opacity, so the keyboard focus ring keeps full strength. Callers
/// must pass the surface the icon actually paints on (the toolbar rail for
/// the Zen entry), not the canvas background, or the ratio no longer holds.
pub(crate) fn faded_chrome(background: Hsla, foreground: Hsla) -> Hsla {
    text_at_contrast(background, foreground, NON_TEXT_RATIO)
}

/// Resting tone for animated shimmer labels: `tone` blended toward the seat
/// until it just holds the quiet-text floor, so the moving sweep carries the
/// emphasis instead of the static glyphs. Returns `tone` untouched when it is
/// already at or below the floor, and for the static reduced-motion path
/// callers pass `tone` directly rather than this.
///
/// Anchored to [`ThemeColor::popover`], like [`muted_text()`], because raised
/// surfaces move toward the text color in both polarities, so the popover is
/// the hardest seat: holding the floor there holds it on the canvas, panel, and
/// group box too. Anchoring to the canvas instead (the obvious-looking choice)
/// lands at ~2.7:1 on the seats these labels actually use, below the floor.
///
/// The sweep's bright end is the palette foreground, not a pole picked here: it
/// is the maximum-contrast text token by construction (themes are AA-gated on
/// every surface while this is capped at the quiet floor), so the band provably
/// outshines the text it crosses. Pinning it also avoids two Kit behaviours: it
/// mixes the text toward a pole and flips when the text is within 0.1 lightness
/// of it (on Ciapre, muted and foreground are 0.097 apart, so the band came out
/// darker than the text), and on low-headroom palettes the "far pole" is the
/// background itself, a background-coloured sweep.
pub(crate) fn shimmer_resting(colors: &ThemeColor, tone: Hsla) -> Hsla {
    text_at_contrast(colors.popover, tone, NON_TEXT_RATIO)
}

pub(crate) fn text_at_contrast(background: Hsla, foreground: Hsla, minimum: f32) -> Hsla {
    let mut low = 0.0_f32;
    let mut high = 1.0_f32;
    if contrast_ratio(foreground, background) < minimum {
        return foreground;
    }
    for _ in 0..24 {
        let middle = (low + high) / 2.0;
        if contrast_ratio(mix(foreground, background, middle), background) >= minimum {
            low = middle;
        } else {
            high = middle;
        }
    }
    // Sit just inside the passing range.
    mix(foreground, background, low)
}

/// Linear blend of two colors; `amount` is the share of `upper`, taken in
/// RGB. Blending HSL lightness alone keeps the lower color's saturation, which
/// turns a near-white cream vivid yellow as soon as it darkens.
pub(crate) fn mix(lower: Hsla, upper: Hsla, amount: f32) -> Hsla {
    let (from, to) = (gpui_kit::Rgba::from(lower), gpui_kit::Rgba::from(upper));
    let channel = |from: f32, to: f32| from + (to - from) * amount;
    gpui_kit::Rgba {
        r: channel(from.r, to.r),
        g: channel(from.g, to.g),
        b: channel(from.b, to.b),
        a: channel(from.a, to.a),
    }
    .into()
}

#[derive(Clone, Copy)]
pub(crate) struct NavigationSurfaces {
    pub(crate) rail: Hsla,
    pub(crate) panel: Hsla,
}

/// Keep the navigation shell visually distinct from the inset workspace.
/// Dark palettes recess the shell and sidebar; light palettes use the shared
/// secondary surface without changing component colors.
pub(crate) fn navigation_surfaces(background: Hsla, secondary: Hsla, foreground: Hsla) -> NavigationSurfaces {
    let surfaces = if relative_luminance(background) < 0.179 {
        let recessed = filled_button_foreground(foreground);
        NavigationSurfaces {
            rail: mix(background, recessed, 0.35),
            panel: mix(background, recessed, 0.55),
        }
    } else {
        NavigationSurfaces {
            rail: secondary,
            panel: mix(background, secondary, 0.55),
        }
    };
    let rail = if contrast_ratio(background, surfaces.rail) < SEPARATION_FLOOR {
        filled_surface(background, foreground, RESTING_FILL_MAX_STEP, None)
    } else {
        surfaces.rail
    };
    let panel = if contrast_ratio(rail, surfaces.panel) < LAYER_GAP
        || contrast_ratio(background, surfaces.panel) < SEPARATION_FLOOR
    {
        filled_surface(background, foreground, RAISED_FILL_MAX_STEP, Some(rail))
    } else {
        surfaces.panel
    };
    NavigationSurfaces { rail, panel }
}

/// Mid-tone backdrop of each appearance (dark glass 0.25, light glass 0.75).
/// GPUI keeps only the blur of the macOS material and strips its tint, so the
/// real backdrop is whatever window sits behind the app. This models the
/// common case, where glass owes text full AA; [`hostile_backdrop`] models the
/// worst one.
pub(crate) fn vibrancy_backdrop(dark: bool) -> Hsla {
    Hsla {
        h: 0.0,
        s: 0.0,
        l: if dark { 0.25 } else { 0.75 },
        a: 1.0,
    }
}

/// The backdrop that hurts a theme most: a white window behind a dark theme, a
/// black one behind a light theme.
pub(crate) fn hostile_backdrop(dark: bool) -> Hsla {
    Hsla {
        h: 0.0,
        s: 0.0,
        l: if dark { 1.0 } else { 0.0 },
        a: 1.0,
    }
}

/// Translucent floor and step for the glass scan: visibly see-through, but
/// bounded so a palette that cannot stay readable falls back to its opaque tint.
pub(super) const GLASS_ALPHA_FLOOR: f32 = 0.30;
pub(super) const GLASS_ALPHA_STEPS: usize = 71;

/// The most see-through fill of `tint` that keeps content readable over both
/// backdrops. Text holds AA (4.5:1) everywhere. Muted text holds AA over the
/// typical backdrop and 3:1 over the hostile one: demanding AA there too would
/// leave almost no translucency. Falls back to the opaque tint.
fn readable_glass(colors: &ThemeColor, tint: Hsla, typical: Hsla, hostile: Hsla) -> Hsla {
    let readable = |backdrop: Hsla, alpha: f32, muted_floor: f32| {
        let surface = composite_status_surface(backdrop, tint, alpha);
        contrast_ratio(colors.foreground, surface) >= 4.5
            && contrast_ratio(label_foreground(colors), surface) >= muted_floor
            && contrast_ratio(colors.muted_foreground, surface) >= muted_floor
    };
    for step in 0..GLASS_ALPHA_STEPS {
        let alpha = GLASS_ALPHA_FLOOR + step as f32 * 0.01;
        let accent = contrast_ratio(colors.primary, composite_status_surface(typical, tint, alpha));
        if accent >= 3.0 && readable(typical, alpha, 4.5) && readable(hostile, alpha, 3.0) {
            return tint.opacity(alpha);
        }
    }
    tint
}

/// The one sheet of tinted glass under the rail, toolbar, and sidebar. The root
/// body paints it once, so no seam shows between the chrome regions.
pub(crate) fn translucent_chrome_surface(colors: &ThemeColor) -> Hsla {
    let dark = relative_luminance(colors.background) < 0.179;
    let rail = navigation_surfaces(colors.background, colors.secondary, colors.foreground).rail;
    readable_glass(colors, rail, vibrancy_backdrop(dark), hostile_backdrop(dark))
}

/// The chrome glass as it looks over the hostile backdrop, for calibrating a
/// tone painted on it.
pub(super) fn chrome_over_hostile_backdrop(colors: &ThemeColor) -> Hsla {
    let dark = relative_luminance(colors.background) < 0.179;
    let chrome = translucent_chrome_surface(colors);
    composite_status_surface(hostile_backdrop(dark), chrome, chrome.a)
}

/// The sidebar panel's own fill, laid over [`translucent_chrome_surface`].
pub(crate) fn translucent_sidebar_surface(colors: &ThemeColor) -> Hsla {
    let dark = relative_luminance(colors.background) < 0.179;
    let chrome = translucent_chrome_surface(colors);
    let panel = navigation_surfaces(colors.background, colors.secondary, colors.foreground).panel;
    let typical = composite_status_surface(vibrancy_backdrop(dark), chrome, chrome.a);
    readable_glass(colors, panel, typical, chrome_over_hostile_backdrop(colors))
}

/// WCAG contrast ratio between two colors.
pub(crate) fn contrast_ratio(a: Hsla, b: Hsla) -> f32 {
    contrast_ratio_luminance(relative_luminance(a), relative_luminance(b))
}

/// Ratio from two already-measured luminances. Lets callers that compare one
/// color against a fixed reference (e.g. `hairline`'s binary search) measure
/// that reference once instead of once per iteration, bit-identically.
pub(crate) fn contrast_ratio_luminance(la: f32, lb: f32) -> f32 {
    let (lighter, darker) = if la >= lb { (la, lb) } else { (lb, la) };
    (lighter + 0.05) / (darker + 0.05)
}

pub(crate) fn relative_luminance(color: Hsla) -> f32 {
    let channel = |value: f32| -> f32 {
        if value <= 0.03928 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    let rgba = gpui_kit::Rgba::from(color);
    0.2126 * channel(rgba.r) + 0.7152 * channel(rgba.g) + 0.0722 * channel(rgba.b)
}
