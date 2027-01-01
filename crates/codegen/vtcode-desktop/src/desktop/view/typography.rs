//! Installed-font selection reuses the retained Kit command palette.

#[cfg(test)]
use std::cell::{Cell, RefCell};

use super::{DesktopView, PaletteAction, PaletteKind, command, desktop_ghost_button, settings_row};
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Window};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FontTarget {
    Ui,
    Code,
}

// Test-only font catalog hooks. Every scan makes the platform enumerate each
// installed font descriptor, so tests count scans to prove a render path
// reuses the family `apply_typography` resolved. Headless tests enumerate no
// system fonts, so a test supplies the catalog a saved family resolves against.
#[cfg(test)]
std::thread_local! {
    static FONT_SCANS: Cell<usize> = const { Cell::new(0) };
    static TEST_INSTALLED_FONTS: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

#[cfg(test)]
pub(in crate::desktop::view) fn font_scans() -> usize {
    FONT_SCANS.get()
}

#[cfg(test)]
pub(in crate::desktop::view) fn set_test_installed_fonts(fonts: Option<Vec<String>>) {
    TEST_INSTALLED_FONTS.with(|catalog| *catalog.borrow_mut() = fonts);
}

/// One scan of the installed families. Too costly for a render path: resolve
/// through `apply_typography` and read the stored family instead.
pub(super) fn installed_fonts(cx: &App) -> Vec<String> {
    #[cfg(test)]
    {
        FONT_SCANS.set(FONT_SCANS.get() + 1);
        if let Some(fonts) = TEST_INSTALLED_FONTS.with(|catalog| catalog.borrow().clone()) {
            return fonts;
        }
    }
    normalize_font_names(cx.text_system().all_font_names())
}

fn normalize_font_names(fonts: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut fonts = fonts
        .into_iter()
        .filter(|name| {
            !name.trim().is_empty()
                && name.len() <= 128
                && !name.starts_with('.')
                && !name.chars().any(char::is_control)
        })
        .collect::<Vec<_>>();
    fonts.sort_unstable();
    fonts.dedup();
    fonts
}

pub(super) fn resolve_font(saved: Option<&str>, fallback: &str, installed: &[String]) -> String {
    saved
        .filter(|name| installed.iter().any(|font| font == name))
        .unwrap_or(fallback)
        .to_owned()
}

/// Display family for the UI font row: the saved preference resolved
/// against installed fonts, falling back to the system sentinel Kit's
/// 1.0 deferred font probe would otherwise rewrite on the theme (which
/// hides the row's localized default label).
pub(super) fn display_ui_font_family(saved: Option<&str>, cx: &App) -> gpui_kit::SharedString {
    resolve_font(saved, ".SystemUIFont", &installed_fonts(cx)).into()
}

pub(super) fn default_code_font(cx: &App) -> gpui_kit::SharedString {
    installed_fonts(cx)
        .into_iter()
        .find(|name| name == "SF Mono")
        .map_or_else(|| cx.theme().mono_font_family.clone(), Into::into)
}

impl DesktopView {
    pub(super) fn open_font_palette(&mut self, target: FontTarget, window: &mut Window, cx: &mut Context<Self>) {
        self.close_settings(window, cx);
        let default_label = match target {
            FontTarget::Ui if cfg!(target_os = "macos") => {
                rust_i18n::t!("app.appearance.system_default_font", font = "SF Pro").to_string()
            }
            FontTarget::Ui => rust_i18n::t!("app.appearance.system_default").to_string(),
            FontTarget::Code => {
                rust_i18n::t!("app.appearance.system_default_font", font = self.default_code_font.as_str()).to_string()
            }
        };
        let installed = installed_fonts(cx);
        let mut entries = vec![command(
            default_label,
            PaletteAction::SelectFont { target, family: None },
        )];
        entries.extend(
            installed.iter().map(|family| {
                command(family.clone(), PaletteAction::SelectFont { target, family: Some(family.clone()) })
            }),
        );
        self.show_palette(
            PaletteKind::Fonts(target),
            vec![(rust_i18n::t!("app.appearance.installed_fonts").to_string(), entries)],
            window,
            cx,
        );
    }

    pub(super) fn select_font(&mut self, target: FontTarget, family: Option<String>, cx: &mut Context<Self>) {
        let installed = installed_fonts(cx);
        if family.as_ref().is_some_and(|family| !installed.contains(family)) {
            return;
        }
        match target {
            FontTarget::Ui => self.preferences.set_ui_font_family(self.theme_mode, family),
            FontTarget::Code => self.preferences.set_code_font_family(self.theme_mode, family),
        }
        self.apply_typography(cx);
        self.save_preferences();
    }

    /// App-context content builder, hostable inside a Kit `SettingItem`
    /// closure. The family comes from a captured snapshot: reading the entity
    /// here would panic while Kit renders inside `view.update`.
    pub(super) fn render_font_family_content(
        target: FontTarget,
        family: gpui_kit::SharedString,
        view: Entity<Self>,
        cx: &mut App,
    ) -> AnyElement {
        let (id, label) = match target {
            FontTarget::Ui => ("choose-ui-font", rust_i18n::t!("app.appearance.ui_font").to_string()),
            FontTarget::Code => ("choose-code-font", rust_i18n::t!("app.appearance.code_font").to_string()),
        };
        let display: gpui_kit::SharedString = if family.as_str() == ".SystemUIFont" {
            if cfg!(target_os = "macos") {
                rust_i18n::t!("app.appearance.system_pro").to_string().into()
            } else {
                rust_i18n::t!("app.appearance.system_short").to_string().into()
            }
        } else {
            family.clone()
        };
        settings_row(
            label.clone(),
            "",
            desktop_ghost_button(id)
                .label(display.clone())
                .accessibility_label(
                    rust_i18n::t!("app.appearance.choose_current", label = label.as_str(), value = display.as_str())
                        .to_string(),
                )
                .on_click({
                    let view = view.clone();
                    move |_, window: &mut Window, cx: &mut App| {
                        view.update(cx, |view, cx| view.open_font_palette(target, window, cx));
                    }
                }),
            &cx.theme().colors,
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{normalize_font_names, resolve_font};

    #[test]
    fn font_catalog_snapshots_are_normalized_without_hiding_later_fonts() {
        let first = normalize_font_names(vec!["Menlo".into(), "Menlo".into(), ".SystemUIFont".into()]);
        let refreshed = normalize_font_names(vec!["Menlo".into(), "Newly Registered Font".into()]);

        assert_eq!(first, vec!["Menlo"]);
        assert_eq!(refreshed, vec!["Menlo", "Newly Registered Font"]);
    }

    #[test]
    fn missing_or_invalid_fonts_fall_back_without_overriding_independent_choices() {
        let installed = vec!["Menlo".into(), "Helvetica Neue".into()];
        assert_eq!(resolve_font(Some("Helvetica Neue"), ".SystemUIFont", &installed), "Helvetica Neue");
        assert_eq!(resolve_font(Some("Menlo"), "Monaco", &installed), "Menlo");
        for invalid in [None, Some("Removed font"), Some(""), Some("Menlo\n")] {
            assert_eq!(resolve_font(invalid, ".SystemUIFont", &installed), ".SystemUIFont");
        }
    }

    #[test]
    fn terminal_override_falls_back_to_the_code_family_not_the_ui_default() {
        let installed = vec!["Menlo".into(), "Helvetica Neue".into()];
        let code_family = "SF Mono";
        assert_eq!(resolve_font(Some("Menlo"), code_family, &installed), "Menlo");
        // A stale terminal family must follow Code, never jump to the UI font.
        assert_eq!(resolve_font(Some("Removed font"), code_family, &installed), code_family);
        assert_eq!(resolve_font(None, code_family, &installed), code_family);
    }
}
