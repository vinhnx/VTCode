//! Theme picker sections for the appearance settings: swatch buttons and
//! per-mode groups with their own virtualized scrollers.
//!
//! Each mode row hosts its virtual list in a small child view ([`ThemeGrid`])
//! rather than in `DesktopView`, with a weak back-reference to avoid an entity
//! cycle. The virtual list mounts only the visible swatch window per frame;
//! GPUI's scroller notifies `window.current_view()` on wheel ticks, which is
//! now the grid, though `mark_view_dirty` still dirties ancestor views. The
//! per-swatch `hairline` cost is separately cached in `themes/hairline.rs`.

use super::*;
use gpui_kit::{Rems, rems};

/// Swatch button box in rems, so a larger interface font grows the cell with
/// its label instead of clipping it. Cells add the inter-item gap so
/// consecutive swatches land as a flex `gap_2` row would lay them.
const SWATCH_CELL_WIDTH: f32 = 6.5;
const SWATCH_CELL_GAP: f32 = 0.5;
const SWATCH_CELL_HEIGHT: f32 = 7.0;
/// The caption lane that names a swatch's light or dark profile. Without
/// separate profiles there is nothing to name, so rows give the lane back.
const SWATCH_CAPTION_HEIGHT: f32 = 1.5;

/// Swatch height with or without the profile caption lane.
fn swatch_height(separate_profiles: bool) -> Rems {
    rems(if separate_profiles {
        SWATCH_CELL_HEIGHT
    } else {
        SWATCH_CELL_HEIGHT - SWATCH_CAPTION_HEIGHT
    })
}
/// Room under a row for its horizontal scrollbar.
const SCROLLBAR_LANE: f32 = 16.0;
/// One swatch plus its trailing gap, in rems: the row's uniform step. Chevron paging
/// and scroll-into-view math share it so the pixels cannot drift.
pub(super) const THEME_SWATCH_STRIDE: f32 = SWATCH_CELL_WIDTH + SWATCH_CELL_GAP;

/// Size table for one mode's row: uniform cells, so only the visible
/// window builds per frame. The count comes from the same grid entries the
/// item closure indexes, so a saved custom theme extends the scroll range.
fn swatch_sizes(count: usize, rem_size: Pixels) -> Rc<Vec<Size<Pixels>>> {
    Rc::new(
        (0..count)
            .map(|ix| {
                let width = if ix + 1 == count {
                    SWATCH_CELL_WIDTH
                } else {
                    THEME_SWATCH_STRIDE
                };
                size(rem_size * width, rem_size * SWATCH_CELL_HEIGHT)
            })
            .collect(),
    )
}

/// Refresh the size table only when the row count or font scale changes. A saved
/// theme rename rebuilds entries and duplicates but must not reallocate the
/// geometry the virtual list holds.
fn refresh_swatch_sizes(sizes: &mut Rc<Vec<Size<Pixels>>>, count: usize, rem_size: Pixels) {
    let height = rem_size * SWATCH_CELL_HEIGHT;
    if sizes.len() != count || sizes.first().is_some_and(|cell| cell.height != height) {
        *sizes = swatch_sizes(count, rem_size);
    }
}

/// The slice of live view state a swatch needs to decide its active/profile
/// badges. Copied out of `DesktopView` before each item is built so the
/// virtual list's item closure never holds a read guard across a mutable
/// `App` borrow.
#[derive(Clone)]
pub(super) struct ThemeSelection {
    theme_id: String,
    separate_profiles: bool,
    light_theme: Option<String>,
    dark_theme: Option<String>,
}

impl ThemeSelection {
    fn capture(view: &DesktopView) -> Self {
        Self {
            theme_id: view.theme_id.clone(),
            separate_profiles: view.preferences.separate_theme_profiles,
            light_theme: view.preferences.light_theme.clone(),
            dark_theme: view.preferences.dark_theme.clone(),
        }
    }
}

/// One virtualized theme row, hosted in its own view so wheel-driven repaints
/// stay off the rest of the desktop. The retained scroll handle is shared
/// with `DesktopView` (chevrons, tests, and the other profile's row use it).
/// The `WeakEntity` back-reference avoids an entity cycle: the view owns this
/// grid, so the grid must not own the view back.
pub(super) struct ThemeGrid {
    mode: ThemeMode,
    scroll: VirtualListScrollHandle,
    view: WeakEntity<DesktopView>,
    /// Derived swatch data is owned by the grid and shared with the item
    /// closure behind `Rc`, so a frame only clones refcounts — never the size
    /// table, the entry list, or the built-in label histogram.
    sizes: Rc<Vec<Size<Pixels>>>,
    entries: Rc<Vec<themes::ThemeGridEntry>>,
    duplicates: Rc<HashSet<String>>,
}

impl ThemeGrid {
    pub(super) fn new(
        mode: ThemeMode,
        scroll: VirtualListScrollHandle,
        view: &Entity<DesktopView>,
        customs: &[themes::CustomTheme],
    ) -> Self {
        let mut grid = Self {
            mode,
            scroll,
            view: view.downgrade(),
            sizes: Rc::new(Vec::new()),
            entries: Rc::new(Vec::new()),
            duplicates: Rc::new(HashSet::new()),
        };
        grid.set_customs(customs);
        grid
    }

    /// Rebuild the swatch projections after a saved-theme mutation. Called
    /// from the save/delete callbacks, never from `render`, so virtualization
    /// does no O(n) work per frame. The size table follows in `render`, which
    /// knows the font scale and keeps the table while nothing changed.
    pub(super) fn set_customs(&mut self, customs: &[themes::CustomTheme]) {
        self.entries = Rc::new(themes::grid_entries_for(self.mode, customs));
        self.duplicates = Rc::new(themes::grid_duplicate_labels(customs));
    }
}

impl Render for ThemeGrid {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        refresh_swatch_sizes(&mut self.sizes, self.entries.len(), window.rem_size());
        let mode = self.mode;
        let light = mode == ThemeMode::Light;
        let label = if light {
            rust_i18n::t!("app.settings.appearance.light").to_string()
        } else {
            rust_i18n::t!("app.settings.appearance.dark").to_string()
        };
        // Saved customs arrive through `set_customs` from the save/delete
        // callbacks (and at construction from launch preferences), so render
        // only clones refcounts instead of rebuilding the size table and the
        // built-in label histogram every frame.
        let sizes = Rc::clone(&self.sizes);
        let list_id = if light { "theme-list-light" } else { "theme-list-dark" };
        let scroller_id = if light {
            "theme-scroller-light"
        } else {
            "theme-scroller-dark"
        };
        let scroll = self.scroll.clone();
        let separate = self
            .view
            .upgrade()
            .is_some_and(|desktop| desktop.read(cx).preferences.separate_theme_profiles);

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(themes::muted_text(&cx.theme().colors))
                    .child(label.clone()),
            )
            .child(
                div()
                    .id(list_id)
                    .test_support()
                    .role(gpui_kit::Role::Group)
                    .aria_label(label)
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .h(swatch_height(separate).to_pixels(window.rem_size()) + px(SCROLLBAR_LANE))
                    .relative()
                    .child(
                        h_virtual_list(cx.entity(), scroller_id, sizes, move |grid, range, _, cx| {
                            let Some(desktop) = grid.view.upgrade() else {
                                return Vec::new();
                            };
                            let selection = ThemeSelection::capture(desktop.read(cx));
                            range
                                .filter_map(|ix| {
                                    let entry = grid.entries.get(ix)?.clone();
                                    let duplicate = grid.duplicates.contains(entry.label().as_ref());
                                    Some(DesktopView::render_theme_swatch_content(
                                        entry, duplicate, &selection, &desktop, cx,
                                    ))
                                })
                                .collect::<Vec<_>>()
                        })
                        .track_scroll(&scroll),
                    )
                    .child(ScrollableMask::vertical_wheel(&scroll))
                    .child(Scrollbar::horizontal(&scroll)),
            )
    }
}

impl DesktopView {
    /// One theme entry in the settings picker: a color preview chip that
    /// applies live on click. Reads the live view (not captured props) so
    /// the virtualized row's item closure stays a pure function of the
    /// visible index.
    pub(super) fn render_theme_swatch_content(
        entry: themes::ThemeGridEntry,
        duplicate: bool,
        selection: &ThemeSelection,
        view: &Entity<Self>,
        cx: &mut App,
    ) -> AnyElement {
        let (background, foreground) = entry.preview();
        let entry_id = entry.id();
        let label = if duplicate {
            format!("{entry_id} · {}", entry.label())
        } else {
            entry.label().into_owned()
        };
        let active = selection.theme_id == entry_id;
        let separate = selection.separate_profiles;
        let light_profile = separate && selection.light_theme.as_deref() == Some(entry_id.as_str());
        let dark_profile = separate && selection.dark_theme.as_deref() == Some(entry_id.as_str());
        let badge = if active {
            "active"
        } else if light_profile && dark_profile {
            "light and dark profiles"
        } else if light_profile {
            "light profile"
        } else if dark_profile {
            "dark profile"
        } else {
            ""
        };
        // Only the active theme gets the filled highlight; profile themes keep a
        // semibold label so a light/dark pair never reads as doubly selected.
        // Profile assignments also get a visible caption: semibold alone is too
        // quiet to explain which swatch a light/dark profile points at.
        let badged = !badge.is_empty();
        let mut caption = Vec::new();
        if light_profile {
            caption.push(rust_i18n::t!("app.settings.appearance.light").to_string());
        }
        if dark_profile {
            caption.push(rust_i18n::t!("app.settings.appearance.dark").to_string());
        }
        let profile_caption = (!caption.is_empty()).then(|| caption.join(" · "));
        let id = format!("theme-{entry_id}");
        let swatch = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .h(rems(2.5))
                    .rounded_md()
                    .bg(background)
                    .border_1()
                    .border_color(themes::hairline(background, cx.theme().colors.foreground))
                    .p_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    // Concentric mock bars: p_1 inside rounded_md → xs tier.
                    .when_some(entry.accent(), |chip, accent| chip.child(div().h(px(6.)).rounded_xs().bg(accent)))
                    .child(div().h(px(4.)).w_3_4().rounded_xs().bg(foreground))
                    .child(div().h(px(4.)).w_1_2().rounded_xs().bg(foreground.opacity(0.6))),
            )
            .child(
                div()
                    .text_xs()
                    .truncate()
                    .when(badged, |label| label.font_semibold())
                    .child(label.clone()),
            )
            .when(separate, |swatch| {
                swatch.child(
                    div()
                        .id(format!("theme-{entry_id}-profile"))
                        .test_support()
                        .h(rems(1.25))
                        .text_xs()
                        .truncate()
                        .text_color(cx.theme().colors.muted_foreground)
                        .when_some(profile_caption, |lane, caption| {
                            lane.role(gpui_kit::Role::Label).aria_label(caption.clone()).child(caption)
                        }),
                )
            });
        desktop_ghost_button(id)
            .accessibility_label(if badged { format!("{label} ({badge})") } else { label })
            .toggled(active)
            .w(rems(SWATCH_CELL_WIDTH))
            .flex_shrink_0()
            .h(swatch_height(separate))
            .p_2()
            .when(active, |button| button.bg(cx.theme().colors.popover))
            .rounded_lg()
            .on_click({
                let view = view.clone();
                let theme_id = entry_id.clone();
                move |_, window: &mut Window, cx: &mut App| {
                    view.update(cx, |view, cx| {
                        view.apply_theme(theme_id.clone(), window, cx);
                    });
                }
            })
            .child(swatch)
            .into_any_element()
    }

    /// Host one mode's grid child view. The header and virtual scroller live
    /// in [`ThemeGrid`]; the handle stays on `DesktopView` so chevron paging
    /// and tests keep one scroll position per mode.
    pub(super) fn render_theme_group_content(grid: &Entity<ThemeGrid>) -> AnyElement {
        grid.clone().into_any_element()
    }

    /// Saved-theme mutations change both grids' rows. Each grid is its own
    /// view, so the parent's notify does not repaint them. Rebuild each grid's
    /// derived swatch tables here (the only mutation path), then notify.
    pub(super) fn notify_theme_grids(&self, cx: &mut App) {
        let customs = &self.preferences.custom_themes;
        self.theme_picker.theme_grid_light.update(cx, |grid, cx| {
            grid.set_customs(customs);
            cx.notify();
        });
        self.theme_picker.theme_grid_dark.update(cx, |grid, cx| {
            grid.set_customs(customs);
            cx.notify();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swatch_sizes_reuse_the_table_until_the_count_or_scale_changes() {
        let rem = px(16.);
        let mut sizes = Rc::new(Vec::new());
        refresh_swatch_sizes(&mut sizes, 7, rem);
        let first = Rc::clone(&sizes);
        refresh_swatch_sizes(&mut sizes, 7, rem);
        assert!(Rc::ptr_eq(&first, &sizes));
        assert_eq!(first.len(), 7);
        assert_eq!(first[0], size(px(112.), px(112.)));
        assert_eq!(first[6].width, px(104.), "only the last cell drops the trailing gap");

        refresh_swatch_sizes(&mut sizes, 8, rem);
        assert!(!Rc::ptr_eq(&first, &sizes));
        assert_eq!(sizes.len(), 8);
        assert_eq!(sizes[7].width, px(104.));

        refresh_swatch_sizes(&mut sizes, 8, px(24.));
        assert_eq!(sizes[0], size(px(168.), px(168.)), "cells grow with the font scale");
    }
}
