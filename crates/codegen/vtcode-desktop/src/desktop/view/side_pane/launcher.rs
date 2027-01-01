//! The pane's empty state: every destination, with what is known about it now.

use super::super::palette::suggested_shortcut;
use super::*;
use gpui_kit::rems;

impl DesktopView {
    pub(super) fn render_side_pane_launcher(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        div()
            .id("side-pane-launcher")
            .test_support()
            .track_focus(&self.side_pane.content_focus)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p_4()
            .child(
                div().w_full().max_w(rems(20.)).flex().flex_col().gap_1().children(
                    SidePaneTab::ALL
                        .into_iter()
                        .map(|tab| self.render_launcher_row(tab, &colors, cx)),
                ),
            )
            .into_any_element()
    }

    fn render_launcher_row(
        &self,
        tab: SidePaneTab,
        colors: &gpui_kit::component::theme::ThemeColor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = tab.label();
        let meta = self.side_pane_tab_meta(&tab, cx);
        let shortcut = self.side_pane_tab_shortcut(&tab);
        // One accessible sentence; the parts below are its visual layout.
        let name = std::iter::once(label.as_str())
            .chain(meta.as_deref())
            .chain(shortcut.as_deref())
            .collect::<Vec<_>>()
            .join(", ");
        desktop_ghost_button(format!("side-pane-launch-{}", tab.id()))
            .w_full()
            .accessibility_label(name)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(Icon::new(tab.icon()).small().text_color(themes::muted_text(colors)))
                    .child(div().flex_1().min_w_0().truncate().text_left().child(label))
                    .children([meta, shortcut].into_iter().flatten().map(|detail| {
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(themes::muted_text(colors))
                            .child(detail)
                    })),
            )
            .on_click(cx.listener(move |view, _, window, cx| view.open_side_pane_tab(tab.clone(), window, cx)))
            .into_any_element()
    }

    /// Live detail for one destination. `None` when it is not known, because
    /// a zero would claim something was checked.
    fn side_pane_tab_meta(&self, tab: &SidePaneTab, cx: &App) -> Option<String> {
        match tab {
            SidePaneTab::Overview => self.context_percent().map(|percent| format!("{percent}%")),
            SidePaneTab::Goal => self.goal_bar.goal_snapshot.as_ref().map(|snapshot| {
                format!(
                    "{} · {}",
                    super::super::goal::goal_state_label(snapshot.state),
                    super::super::goal::goal_live_elapsed_label(snapshot, self.goal_bar.goal_snapshot_at)
                )
            }),
            SidePaneTab::Tasks => self
                .tracker_snapshot
                .as_ref()
                .filter(|snapshot| !snapshot.items.is_empty())
                .map(|snapshot| format!("{}/{}", snapshot.completed, snapshot.total)),
            SidePaneTab::Activity => {
                let running = self.activity_tasks().running.len();
                (running > 0).then(|| rust_i18n::t!("app.side_pane.running_count", count = running).to_string())
            }
            SidePaneTab::Changes => self
                .current_review_totals(cx)
                .map(|totals| format!("+{} −{}", totals.additions, totals.deletions)),
            SidePaneTab::Plan
            | SidePaneTab::Files
            | SidePaneTab::File(_)
            | SidePaneTab::Terminal
            | SidePaneTab::Browser => None,
        }
    }

    /// Every destination in the command palette, plus the pane toggle.
    pub(in crate::desktop::view) fn side_pane_palette_group(&self) -> (String, Vec<PaletteCommand>) {
        let rows = std::iter::once(suggested_shortcut(shortcuts::CommandId::SidePane, &self.preferences.shortcuts))
            .chain(
                SidePaneTab::ALL
                    .into_iter()
                    .map(|tab| command(tab.label(), PaletteAction::OpenSidePane(tab))),
            )
            .collect();
        (rust_i18n::t!("app.side_pane.pane_label").to_string(), rows)
    }

    fn side_pane_tab_shortcut(&self, tab: &SidePaneTab) -> Option<String> {
        let chord = shortcuts::staged_value(&self.preferences.shortcuts, shortcuts::lookup(tab.command()?));
        (!chord.is_empty()).then(|| shortcuts::shortcut_accessibility_value(chord))
    }
}
