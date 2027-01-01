//! Flat settings groups, rows, and their label tiers.

use super::*;

/// One titled run of settings rows, drawn flat on the page: a hairline between
/// rows carries the structure, so a page never reads as boxes inside boxes.
///
/// Each `.child(...)` is one row and gets a rule above it, except the first.
/// Help text and toolbars that belong to the whole group go in `.intro(...)`,
/// which adds no rule.
#[derive(IntoElement, Default)]
pub(in crate::desktop::view) struct SettingsGroup {
    title: Option<AnyElement>,
    intro: Vec<AnyElement>,
    rows: Vec<AnyElement>,
    footer: Option<AnyElement>,
}

impl SettingsGroup {
    pub(in crate::desktop::view) fn intro(mut self, element: impl IntoElement) -> Self {
        self.intro.push(element.into_any_element());
        self
    }

    /// Small print after the last row.
    pub(in crate::desktop::view) fn footer(mut self, element: impl IntoElement) -> Self {
        self.footer = Some(element.into_any_element());
        self
    }
}

impl ParentElement for SettingsGroup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.rows.extend(elements);
    }
}

impl RenderOnce for SettingsGroup {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.theme().colors;
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .children(self.title)
            .children(self.intro)
            .children(self.rows.into_iter().enumerate().map(|(index, row)| {
                div()
                    .w_full()
                    .min_w_0()
                    .when(index > 0, |lane| lane.border_t_1().border_color(themes::soft_edge_color(&colors)).pt_3())
                    .child(row)
            }))
            .children(
                self.footer
                    .map(|footer| div().text_xs().text_color(themes::muted_text(&colors)).child(footer)),
            )
    }
}

/// A [`SettingsGroup`] under its own heading.
pub(in crate::desktop::view) fn settings_group_box(
    title: impl Into<gpui_kit::SharedString>,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> SettingsGroup {
    SettingsGroup {
        title: Some(group_box_title(title, colors).into_any_element()),
        ..SettingsGroup::default()
    }
}

/// A [`SettingsGroup`] for rows the page title, or the only row, already names.
pub(in crate::desktop::view) fn settings_group_box_untitled() -> SettingsGroup {
    SettingsGroup::default()
}

/// One settings row: title and description stacked left, a control pinned
/// right and centered on the whole text block, so every control in a group sits
/// midway between its rules. The row wraps so the control drops below the text
/// in narrow pages.
pub(in crate::desktop::view) fn settings_row(
    title: impl Into<gpui_kit::SharedString>,
    description: impl Into<gpui_kit::SharedString>,
    control: impl IntoElement,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> impl IntoElement {
    let description = description.into();
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .min_w(themes::layout::settings::ROW_TEXT_MIN_WIDTH)
                .flex_1()
                .flex()
                .flex_col()
                .gap_1()
                .child(row_title(title, colors))
                .when(!description.is_empty(), |text| text.child(row_description(description, colors))),
        )
        // Selects fill their parent, which would push them to a line of their
        // own; a lane that hugs its content keeps them on the title's line.
        .child(div().flex_shrink_0().max_w_full().child(control))
}

/// Settings-row title: one step below group headings, medium at primary
/// foreground so it reads as the field's label rather than its help text.
/// Weight and size carry the tier, so the description can keep its bright
/// secondary tone without the two lines collapsing into one.
pub(in crate::desktop::view) fn row_title(
    text: impl Into<gpui_kit::SharedString>,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> impl IntoElement {
    div().text_sm().font_medium().text_color(colors.foreground).child(text.into())
}

/// Settings-row description: one size below the title, set in the brighter
/// secondary ramp so small muted copy stays readable on every fill. The size
/// step keeps help text from masquerading as the label on the same line.
pub(in crate::desktop::view) fn row_description(
    text: impl Into<gpui_kit::SharedString>,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> impl IntoElement {
    div().text_xs().text_color(themes::muted_text(colors)).child(text.into())
}

/// Trailing settings toggle: the row title already names the setting, so the
/// control renders the switch alone and keeps the title as its accessible
/// name (Kit Settings parity: fields inherit their setting's title). The
/// row's trailing pin keeps every toggle on one spine with no label lane.
pub(in crate::desktop::view) fn settings_switch(
    id: impl Into<gpui_kit::ElementId>,
    label: impl Into<gpui_kit::SharedString>,
    checked: bool,
    on_click: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    gpui_kit::component::switch::Switch::new(id)
        .flex_shrink_0()
        .checked(checked)
        .accessibility_label(label.into())
        .cursor_pointer()
        .on_click(on_click)
}

/// A whole row for one plain on/off setting: the name on the left, the switch
/// on the shared trailing spine.
pub(in crate::desktop::view) fn settings_switch_row(
    id: impl Into<gpui_kit::ElementId>,
    title: impl Into<gpui_kit::SharedString>,
    description: impl Into<gpui_kit::SharedString>,
    checked: bool,
    colors: &gpui_kit::component::theme::ThemeColor,
    on_click: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let title = title.into();
    settings_row(title.clone(), description, settings_switch(id, title, checked, on_click), colors)
}
