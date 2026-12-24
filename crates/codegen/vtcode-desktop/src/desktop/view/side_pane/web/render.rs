//! How the Browser tab looks.

use super::super::super::web_pane_state::PageWidth;
use super::*;
use gpui_kit::component::input::Input;

type Choice = fn(&mut DesktopView, &mut Window, &mut Context<DesktopView>);

impl DesktopView {
    pub(in crate::desktop::view::side_pane) fn render_web_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.close_page_of_other_store();
        // Once the page is large, it stays that way until it is made small.
        self.web_pane.small = false;
        let shown = self.web_pane.status.url.is_some();
        let native = self.web_pane.live.as_ref().filter(|_| shown).map(|live| live.native.clone());
        let content = match native {
            Some(native) => self.render_web_page(native, cx),
            None => self.render_web_empty(cx),
        };
        div()
            .id("side-pane-browser")
            .test_support()
            .track_focus(&self.side_pane.content_focus)
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(self.render_web_toolbar(cx))
            .child(pane_divider("web-toolbar-divider", false, &cx.theme().colors))
            .children(self.render_agent_strip("web-stop-agent", cx))
            .children(self.render_web_notice(cx))
            .child(content)
            .into_any_element()
    }

    fn render_web_page(&self, native: NativeView, cx: &mut Context<Self>) -> AnyElement {
        if let Some(live) = &self.web_pane.live {
            live.page.set_layout(None);
        }
        div()
            .id("web-page")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(self.web_pane.status.title.clone())
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .justify_center()
            .bg(cx.theme().colors.muted)
            .child(
                div()
                    .relative()
                    .size_full()
                    .when_some(self.web_pane.width.pixels(), |page, width| page.max_w(px(width)))
                    .child(native)
                    .children(self.render_agent_cursor(cx)),
            )
            .into_any_element()
    }

    fn render_web_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let status = &self.web_pane.status;
        let button = |id: &'static str, icon: IconName, label: String| {
            desktop_ghost_button(id)
                .icon(icon)
                .small()
                .accessibility_label(label.clone())
                .tooltip(label)
        };
        let loading = self.web_pane.loading();
        let (icon, label) = if loading {
            (IconName::X, rust_i18n::t!("app.web_pane.stop").to_string())
        } else {
            (IconName::RefreshCw, rust_i18n::t!("app.web_pane.reload").to_string())
        };
        div()
            .id("web-toolbar")
            .test_support()
            .flex_shrink_0()
            .w_full()
            .flex()
            .items_center()
            .gap_1()
            .p_2()
            .child(
                button("web-back", IconName::ArrowLeft, rust_i18n::t!("app.web_pane.back").to_string())
                    .desktop_disabled(!status.can_go_back)
                    .on_click(cx.listener(|view, _, _, cx| view.step_web_page(false, cx))),
            )
            .child(
                button("web-forward", IconName::ArrowRight, rust_i18n::t!("app.web_pane.forward").to_string())
                    .desktop_disabled(!status.can_go_forward)
                    .on_click(cx.listener(|view, _, _, cx| view.step_web_page(true, cx))),
            )
            .child(
                button("web-reload", icon, label)
                    .desktop_disabled(!loading && status.url.is_none())
                    .on_click(cx.listener(|view, _, _, cx| view.reload_or_stop_web_page(cx))),
            )
            .child(
                Input::new(&self.web_pane.address)
                    .flex_1()
                    .min_w_0()
                    .small()
                    .aria_label(rust_i18n::t!("app.web_pane.address").to_string())
                    .prefix(Icon::new(IconName::Globe).small()),
            )
            .child(
                button("web-minimize", IconName::PictureInPicture2, rust_i18n::t!("app.web_pane.minimize").to_string())
                    .desktop_disabled(status.url.is_none() && !loading)
                    .on_click(cx.listener(|view, _, window, cx| view.minimize_web_page(window, cx))),
            )
            .child(self.render_web_menu(cx))
            .into_any_element()
    }

    fn render_web_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let label = rust_i18n::t!("app.web_pane.menu").to_string();
        let view = cx.entity().downgrade();
        let no_page = self.web_pane.status.url.is_none();
        let (width, links) = (self.web_pane.width, !self.preferences.open_links_outside);
        let cookies = KeepCookies::from_saved(self.preferences.browser_cookies.as_deref());
        desktop_ghost_button("web-menu")
            .icon(IconName::Ellipsis)
            .small()
            .accessibility_label(label.clone())
            .tooltip(label)
            .dropdown_menu(move |menu, window, cx| {
                let item = |label: String, choice: Choice| {
                    let view = view.clone();
                    PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let _updated = view.update(cx, |view, cx| choice(view, window, cx));
                    })
                };
                let (width_view, cookie_view) = (view.clone(), view.clone());
                menu.item(
                    item(rust_i18n::t!("app.web_pane.copy_link").to_string(), |view, window, cx| {
                        if let Some(url) = &view.web_pane.status.url {
                            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(url.as_str().to_owned()));
                            crate::desktop::notifications::copied_to_clipboard(window, cx);
                        }
                    })
                    .disabled(no_page),
                )
                .item(
                    item(rust_i18n::t!("app.web_pane.open_externally").to_string(), |view, _, cx| {
                        if let Some(url) = &view.web_pane.status.url {
                            cx.open_url(url.as_str());
                        }
                    })
                    .disabled(no_page),
                )
                .item(
                    item(rust_i18n::t!("app.web_pane.save_screenshot").to_string(), |view, window, cx| {
                        view.save_web_screenshot(window, cx);
                    })
                    .disabled(no_page),
                )
                .separator()
                .submenu(rust_i18n::t!("app.web_pane.width").to_string(), window, cx, move |menu, _, _| {
                    PageWidth::ALL.into_iter().fold(menu, |menu, choice| {
                        let view = width_view.clone();
                        menu.item(PopupMenuItem::new(choice.label()).checked(choice == width).on_click(
                            move |_, _, cx| {
                                let _updated = view.update(cx, |view, cx| {
                                    view.web_pane.width = choice;
                                    cx.notify();
                                });
                            },
                        ))
                    })
                })
                .submenu(rust_i18n::t!("app.web_pane.keep_cookies").to_string(), window, cx, move |menu, _, _| {
                    KeepCookies::ALL.into_iter().fold(menu, |menu, choice| {
                        let view = cookie_view.clone();
                        menu.item(PopupMenuItem::new(choice.label()).checked(choice == cookies).on_click(
                            move |_, window, cx| {
                                let _updated = view.update(cx, |view, cx| view.set_keep_cookies(choice, window, cx));
                            },
                        ))
                    })
                })
                .item(
                    item(rust_i18n::t!("app.web_pane.links_in_app").to_string(), |view, _, cx| {
                        view.toggle_links_in_app(cx);
                    })
                    .checked(links),
                )
                .separator()
                .item(item(rust_i18n::t!("app.web_pane.clear").to_string(), |view, window, cx| {
                    view.confirm_clear_browsing_data(window, cx);
                }))
            })
            .anchor(Anchor::TopRight)
            .into_any_element()
    }

    fn render_web_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notice = self.web_pane.notice?;
        let retry = notice.can_retry().then(|| {
            desktop_secondary_button("web-retry")
                .label(rust_i18n::t!("app.web_pane.retry").to_string())
                .small()
                .on_click(cx.listener(|view, _, window, cx| view.retry_web_page(window, cx)))
        });
        Some(
            div()
                .flex_shrink_0()
                .p_2()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().child(warning_alert(
                    "web-notice",
                    notice.message(),
                    &cx.theme().colors,
                )))
                .children(retry)
                .into_any_element(),
        )
    }

    fn render_web_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.web_pane.loading() {
            return div()
                .id("web-loading")
                .test_support()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(shimmer_label(
                    "web-loading-label",
                    rust_i18n::t!("app.web_pane.loading").to_string(),
                    themes::muted_text(&cx.theme().colors),
                    cx,
                ))
                .into_any_element();
        }
        let servers = self.running_local_servers();
        div()
            .id("web-empty")
            .test_support()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .p_4()
            .child(empty_state(
                rust_i18n::t!("app.web_pane.empty_title").to_string(),
                rust_i18n::t!("app.web_pane.empty_description").to_string(),
                SidePaneTab::Browser.icon(),
            ))
            .children(servers.into_iter().map(|url| {
                let name = url.origin().to_string();
                desktop_secondary_button(format!("web-server-{name}"))
                    .label(name)
                    .small()
                    .on_click(cx.listener(move |view, _, window, cx| view.open_web_page(url.clone(), window, cx)))
            }))
            .into_any_element()
    }
}
