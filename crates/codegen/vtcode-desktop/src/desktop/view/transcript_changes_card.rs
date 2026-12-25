//! The changed-files card. A finished request shows one below its newest
//! answer, or on its last edit when it was restored without an answer. Any other edit shows
//! its own only while nothing else reaches it (see
//! [`TranscriptItem::is_hidden_change`]). Files open in the Changes tab.

use super::file_menu::{file_copy_items, file_open_items, file_reveal_item};
use super::turn_undo::{TurnUndoState, undo_turn_id};
use super::*;
use crate::desktop::transcript::RecordedScope;
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::theme::ThemeColor;
use gpui_kit::{Rems, rems};
use std::collections::HashMap;

/// Bar length of the largest file on the page.
const BAR_MAX: Rems = rems(3.);
/// Shortest visible bar, so one line among thousands still shows.
const BAR_MIN: Rems = rems(0.25);

struct CardFile<'a> {
    path: &'a str,
    kind: DiffFileKind,
    counts: Option<(u64, u64)>,
}

impl CardFile<'_> {
    fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(self.path)
    }

    /// Everything the row shows by position, color or length, in words.
    fn accessibility_label(&self) -> String {
        let mut label = self.path.to_owned();
        if let Some(marker) = self.kind.marker() {
            label = format!("{label}, {marker}");
        }
        if let Some((added, deleted)) = self.counts {
            label = format!("{label}, +{added} −{deleted}");
        }
        label
    }
}

/// The files on the shown page of a card.
fn page_files(item: &TranscriptItem) -> Vec<CardFile<'_>> {
    let start = item.changed_files_offset;
    let count = item.changed_files_page();
    match item.card_diff() {
        Some(diff) => {
            // The card's totals are the file's own when there is only one.
            let counts = match diff.files.len() {
                1 => diff.additions.zip(diff.deletions),
                _ => None,
            };
            diff.files
                .iter()
                .skip(start)
                .take(count)
                .map(|file| CardFile { path: &file.path, kind: file.kind, counts })
                .collect()
        }
        None => item
            .card_files()
            .iter()
            .skip(start)
            .take(count)
            .map(|entry| CardFile {
                path: &entry.file.path,
                kind: entry.file.kind,
                counts: entry.counts,
            })
            .collect(),
    }
}

/// Added and deleted bar lengths, to the scale of the page's largest file.
fn bar_lengths(added: u64, deleted: u64, largest: u64) -> (Rems, Rems) {
    let length = |lines: u64| {
        if lines == 0 {
            return rems(0.);
        }
        let share = lines as f32 / largest.max(lines) as f32;
        rems((share * BAR_MAX.0).max(BAR_MIN.0))
    };
    (length(added), length(deleted))
}

/// How often each file name occurs, to tell files of one name apart.
fn name_counts<'a>(files: &'a [CardFile<'_>]) -> HashMap<&'a str, usize> {
    let mut names = HashMap::with_capacity(files.len());
    for file in files {
        *names.entry(file.name()).or_insert(0) += 1;
    }
    names
}

pub(super) fn render_changes_card(
    view: &DesktopView,
    item: &TranscriptItem,
    cx: &mut Context<DesktopView>,
) -> AnyElement {
    let colors = cx.theme().colors;
    let border = themes::hairline(colors.background, colors.foreground);
    let failed = item.card_diff().is_some_and(|diff| diff.failed);
    // A failed patch changed nothing, so there is nothing to open.
    let scope = (!failed).then(|| match item.card_diff() {
        Some(_) => RecordedScope::Call(item.id.clone()),
        None if item.request_files.is_some() => RecordedScope::Request(item.id.clone()),
        None => RecordedScope::Turn(item.id.clone()),
    });
    let files = page_files(item);
    let largest = files
        .iter()
        .filter_map(|file| file.counts)
        .map(|(added, deleted)| added.saturating_add(deleted))
        .max()
        .unwrap_or(0);
    let names = name_counts(&files);
    let rows: Vec<_> = files
        .iter()
        .map(|file| {
            let ambiguous = names.get(file.name()).is_some_and(|count| *count > 1);
            render_file_row(view, item, file, scope.as_ref(), ambiguous, largest, cx)
        })
        .collect();

    div()
        .id(format!("turn-files-card-{}", item.id))
        .test_support()
        .w_full()
        .min_w_0()
        .rounded_lg()
        .border_1()
        .border_color(border)
        .bg(colors.background)
        .flex()
        .flex_col()
        .child(render_header(view, item, scope.as_ref(), cx))
        .child(div().h(px(1.)).bg(border))
        .child(
            div()
                .p(themes::layout::padding::CARD_INSET)
                .flex()
                .flex_col()
                .children(rows)
                .children(render_page_toggle(item, &colors, cx)),
        )
        .into_any_element()
}

fn render_header(
    view: &DesktopView,
    item: &TranscriptItem,
    scope: Option<&RecordedScope>,
    cx: &mut Context<DesktopView>,
) -> gpui_kit::Div {
    let colors = cx.theme().colors;
    let muted = themes::muted_text(&colors);
    let total = item.changed_files_len();
    let title = if total == 1 {
        rust_i18n::t!("app.transcript.turn_edited_file_one").to_string()
    } else {
        rust_i18n::t!("app.transcript.turn_edited_files_many", n = total).to_string()
    };
    let (totals, status) = match item.card_diff() {
        Some(diff) if diff.failed => {
            (None, Some((rust_i18n::t!("app.transcript.patch_failed").to_string(), colors.danger)))
        }
        Some(diff) => (diff.additions.zip(diff.deletions), diff.incomplete.then(|| partial_status(muted))),
        None => {
            let (totals, incomplete) = item.card_totals();
            (totals, incomplete.then(|| partial_status(muted)))
        }
    };
    div()
        .px(themes::layout::padding::CHANGE_CARD_SPINE)
        .py_1()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .text_size(themes::layout::typography::ROW)
        .child(
            div()
                .id(format!("turn-files-title-{}", item.id))
                .role(gpui_kit::Role::Label)
                .aria_label(title.clone())
                .test_support()
                .min_w_0()
                .font_medium()
                .text_color(colors.foreground)
                .child(title),
        )
        .when_some(totals, |header, (added, deleted)| header.child(change_counts(added, deleted, &colors)))
        .when_some(status, |header, (label, color)| {
            header.child(
                div()
                    .id(format!("turn-files-status-{}", item.id))
                    .role(gpui_kit::Role::Label)
                    .aria_label(label.clone())
                    .test_support()
                    .min_w_0()
                    .text_color(color)
                    .child(label),
            )
        })
        .children(scope.map(|scope| render_view_changes(view, item, scope.clone(), &colors, cx)))
        .children(render_undo(view, item, muted, cx).map(|undo| div().ml_auto().child(undo)))
}

fn partial_status(color: gpui_kit::Hsla) -> (String, gpui_kit::Hsla) {
    (rust_i18n::t!("app.inspector.partial_diff").to_string(), color)
}

fn render_view_changes(
    view: &DesktopView,
    item: &TranscriptItem,
    scope: RecordedScope,
    colors: &ThemeColor,
    cx: &mut Context<DesktopView>,
) -> gpui_kit::Div {
    let label = rust_i18n::t!("app.transcript.turn_view_changes").to_string();
    let group = format!("turn-changes-group-{}", item.id);
    let foreground = colors.foreground;
    div().group(group.clone()).child(pane_link(
        desktop_ghost_button(format!("turn-changes-{}", item.id))
            .accessibility_label(label.clone())
            .small()
            .child(
                div()
                    .text_color(themes::muted_text(colors))
                    .group_hover(group, move |label| label.text_color(foreground))
                    .child(label),
            ),
        PaneTarget::Changes { scope, file: None },
        view,
        cx,
    ))
}

fn render_undo(
    view: &DesktopView,
    item: &TranscriptItem,
    muted: gpui_kit::Hsla,
    cx: &mut Context<DesktopView>,
) -> Option<AnyElement> {
    // Undo reverts exactly one turn, so only a card that lists one finished
    // turn offers it.
    if item.is_diff() || item.request_files.is_some() {
        return None;
    }
    let turn_id = undo_turn_id(item)?.to_owned();
    let state = view.turn_lifecycle.turn_undos.get(turn_id.as_str());
    if state == Some(&TurnUndoState::Undone) {
        return Some(
            div()
                .text_color(muted)
                .child(rust_i18n::t!("app.transcript.turn_undone").to_string())
                .into_any_element(),
        );
    }
    Some(
        desktop_ghost_button(format!("turn-undo-{turn_id}"))
            .label(rust_i18n::t!("app.transcript.turn_undo").to_string())
            .accessibility_label(rust_i18n::t!("app.transcript.turn_undo_action").to_string())
            .small()
            .desktop_disabled(state.is_some())
            .on_click(cx.listener(move |view, _, _, cx| {
                let _sent = view.request_turn_undo(&turn_id);
                cx.notify();
            }))
            .into_any_element(),
    )
}

fn render_file_row(
    view: &DesktopView,
    item: &TranscriptItem,
    file: &CardFile<'_>,
    scope: Option<&RecordedScope>,
    ambiguous: bool,
    largest: u64,
    cx: &mut Context<DesktopView>,
) -> AnyElement {
    let colors = cx.theme().colors;
    let muted = themes::muted_text(&colors);
    let path = file.path.to_owned();
    let group = format!("turn-file-group-{}-{path}", item.id);
    let directory = file
        .path
        .rsplit_once('/')
        .filter(|_| ambiguous)
        .map(|(directory, _)| directory.to_owned());
    let marker = file.kind.marker().map(|marker| {
        let color = match file.kind {
            DiffFileKind::Delete => colors.danger,
            DiffFileKind::Add | DiffFileKind::Update => colors.success,
        };
        div().flex_none().text_color(color).child(marker)
    });
    let content = div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap(themes::layout::gap::TITLE)
        .text_size(themes::layout::typography::ROW)
        .child(
            transcript_icon_slot(Icon::new(file_tree::file_icon(&path)).xsmall().text_color(muted))
                .id(format!("turn-file-icon-{}-{path}", item.id))
                .test_support(),
        )
        .child(
            div()
                .id(format!("turn-file-path-{}-{path}", item.id))
                .test_support()
                .min_w_0()
                .flex_1()
                .flex()
                .items_center()
                .gap(themes::layout::gap::TITLE)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.foreground)
                        .child(file.name().to_owned()),
                )
                .children(marker)
                .when_some(directory, |row, directory| {
                    row.child(
                        div()
                            .id(format!("turn-file-directory-{}-{path}", item.id))
                            .test_support()
                            .min_w_0()
                            .truncate()
                            .text_color(muted)
                            .child(directory),
                    )
                }),
        )
        .when_some(file.counts, |row, counts| row.child(render_change_lane(&group, counts, largest, &colors)));

    let row = match scope {
        Some(scope) => {
            let button = desktop_ghost_button(format!("turn-file-{}-{path}", item.id))
                .accessibility_label(file.accessibility_label())
                .tooltip(path.clone())
                // Concentric with the card: rows sit CARD_INSET inside it.
                .rounded(ButtonRounded::Size(themes::layout::radius::CHANGE_CARD_ROW.to_pixels(cx.theme().font_size)))
                .small()
                .w_full()
                .justify_start()
                .min_w_0()
                .child(content);
            let target = PaneTarget::Changes { scope: scope.clone(), file: Some(path.clone()) };
            pane_link(button, target, view, cx).into_any_element()
        }
        None => div()
            .h_6()
            .px(themes::layout::padding::ROW_INSET)
            .flex()
            .items_center()
            .child(content)
            .into_any_element(),
    };
    let card = div()
        .id(format!("turn-file-card-{}-{path}", item.id))
        .test_support()
        .group(group)
        .w_full()
        .child(row);
    let Some(target) = scope.map(|scope| PaneTarget::Changes { scope: scope.clone(), file: Some(path.clone()) }) else {
        return card.into_any_element();
    };
    let (view, deleted) = (cx.entity().downgrade(), file.kind == DiffFileKind::Delete);
    card.context_menu(move |menu, window, cx| {
        let (diff_view, target) = (view.clone(), target.clone());
        let menu = menu.item(PopupMenuItem::new("Open diff").on_click(move |_, window, cx| {
            let _updated = diff_view.update(cx, |view, cx| view.open_pane_target(target.clone(), window, cx));
        }));
        if deleted {
            return file_copy_items(menu.separator(), &path, &view);
        }
        let menu = file_open_items(menu, &path, &view, window, cx)
            .item(file_reveal_item(&path, &view))
            .separator();
        file_copy_items(menu, &path, &view)
    })
    .into_any_element()
}

/// A bar at rest and the counts while the row is hovered. The counts always
/// hold their width, so the swap never moves the row.
fn render_change_lane(group: &str, (added, deleted): (u64, u64), largest: u64, colors: &ThemeColor) -> gpui_kit::Div {
    let (added_length, deleted_length) = bar_lengths(added, deleted, largest);
    let bar = |length: Rems, color| {
        (length.0 > 0.).then(|| div().w(length).h(themes::layout::gap::COMPACT).rounded_full().bg(color))
    };
    div()
        .relative()
        .flex_none()
        .min_w(BAR_MAX)
        .flex()
        .justify_end()
        .child(
            change_counts(added, deleted, colors)
                .invisible()
                .group_hover(group.to_owned(), |counts| counts.visible()),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .flex()
                .items_center()
                .gap(px(2.))
                .group_hover(group.to_owned(), |bars| bars.invisible())
                .children(bar(added_length, colors.success))
                .children(bar(deleted_length, colors.danger)),
        )
}

fn render_page_toggle(item: &TranscriptItem, colors: &ThemeColor, cx: &mut Context<DesktopView>) -> Option<AnyElement> {
    let total = item.changed_files_len();
    if total <= TranscriptItem::CHANGED_FILES_PREVIEW {
        return None;
    }
    let remaining = total.saturating_sub(item.changed_files_offset.saturating_add(item.changed_files_page()));
    let label = if remaining == 0 {
        rust_i18n::t!("app.transcript.collapse").to_string()
    } else {
        rust_i18n::t!("app.transcript.notice_stack_show", n = remaining).to_string()
    };
    let id = item.id.clone();
    Some(
        desktop_ghost_button(format!("turn-files-toggle-{id}"))
            .accessibility_label(label.clone())
            .aria_expanded(remaining == 0)
            .rounded(ButtonRounded::Size(themes::layout::radius::CHANGE_CARD_ROW.to_pixels(cx.theme().font_size)))
            .small()
            .w_full()
            .justify_start()
            .child(
                div()
                    // Fill the button: it centers narrower content.
                    .w_full()
                    .flex()
                    .gap(themes::layout::gap::TITLE)
                    .text_color(themes::muted_text(colors))
                    // An empty icon lane keeps the label under the file names.
                    .child(div().flex_none().w(themes::layout::ICON_SLOT))
                    .child(
                        div()
                            .id(format!("turn-files-toggle-label-{id}"))
                            .test_support()
                            .min_w_0()
                            .truncate()
                            .child(label),
                    ),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.transcript.toggle_changed_files(&id);
                cx.notify();
            }))
            .into_any_element(),
    )
}

/// A line count that opens the edits it counts in the Changes tab.
pub(super) fn change_counts_link(
    id: String,
    (added, deleted): (u64, u64),
    counts: impl IntoElement,
    scope: RecordedScope,
    view: &DesktopView,
    cx: &mut Context<DesktopView>,
) -> Button {
    let label = rust_i18n::t!("app.transcript.turn_view_changes");
    pane_link(
        desktop_ghost_button(id)
            .accessibility_label(format!("{label}: +{added} \u{2212}{deleted}"))
            .tooltip(label.to_string())
            .small()
            .flex_none()
            .px(themes::layout::gap::COMPACT)
            .child(counts),
        PaneTarget::Changes { scope, file: None },
        view,
        cx,
    )
}

/// Shared added/deleted spans for changed-files cards and the turn header.
/// Signs carry the meaning; the theme colors reinforce it.
pub(super) fn change_counts(added: u64, deleted: u64, colors: &ThemeColor) -> gpui_kit::Div {
    div()
        .flex()
        .flex_none()
        .gap_1()
        .child(div().text_color(colors.success).child(format!("+{added}")))
        .child(div().text_color(colors.danger).child(format!("−{deleted}")))
}

/// The same pair without a side that did not change, or `None` for no change.
pub(super) fn nonzero_change_counts(added: u64, deleted: u64, colors: &ThemeColor) -> Option<gpui_kit::Div> {
    (added > 0 || deleted > 0).then(|| {
        div()
            .flex()
            .flex_none()
            .gap_1()
            .when(added > 0, |row| row.child(div().text_color(colors.success).child(format!("+{added}"))))
            .when(deleted > 0, |row| row.child(div().text_color(colors.danger).child(format!("−{deleted}"))))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_scale_to_the_largest_file_and_keep_small_sides_visible() {
        assert_eq!(bar_lengths(0, 0, 0), (rems(0.), rems(0.)));
        assert_eq!(bar_lengths(200, 0, 200), (rems(3.), rems(0.)));
        assert_eq!(bar_lengths(50, 100, 200), (rems(0.75), rems(1.5)));
        assert_eq!(bar_lengths(1, 0, 100_000), (rems(0.25), rems(0.)));
        assert_eq!(bar_lengths(0, u64::MAX, u64::MAX), (rems(0.), rems(3.)));
    }
}
