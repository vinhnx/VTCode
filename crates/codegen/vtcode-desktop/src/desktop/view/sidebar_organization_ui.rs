//! Sidebar organization controls: the Organize menu, filter chips, and
//! the one mutation path shared by menu items and chips.

use super::*;

/// One sidebar organization choice. Popup menus cannot run view callbacks, so
/// every menu item dispatches a typed action and the root handler funnels it
/// through [`DesktopView::apply_sidebar_change`].
#[derive(Clone, Copy)]
pub(super) enum SidebarChange {
    FilterAll,
    FilterPinned,
    FilterCurrentWorkspace,
    FilterActiveTags,
    GroupPinnedFirst,
    GroupByProject,
    GroupFlat,
    SortLastUpdated,
    SortManualOrder,
    ClearFilters,
}

impl DesktopView {
    /// One Kit dropdown with Filters, Groups, and Sort submenus. Checkmarks
    /// keep the current choice visible; Kit owns submenu keyboard navigation,
    /// Escape dismissal, and focus restoration.
    pub(super) fn render_organize_button(&self, _cx: &mut Context<Self>) -> AnyElement {
        let label = rust_i18n::t!("app.workspace.organize").to_string();
        let organization = &self.preferences.sidebar_organization;
        let pinned_only = organization.pinned_only;
        let current_only = organization.current_workspace_only;
        let tags_active = !self.preferences.workspace_tags.effective_active().is_empty();
        let has_workspace = self.workspace.is_some();
        let grouping = organization.grouping;
        let sort = organization.sort;
        let filters_label = rust_i18n::t!("app.workspace.filters").to_string();
        let groups_label = rust_i18n::t!("app.workspace.groups").to_string();
        let sort_label = rust_i18n::t!("app.workspace.sort_by").to_string();
        let all_label = rust_i18n::t!("app.workspace.all_threads").to_string();
        let pinned_label = rust_i18n::t!("app.workspace.pinned_only").to_string();
        let current_label = rust_i18n::t!("app.workspace.current_workspace_only").to_string();
        let tags_filter_label = rust_i18n::t!("app.workspace.active_tags").to_string();
        let pinned_first_label = rust_i18n::t!("app.workspace.pinned_first").to_string();
        let by_project_label = rust_i18n::t!("app.workspace.by_project").to_string();
        let one_list_label = rust_i18n::t!("app.workspace.one_list").to_string();
        let last_updated_label = rust_i18n::t!("app.workspace.last_updated").to_string();
        let manual_order_label = rust_i18n::t!("app.workspace.manual_order").to_string();
        let clear_label = rust_i18n::t!("app.workspace.clear_filters").to_string();
        let any_filter = pinned_only || current_only || tags_active;

        desktop_ghost_button("sidebar-organize")
            .icon(IconName::SlidersHorizontal)
            .small()
            .rounded_lg()
            .accessibility_label(label.clone())
            .tooltip(label)
            .dropdown_menu(move |menu, window, cx| {
                // Rebind inside the `Fn` so nested `move` closures own their
                // labels instead of consuming the outer captured values.
                let all_label = all_label.clone();
                let pinned_label = pinned_label.clone();
                let current_label = current_label.clone();
                let tags_filter_label = tags_filter_label.clone();
                let pinned_first_label = pinned_first_label.clone();
                let by_project_label = by_project_label.clone();
                let one_list_label = one_list_label.clone();
                let last_updated_label = last_updated_label.clone();
                let manual_order_label = manual_order_label.clone();
                menu.submenu(filters_label.clone(), window, cx, move |submenu, _, _| {
                    submenu
                        .menu_with_check(all_label.clone(), !any_filter, Box::new(SidebarFilterAll))
                        .menu_with_check(pinned_label.clone(), pinned_only, Box::new(SidebarFilterPinned))
                        .menu_with_check_and_disabled(
                            current_label.clone(),
                            current_only,
                            Box::new(SidebarFilterCurrentWorkspace),
                            !has_workspace && !current_only,
                        )
                        .menu_with_check_and_disabled(
                            tags_filter_label.clone(),
                            tags_active,
                            Box::new(SidebarFilterActiveTags),
                            !tags_active,
                        )
                })
                .submenu(groups_label.clone(), window, cx, move |submenu, _, _| {
                    submenu
                        .menu_with_check(
                            pinned_first_label.clone(),
                            grouping == ThreadGrouping::PinnedFirst,
                            Box::new(SidebarGroupPinnedFirst),
                        )
                        .menu_with_check(
                            by_project_label.clone(),
                            grouping == ThreadGrouping::ByProject,
                            Box::new(SidebarGroupByProject),
                        )
                        .menu_with_check(
                            one_list_label.clone(),
                            grouping == ThreadGrouping::Flat,
                            Box::new(SidebarGroupFlat),
                        )
                })
                .submenu(sort_label.clone(), window, cx, move |submenu, _, _| {
                    submenu
                        .menu_with_check(
                            last_updated_label.clone(),
                            sort == ThreadSort::LastUpdated,
                            Box::new(SidebarSortLastUpdated),
                        )
                        .menu_with_check(
                            manual_order_label.clone(),
                            sort == ThreadSort::ManualOrder,
                            Box::new(SidebarSortManualOrder),
                        )
                })
                .separator()
                .menu_with_disabled(clear_label.clone(), Box::new(SidebarClearFilters), !any_filter)
            })
            .into_any_element()
    }

    /// Active filters stay visible as removable chips: a filter that silently
    /// narrows the list must be obvious and reversible without a menu.
    pub(super) fn render_sidebar_filter_chips(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let organization = &self.preferences.sidebar_organization;
        if !organization.has_filters(!self.preferences.workspace_tags.effective_active().is_empty()) {
            return None;
        }
        let mut chips = div().flex().flex_wrap().gap_1();
        if organization.pinned_only {
            chips = chips.child(
                desktop_ghost_button("filter-chip-pinned")
                    .small()
                    .label(rust_i18n::t!("app.workspace.pinned_only").to_string())
                    .icon(IconName::Pin)
                    .on_click(cx.listener(|view: &mut Self, _, _, cx| {
                        view.apply_sidebar_change(SidebarChange::FilterPinned, cx)
                    })),
            );
        }
        if organization.current_workspace_only {
            chips = chips.child(
                desktop_ghost_button("filter-chip-workspace")
                    .small()
                    .label(rust_i18n::t!("app.workspace.current_workspace_only").to_string())
                    .icon(IconName::FolderGit2)
                    .on_click(cx.listener(|view: &mut Self, _, _, cx| {
                        view.apply_sidebar_change(SidebarChange::FilterCurrentWorkspace, cx)
                    })),
            );
        }
        if !self.preferences.workspace_tags.effective_active().is_empty() {
            chips = chips.child(
                desktop_ghost_button("filter-chip-tags")
                    .small()
                    .label(self.tag_active_label())
                    .icon(IconName::Tags)
                    .on_click(cx.listener(|view: &mut Self, _, _, cx| {
                        view.apply_sidebar_change(SidebarChange::FilterActiveTags, cx)
                    })),
            );
        }
        chips = chips.child(
            desktop_ghost_button("filter-chip-clear")
                .small()
                .label(rust_i18n::t!("app.workspace.clear_filters").to_string())
                .icon(IconName::X)
                .on_click(
                    cx.listener(|view: &mut Self, _, _, cx| view.apply_sidebar_change(SidebarChange::ClearFilters, cx)),
                ),
        );
        Some(chips.into_any_element())
    }

    /// Apply one organization choice from a menu or chip. Mutating state here
    /// keeps the projection, browser, and keyboard highlight in lockstep.
    pub(super) fn apply_sidebar_change(&mut self, change: SidebarChange, cx: &mut Context<Self>) {
        // A scope filter without an open workspace would silently empty the
        // list, so the menu disables it and the handler refuses stale actions.
        if matches!(change, SidebarChange::FilterCurrentWorkspace)
            && self.workspace.is_none()
            && !self.preferences.sidebar_organization.current_workspace_only
        {
            return;
        }
        let before = self.preferences.sidebar_organization.clone();
        let before_tags = self.preferences.workspace_tags.active.clone();
        match change {
            SidebarChange::FilterAll | SidebarChange::ClearFilters => {
                let _ = self
                    .preferences
                    .sidebar_organization
                    .clear_filters(&mut self.preferences.workspace_tags);
            }
            SidebarChange::FilterPinned => {
                self.preferences.sidebar_organization.pinned_only = !self.preferences.sidebar_organization.pinned_only
            }
            SidebarChange::FilterCurrentWorkspace => {
                self.preferences.sidebar_organization.current_workspace_only =
                    !self.preferences.sidebar_organization.current_workspace_only
            }
            SidebarChange::FilterActiveTags => self.preferences.workspace_tags.active.clear(),
            SidebarChange::GroupPinnedFirst => {
                self.preferences.sidebar_organization.grouping = ThreadGrouping::PinnedFirst
            }
            SidebarChange::GroupByProject => self.preferences.sidebar_organization.grouping = ThreadGrouping::ByProject,
            SidebarChange::GroupFlat => self.preferences.sidebar_organization.grouping = ThreadGrouping::Flat,
            SidebarChange::SortLastUpdated => self.preferences.sidebar_organization.sort = ThreadSort::LastUpdated,
            SidebarChange::SortManualOrder => self.preferences.sidebar_organization.sort = ThreadSort::ManualOrder,
        }
        if before == self.preferences.sidebar_organization && before_tags == self.preferences.workspace_tags.active {
            return;
        }
        self.preferences.save();
        cx.notify();
    }
}
