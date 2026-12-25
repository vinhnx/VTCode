//! Compile-time and style-level guards for shared desktop design-system rules.

use super::*;
use crate::desktop::themes;
use crate::desktop::view::components::DesktopTagExt;
use gpui_kit::component::tag::Tag;

#[test]
fn compact_tags_use_the_12px_type_floor() {
    let mut tag = Tag::secondary().small_floor();
    assert_eq!(tag.text_style().font_size, Some(gpui_kit::rems(0.75).into()));
}

#[gpui_kit::test]
fn segmented_choice_paints_capsules_at_both_ends_and_zoom_levels(cx: &mut TestAppContext) {
    use gpui_kit::component::theme::Theme;

    let (window, view) = open_desktop_sized(cx, 1280., 1100.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        select_settings_category(window, SettingsTab::Accessibility, cx);
        scroll_settings_into_view(window, "reduced-motion-tabs", cx);
    })
    .unwrap();
    settle_fade_animations(cx);
    for (theme_id, base_size) in [
        (themes::SYSTEM_LIGHT_ID, 14.),
        (themes::SYSTEM_LIGHT_ID, 16.),
        (themes::SYSTEM_DARK_ID, 24.),
    ] {
        cx.update(|cx| {
            let _mode = themes::apply_by_id(theme_id, None, cx);
            Theme::update(cx, |theme| theme.font_size = px(base_size));
        });
        cx.update_window(window, |_, window, cx| {
            scroll_settings_into_view(window, "reduced-motion-tabs", cx);
            for (key, selected) in [("home", 0), ("end", 2)] {
                view.read(cx).appearance_controls.motion_choice_focus.clone().focus(window, cx);
                window.press(key, cx);
                cx.set_reduce_motion(true);
                window.render_frame(cx);
                window.render_frame(cx);
                let wrapper = window.find("reduced-motion-tabs").bounds().scale(window.scale_factor());
                let tab = window
                    .within("reduced-motion-tabs")
                    .find(selected)
                    .bounds()
                    .scale(window.scale_factor());
                let content = window
                    .within("reduced-motion-tabs")
                    .within(selected)
                    .find("tab-content")
                    .bounds()
                    .scale(window.scale_factor());
                let track_color = themes::segmented_capsule_track(&cx.theme().colors);
                let pill_color = cx.theme().colors.tab_bar_segmented;
                let quads = window.painted_quads();
                let track = quads
                    .iter()
                    .find(|quad| {
                        quad.background == track_color.into()
                            && quad.bounds.contains(&wrapper.center())
                            && (quad.bounds.size.width.0 - wrapper.size.width.0).abs() <= 2. * window.scale_factor()
                            && quad.corner_radii.top_left.0 > 0.
                    })
                    .expect("segmented track must paint");
                let pill = quads
                    .iter()
                    .find(|quad| {
                        quad.background == pill_color.into()
                            && quad.bounds.contains(&tab.center())
                            && quad.bounds.size.width.0 <= tab.size.width.0 + 2. * window.scale_factor()
                            && quad.bounds.size.height.0 <= tab.size.height.0
                            && quad.corner_radii.top_left.0 > 0.
                    })
                    .expect("selected segment must paint");
                let expected_line_height = base_size * 0.875 * 1.25 * window.scale_factor();
                assert!(
                    content.size.height.0 + 0.5 >= expected_line_height,
                    "the clipped label container must fit its line box at {base_size}px: {content:?}"
                );
                assert!(
                    (pill.bounds.size.height.0 - content.size.height.0).abs() <= window.scale_factor()
                        && (pill.bounds.center().y.0 - content.center().y.0).abs() <= window.scale_factor(),
                    "the selected indicator must match its label container: pill={pill:?}, content={content:?}"
                );
                assert!(
                    (tab.size.height.0 - base_size * 1.5 * window.scale_factor()).abs() <= window.scale_factor(),
                    "the tab height must follow UI zoom at {base_size}px: {tab:?}"
                );
                for (name, quad) in [("track", track), ("pill", pill)] {
                    assert!(
                        quad.corner_radii.top_left.0 >= quad.bounds.size.height.0 / 2.
                            && quad.corner_radii.top_right.0 >= quad.bounds.size.height.0 / 2.,
                        "{name} must be a capsule at {base_size}px, selected={selected}: {quad:?}"
                    );
                }
                assert!(wrapper.contains(&tab.center()), "selected tab stays inside the track");
            }
        })
        .unwrap();
    }
}
