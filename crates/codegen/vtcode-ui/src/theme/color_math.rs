use anstyle::RgbColor;
use vtcode_commons::color256_theme::rgb_to_ansi256_for_theme;
use vtcode_commons::colors::color_to_rgb;
use vtcode_config::constants::ui;

pub(crate) const MAX_DARK_BG_TEXT_LUMINANCE: f32 = 0.92;
pub(crate) const MIN_DARK_BG_TEXT_LUMINANCE: f32 = 0.20;
pub(crate) const MAX_LIGHT_BG_TEXT_LUMINANCE: f32 = 0.68;

pub(crate) fn relative_luminance(color: RgbColor) -> f32 {
    fn channel(value: u8) -> f32 {
        let c = (value as f32) / 255.0;
        if c <= ui::THEME_RELATIVE_LUMINANCE_CUTOFF {
            c / ui::THEME_RELATIVE_LUMINANCE_LOW_FACTOR
        } else {
            ((c + ui::THEME_RELATIVE_LUMINANCE_OFFSET) / (1.0 + ui::THEME_RELATIVE_LUMINANCE_OFFSET))
                .powf(ui::THEME_RELATIVE_LUMINANCE_EXPONENT)
        }
    }

    let r = channel(color.0);
    let g = channel(color.1);
    let b = channel(color.2);

    ui::THEME_RED_LUMINANCE_COEFFICIENT * r
        + ui::THEME_GREEN_LUMINANCE_COEFFICIENT * g
        + ui::THEME_BLUE_LUMINANCE_COEFFICIENT * b
}

pub(crate) fn contrast_ratio(foreground: RgbColor, background: RgbColor) -> f32 {
    let fg = relative_luminance(foreground);
    let bg = relative_luminance(background);
    let (lighter, darker) = if fg > bg { (fg, bg) } else { (bg, fg) };
    (lighter + ui::THEME_CONTRAST_RATIO_OFFSET) / (darker + ui::THEME_CONTRAST_RATIO_OFFSET)
}

fn darken(color: RgbColor, ratio: f32) -> RgbColor {
    mix(color, RgbColor(0, 0, 0), ratio)
}

fn adjust_luminance_to_target(color: RgbColor, target: f32) -> RgbColor {
    let current = relative_luminance(color);
    if (current - target).abs() < 1e-3 {
        return color;
    }

    if current < target {
        let denom = (1.0 - current).max(1e-6);
        let ratio = ((target - current) / denom).clamp(0.0, 1.0);
        lighten(color, ratio)
    } else {
        let denom = current.max(1e-6);
        let ratio = ((current - target) / denom).clamp(0.0, 1.0);
        darken(color, ratio)
    }
}

pub(crate) fn balance_text_luminance(color: RgbColor, background: RgbColor, min_contrast: f32) -> RgbColor {
    let bg_luminance = relative_luminance(background);
    let mut candidate = color;
    let current = relative_luminance(candidate);
    if bg_luminance < 0.5 {
        if current < MIN_DARK_BG_TEXT_LUMINANCE {
            candidate = adjust_luminance_to_target(candidate, MIN_DARK_BG_TEXT_LUMINANCE);
        } else if current > MAX_DARK_BG_TEXT_LUMINANCE {
            candidate = adjust_luminance_to_target(candidate, MAX_DARK_BG_TEXT_LUMINANCE);
        }
    } else if current > MAX_LIGHT_BG_TEXT_LUMINANCE {
        candidate = adjust_luminance_to_target(candidate, MAX_LIGHT_BG_TEXT_LUMINANCE);
    }

    ensure_contrast(candidate, background, min_contrast, &[color])
}

pub(crate) fn ensure_contrast(
    candidate: RgbColor,
    background: RgbColor,
    min_ratio: f32,
    fallbacks: &[RgbColor],
) -> RgbColor {
    if contrast_ratio(candidate, background) >= min_ratio {
        return candidate;
    }

    for &fallback in fallbacks {
        if contrast_ratio(fallback, background) >= min_ratio {
            return fallback;
        }
    }

    let black = RgbColor(0, 0, 0);
    let white = RgbColor(255, 255, 255);
    if contrast_ratio(black, background) >= contrast_ratio(white, background) {
        black
    } else {
        white
    }
}

/// Granularity of the search for a readable shade.
const READABLE_STEPS: u32 = 20;

/// `color`, moved toward white or black only as far as `min_contrast` on
/// `background` requires, so the hue survives where it can.
///
/// The result has the color depth of `background`: on an indexed background the
/// shade that is measured is the indexed one that gets painted. Named ANSI
/// colors are returned unchanged because the terminal decides what they are.
pub(crate) fn readable_on(color: anstyle::Color, background: anstyle::Color, min_contrast: f32) -> anstyle::Color {
    use anstyle::{Ansi256Color, Color};

    if matches!(color, Color::Ansi(_)) || matches!(background, Color::Ansi(_)) {
        return color;
    }
    let (Some(source), Some(background_rgb)) = (color_to_rgb(&color), color_to_rgb(&background)) else {
        return color;
    };
    let on_light = relative_luminance(background_rgb) > ui::THEME_FILLED_TEXT_LUMINANCE_CROSSOVER;
    let target = if on_light {
        RgbColor(0, 0, 0)
    } else {
        RgbColor(255, 255, 255)
    };
    let paint = |shade: RgbColor| match background {
        Color::Ansi256(_) => {
            Color::Ansi256(Ansi256Color(rgb_to_ansi256_for_theme(shade.0, shade.1, shade.2, on_light)))
        }
        Color::Ansi(_) | Color::Rgb(_) => Color::Rgb(shade),
    };
    (0..=READABLE_STEPS)
        .map(|step| paint(mix(source, target, step as f32 / READABLE_STEPS as f32)))
        .find(|candidate| {
            color_to_rgb(candidate).is_some_and(|rgb| contrast_ratio(rgb, background_rgb) >= min_contrast)
        })
        .unwrap_or_else(|| paint(target))
}

pub(crate) fn mix(color: RgbColor, target: RgbColor, ratio: f32) -> RgbColor {
    let ratio = ratio.clamp(ui::THEME_MIX_RATIO_MIN, ui::THEME_MIX_RATIO_MAX);
    let blend = |c: u8, t: u8| -> u8 {
        let c = c as f32;
        let t = t as f32;
        ((c + (t - c) * ratio).round()).clamp(ui::THEME_BLEND_CLAMP_MIN, ui::THEME_BLEND_CLAMP_MAX) as u8
    };

    RgbColor(blend(color.0, target.0), blend(color.1, target.1), blend(color.2, target.2))
}

/// Granularity of the dimming search, as a fraction of the blend range.
const DIM_STEPS: u32 = 20;

/// Recede a color toward the background, keeping the result readable.
///
/// The result is the requested share of the background mix, or the dimmest
/// tint that still clears the contrast floor when the share would go too far.
/// Light and dark themes therefore both keep a legible surface instead of
/// washing the text out. Palette colors that are not plain RGB are returned
/// unchanged: the recipe needs true-color luminance math.
pub(crate) fn recede_toward_background(
    base: anstyle::Color,
    background: anstyle::Color,
    ratio: f32,
    min_contrast: f32,
) -> anstyle::Color {
    let (anstyle::Color::Rgb(base_rgb), anstyle::Color::Rgb(background_rgb)) = (base, background) else {
        return base;
    };
    let candidate = mix(base_rgb, background_rgb, ratio);
    if contrast_ratio(candidate, background_rgb) >= min_contrast {
        return candidate.into();
    }
    // The requested share would go too far: take the dimmest tint that still
    // clears the floor.
    let mut dimmed = base_rgb;
    for step in 1..=DIM_STEPS {
        let step_ratio = step as f32 / DIM_STEPS as f32;
        let step_candidate = mix(base_rgb, background_rgb, step_ratio);
        if contrast_ratio(step_candidate, background_rgb) >= min_contrast {
            dimmed = step_candidate;
        } else {
            break;
        }
    }
    dimmed.into()
}

pub(crate) fn lighten(color: RgbColor, ratio: f32) -> RgbColor {
    mix(
        color,
        RgbColor(ui::THEME_COLOR_WHITE_RED, ui::THEME_COLOR_WHITE_GREEN, ui::THEME_COLOR_WHITE_BLUE),
        ratio,
    )
}

/// Foreground for a filled control: the white/black choice at the WCAG
/// equal-contrast crossover (luminance 0.179), readable on every saturated
/// accent. Shared by the desktop client and the CLI palette export.
pub fn filled_text(color: RgbColor) -> RgbColor {
    const BLACK: RgbColor = RgbColor(0, 0, 0);
    const WHITE: RgbColor = RgbColor(255, 255, 255);
    if relative_luminance(color) > ui::THEME_FILLED_TEXT_LUMINANCE_CROSSOVER {
        BLACK
    } else {
        WHITE
    }
}

/// The softest text color that still meets WCAG AA against `background`: the
/// palette foreground blended toward the background just until the threshold
/// holds. Returns the foreground untouched when even it cannot reach AA.
pub fn aa_muted_text(background: RgbColor, foreground: RgbColor) -> RgbColor {
    let aa_ratio = ui::THEME_MIN_CONTRAST_RATIO;
    if contrast_ratio(foreground, background) < aa_ratio {
        return foreground;
    }
    let mut low = 0.0_f32;
    let mut high = 1.0_f32;
    for _ in 0..AA_SEARCH_STEPS {
        let middle = (low + high) / 2.0;
        if contrast_ratio(mix(foreground, background, middle), background) >= aa_ratio {
            low = middle;
        } else {
            high = middle;
        }
    }
    // Sit just inside the passing range.
    mix(foreground, background, low)
}

/// Bisection steps for [`aa_muted_text`]; 20 halvings land well under one
/// 8-bit channel step.
const AA_SEARCH_STEPS: u32 = 20;
