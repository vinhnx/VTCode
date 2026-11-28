//! WCAG contrast and glass-alpha color math shared by all derived tokens.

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

/// Linear blend of two colors; `amount` is the share of `upper`.
pub(crate) fn mix(lower: Hsla, upper: Hsla, amount: f32) -> Hsla {
    Hsla {
        h: lower.h,
        s: lower.s,
        l: lower.l + (upper.l - lower.l) * amount,
        a: lower.a + (upper.a - lower.a) * amount,
    }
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
    let rail = if contrast_ratio(background, surfaces.rail) < 1.02 {
        filled_surface(background, foreground, RESTING_FILL_MAX_STEP, None)
    } else {
        surfaces.rail
    };
    let panel = if contrast_ratio(rail, surfaces.panel) < 1.02 || contrast_ratio(background, surfaces.panel) < 1.02 {
        filled_surface(background, foreground, RAISED_FILL_MAX_STEP, Some(rail))
    } else {
        surfaces.panel
    };
    NavigationSurfaces { rail, panel }
}

/// Model of the backdrop a glass surface actually sits on: the system
/// vibrancy material tints the blurred wallpaper toward the appearance's own
/// base, and blur plus saturation pull extreme wallpapers toward mid-tone.
/// Checking contrast against pure black AND pure white instead would pin the
/// fill at alpha >= 0.80 — often fully opaque — and the "translucent sidebar"
/// toggle would render opaque. The macOS Liquid Glass answer is that the
/// material itself adapts behind the content, so glass readability is checked
/// against this modeled backdrop; the floor below keeps the scan honest when
/// a palette cannot reach AA over it.
const VIBRANCY_WALLPAPER_VARIANCE: f32 = 0.5;

/// Modeled luminance of the vibrancy backdrop per appearance: half-way toward
/// the mode's own pole from mid-gray (dark glass ≈ 0.25, light glass ≈ 0.75).
pub(crate) fn vibrancy_backdrop(dark: bool) -> Hsla {
    let l = if dark {
        VIBRANCY_WALLPAPER_VARIANCE * 0.5
    } else {
        1.0 - VIBRANCY_WALLPAPER_VARIANCE * 0.5
    };
    Hsla { h: 0.0, s: 0.0, l, a: 1.0 }
}

/// Translucent floor and step for the glass scan: visibly see-through, but
/// bounded so a palette that cannot reach AA falls back to its opaque tint.
pub(super) const GLASS_ALPHA_FLOOR: f32 = 0.30;
pub(super) const GLASS_ALPHA_STEPS: usize = 71;

/// Choose the lightest-alpha glass fill of `tint` over the modeled vibrancy
/// backdrop that keeps WCAG AA text (4.5:1) and icon (3:1) contrast. Falls
/// back to the opaque tint when no alpha in the glass band qualifies.
pub(crate) fn translucent_glass_surface(colors: &ThemeColor, tint: Hsla) -> Hsla {
    let dark = relative_luminance(colors.background) < 0.179;
    let backdrop = vibrancy_backdrop(dark);
    for step in 0..GLASS_ALPHA_STEPS {
        let alpha = GLASS_ALPHA_FLOOR + step as f32 * 0.01;
        let composite = composite_status_surface(backdrop, tint, alpha);
        let readable = contrast_ratio(colors.foreground, composite) >= 4.5
            && contrast_ratio(colors.muted_foreground, composite) >= 4.5
            && contrast_ratio(label_foreground(colors), composite) >= 4.5
            && contrast_ratio(colors.primary, composite) >= 3.0;
        if readable {
            return tint.opacity(alpha);
        }
    }
    tint
}

/// Choose a translucent sidebar fill whose readability is modeled against the
/// vibrancy backdrop (see [`vibrancy_backdrop`]), not worst-case wallpapers.
pub(crate) fn translucent_sidebar_surface(colors: &ThemeColor) -> Hsla {
    let panel = navigation_surfaces(colors.background, colors.secondary, colors.foreground).panel;
    translucent_glass_surface(colors, panel)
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
