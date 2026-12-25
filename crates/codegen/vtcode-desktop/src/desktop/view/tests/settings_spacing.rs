use super::super::{row_description, settings_group_box, settings_group_box_untitled, settings_row};
use super::*;
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::*;
use gpui_kit::{Context, IntoElement, Render, TestSupportExt, Window, div};

/// Probe mounting one settings row plus its title and description in
/// isolation, so the title/description gap contract is asserted on rendered
/// geometry rather than builder source. Short single-line copy keeps every
/// lane on one line at any probe width.
struct SettingsRowSpacingProbe;

impl Render for SettingsRowSpacingProbe {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(div().id("probe-row").test_support().child(settings_row(
                "Interface language",
                "Applies immediately",
                div(),
                &colors,
            )))
            .child(
                div()
                    .id("probe-title")
                    .test_support()
                    .child(row_title("Interface language", &colors)),
            )
            .child(
                div()
                    .id("probe-description")
                    .test_support()
                    .child(row_description("Applies immediately", &colors)),
            )
            .child(div().id("probe-row-empty").test_support().child(settings_row(
                "Interface language",
                "",
                div(),
                &colors,
            )))
            .child(
                div().id("probe-gap-group").test_support().child(
                    settings_group_box("Probe group", &colors)
                        .child(div().id("probe-gap-first").test_support().w_full().h(px(12.)))
                        .child(div().id("probe-gap-second").test_support().w_full().h(px(12.))),
                ),
            )
            .child(div().id("probe-padding-group").test_support().child(
                settings_group_box_untitled().child(div().id("probe-padding-child").test_support().w_full().h(px(12.))),
            ))
            .child(
                div().id("probe-footer-group").test_support().child(
                    settings_group_box_untitled()
                        .intro(div().id("probe-footer-title").test_support().child("Footnote group"))
                        .child(div().id("probe-footer-body").test_support().w_full().h(px(12.)))
                        .footer(div().id("probe-footer-note").test_support().child("Supporting copy")),
                ),
            )
            .child(div().w(gpui_kit::rems(18.)).child(settings_row(
                "Interface language",
                "Applies immediately",
                div().id("probe-wrap-fits").test_support().w(gpui_kit::rems(7.)).h_8(),
                &colors,
            )))
            .child(
                div()
                    .id("probe-wrap-row")
                    .test_support()
                    .w(gpui_kit::rems(18.))
                    .child(settings_row(
                        "Interface language",
                        "Applies immediately",
                        div().id("probe-wrap-control").test_support().w(gpui_kit::rems(9.)).h_8(),
                        &colors,
                    )),
            )
            .child(div().id("probe-align-row").test_support().child(settings_row(
                "Interface language",
                "Applies immediately",
                div().id("probe-align-control").test_support().w_16().h_8(),
                &colors,
            )))
    }
}

fn open_spacing_probe(cx: &mut TestAppContext) -> AnyWindowHandle {
    cx.update(gpui_kit::init);
    let (window, _probe) = open_window_sync(
        cx,
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(640.), px(480.))))),
            ..Default::default()
        },
        |_, cx| cx.new(|_| SettingsRowSpacingProbe),
    );
    window
}

#[gpui_kit::test]
fn settings_row_separates_title_from_description(cx: &mut TestAppContext) {
    let window = open_spacing_probe(cx);
    // Asymmetric extremes: the smallest and largest UI base sizes must both
    // keep a positive gap, not just the default.
    for base_size in [14., 24.] {
        cx.update(|cx| {
            Theme::update(cx, |theme| {
                theme.font_size = px(base_size);
            });
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let row = window.find("probe-row").bounds().size.height;
            let title = window.find("probe-title").bounds().size.height;
            let description = window.find("probe-description").bounds().size.height;
            assert!(
                row > title + description,
                "the row ({row:?}) must be taller than title ({title:?}) + description ({description:?}) at {base_size}px"
            );
            let row_empty = window.find("probe-row-empty").bounds().size.height;
            assert_eq!(
                row_empty, title,
                "an empty description adds no dead gap: row ({row_empty:?}) must equal title ({title:?}) at {base_size}px"
            );
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn settings_row_title_outweighs_description(cx: &mut TestAppContext) {
    let window = open_spacing_probe(cx);
    // A field label and its help text must not read as the same tier: the
    // title is one size step larger so hierarchy survives at both the
    // smallest and largest UI base sizes, not just the default.
    for base_size in [14., 24.] {
        cx.update(|cx| {
            Theme::update(cx, |theme| {
                theme.font_size = px(base_size);
            });
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let title = window.find("probe-title").bounds().size.height;
            let description = window.find("probe-description").bounds().size.height;
            assert!(
                title > description,
                "row title ({title:?}) must render taller than its description ({description:?}) at {base_size}px"
            );
        })
        .unwrap();
    }
}

/// Runs `check` on the probe at the smallest and largest UI base sizes.
fn at_both_font_sizes(cx: &mut TestAppContext, check: impl Fn(&mut Window, f32)) {
    let window = open_spacing_probe(cx);
    for base_size in [14., 24.] {
        cx.update(|cx| Theme::update(cx, |theme| theme.font_size = px(base_size)));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            check(window, base_size);
        })
        .unwrap();
    }
}

/// Rows sit two `gap_3` steps apart with a 1px rule between them.
#[gpui_kit::test]
fn settings_rows_are_separated_by_a_ruled_gap(cx: &mut TestAppContext) {
    at_both_font_sizes(cx, |window, base_size| {
        let first = window.find("probe-gap-first").bounds();
        let second = window.find("probe-gap-second").bounds();
        let gap = second.top() - first.bottom();
        assert!((gap - px(base_size * 1.5 + 1.)).abs() < px(0.5), "gap={gap:?} at {base_size}px");
    });
}

/// A group is flat: title, rows and footer share the page's own edges.
#[gpui_kit::test]
fn settings_group_adds_no_inset(cx: &mut TestAppContext) {
    at_both_font_sizes(cx, |window, base_size| {
        let group = window.find("probe-padding-group").bounds();
        assert_eq!(window.find("probe-padding-child").bounds(), group, "at {base_size}px");
        let left = window.find("probe-footer-group").bounds().left();
        let body = window.find("probe-footer-body").bounds();
        let note = window.find("probe-footer-note").bounds();
        assert_eq!((window.find("probe-footer-title").bounds().left(), body.left(), note.left()), (left, left, left));
        assert!(note.top() > body.bottom());
    });
}

/// A short control beside two lines of text sits midway between the rules.
#[gpui_kit::test]
fn settings_row_centers_its_control(cx: &mut TestAppContext) {
    at_both_font_sizes(cx, |window, base_size| {
        let row = window.find("probe-align-row").bounds();
        let control = window.find("probe-align-control").bounds();
        assert!((control.center().y - row.center().y).abs() <= px(1.), "{control:?} in {row:?} at {base_size}px");
        assert_eq!(control.right(), row.right());
    });
}

/// A control that leaves the text too little room drops to its own line.
#[gpui_kit::test]
fn settings_row_wraps_only_when_the_text_is_squeezed(cx: &mut TestAppContext) {
    at_both_font_sizes(cx, |window, base_size| {
        let row = window.find("probe-wrap-row").bounds();
        let below = window.find("probe-wrap-control").bounds();
        assert_eq!(below.left(), row.left(), "at {base_size}px");
        let beside = window.find("probe-wrap-fits").bounds();
        assert!(beside.left() > row.left() + px(base_size * 10.), "{beside:?} at {base_size}px");
    });
}

/// A select fills its parent, so it must be held on the title's line.
#[gpui_kit::test]
fn notification_controls_share_the_trailing_edge(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        select_settings_category(window, 5, cx);
        let toggle = window.find("notifications-enabled").bounds();
        let select = window.find("turn-completion-select").bounds();
        assert_eq!(select.right(), toggle.right(), "select={select:?} toggle={toggle:?}");
        // Rows of two text lines are equally tall, unless a control wrapped.
        let next = window.find("notifications-permission").bounds();
        let (above, below) = (select.center().y - toggle.center().y, next.center().y - select.center().y);
        assert!((above - below).abs() <= px(1.), "select wrapped: {above:?} above, {below:?} below");
    })
    .unwrap();
}

#[gpui_kit::test]
fn appearance_sections_keep_order_air_and_narrow_containment(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        // Asymmetric row heights: title-only family rows, title+description
        // size rows, and the code preview must stack in strict order.
        let ui_font = window.find("choose-ui-font").bounds();
        let code_font = window.find("choose-code-font").bounds();
        let ui_size = window.find("font-ui-value").bounds();
        let code_size = window.find("font-code-value").bounds();
        let preview = window.find("appearance-code-preview").bounds();
        for (upper, lower, name) in [
            (ui_font, code_font, "ui-font/code-font"),
            (code_font, ui_size, "code-font/ui-size"),
            (ui_size, code_size, "ui-size/code-size"),
            (code_size, preview, "code-size/preview"),
        ] {
            assert!(
                upper.origin.y + upper.size.height <= lower.origin.y + px(1.),
                "{name} rows must not overlap: upper={upper:?} lower={lower:?}"
            );
        }
        let typography = window.find("appearance-typography-group").bounds();
        let language = window.find("appearance-language-group").bounds();
        let typography_bottom = typography.origin.y + typography.size.height;
        assert!(
            typography_bottom <= language.origin.y + px(1.),
            "typography and language sections must not touch: typography={typography:?} language={language:?}"
        );
        let section_gap = language.origin.y - typography_bottom;
        assert!(section_gap >= px(20.), "sections keep air between them (section-scale gap): gap={section_gap:?}");
    })
    .unwrap();

    // Narrow viewports stack the nav above the content; groups (including
    // the typography code preview) must stay inside the content spine
    // instead of overflowing it.
    cx.simulate_window_resize(window, size(px(600.), px(700.)));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let content = window.find("settings-content").bounds();
        let content_right = content.origin.x + content.size.width;
        for id in [
            "appearance-typography-group",
            "appearance-language-group",
            "appearance-files-group",
        ] {
            let bounds = window.find(id).bounds();
            assert!(
                bounds.origin.x + bounds.size.width <= content_right + px(1.),
                "{id} must stay inside the narrow content: bounds={bounds:?} content={content:?}"
            );
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn status_bar_long_labels_shrink_instead_of_pushing_siblings_out(cx: &mut TestAppContext) {
    // GPUI's flex layout already releases a truncating label's minimum width
    // inside the status bar's `min_w_0` rows, so long workspace/branch/model
    // copy ellipsizes instead of swallowing its siblings. Pin that contract at
    // both font-size extremes: a future tier change must not reintroduce the
    // CSS-style nowrap overflow the style guide warns about.
    let (window, view) = open_desktop_sized(cx, 600., 560.);
    view.update(cx, |view, cx| {
        view.preferences.show_status_bar = true;
        view.workspace = Some(PathBuf::from(format!("/projects/{}", "w".repeat(160))));
        view.git_branch = Some("feature/an-extremely-long-branch-name-that-never-ends".to_string());
        let mut config = runtime_options_config();
        config.provider = "provider-with-a-very-long-name".to_string();
        config.model = "model-with-a-very-long-name".to_string();
        view.configuration = Some(config);
        cx.notify();
    });
    for base_size in [14., 24.] {
        cx.update(|cx| {
            Theme::update(cx, |theme| {
                theme.font_size = px(base_size);
            });
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let bar = window.find("status-bar").bounds();
            let bar_right = bar.origin.x + bar.size.width;
            for id in [
                "status-bar-workspace",
                "status-bar-branch",
                "status-bar-sandbox",
                "status-bar-provider-model",
            ] {
                let bounds = window.find(id).bounds();
                assert!(
                    bounds.origin.x >= bar.origin.x - px(1.)
                        && bounds.origin.x + bounds.size.width <= bar_right + px(1.),
                    "{id} must shrink inside the status bar at {base_size}px: bounds={bounds:?}, bar={bar:?}"
                );
            }
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn settings_panel_spans_the_center_container_while_other_routes_stay_inset(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        let panel = window.find("settings-panel").bounds();
        let gutter = window.find("route-page-gutter").bounds();
        assert_eq!(panel.origin.x, gutter.origin.x, "settings reaches the leading center edge: {panel:?} {gutter:?}");
        assert_eq!(panel.right(), gutter.right(), "settings reaches the trailing center edge: {panel:?} {gutter:?}");

        // Asymmetric comparison: the shared centered container must still
        // inset the other routes, so the full-width change is settings-only.
        view.update(cx, |view, cx| view.open_thread_browser(window, cx));
        window.render_frame(cx);
        let browser = window.find("thread-browser").bounds();
        assert!(browser.origin.x > gutter.origin.x, "browser keeps its leading inset: {browser:?} {gutter:?}");
        assert!(browser.right() < gutter.right(), "browser keeps its trailing inset: {browser:?} {gutter:?}");
    })
    .unwrap();
}

#[gpui_kit::test]
fn settings_container_and_sections_keep_horizontal_air(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
    })
    .unwrap();
    // Asymmetric extremes: panel insets, divider gaps, and section padding
    // are rem-based, so they must hold at the smallest and largest UI base
    // sizes, not just the default.
    for base_size in [14., 24.] {
        cx.update(|cx| {
            Theme::update(cx, |theme| {
                theme.font_size = px(base_size);
            });
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let panel = window.find("settings-panel").bounds();
            let title = window.find("settings-title").bounds();
            // Wide viewports host the Kit container: the sidebar rows and
            // the full-width typography group proxy the legacy nav and
            // content edges (Kit exposes no stable full-height content
            // id, so the bottom inset has no equivalent here).
            let sidebar_row = window.find("0-0").bounds();
            let group = window.find("appearance-typography-group").bounds();
            let panel_right = panel.origin.x + panel.size.width;
            // Panel insets at `px_4` (1rem): sidebar and content sit one
            // panel step inside the panel.
            let inset = base_size - 1.;
            assert!(
                sidebar_row.origin.x - panel.origin.x >= px(inset),
                "sidebar keeps a panel-scale leading inset at {base_size}px: row={sidebar_row:?} panel={panel:?}"
            );
            assert!(
                title.origin.x - panel.origin.x >= px(inset),
                "title keeps a panel-scale leading inset at {base_size}px: title={title:?} panel={panel:?}"
            );
            assert!(
                panel_right - (group.origin.x + group.size.width) >= px(inset),
                "content keeps a panel-scale trailing inset at {base_size}px: group={group:?} panel={panel:?}"
            );
            // The Kit sidebar sits beside the hosted content instead of
            // overlapping it.
            assert!(
                sidebar_row.origin.x + sidebar_row.size.width <= group.origin.x + px(1.),
                "sidebar sits beside content at {base_size}px: row={sidebar_row:?} group={group:?}"
            );
            // Groups are flat, so a full-width row meets both group edges.
            let preview = window.find("appearance-code-preview").bounds();
            assert_eq!(
                (preview.left(), preview.right()),
                (group.left(), group.right()),
                "row spans its group at {base_size}px"
            );
        })
        .unwrap();
    }
}

/// A UI font-size change rescales the window rem, so the Kit surface radius
/// tokens must be rebuilt in the same `Theme::update` that sets the font size.
/// Otherwise Kit popovers keep the old pixel radii while the app surfaces
/// around them zoom, breaking the concentric tier contract at 14px and 24px.
#[gpui_kit::test]
fn typography_changes_rescale_kit_radius_tokens(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop_sized(cx, 1200., 800.);
    for size in [14_u8, 16, 24] {
        view.update(cx, |view, cx| {
            view.preferences.ui_font_size = Some(size);
            view.apply_typography(cx);
        });
        cx.update(|cx| {
            let theme = cx.theme();
            let rem = px(f32::from(size));
            assert_eq!(theme.font_size, rem, "font size at {size}px");
            assert_eq!(theme.radius, gpui_kit::rems(0.5).to_pixels(rem), "base radius at {size}px");
            assert_eq!(theme.radius_lg, gpui_kit::rems(0.75).to_pixels(rem), "large radius at {size}px");
        });
    }
}

/// Every size stepper reads minus, value, plus, and both share one column.
#[gpui_kit::test]
fn font_size_steppers_share_one_column(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            // One and two digits, the widest difference the range allows.
            view.preferences
                .set_code_font_size(view.theme_mode, crate::desktop::preferences::MIN_CODE_FONT_SIZE);
            view.open_settings(window, cx);
        });
        window.render_frame(cx);
        let column = |key: &str| ["0", "value", "1"].map(|part| window.find(format!("font-{key}-{part}")).bounds());
        let (ui, code) = (column("ui"), column("code"));
        for [minus, value, plus] in [ui, code] {
            assert!(minus.right() <= value.left() && value.right() <= plus.left(), "{minus:?} {value:?} {plus:?}");
        }
        for (upper, lower) in ui.iter().zip(&code) {
            assert_eq!((upper.left(), upper.right()), (lower.left(), lower.right()));
        }
    })
    .unwrap();
}

/// Switches sit on the trailing edge on every page, not beside their label.
#[gpui_kit::test]
fn accessibility_switches_share_the_trailing_edge(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        select_settings_category(window, 2, cx);
        let card = window.find("accessibility-display-group").bounds();
        let status_bar = window.find("show-status-bar").bounds();
        let contrast = window.find("high-contrast").bounds();
        assert_eq!(status_bar.right(), contrast.right());
        assert!(status_bar.left() > card.center().x, "switch={status_bar:?} card={card:?}");
    })
    .unwrap();
}
