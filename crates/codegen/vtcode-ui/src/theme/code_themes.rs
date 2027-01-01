//! Code themes: the syntax palettes offered by VT Code.
//!
//! One color per syntax role, which becomes a set of TextMate
//! scopes. The source colors are
//! the published ones (see `THIRD-PARTY-NOTICES`); text that is too faint for
//! WCAG AA on the theme's own background is shaded when the catalog is built.

use std::sync::LazyLock;

use anstyle::{Color, RgbColor};
use vtcode_config::constants::ui;

use super::color_math::readable_on;

/// Setting value that leaves the code theme to the app.
pub const AUTO_CODE_THEME: &str = "auto";

/// The colors of a code theme, by syntax role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodeThemeColors {
    pub(crate) background: RgbColor,
    pub(crate) foreground: RgbColor,
    pub(crate) comment: RgbColor,
    pub(crate) keyword: RgbColor,
    pub(crate) string: RgbColor,
    pub(crate) number: RgbColor,
    pub(crate) constant: RgbColor,
    pub(crate) function: RgbColor,
    pub(crate) type_name: RgbColor,
    pub(crate) variable: RgbColor,
    pub(crate) property: RgbColor,
    pub(crate) operator: RgbColor,
    pub(crate) punctuation: RgbColor,
    pub(crate) tag: RgbColor,
    pub(crate) attribute: RgbColor,
}

/// A selectable code theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodeTheme {
    pub id: &'static str,
    pub label: &'static str,
    /// Made for a light background.
    pub light: bool,
    pub(crate) colors: CodeThemeColors,
}

/// Every code theme, light ones first.
pub fn code_themes() -> &'static [CodeTheme] {
    static THEMES: LazyLock<Vec<CodeTheme>> = LazyLock::new(|| SOURCES.iter().map(Source::resolve).collect());
    &THEMES
}

/// The code theme with this id, ignoring case and surrounding space.
pub fn code_theme(id: &str) -> Option<&'static CodeTheme> {
    let id = id.trim();
    code_themes().iter().find(|theme| theme.id.eq_ignore_ascii_case(id))
}

/// The code theme used until the user chooses one.
pub fn default_code_theme(light: bool) -> Option<&'static CodeTheme> {
    code_theme(if light {
        ui::DEFAULT_LIGHT_CODE_THEME
    } else {
        ui::DEFAULT_DARK_CODE_THEME
    })
}

/// Published colors, in the field order of [`CodeThemeColors`].
struct Source {
    id: &'static str,
    label: &'static str,
    light: bool,
    colors: [u32; 15],
}

impl Source {
    fn resolve(&self) -> CodeTheme {
        let [
            background,
            foreground,
            comment,
            keyword,
            string,
            number,
            constant,
            function,
            type_name,
            variable,
            property,
            operator,
            punctuation,
            tag,
            attribute,
        ] = self.colors.map(rgb);
        let text = |color: RgbColor| match readable_on(
            Color::Rgb(color),
            Color::Rgb(background),
            ui::THEME_MIN_CONTRAST_RATIO,
        ) {
            Color::Rgb(shade) => shade,
            Color::Ansi(_) | Color::Ansi256(_) => color,
        };
        CodeTheme {
            id: self.id,
            label: self.label,
            light: self.light,
            colors: CodeThemeColors {
                background,
                foreground: text(foreground),
                comment: text(comment),
                keyword: text(keyword),
                string: text(string),
                number: text(number),
                constant: text(constant),
                function: text(function),
                type_name: text(type_name),
                variable: text(variable),
                property: text(property),
                operator: text(operator),
                punctuation: text(punctuation),
                tag: text(tag),
                attribute: text(attribute),
            },
        }
    }
}

const fn rgb(value: u32) -> RgbColor {
    let [_, red, green, blue] = value.to_be_bytes();
    RgbColor(red, green, blue)
}

const SOURCES: &[Source] = &[
    Source {
        id: "vitesse-light",
        label: "Vitesse Light",
        light: true,
        colors: [
            0xFFFFFF, 0x393A34, 0xA0ADA0, 0x1E754F, 0xB56959, 0x2F798A, 0x1E754F, 0x59873A, 0x2E8F82, 0xB07D48,
            0x998418, 0xAB5959, 0x999999, 0x1E754F, 0xB07D48,
        ],
    },
    Source {
        id: "github-light",
        label: "GitHub Light",
        light: true,
        colors: [
            0xFFFFFF, 0x24292E, 0x6A737D, 0xD73A49, 0x032F62, 0x005CC5, 0x005CC5, 0x6F42C1, 0x6F42C1, 0x24292E,
            0x24292E, 0xD73A49, 0x24292E, 0x22863A, 0x6F42C1,
        ],
    },
    Source {
        id: "vscode-light",
        label: "VS Code Light",
        light: true,
        colors: [
            0xFFFFFF, 0x000000, 0x008000, 0xAF00DB, 0xA31515, 0x098658, 0x0000FF, 0x795E26, 0x267F99, 0x001080,
            0x001080, 0x000000, 0x000000, 0x800000, 0xE50000,
        ],
    },
    Source {
        id: "one-light",
        label: "One Light",
        light: true,
        colors: [
            0xFAFAFA, 0x383A42, 0xA0A1A7, 0xA626A4, 0x50A14F, 0x986801, 0x986801, 0x4078F2, 0xC18401, 0xE45649,
            0xE45649, 0x383A42, 0x383A42, 0xE45649, 0x986801,
        ],
    },
    Source {
        id: "catppuccin-latte",
        label: "Catppuccin Latte",
        light: true,
        colors: [
            0xEFF1F5, 0x4C4F69, 0x7C7F93, 0x8839EF, 0x40A02B, 0xFE640B, 0xD20F39, 0x1E66F5, 0xDF8E1D, 0x4C4F69,
            0xDF8E1D, 0x179299, 0x7C7F93, 0x1E66F5, 0xDF8E1D,
        ],
    },
    Source {
        id: "solarized-light",
        label: "Solarized Light",
        light: true,
        colors: [
            0xFDF6E3, 0x657B83, 0x93A1A1, 0x859900, 0x2AA198, 0xD33682, 0xB58900, 0x268BD2, 0xCB4B16, 0x268BD2,
            0x268BD2, 0x859900, 0x657B83, 0x268BD2, 0x93A1A1,
        ],
    },
    Source {
        id: "gruvbox-light",
        label: "Gruvbox Light",
        light: true,
        colors: [
            0xFBF1C7, 0x3C3836, 0x928374, 0x9D0006, 0x79740E, 0x8F3F71, 0x8F3F71, 0xB57614, 0xB57614, 0x076678,
            0x076678, 0x427B58, 0x7C6F64, 0x427B58, 0xB57614,
        ],
    },
    Source {
        id: "vitesse-dark",
        label: "Vitesse Dark",
        light: false,
        colors: [
            0x121212, 0xDBD7CA, 0x758575, 0x4D9375, 0xC98A7D, 0x4C9A91, 0x4D9375, 0x80A665, 0x5DA994, 0xBD976A,
            0xB8A965, 0xCB7676, 0x666666, 0x4D9375, 0xBD976A,
        ],
    },
    // Noir and Mono are VT Code's own: the colors of the UI themes of the same
    // name, with neutral steps between them for the roles those do not have.
    Source {
        id: "noir",
        label: "Noir",
        light: false,
        colors: [
            0x0A0A0B, 0xF4F4F5, 0x8A8A92, 0xCC8A3E, 0xAEA47F, 0xC16A68, 0xC16A68, 0xDDD6BC, 0xD9A866, 0xF4F4F5,
            0xD4D4D8, 0xA1A1AA, 0xA1A1AA, 0xCC8A3E, 0xAEA47F,
        ],
    },
    Source {
        id: "mono",
        label: "Mono",
        light: false,
        colors: [
            0x000000, 0xDBD7CA, 0x808080, 0xFFFFFF, 0xBBBBBB, 0xBBBBBB, 0xFFFFFF, 0xFFFFFF, 0xDBD7CA, 0xDBD7CA,
            0xDBD7CA, 0x999999, 0x999999, 0xFFFFFF, 0xBBBBBB,
        ],
    },
    Source {
        id: "github-dark",
        label: "GitHub Dark",
        light: false,
        colors: [
            0x24292E, 0xE1E4E8, 0x6A737D, 0xF97583, 0x9ECBFF, 0x79B8FF, 0x79B8FF, 0xB392F0, 0xB392F0, 0xE1E4E8,
            0xE1E4E8, 0xF97583, 0xE1E4E8, 0x85E89D, 0xB392F0,
        ],
    },
    Source {
        id: "github-dark-dimmed",
        label: "GitHub Dark Dimmed",
        light: false,
        colors: [
            0x212830, 0xD1D7E0, 0x9198A1, 0xF47067, 0x96D0FF, 0x6CB6FF, 0x6CB6FF, 0xDCBDFB, 0xF69D50, 0xD1D7E0,
            0xD1D7E0, 0xF47067, 0xD1D7E0, 0x8DDB8C, 0x6CB6FF,
        ],
    },
    Source {
        id: "github-dark-high-contrast",
        label: "GitHub Dark High Contrast",
        light: false,
        colors: [
            0x010409, 0xFFFFFF, 0x9198A1, 0xFF9492, 0xADDCFF, 0x91CBFF, 0x91CBFF, 0xDBB7FF, 0xFFB757, 0xFFFFFF,
            0xFFFFFF, 0xFF9492, 0xFFFFFF, 0x72F088, 0x91CBFF,
        ],
    },
    Source {
        id: "vscode-dark",
        label: "VS Code Dark",
        light: false,
        colors: [
            0x1E1E1E, 0xD4D4D4, 0x6A9955, 0xC586C0, 0xCE9178, 0xB5CEA8, 0x569CD6, 0xDCDCAA, 0x4EC9B0, 0x9CDCFE,
            0x9CDCFE, 0xD4D4D4, 0xD4D4D4, 0x569CD6, 0x9CDCFE,
        ],
    },
    Source {
        id: "one-dark-pro",
        label: "One Dark Pro",
        light: false,
        colors: [
            0x282C34, 0xABB2BF, 0x7F848E, 0xC678DD, 0x98C379, 0xD19A66, 0xD19A66, 0x61AFEF, 0xE5C07B, 0xE06C75,
            0xE06C75, 0xABB2BF, 0xABB2BF, 0xE06C75, 0xD19A66,
        ],
    },
    Source {
        id: "dracula",
        label: "Dracula",
        light: false,
        colors: [
            0x282A36, 0xF8F8F2, 0x6272A4, 0xFF79C6, 0xF1FA8C, 0xBD93F9, 0xBD93F9, 0x50FA7B, 0x8BE9FD, 0xF8F8F2,
            0xF8F8F2, 0xFF79C6, 0xF8F8F2, 0xFF79C6, 0x50FA7B,
        ],
    },
    Source {
        id: "catppuccin-frappe",
        label: "Catppuccin Frappe",
        light: false,
        colors: [
            0x303446, 0xC6D0F5, 0x949CBB, 0xCA9EE6, 0xA6D189, 0xEF9F76, 0xE78284, 0x8CAAEE, 0xE5C890, 0xC6D0F5,
            0xE5C890, 0x81C8BE, 0x949CBB, 0x8CAAEE, 0xE5C890,
        ],
    },
    Source {
        id: "catppuccin-macchiato",
        label: "Catppuccin Macchiato",
        light: false,
        colors: [
            0x24273A, 0xCAD3F5, 0x939AB7, 0xC6A0F6, 0xA6DA95, 0xF5A97F, 0xED8796, 0x8AADF4, 0xEED49F, 0xCAD3F5,
            0xEED49F, 0x8BD5CA, 0x939AB7, 0x8AADF4, 0xEED49F,
        ],
    },
    Source {
        id: "catppuccin-mocha",
        label: "Catppuccin Mocha",
        light: false,
        colors: [
            0x1E1E2E, 0xCDD6F4, 0x9399B2, 0xCBA6F7, 0xA6E3A1, 0xFAB387, 0xF38BA8, 0x89B4FA, 0xF9E2AF, 0xCDD6F4,
            0xF9E2AF, 0x94E2D5, 0x9399B2, 0x89B4FA, 0xF9E2AF,
        ],
    },
    Source {
        id: "solarized-dark",
        label: "Solarized Dark",
        light: false,
        colors: [
            0x002B36, 0x839496, 0x586E75, 0x859900, 0x2AA198, 0xD33682, 0xB58900, 0x268BD2, 0xCB4B16, 0x268BD2,
            0x268BD2, 0x859900, 0x839496, 0x268BD2, 0x93A1A1,
        ],
    },
    Source {
        id: "gruvbox-dark",
        label: "Gruvbox Dark",
        light: false,
        colors: [
            0x282828, 0xEBDBB2, 0x928374, 0xFB4934, 0xB8BB26, 0xD3869B, 0xD3869B, 0xFABD2F, 0xFABD2F, 0x83A598,
            0x83A598, 0x8EC07C, 0xA89984, 0x8EC07C, 0xFABD2F,
        ],
    },
    Source {
        id: "nord",
        label: "Nord",
        light: false,
        colors: [
            0x2E3440, 0xD8DEE9, 0x616E88, 0x81A1C1, 0xA3BE8C, 0xB48EAD, 0x81A1C1, 0x88C0D0, 0x8FBCBB, 0xD8DEE9,
            0xD8DEE9, 0x81A1C1, 0xECEFF4, 0x81A1C1, 0x8FBCBB,
        ],
    },
    Source {
        id: "tokyo-night",
        label: "Tokyo Night",
        light: false,
        colors: [
            0x1A1B26, 0xA9B1D6, 0x51597D, 0xBB9AF7, 0x9ECE6A, 0xFF9E64, 0xFF9E64, 0x7AA2F7, 0xC0CAF5, 0xC0CAF5,
            0x7DCFFF, 0x89DDFF, 0x89DDFF, 0xF7768E, 0xBB9AF7,
        ],
    },
    Source {
        id: "night-owl",
        label: "Night Owl",
        light: false,
        colors: [
            0x011627, 0xD6DEEB, 0x637777, 0xC792EA, 0xECC48D, 0xF78C6C, 0x82AAFF, 0x82AAFF, 0xFFCB8B, 0xC5E478,
            0xBAEBE2, 0x7FDBCA, 0xD6DEEB, 0xCAECE6, 0xC5E478,
        ],
    },
    Source {
        id: "monokai",
        label: "Monokai",
        light: false,
        colors: [
            0x272822, 0xF8F8F2, 0x88846F, 0xF92672, 0xE6DB74, 0xAE81FF, 0xAE81FF, 0xA6E22E, 0xA6E22E, 0xF8F8F2,
            0xF8F8F2, 0xF92672, 0xF8F8F2, 0xF92672, 0xA6E22E,
        ],
    },
    Source {
        id: "ciapre-dark",
        label: "Ciapre Dark",
        light: false,
        colors: [
            0x222222, 0xC2B790, 0x696969, 0xC24D43, 0xBAB972, 0xC24D43, 0xDB592E, 0xDEA050, 0x6B84A3, 0xE64976,
            0xE64976, 0xC24D43, 0xC2B790, 0xA87B60, 0x60827E,
        ],
    },
    Source {
        id: "ciapre-blue",
        label: "Ciapre Blue",
        light: false,
        colors: [
            0x1F2433, 0xC2B790, 0x696969, 0xC24D43, 0xBAB972, 0xC24D43, 0xDB592E, 0xDEA050, 0x6B84A3, 0xE64976,
            0xE64976, 0xC24D43, 0xC2B790, 0xA87B60, 0x60827E,
        ],
    },
];

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::theme::color_math::{contrast_ratio, relative_luminance};

    #[test]
    fn ids_and_labels_are_unique_and_none_is_auto() {
        let ids: HashSet<_> = code_themes().iter().map(|theme| theme.id).collect();
        let labels: HashSet<_> = code_themes().iter().map(|theme| theme.label).collect();
        assert_eq!((ids.len(), labels.len()), (SOURCES.len(), SOURCES.len()));
        assert!(code_theme(AUTO_CODE_THEME).is_none());
    }

    #[test]
    fn the_defaults_are_vitesse_light_and_ciapre_dark() {
        let default = |light| default_code_theme(light).map(|theme| (theme.id, theme.light));
        assert_eq!(default(true), Some(("vitesse-light", true)));
        assert_eq!(default(false), Some(("ciapre-dark", false)));
    }

    #[test]
    fn noir_and_mono_share_the_canvas_of_their_ui_theme() {
        for id in ["noir", "mono"] {
            let ui_theme = crate::theme::registry::theme_definition(id).expect("built-in UI theme");
            let colors = code_theme(id).expect("built-in code theme").colors;
            assert_eq!(colors.background, ui_theme.palette.background, "{id}");
            assert_eq!(colors.foreground, ui_theme.palette.foreground, "{id}");
        }
    }

    #[test]
    fn stated_lightness_matches_the_background() {
        for theme in code_themes() {
            assert_eq!(relative_luminance(theme.colors.background) > 0.5, theme.light, "{}", theme.id);
        }
    }

    #[test]
    fn every_color_is_readable_on_its_background() {
        for theme in code_themes() {
            let c = theme.colors;
            for (role, color) in [
                ("foreground", c.foreground),
                ("comment", c.comment),
                ("keyword", c.keyword),
                ("string", c.string),
                ("number", c.number),
                ("constant", c.constant),
                ("function", c.function),
                ("type_name", c.type_name),
                ("variable", c.variable),
                ("property", c.property),
                ("operator", c.operator),
                ("punctuation", c.punctuation),
                ("tag", c.tag),
                ("attribute", c.attribute),
            ] {
                let ratio = contrast_ratio(color, c.background);
                assert!(ratio >= 4.5, "{} {role}: {ratio:.2}", theme.id);
            }
        }
    }

    #[test]
    fn readable_colors_stay_as_published() {
        let github = code_theme(" GitHub-Dark ").expect("lookup ignores case and space");
        assert_eq!(github.colors.background, RgbColor(0x24, 0x29, 0x2E));
        assert_eq!(github.colors.keyword, RgbColor(0xF9, 0x75, 0x83));
        assert_ne!(github.colors.comment, RgbColor(0x6A, 0x73, 0x7D), "3.0:1 as published");
    }
}
