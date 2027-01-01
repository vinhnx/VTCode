//! Project-tag filter UI and its sessions-in-context projection.
//!
//! The sidebar trigger opens a searchable popover; plain clicks select one
//! context and Shift-clicks combine contexts. Management lives in one modal
//! so rename/merge/delete and per-project edits stay on a single surface.
use std::borrow::Cow;

use super::*;
use gpui_kit::ClickEvent;
use gpui_kit::base::InteractiveElementExt;
use gpui_kit::component::popover::PopoverState;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::theme::ThemeColor;

use crate::desktop::project_tags::{MAX_TAGS_PER_WORKSPACE, normalize_tag};

/// One neutral tag chip. Selected tags use the filled accent token with the
/// design system's AA-safe label; resting tags use a recessed fill with the
/// shared soft-edge border. No per-tag colors: tags are labels, not status.
pub(super) fn project_tag_chip(tag: &str, selected: bool, colors: &ThemeColor) -> Tag {
    let (fill, label, border) = if selected {
        (colors.primary, themes::filled_button_foreground(colors.primary), colors.primary)
    } else {
        (colors.secondary, colors.foreground, themes::soft_edge_color(colors))
    };
    Tag::custom(fill, label, border)
        .small_floor()
        .rounded_full()
        .max_w(gpui_kit::rems(8.))
        .child(div().truncate().child(tag.to_owned()))
}

/// Body of the tag picker behind the Projects heading's filter button.
fn tag_picker_content(
    view: WeakEntity<DesktopView>,
    search: Entity<InputState>,
) -> impl Fn(&mut PopoverState, &mut Window, &mut Context<PopoverState>) -> AnyElement {
    move |_popover, _window, cx| {
        let colors = cx.theme().colors;
        let weak = view.clone();
        let query = search.read(cx).value().to_string().to_lowercase();
        let (tags, project_names, active_tags, pinned_tags) = weak
            .read_with(cx, |view, _| {
                let state = &view.preferences.workspace_tags;
                let all = state.all_tags();
                let matches_query = |tag: &str| {
                    query.is_empty()
                        || tag.contains(&query)
                        || state.workspaces.iter().any(|(path, tags)| {
                            path.to_lowercase().contains(&query) && tags.iter().any(|entry| entry == tag)
                        })
                };
                let tags = all.into_iter().filter(|(tag, _)| matches_query(tag)).collect::<Vec<_>>();
                let project_names = view.preferences.recent_workspaces.len();
                (tags, project_names, state.active.clone(), view.preferences.pinned.tags.clone())
            })
            .ok()
            .unwrap_or((Vec::new(), 0, Vec::new(), Vec::new()));

        let mut content = div()
            .id("tag-filter-list")
            .w_full()
            .max_h(px(340.))
            .lock_scroll_axis()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1()
            .child(Input::new(&search).small().w_full())
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(format!("{project_names} projects")),
            );
        if tags.is_empty() {
            content = content.child(div().px_2().py_2().text_sm().text_color(colors.muted_foreground).child(
                if query.is_empty() {
                    "No tags yet. Manage tags to add one."
                } else {
                    "No tags match your search."
                },
            ));
        }
        for (tag, count) in tags {
            let selected = active_tags.iter().any(|active| active == &tag);
            let pinned = pinned_tags.iter().any(|pinned| pinned == &tag);
            let tag_for_click = tag.clone();
            let click_weak = weak.clone();
            let tag_for_pin = tag.clone();
            let pin_weak = weak.clone();
            content = content.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        desktop_ghost_button(format!("tag-filter-{tag}"))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .w_full()
                                    .child(project_tag_chip(&tag, selected, &colors))
                                    .child(
                                        div()
                                            .flex_1()
                                            .text_xs()
                                            .text_color(colors.muted_foreground)
                                            .child(count.to_string()),
                                    ),
                            )
                            .accessibility_label(format!("{tag}, {count} projects"))
                            .flex_1()
                            .justify_start()
                            .toggled(selected)
                            .on_click(move |event: &ClickEvent, window, cx| {
                                let _updated = click_weak.update(cx, |view, cx| {
                                    view.toggle_tag_filter(&tag_for_click, event.modifiers().shift, window, cx);
                                });
                            }),
                    )
                    .child(
                        desktop_ghost_button(format!("tag-filter-pin-{tag}"))
                            .icon(IconName::Pin)
                            .xsmall()
                            .desktop_selected(pinned, &colors)
                            .accessibility_label(format!("{} tag {tag}", if pinned { "Unpin" } else { "Pin" }))
                            .tooltip(format!("{} {tag}", if pinned { "Unpin" } else { "Pin" }))
                            .on_click(move |_, _, cx| {
                                let _updated = pin_weak.update(cx, |view, cx| view.toggle_pin_tag(&tag_for_pin, cx));
                            }),
                    ),
            );
        }
        if !active_tags.is_empty() {
            let clear_weak = weak.clone();
            content = content.child(
                desktop_ghost_button("tag-filter-clear")
                    .icon(IconName::X)
                    .label("Clear filter")
                    .w_full()
                    .justify_start()
                    .on_click(move |_, _, cx| {
                        let _updated = clear_weak.update(cx, |view, cx| view.clear_tag_filter(cx));
                    }),
            );
        }
        let manage_weak = weak.clone();
        content = content.child(
            desktop_ghost_button("tag-manage-open")
                .icon(IconName::Settings2)
                .label("Manage tags")
                .w_full()
                .justify_start()
                .on_click(move |_, window, cx| {
                    let _updated = manage_weak.update(cx, |view, cx| view.open_tag_manager(window, cx));
                }),
        );
        content.into_any_element()
    }
}

fn tag_filter_popover(
    id: &'static str,
    trigger: Button,
    open: bool,
    view: WeakEntity<DesktopView>,
    search: Entity<InputState>,
) -> Popover {
    let open_view = view.clone();
    Popover::new(id)
        .anchor(Anchor::TopLeft)
        .offset(px(6.))
        .w(px(300.))
        .max_h(px(380.))
        .open(open)
        .on_open_change(move |is_open, window, cx| {
            let _updated = open_view.update(cx, |view, cx| {
                // Kit does not announce prop-driven closes, so reset on both
                // transitions.
                view.tag_panel
                    .tag_search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                view.tag_panel.tag_filter_open = *is_open;
                cx.notify();
            });
        })
        .trigger(trigger)
        .content(tag_picker_content(view, search))
}

impl DesktopView {
    /// Sessions in the active context. Tags, pins, and workspace scope are
    /// intersected in the one pure projection shared with the browser and the
    /// keyboard highlight. The unfiltered, unpinned case borrows the raw
    /// session list; only an actual filter or regroup allocates. Never cache
    /// it: tests and session-list responses seed `sessions` directly.
    pub(super) fn context_sessions(&self) -> Cow<'_, [SessionSummary]> {
        visible_sessions(
            &self.session_list.sessions,
            &self.preferences.pinned,
            &self.preferences.workspace_tags,
            self.workspace.as_ref().and_then(|path| path.to_str()),
            &self.preferences.sidebar_organization,
        )
    }

    /// Sessions offered by the global command palette. Sidebar-only filters
    /// (pinned, workspace scope, grouping, sort) must not hide or reorder
    /// loaded threads there; tags and pin promotion keep their prior behavior.
    pub(super) fn palette_sessions(&self) -> Cow<'_, [SessionSummary]> {
        visible_sessions(
            &self.session_list.sessions,
            &self.preferences.pinned,
            &self.preferences.workspace_tags,
            self.workspace.as_ref().and_then(|path| path.to_str()),
            &SidebarOrganization::default(),
        )
    }

    /// Workspaces visible under the active tag filter: pinned projects lead in
    /// pin order, then the recent list in MRU order. A pinned path that aged
    /// out of the recent list stays reachable here.
    pub(super) fn visible_recent_workspaces(&self) -> Vec<String> {
        let ordered = self.preferences.pinned.ordered_workspaces(&self.preferences.recent_workspaces);
        self.preferences.workspace_tags.visible_workspaces(&ordered)
    }

    /// Trigger label: empty, one tag, or the first tag plus a count.
    pub(super) fn tag_active_label(&self) -> String {
        self.preferences.workspace_tags.active_label()
    }

    /// Mark a tag mutation as persisted and refresh the dependent projection.
    fn commit_tag_change(&mut self, changed: bool, cx: &mut Context<Self>) {
        if !changed {
            return;
        }
        // Every mutation can remove the last project carrying a tag; keep the
        // active set free of stale entries so the unfiltered path stays cheap.
        let _ = self.preferences.workspace_tags.prune_active();
        self.preferences.save();
        cx.notify();
    }

    /// Whether a tag pick may move an untouched new-thread page into the
    /// selected context. Workspace switches restart the local service, so a
    /// conversation, draft, attachment, or retained submission blocks it.
    fn new_thread_page_untouched(&self, cx: &Context<Self>) -> bool {
        self.selected_session_id.is_none()
            && self.composer_panel.composer.read(cx).value().trim().is_empty()
            && self.attachment_panel.attachments.is_empty()
            && self.submissions.retained_submission.is_none()
            && self.workspace_switch_idle()
    }

    /// Apply a new active set, prune stale entries, and move an untouched
    /// landing page into the resulting context. Shared by every filter path
    /// so the auto-switch rule cannot drift between them.
    fn apply_tag_filter(&mut self, next: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.preferences.workspace_tags.active == next {
            return;
        }
        self.preferences.workspace_tags.active = next;
        self.commit_tag_change(true, cx);

        if !self.preferences.workspace_tags.active.is_empty()
            && self.new_thread_page_untouched(cx)
            && let Some(path) = self.visible_recent_workspaces().into_iter().next()
            && self
                .workspace
                .as_ref()
                .is_none_or(|current| current.display().to_string() != path)
        {
            self.select_workspace_from_ui(PathBuf::from(path), window, cx);
        }
    }

    /// Select or combine a tag context. A plain click picks one tag (or clears
    /// it when already selected); Shift+click toggles it in the existing set.
    pub(super) fn toggle_tag_filter(&mut self, tag: &str, combine: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = &self.preferences.workspace_tags.active;
        let next = if combine {
            let mut next = current.clone();
            match next.iter().position(|existing| existing == tag) {
                Some(index) => {
                    let _ = next.remove(index);
                }
                None => next.push(tag.to_owned()),
            }
            next
        } else if current.as_slice() == [tag] {
            Vec::new()
        } else {
            vec![tag.to_owned()]
        };
        self.apply_tag_filter(next, window, cx);
    }

    pub(super) fn clear_tag_filter(&mut self, cx: &mut Context<Self>) {
        self.preferences.workspace_tags.active.clear();
        self.commit_tag_change(true, cx);
    }

    pub(super) fn open_tag_manager(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.disarm_double_escape();
        // Deferred popovers paint above modal scrims, so the picker may not
        // survive the manager opening.
        self.tag_panel.tag_filter_open = false;
        self.tag_panel
            .tag_search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.tag_panel.tag_manager_open = true;
        self.tag_panel.tag_error = None;
        self.tag_panel.tag_manager_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn close_tag_manager(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.disarm_double_escape();
        self.tag_panel.tag_manager_open = false;
        self.tag_panel.tag_project_editor = None;
        self.tag_panel.tag_rename_target = None;
        self.tag_panel.tag_delete_target = None;
        self.tag_panel.tag_error = None;
        self.focus_workspace(window, cx);
        cx.notify();
    }

    pub(super) fn add_project_tag(&mut self, workspace: &str, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.tag_panel.tag_project_input.read(cx).value().to_string();
        let Some(tag) = normalize_tag(&raw) else {
            self.tag_panel.tag_error = Some("Use 1-32 lowercase characters, without commas".to_owned());
            cx.notify();
            return;
        };
        let state = &self.preferences.workspace_tags;
        let current = state.workspaces.get(workspace);
        if current.is_some_and(|tags| tags.contains(&tag)) {
            self.tag_panel.tag_error = Some(format!("\"{tag}\" is already on this project"));
            cx.notify();
            return;
        }
        if current.is_some_and(|tags| tags.len() >= MAX_TAGS_PER_WORKSPACE) {
            self.tag_panel.tag_error = Some(format!("At the {MAX_TAGS_PER_WORKSPACE}-tag limit"));
            cx.notify();
            return;
        }
        let changed = self.preferences.workspace_tags.add_tag(workspace, &tag);
        if changed {
            self.tag_panel
                .tag_project_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.tag_panel.tag_error = None;
        self.commit_tag_change(changed, cx);
    }

    pub(super) fn remove_project_tag(&mut self, workspace: &str, tag: &str, cx: &mut Context<Self>) {
        let changed = self.preferences.workspace_tags.remove_tag(workspace, tag);
        self.commit_tag_change(changed, cx);
    }

    pub(super) fn start_tag_rename(&mut self, tag: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.tag_panel.tag_rename_target = Some(tag.to_owned());
        self.tag_panel.tag_delete_target = None;
        self.tag_panel.tag_error = None;
        self.tag_panel
            .tag_rename_input
            .update(cx, |input, cx| input.set_value(tag, window, cx));
        cx.notify();
    }

    pub(super) fn confirm_tag_rename(&mut self, cx: &mut Context<Self>) {
        let Some(from) = self.tag_panel.tag_rename_target.clone() else {
            return;
        };
        let to = self.tag_panel.tag_rename_input.read(cx).value().to_string();
        let Some(normalized) = normalize_tag(&to) else {
            self.tag_panel.tag_error = Some("Use 1-32 lowercase characters, without commas".to_owned());
            cx.notify();
            return;
        };
        let tag_changed = self.preferences.workspace_tags.rename_tag(&from, &normalized);
        let pin_changed = self.preferences.pinned.rename_tag(&from, &normalized);
        self.tag_panel.tag_rename_target = None;
        self.tag_panel.tag_error = None;
        self.commit_tag_change(tag_changed || pin_changed, cx);
    }

    pub(super) fn confirm_tag_delete(&mut self, cx: &mut Context<Self>) {
        let Some(tag) = self.tag_panel.tag_delete_target.clone() else {
            return;
        };
        let tag_changed = self.preferences.workspace_tags.delete_tag(&tag);
        let pin_changed = self.preferences.pinned.delete_tag(&tag);
        self.tag_panel.tag_delete_target = None;
        self.commit_tag_change(tag_changed || pin_changed, cx);
    }

    /// Sidebar trigger plus its searchable tag popover.
    pub(super) fn render_tag_filter(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let label = self.tag_active_label();
        let active = !label.is_empty();
        let trigger = desktop_ghost_button("project-tag-filter")
            .icon(IconName::Tags)
            .when(active, |button| button.child(project_tag_chip(&label, true, &colors)))
            .small()
            .accessibility_label(if active {
                format!("Filter projects by tag: {label}")
            } else {
                "Filter projects by tag".to_owned()
            })
            .tooltip("Filter projects by tag")
            .toggled(self.tag_panel.tag_filter_open || active);
        tag_filter_popover(
            "project-tag-filter-popover",
            trigger,
            self.tag_panel.tag_filter_open,
            cx.entity().downgrade(),
            self.tag_panel.tag_search.clone(),
        )
        .into_any_element()
    }
}

mod render;
