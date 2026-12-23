//! Overview tab: where this conversation runs and how far along it is, built
//! only from state the window already holds.

use super::*;
use gpui_kit::rems;

impl DesktopView {
    /// Share of the model's context window in use, when both sides are known.
    pub(in crate::desktop::view) fn context_percent(&self) -> Option<u8> {
        self.configuration
            .as_ref()
            .and_then(|config| config.context_window)
            .zip(self.last_usage.as_ref())
            .and_then(|(window, usage)| context_format::context_usage_percent(usage, window))
    }

    pub(super) fn render_overview_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let sections = [
            Some(self.render_overview_environment(&colors)),
            self.render_overview_usage(&colors),
            self.render_overview_progress(&colors),
            Some(self.render_overview_changes(&colors, cx)),
        ];
        let mut content = div().w_full().flex().flex_col();
        for (index, section) in sections.into_iter().flatten().enumerate() {
            if index > 0 {
                content = content.child(pane_divider(format!("overview-divider-{index}"), false, &colors));
            }
            content = content.child(section);
        }
        div()
            .id("side-pane-overview")
            .test_support()
            .track_focus(&self.side_pane.content_focus)
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(scroll_column("overview-scroll", &self.side_pane.overview_scroll, content))
            .into_any_element()
    }

    fn render_overview_environment(&self, colors: &gpui_kit::component::theme::ThemeColor) -> AnyElement {
        let workspace = self
            .workspace
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| rust_i18n::t!("app.side_pane.no_workspace").to_string());
        let configuration = self.configuration.as_ref();
        let trust = configuration.map(|config| {
            if config.workspace_trust.is_restricted() {
                rust_i18n::t!("app.side_pane.trust_restricted").to_string()
            } else if config.workspace_trust.is_full_auto() {
                rust_i18n::t!("app.side_pane.trust_full_auto").to_string()
            } else {
                rust_i18n::t!("app.side_pane.trust_trusted").to_string()
            }
        });
        let rows = [
            ("workspace", rust_i18n::t!("app.side_pane.workspace"), Some(workspace)),
            ("branch", rust_i18n::t!("app.side_pane.branch"), self.git_branch.clone()),
            (
                "model",
                rust_i18n::t!("app.side_pane.model"),
                configuration.map(|config| format!("{} · {}", config.provider, config.model)),
            ),
            (
                "sandbox",
                rust_i18n::t!("app.side_pane.sandbox"),
                configuration.and_then(|config| config.sandbox.clone()),
            ),
            ("trust", rust_i18n::t!("app.side_pane.trust"), trust),
        ];
        overview_section(
            "overview-environment",
            rust_i18n::t!("app.side_pane.environment").to_string(),
            rows.into_iter()
                .filter_map(|(id, label, value)| value.map(|value| overview_row(id, label.to_string(), value, colors))),
            colors,
        )
    }

    fn render_overview_usage(&self, colors: &gpui_kit::component::theme::ThemeColor) -> Option<AnyElement> {
        let usage = self.last_usage.as_ref()?;
        let rows = [
            (
                "context",
                rust_i18n::t!("app.side_pane.context"),
                self.context_percent().map(|percent| format!("{percent}%")),
            ),
            (
                "input",
                rust_i18n::t!("app.side_pane.input_tokens"),
                Some(context_format::format_context_window(usage.input_tokens)),
            ),
            (
                "cached",
                rust_i18n::t!("app.side_pane.cached_tokens"),
                (usage.cached_input_tokens > 0)
                    .then(|| context_format::format_context_window(usage.cached_input_tokens)),
            ),
            (
                "output",
                rust_i18n::t!("app.side_pane.output_tokens"),
                Some(context_format::format_context_window(usage.output_tokens)),
            ),
        ];
        Some(overview_section(
            "overview-usage",
            rust_i18n::t!("app.side_pane.usage").to_string(),
            rows.into_iter()
                .filter_map(|(id, label, value)| value.map(|value| overview_row(id, label.to_string(), value, colors))),
            colors,
        ))
    }

    fn render_overview_progress(&self, colors: &gpui_kit::component::theme::ThemeColor) -> Option<AnyElement> {
        let snapshot = self.tracker_snapshot.as_ref().filter(|snapshot| !snapshot.items.is_empty())?;
        let title = vtcode_commons::tracker_title::resolve_tracker_title(
            Some(snapshot.title.as_str()),
            snapshot.items.first().map(|item| item.description.as_str()),
            "Tasks",
        );
        let current = tracker_current_index(&snapshot.items);
        let shown = snapshot.items.len().min(TRACKER_INLINE_MAX_ROWS);
        let hidden = snapshot.items.len() - shown;
        let rows = snapshot
            .items
            .iter()
            .take(shown)
            .enumerate()
            .map(|(index, item)| {
                div()
                    .id(format!("overview-task-{}", item.index_path))
                    .test_support()
                    .child(render_task_line(item, Some(index) == current, colors))
                    .into_any_element()
            })
            .chain((hidden > 0).then(|| {
                div()
                    .text_xs()
                    .text_color(themes::muted_text(colors))
                    .child(rust_i18n::t!("app.side_pane.more_tasks", count = hidden).to_string())
                    .into_any_element()
            }))
            .collect::<Vec<_>>();
        Some(overview_section(
            "overview-progress",
            format!("{title} {}/{}", snapshot.completed, snapshot.total),
            rows,
            colors,
        ))
    }

    fn render_overview_changes(
        &self,
        colors: &gpui_kit::component::theme::ThemeColor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let detail = self.current_review_totals(cx).map_or_else(
            || rust_i18n::t!("app.side_pane.changes_not_loaded").to_string(),
            |totals| {
                rust_i18n::t!(
                    "app.side_pane.changes_totals",
                    count = totals.files,
                    additions = totals.additions,
                    deletions = totals.deletions
                )
                .to_string()
            },
        );
        let open = desktop_ghost_button("overview-open-changes")
            .label(rust_i18n::t!("app.side_pane.review_changes").to_string())
            .icon(IconName::GitCompare)
            .small()
            .on_click(cx.listener(|view, _, window, cx| view.open_side_pane_tab(SidePaneTab::Changes, window, cx)));
        let row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(themes::muted_text(colors))
                    .child(detail),
            )
            .child(open)
            .into_any_element();
        overview_section("overview-changes", SidePaneTab::Changes.label(), [row], colors)
    }
}

fn overview_section(
    id: &'static str,
    title: String,
    rows: impl IntoIterator<Item = AnyElement>,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Group)
        .aria_label(title.clone())
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .px_4()
        .py_4()
        .child(row_title(title, colors))
        .children(rows)
        .into_any_element()
}

fn overview_row(
    id: &'static str,
    label: String,
    value: String,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> AnyElement {
    div()
        .id(format!("overview-row-{id}"))
        .test_support()
        .role(gpui_kit::Role::Label)
        .aria_label(format!("{label}: {value}"))
        .w_full()
        .flex()
        .items_center()
        .gap_3()
        .text_sm()
        .child(
            div()
                .w(rems(6.5))
                .flex_shrink_0()
                .text_color(themes::muted_text(colors))
                .child(label),
        )
        .child(div().flex_1().min_w_0().truncate().child(value))
        .into_any_element()
}
