//! Workspace Pinned section: mutations and the sidebar presentation.
//!
//! Pins are stored in `Preferences.pinned` and drawn from the same projections
//! as their normal lists, so a pinned row never becomes a second source of
//! truth. Only a small prefix of each group is shown: the thread list below is
//! a `flex_1` region and must keep room to scroll.

use super::browser::{compact_age, now_unix_secs};
use super::project_tags::project_tag_chip;
use super::tabs;
use super::workspace_picker::{WorkspaceRowClick, WorkspaceRowPin, recent_workspace_list};
use super::*;
use gpui_kit::component::menu::ContextMenuExt;

const MAX_PINNED_THREAD_ROWS: usize = 3;
const MAX_PINNED_PROJECT_ROWS: usize = 3;
const MAX_PINNED_TAG_CHIPS: usize = 4;

impl DesktopView {
    /// Save and repaint after a real pin mutation. Mirrors the tag filter's
    /// commit path so preference writes stay one per interaction.
    pub(super) fn commit_pin_change(&mut self, changed: bool, cx: &mut Context<Self>) {
        if !changed {
            return;
        }
        self.preferences.save();
        cx.notify();
    }

    /// Pin or unpin one thread in the workspace recorded on its session summary.
    pub(super) fn toggle_pin_thread(&mut self, workspace: &str, session_id: &str, cx: &mut Context<Self>) {
        let changed = self.preferences.pinned.toggle_thread(workspace, session_id);
        self.commit_pin_change(changed, cx);
    }

    /// Pin or unpin one project. Pins live outside the MRU list, so this never
    /// evicts a recent workspace.
    pub(super) fn toggle_pin_workspace(&mut self, path: &str, cx: &mut Context<Self>) {
        let changed = self.preferences.pinned.toggle_workspace(path);
        self.commit_pin_change(changed, cx);
    }

    /// Pin or unpin one tag as a quick filter. Pinning never changes the
    /// active filter; clicking the chip in the section still does that.
    pub(super) fn toggle_pin_tag(&mut self, tag: &str, cx: &mut Context<Self>) {
        let changed = self.preferences.pinned.toggle_tag(tag);
        self.commit_pin_change(changed, cx);
    }

    /// Drop a deleted thread's pin after the server confirms the deletion.
    pub(super) fn unpin_deleted_thread(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let changed = self.preferences.pinned.remove_thread(session_id);
        self.commit_pin_change(changed, cx);
    }

    /// Projects the Pinned section has room for, in pin order.
    fn pinned_project_rows(&self) -> Vec<String> {
        self.preferences
            .pinned
            .ordered_workspaces(&self.preferences.recent_workspaces)
            .into_iter()
            .filter(|path| self.preferences.pinned.is_workspace_pinned(path))
            .take(MAX_PINNED_PROJECT_ROWS)
            .collect()
    }

    /// Projects listed under the Projects heading: the visible ones, minus
    /// those the open Pinned section already shows above.
    pub(super) fn sidebar_projects(&self) -> Vec<String> {
        let mut projects = self.visible_recent_workspaces();
        if self.pinned_section_expanded {
            let pinned = self.pinned_project_rows();
            projects.retain(|path| !pinned.contains(path));
        }
        projects
    }

    /// Collapsible Pinned block above the normal workspace sections. Hidden
    /// entirely when nothing is pinned, so it costs no sidebar height on a
    /// fresh installation.
    pub(super) fn render_pinned_section(
        &self,
        menu: Option<AnyElement>,
        show_age: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let now = now_unix_secs();
        let tags = self.preferences.workspace_tags.all_tags();
        let active = self.preferences.workspace_tags.active.clone();
        let pinned_tags = self
            .preferences
            .pinned
            .existing_tags(&tags)
            .take(MAX_PINNED_TAG_CHIPS)
            .collect::<Vec<_>>();
        // Pins are shortcuts, so this section ignores the active tag filter.
        // The normal lists stay filtered; only these explicit picks are
        // promoted, and they keep pin order rather than server recency.
        let pinned_projects = self.pinned_project_rows();
        let mut pinned_threads = self
            .session_list
            .sessions
            .iter()
            .filter(|session| {
                self.preferences
                    .pinned
                    .is_thread_pinned(&session.workspace, &session.session_id)
            })
            .collect::<Vec<_>>();
        pinned_threads.sort_by_key(|session| {
            self.preferences
                .pinned
                .thread_pin_index(&session.workspace, &session.session_id)
                .unwrap_or(usize::MAX)
        });
        pinned_threads.truncate(MAX_PINNED_THREAD_ROWS);

        if pinned_threads.is_empty() && pinned_projects.is_empty() && pinned_tags.is_empty() {
            return div().into_any_element();
        }

        let expanded = self.pinned_section_expanded;
        let header = desktop_ghost_button("pinned-section-toggle")
            .w_full()
            .px_0()
            .accessibility_label(format!("{} Pinned", if expanded { "Collapse" } else { "Expand" }))
            .toggled(expanded)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(eyebrow_label("Pinned", &colors))
                    .child(transcript_chevron_lane(expanded).text_color(colors.muted_foreground)),
            )
            .on_click(cx.listener(|view: &mut Self, _, _, cx| {
                view.pinned_section_expanded = !view.pinned_section_expanded;
                cx.notify();
            }));

        let mut section = div()
            .id("pinned-section")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label("Pinned")
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(header.flex_1())
                    .when_some(menu, |row, menu| row.child(menu)),
            );
        if !expanded {
            return section.into_any_element();
        }

        // One kind of pin needs no second heading under "Pinned".
        let groups = [
            !pinned_threads.is_empty(),
            !pinned_projects.is_empty(),
            !pinned_tags.is_empty(),
        ];
        let grouped = groups.into_iter().filter(|present| *present).count() > 1;
        if !pinned_threads.is_empty() {
            section = section.when(grouped, |section| section.child(eyebrow_label("Threads", &colors)));
            for session in pinned_threads {
                let session_id = session.session_id.clone();
                let workspace = session.workspace.clone();
                let menu_id = session_id.clone();
                let unpin_id = session_id.clone();
                let unpin_workspace = workspace.clone();
                let menu_workspace = workspace.clone();
                let label = session_display_title(&session_id, session.title.as_deref());
                let selected = self.selected_session_id.as_deref() == Some(session_id.as_str());
                let tabbed = self.session_list.open_tabs.iter().any(|tab| tab == &session_id);
                // Same gate as the sidebar and browser rows: a disconnected
                // service or a pending switch must not leave a live shortcut.
                let enabled = self.load_session_available(&session_id);
                let row_group = format!("row-pinned-thread-{session_id}");
                let age = show_age.then(|| compact_age(session.updated_at, now)).flatten();
                section = section.child(
                    div()
                        .group(row_group.clone())
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            desktop_ghost_button(format!("pinned-thread-{session_id}"))
                                .accessibility_label(label.clone())
                                .child(thread_label(label, age, &colors))
                                .toggled(selected)
                                .desktop_disabled(!enabled)
                                .flex_1()
                                .justify_start()
                                .when(selected, |button| button.bg(colors.secondary).text_color(colors.foreground))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    let _ = view.open_session_row(session_id.clone(), window, cx);
                                })),
                        )
                        .child(RevealedRowAction::new(
                            row_group,
                            desktop_ghost_button(format!("pinned-thread-unpin-{unpin_id}"))
                                .icon(IconName::Pin)
                                .desktop_selected(true, &colors)
                                .accessibility_label(format!("Unpin thread {unpin_id}"))
                                .tooltip("Unpin thread")
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.toggle_pin_thread(&unpin_workspace, &unpin_id, cx);
                                })),
                            false,
                        ))
                        .context_menu(move |menu, _, _| {
                            tabs::session_row_menu(menu, &menu_id, &menu_workspace, tabbed, true)
                        }),
                );
            }
        }

        if !pinned_projects.is_empty() {
            section = section.when(grouped, |section| section.child(eyebrow_label("Projects", &colors)));
            let click: WorkspaceRowClick<DesktopView> =
                Rc::new(|view, path, window, cx| view.select_workspace_from_ui(path, window, cx));
            let pin: WorkspaceRowPin<DesktopView> =
                Rc::new(|view, path, _window, cx| view.toggle_pin_workspace(&path, cx));
            let is_pinned = |path: &str| self.preferences.pinned.is_workspace_pinned(path);
            let current = self.workspace.as_ref().map(|path| path.display().to_string());
            let rows_disabled = !self.workspace_switch_idle() || self.submissions.retained_submission.is_some();
            section = section.child(recent_workspace_list(
                &click,
                &pin,
                &is_pinned,
                PINNED_NAMESPACE,
                &pinned_projects,
                current.as_deref(),
                rows_disabled,
                cx,
            ));
        }

        if !pinned_tags.is_empty() {
            section = section.when(grouped, |section| section.child(eyebrow_label("Tags", &colors)));
            let mut chips = div().flex().flex_wrap().items_center().gap_1();
            for tag in pinned_tags {
                let selected = active.iter().any(|active| active == tag);
                let tag_for_click = tag.to_owned();
                chips = chips.child(
                    desktop_ghost_button(format!("pinned-tag-{tag}"))
                        .accessibility_label(format!("Filter projects by tag: {tag}"))
                        .child(project_tag_chip(tag, selected, &colors))
                        .toggled(selected)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.toggle_tag_filter(&tag_for_click, false, window, cx);
                        })),
                );
            }
            section = section.child(chips);
        }

        section.into_any_element()
    }
}
