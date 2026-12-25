//! Toolbar chrome: the band fill and the quiet icon tone painted on it.
//!
//! The opaque band paints the navigation rail. The translucent band stays empty
//! and shows the chrome glass the root body paints under rail and toolbar.
//! Keeping both values in one helper prevents the icon from being calibrated
//! against a different surface than the band it sits on.

use gpui_kit::Hsla;
use gpui_kit::component::theme::ThemeColor;

pub(in crate::desktop) struct ToolbarChrome {
    /// Fill behind the toolbar band.
    pub band: Hsla,
    /// Tone for quiet icons painted on that band.
    pub icon_tone: Hsla,
}

/// Toolbar chrome for the current translucency mode.
pub(in crate::desktop) fn toolbar_chrome(translucent: bool, colors: &ThemeColor) -> ToolbarChrome {
    let rail = super::navigation_surfaces(colors.background, colors.secondary, colors.foreground).rail;
    let surface = if translucent {
        super::contrast::chrome_over_hostile_backdrop(colors)
    } else {
        rail
    };
    ToolbarChrome {
        band: toolbar_band_surface(translucent, rail),
        icon_tone: super::faded_chrome(surface, colors.foreground),
    }
}

/// Toolbar band fill: empty in translucent mode, because the root body already
/// paints the shared chrome glass and a second tint would seam against the
/// rail. Transparency must be explicit: Kit TitleBar paints an opaque default
/// gradient that a missing fill would leave standing. Opaque mode keeps the
/// solid rail fill.
pub(in crate::desktop) fn toolbar_band_surface(translucent: bool, rail: Hsla) -> Hsla {
    if translucent {
        gpui_kit::transparent_black()
    } else {
        rail
    }
}
