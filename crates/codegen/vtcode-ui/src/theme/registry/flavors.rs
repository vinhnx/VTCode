//! Catppuccin flavor themes: flavor table, registration, and palette mapping.

use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum CatppuccinFlavorKind {
    Latte,
    Frappe,
    Macchiato,
    Mocha,
}

impl CatppuccinFlavorKind {
    const fn id(self) -> &'static str {
        match self {
            Self::Latte => "catppuccin-latte",
            Self::Frappe => "catppuccin-frappe",
            Self::Macchiato => "catppuccin-macchiato",
            Self::Mocha => "catppuccin-mocha",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Latte => "Catppuccin Latte",
            Self::Frappe => "Catppuccin Frappé",
            Self::Macchiato => "Catppuccin Macchiato",
            Self::Mocha => "Catppuccin Mocha",
        }
    }

    fn flavor(self) -> catppuccin::Flavor {
        match self {
            Self::Latte => PALETTE.latte,
            Self::Frappe => PALETTE.frappe,
            Self::Macchiato => PALETTE.macchiato,
            Self::Mocha => PALETTE.mocha,
        }
    }
}

static CATPPUCCIN_FLAVORS: &[CatppuccinFlavorKind] = &[
    CatppuccinFlavorKind::Latte,
    CatppuccinFlavorKind::Frappe,
    CatppuccinFlavorKind::Macchiato,
    CatppuccinFlavorKind::Mocha,
];

pub(super) fn register_catppuccin_themes(map: &mut HashMap<&'static str, ThemeDefinition>) {
    for &flavor_kind in CATPPUCCIN_FLAVORS {
        let flavor = flavor_kind.flavor();
        map.insert(
            flavor_kind.id(),
            ThemeDefinition {
                id: flavor_kind.id(),
                label: flavor_kind.label(),
                palette: catppuccin_palette(flavor_kind, flavor),
            },
        );
    }
}

fn catppuccin_palette(kind: CatppuccinFlavorKind, flavor: catppuccin::Flavor) -> ThemePalette {
    let colors = flavor.colors;
    if matches!(kind, CatppuccinFlavorKind::Latte) {
        let darken = |c: catppuccin::Color| -> RgbColor {
            RgbColor(c.rgb.r.saturating_sub(32), c.rgb.g.saturating_sub(32), c.rgb.b.saturating_sub(32))
        };
        // Latte (light): use darker accents for WCAG AA contrast on light background
        ThemePalette {
            primary_accent: catppuccin_rgb(colors.mauve),
            background: catppuccin_rgb(colors.base),
            foreground: catppuccin_rgb(colors.text),
            secondary_accent: darken(colors.blue),
            alert: catppuccin_rgb(colors.red),
            logo_accent: darken(colors.maroon),
        }
    } else {
        ThemePalette {
            primary_accent: catppuccin_rgb(colors.lavender),
            background: catppuccin_rgb(colors.base),
            foreground: catppuccin_rgb(colors.text),
            secondary_accent: catppuccin_rgb(colors.sapphire),
            alert: catppuccin_rgb(colors.red),
            logo_accent: catppuccin_rgb(colors.peach),
        }
    }
}

fn catppuccin_rgb(color: catppuccin::Color) -> RgbColor {
    RgbColor(color.rgb.r, color.rgb.g, color.rgb.b)
}
