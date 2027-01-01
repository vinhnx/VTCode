//! The pane's tab strip: chips, their menu, and the strip's keyboard.

use super::super::side_pane_state::CloseTabs;
use super::*;
use crate::desktop::notifications;
use gpui_kit::ClickEvent;
use gpui_kit::ClipboardItem;
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu};

/// What a tab's menu can do, decided when the strip renders.
#[derive(Clone)]
struct TabMenu {
    tab: SidePaneTab,
    has_others: bool,
    has_right: bool,
    can_move_left: bool,
    can_move_right: bool,
    /// A file in the reusable preview tab.
    preview: bool,
}

impl TabMenu {
    fn build(&self, menu: PopupMenu, view: &WeakEntity<DesktopView>) -> PopupMenu {
        let close = |label: &'static str, which: CloseTabs| {
            let (view, tab) = (view.clone(), self.tab.clone());
            PopupMenuItem::new(label).on_click(move |_, window, cx| {
                let _updated = view.update(cx, |view, cx| view.request_close_side_pane_tabs(&tab, which, window, cx));
            })
        };
        let reorder = |label: &'static str, right: bool| {
            let (view, tab) = (view.clone(), self.tab.clone());
            PopupMenuItem::new(label).on_click(move |_, _, cx| {
                let _updated = view.update(cx, |view, cx| view.reorder_side_pane_tab(&tab, right, cx));
            })
        };
        // English literals: new strings stay untranslated until every locale
        // has them, as in the thread tab menu.
        menu.item(close("Close tab", CloseTabs::This))
            .item(close("Close other tabs", CloseTabs::Others).disabled(!self.has_others))
            .item(close("Close tabs to the right", CloseTabs::ToTheRight).disabled(!self.has_right))
            .item(close("Close all tabs", CloseTabs::All))
            .separator()
            .item(reorder("Move left", false).disabled(!self.can_move_left))
            .item(reorder("Move right", true).disabled(!self.can_move_right))
            .when_some(self.file_path(), |menu, path| {
                let (keep_view, keep_path) = (view.clone(), path.clone());
                menu.separator()
                    .when(self.preview, |menu| {
                        menu.item(PopupMenuItem::new("Keep open").on_click(move |_, _, cx| {
                            let _updated = keep_view.update(cx, |view, cx| view.keep_file_open(&keep_path, cx));
                        }))
                    })
                    .item(PopupMenuItem::new("Copy relative path").on_click(move |_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(path.to_string()));
                        notifications::copied_to_clipboard(window, cx);
                    }))
            })
    }

    fn file_path(&self) -> Option<Rc<str>> {
        match &self.tab {
            SidePaneTab::File(path) => Some(path.clone()),
            _ => None,
        }
    }
}

impl DesktopView {
    /// Close the tabs one menu entry covers. An entry that ends a program
    /// without naming the terminal asks first.
    fn request_close_side_pane_tabs(
        &mut self,
        tab: &SidePaneTab,
        which: CloseTabs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.closing_interrupts_terminal(tab, which) {
            self.close_side_pane_tabs(tab, which, window, cx);
            return;
        }
        let tab = tab.clone();
        prompt_confirm::spawn_destructive_confirm(
            "Close the terminal too?".to_owned(),
            "A program is still running in it. Closing the tab ends that program.".to_owned(),
            "Close tabs".to_owned(),
            "Cancel".to_owned(),
            window,
            cx,
            move |view, window, cx| view.close_side_pane_tabs(&tab, which, window, cx),
        );
    }

    /// Whether a bulk close would end a program running in the terminal.
    pub(in crate::desktop::view) fn closing_interrupts_terminal(&self, tab: &SidePaneTab, which: CloseTabs) -> bool {
        which != CloseTabs::This
            && self.terminal_pane.tab.as_ref().is_some_and(|terminal| terminal.is_busy())
            && self.side_pane.tabs_to_close(tab, which).contains(&SidePaneTab::Terminal)
    }

    /// Close tabs, then settle focus once.
    pub(in crate::desktop::view) fn close_side_pane_tabs(
        &mut self,
        tab: &SidePaneTab,
        which: CloseTabs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let closing = self.side_pane.tabs_to_close(tab, which);
        if closing.is_empty() {
            return;
        }
        for closed in &closing {
            self.release_side_pane_tab(closed);
        }
        self.follow_active_file(cx);
        // The launcher left by the last tab hides where it has no room to dock.
        if self.side_pane_placement(window) == SidePanePlacement::Hidden {
            self.focus_composer(window, cx);
        } else {
            self.focus_side_pane(window, cx);
        }
        self.save_preferences();
        cx.notify();
    }

    fn reorder_side_pane_tab(&mut self, tab: &SidePaneTab, right: bool, cx: &mut Context<Self>) {
        if self.side_pane.reorder(tab, right) {
            self.save_preferences();
            cx.notify();
        }
    }

    fn is_preview_tab(&self, tab: &SidePaneTab) -> bool {
        matches!(tab, SidePaneTab::File(path) if self.files_pane.preview.as_ref() == Some(path))
    }

    fn side_pane_tab_menu(&self, tab: &SidePaneTab) -> TabMenu {
        TabMenu {
            tab: tab.clone(),
            has_others: self.side_pane.tabs.len() > 1,
            has_right: self.side_pane.tabs.last() != Some(tab),
            can_move_left: self.side_pane.can_reorder(tab, false),
            can_move_right: self.side_pane.can_reorder(tab, true),
            preview: self.is_preview_tab(tab),
        }
    }

    /// One tab stop, like the thread strip: arrows move a highlight and Enter
    /// opens it, so passing over a tab never starts its work.
    pub(super) fn render_side_pane_strip(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        // The marker answers "what would Enter open", so it needs the keyboard here.
        let keyboard_here = self.side_pane.strip_focus.is_focused(window);
        // Tabbing from the strip to the highlighted tab's close button keeps that
        // button on screen; buttons that are hidden are not tab stops.
        let keyboard_inside = self.side_pane.strip_focus.contains_focused(window, cx);
        let mut bar = div()
            .id("side-pane-tabs-bar")
            .role(gpui_kit::Role::TabList)
            .w_full()
            .flex()
            .items_center()
            .gap_1()
            .pl_2()
            .overflow_x_scroll()
            .track_scroll(&self.side_pane.strip_scroll);
        for tab in &self.side_pane.tabs {
            let title = tab.label();
            // Files in different folders can share a name.
            let label = match tab {
                SidePaneTab::File(path) => path.to_string(),
                _ => title.clone(),
            };
            let preview = self.is_preview_tab(tab);
            let active = self.side_pane.active.as_ref() == Some(tab);
            let highlighted = self.side_pane.highlighted.as_ref() == Some(tab);
            let menu = self.side_pane_tab_menu(tab);
            let menu_view = cx.entity().downgrade();
            let (close, open) = (tab.clone(), tab.clone());
            let group = format!("side-pane-tab-group-{}", tab.id());
            let close_shown = active || (highlighted && keyboard_inside);
            bar = bar.child(
                div()
                    .id(format!("side-pane-tab-{}", tab.id()))
                    .test_support()
                    .group(group.clone())
                    .role(gpui_kit::Role::Tab)
                    .aria_label(label.clone())
                    .aria_selected(active)
                    .when(highlighted, |tab| tab.aria_active_descendant())
                    .flex_shrink_0()
                    .h(gpui_kit::rems(1.75))
                    // With the border, this keeps three chips inside the default width.
                    .px_0p5()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .rounded(cx.theme().radius)
                    // Always present, so becoming active never shifts the label.
                    .border_1()
                    .border_color(gpui_kit::transparent_black())
                    .text_sm()
                    .cursor_pointer()
                    .map(|chip| {
                        if active {
                            chip.bg(colors.tab_active)
                                .border_color(colors.border)
                                .text_color(colors.tab_active_foreground)
                        } else {
                            chip.text_color(colors.tab_foreground).hover(|chip| chip.bg(colors.secondary))
                        }
                    })
                    // Constant width, so moving the highlight never reflows the strip.
                    .child(
                        div()
                            .w(px(2.))
                            .h(gpui_kit::rems(1.))
                            .rounded_full()
                            .when(highlighted && keyboard_here, |rail| rail.bg(colors.tab_active_foreground)),
                    )
                    .child(Icon::new(tab.icon()).small())
                    .child(div().when(preview, |title| title.italic()).child(title))
                    // Hidden by opacity: the button keeps its width and its place
                    // in the accessibility tree.
                    .child(
                        div()
                            .when(!close_shown, |close| close.opacity(0.).group_hover(group, |close| close.opacity(1.)))
                            .child(
                                desktop_ghost_button(format!("side-pane-close-{}", tab.id()))
                                    .icon(IconName::X)
                                    .xsmall()
                                    .tab_stop(close_shown)
                                    .accessibility_label(
                                        rust_i18n::t!("app.side_pane.close_tab", tab = label).to_string(),
                                    )
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        // Nested in the tab: a bubbling click would reopen it.
                                        cx.stop_propagation();
                                        view.close_side_pane_tab(&close, window, cx);
                                    })),
                            ),
                    )
                    .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                        if event.click_count() > 1
                            && let SidePaneTab::File(path) = &open
                        {
                            view.keep_file_open(path, cx);
                        }
                        view.open_side_pane_tab(open.clone(), window, cx);
                    }))
                    .context_menu(move |popup, _, _| menu.build(popup, &menu_view)),
            );
        }
        // Focus rests on the strip, outside every chip, so the strip answers the
        // keyboard's menu key for the highlighted tab.
        let strip_menu = self.side_pane.highlighted.as_ref().map(|tab| self.side_pane_tab_menu(tab));
        let strip_menu_view = cx.entity().downgrade();
        div()
            .id("side-pane-tabs")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(rust_i18n::t!("app.side_pane.tabs_label").to_string())
            .aria_description(rust_i18n::t!("app.side_pane.tabs_hint").to_string())
            .track_focus(&self.side_pane.strip_focus)
            // Shares the thread strip's bindings, including the vim layer.
            .key_context(key_context::THREAD_TABS)
            .on_action(cx.listener(|view, _: &PreviousThreadTab, _, cx| {
                view.side_pane.move_highlight(false);
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &NextThreadTab, _, cx| {
                view.side_pane.move_highlight(true);
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &FirstThreadTab, _, cx| {
                view.side_pane.move_highlight_edge(true);
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &LastThreadTab, _, cx| {
                view.side_pane.move_highlight_edge(false);
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &OpenSelectedThreadTab, window, cx| {
                if let Some(tab) = view.side_pane.highlighted.clone() {
                    view.open_side_pane_tab(tab, window, cx);
                }
            }))
            .w_full()
            .child(bar)
            .context_menu(move |popup, _, _| match &strip_menu {
                Some(menu) => menu.build(popup, &strip_menu_view),
                None => popup,
            })
            .into_any_element()
    }
}
