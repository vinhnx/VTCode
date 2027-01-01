//! Browser tab: one live page beside the conversation.
//!
//! The page is untrusted, and `desktop::browser` bounds what it can reach. This
//! module turns the user's actions into page calls and page events into state.
//! Opening the tab, or restoring it at launch, loads nothing.

use super::super::web_pane_state::{CookieScope, KeepCookies, LivePage, WebNotice, session_store};
use super::*;
use crate::desktop::browser::{self, BrowserPage, CookieStore, PageEvent};
use crate::desktop::markdown::WebLinksInApp;
use anyhow::Context as _;
use futures::StreamExt as _;
use gpui_kit::NativeView;
use objc2::MainThreadMarker;
use vtcode_browser_policy::PageUrl;

mod render;

/// Pages can report changes in a tight loop. One update per frame is enough.
const EVENT_INTERVAL: Duration = Duration::from_millis(16);

/// The guards a page needs, ready before the page exists.
type Guards = (browser::Egress, objc2::rc::Retained<objc2_web_kit::WKContentRuleList>);

impl DesktopView {
    /// Follow a link from the conversation. An address the browser may not show
    /// goes to the default browser, as every link does while the setting is off.
    pub(in crate::desktop::view) fn open_web_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        match PageUrl::parse(url) {
            Ok(url) if !self.modal_open() => {
                self.expand_web_page(window, cx);
                self.open_web_page(url, window, cx);
            }
            _ => cx.open_url(url),
        }
    }

    pub(in crate::desktop::view) fn open_typed_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.web_pane.address.read(cx).value().to_string();
        if typed.trim().is_empty() {
            return;
        }
        match browser::typed_address(&typed) {
            Ok(url) => {
                self.open_web_page(url, window, cx);
                self.focus_web_pane(window, cx);
            }
            Err(error) => {
                self.web_pane.notice = Some(WebNotice::Address(error));
                cx.notify();
            }
        }
    }

    /// Load `url` because the user asked for it, which takes the page back.
    pub(super) fn open_web_page(&mut self, url: PageUrl, window: &mut Window, cx: &mut Context<Self>) {
        self.take_web_page_back();
        self.load_web_page(url, window, cx);
    }

    /// Load `url` for the user or for an agent that they allowed.
    pub(in crate::desktop::view) fn load_web_page(
        &mut self,
        url: PageUrl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_page_of_other_store();
        self.web_pane.notice = None;
        self.web_pane.requested = Some(url);
        if self.web_pane.live.is_some() {
            self.load_requested_page();
        } else if self.web_pane.starting.is_none() {
            self.start_web_page(window, cx);
        }
        cx.notify();
    }

    fn load_requested_page(&mut self) {
        let (Some(live), Some(url)) = (&self.web_pane.live, &self.web_pane.requested) else {
            return;
        };
        if live.page.load(url).is_err() {
            self.web_pane.notice = Some(WebNotice::Address(vtcode_browser_policy::PageUrlError::Invalid));
        }
    }

    fn cookie_scope(&self) -> CookieScope {
        KeepCookies::from_saved(self.preferences.browser_cookies.as_deref()).scope(self.selected_session_id.as_deref())
    }

    /// Close a page that belongs to another thread's cookies or to an older
    /// choice. Must run before anything uses the page.
    pub(in crate::desktop::view) fn close_page_of_other_store(&mut self) {
        let scope = self.cookie_scope();
        if self.web_pane.scope.as_ref().is_some_and(|used| *used != scope) {
            self.web_pane.close();
        }
    }

    /// A page keeps its store for life, so when the store must change, show the
    /// same address in a new page.
    fn move_page_to_own_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = &self.web_pane;
        let open = pane.live.is_some() || pane.starting.is_some();
        let (address, small) = (pane.requested.clone().or_else(|| pane.status.url.clone()), pane.small);
        self.close_page_of_other_store();
        if let Some(url) = address.filter(|_| open && self.web_pane.scope.is_none()) {
            self.open_web_page(url, window, cx);
            self.web_pane.small = small;
        }
    }

    /// A thread without an id keeps its cookies in memory. It has an id now, so
    /// its page moves along. A page of an earlier thread does not.
    pub(in crate::desktop::view) fn keep_page_of_new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.web_pane.scope == Some(CookieScope::Memory) {
            self.move_page_to_own_store(window, cx);
        }
    }

    fn cookie_store(&mut self, scope: &CookieScope, mtm: MainThreadMarker) -> CookieStore {
        match scope {
            CookieScope::Memory => self.web_pane.memory.get_or_insert_with(|| CookieStore::in_memory(mtm)).clone(),
            CookieScope::Named(name) => CookieStore::named(name, mtm),
        }
    }

    /// Get the guards ready, then show the requested page. Tests have no
    /// WebKit view, so there the page stays on its way.
    fn start_web_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.web_pane.scope = Some(self.cookie_scope());
        self.web_pane.starting = Some(cx.spawn_in(window, async move |view, cx| {
            if cfg!(test) {
                return std::future::pending().await;
            }
            let guards = prepare_guards().await;
            let _updated = view.update_in(cx, |view, window, cx| view.show_web_page(guards, window, cx));
        }));
    }

    fn show_web_page(&mut self, guards: anyhow::Result<Guards>, window: &mut Window, cx: &mut Context<Self>) {
        let live = guards.and_then(|guards| self.build_live_page(guards, window, cx));
        self.web_pane.starting = None;
        match live {
            Ok(live) => {
                live.page.set_controlled(self.agent_has_page());
                self.web_pane.live = Some(live);
                self.load_requested_page();
            }
            // The reason is for a developer; the user can only try again.
            Err(error) => {
                vtcode_commons::diagnostics::stderr(format_args!("the browser could not start: {error:#}"));
                self.web_pane.notice = Some(WebNotice::Setup);
            }
        }
        cx.notify();
    }

    #[expect(unsafe_code, reason = "GPUI takes a platform view by pointer")]
    fn build_live_page(
        &mut self,
        (egress, rules): Guards,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<LivePage> {
        let mtm = MainThreadMarker::new().context("the browser needs the main thread")?;
        let scope = self.web_pane.scope.clone().context("the page was closed")?;
        let store = self.cookie_store(&scope, mtm);
        let (page, mut events) = BrowserPage::new(egress, &rules, &store, mtm)?;
        // SAFETY: the pointer is a live WKWebView, which is an NSView in no
        // hierarchy yet. `LivePage` drops the handle before the page.
        let native = unsafe { NativeView::new(page.view_ptr(), window, cx) }?;
        native.set_background(cx.theme().colors.background, cx);
        // These must work whatever the page does with the keyboard.
        native.reserve_action::<ToggleSidePane>();
        native.reserve_action::<CancelRun>();
        let events = cx.spawn_in(window, async move |view, cx| {
            while let Some(first) = events.next().await {
                let mut batch = vec![first];
                while let Ok(event) = events.try_recv() {
                    if !batch.contains(&event) {
                        batch.push(event);
                    }
                }
                let updated = view.update_in(cx, |view, window, cx| {
                    for event in batch {
                        view.apply_page_event(event, window, cx);
                    }
                });
                if updated.is_err() {
                    return;
                }
                cx.background_executor().timer(EVENT_INTERVAL).await;
            }
        });
        Ok(LivePage { native, page, _events: events })
    }

    pub(in crate::desktop::view) fn apply_page_event(
        &mut self,
        event: PageEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PageEvent::Changed => {
                if let Some(live) = &self.web_pane.live {
                    let status = live.page.status();
                    self.apply_page_status(status, window, cx);
                }
                return;
            }
            PageEvent::Refused(refusal) => self.web_pane.notice = Some(WebNotice::Refused(refusal)),
            // What happened to the page itself matters more.
            PageEvent::FrameRefused(refusal) => {
                let _shown = self.web_pane.notice.get_or_insert(WebNotice::FrameRefused(refusal));
            }
            PageEvent::Failed(failure) => self.web_pane.notice = Some(WebNotice::Failed(failure)),
            PageEvent::Crashed => self.web_pane.notice = Some(WebNotice::Crashed),
            // Only a full-size page can be clicked, so this is on purpose.
            PageEvent::UserInput => self.take_web_page_back(),
        }
        cx.notify();
    }

    pub(in crate::desktop::view) fn apply_page_status(
        &mut self,
        status: browser::PageStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.web_pane.status == status {
            return;
        }
        if status.url != self.web_pane.status.url {
            self.web_pane.notice = None;
            self.web_pane.requested = None;
        }
        self.web_pane.status = status;
        self.show_web_address(window, cx);
        cx.notify();
    }

    /// Put the address of the page on screen in the field, unless the user is
    /// typing there.
    pub(in crate::desktop::view) fn show_web_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = &self.web_pane.address;
        if address.focus_handle(cx).is_focused(window) {
            return;
        }
        // Until the first page is shown there is nothing to mistake it for.
        let shown = self.web_pane.status.url.as_ref().or(self.web_pane.requested.as_ref());
        let shown = shown.map(|url| url.as_str().to_owned()).unwrap_or_default();
        if address.read(cx).value() != shown {
            address.update(cx, |input, cx| input.set_value(shown, window, cx));
        }
    }

    pub(super) fn focus_web_pane(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.web_pane.page_focus(cx) {
            Some(page) => page.focus(window, cx),
            None => self.web_pane.address.update(cx, |address, cx| address.focus(window, cx)),
        }
    }

    fn step_web_page(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.take_web_page_back();
        if let Some(live) = &self.web_pane.live {
            self.web_pane.notice = None;
            live.page.step(forward);
            cx.notify();
        }
    }

    /// Load the page again, or what the user asked for last when it never came.
    fn retry_web_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(url) = self.web_pane.requested.clone().or_else(|| self.web_pane.status.url.clone()) {
            self.open_web_page(url, window, cx);
        }
    }

    fn reload_or_stop_web_page(&mut self, cx: &mut Context<Self>) {
        self.take_web_page_back();
        let loading = self.web_pane.loading();
        self.web_pane.starting = None;
        if let Some(live) = &self.web_pane.live {
            if loading {
                live.page.stop();
                self.web_pane.requested = None;
            } else {
                self.web_pane.notice = None;
                live.page.reload();
            }
        }
        cx.notify();
    }

    fn set_keep_cookies(&mut self, choice: KeepCookies, window: &mut Window, cx: &mut Context<Self>) {
        self.preferences.browser_cookies = Some(choice.id().to_owned());
        self.save_preferences();
        self.move_page_to_own_store(window, cx);
        cx.notify();
    }

    fn toggle_links_in_app(&mut self, cx: &mut Context<Self>) {
        self.preferences.open_links_outside = !self.preferences.open_links_outside;
        cx.set_global(WebLinksInApp(!self.preferences.open_links_outside));
        self.save_preferences();
        cx.notify();
    }

    fn confirm_clear_browsing_data(&self, window: &mut Window, cx: &mut Context<Self>) {
        prompt_confirm::spawn_destructive_confirm(
            rust_i18n::t!("app.web_pane.clear_title").to_string(),
            rust_i18n::t!("app.web_pane.clear_detail").to_string(),
            rust_i18n::t!("app.web_pane.clear_action").to_string(),
            rust_i18n::t!("app.web_pane.cancel").to_string(),
            window,
            cx,
            |view, _, cx| {
                let Some(mtm) = MainThreadMarker::new() else {
                    return;
                };
                let scope = view.cookie_scope();
                let cleared = view.cookie_store(&scope, mtm).clear(mtm);
                cx.spawn(async move |view, cx| {
                    let _done = cleared.await;
                    let _updated = view.update(cx, |view, _| {
                        if let Some(live) = &view.web_pane.live {
                            live.page.reload();
                        }
                    });
                })
                .detach();
            },
        );
    }

    /// Delete the cookies that belonged to a deleted session.
    pub(in crate::desktop::view) fn forget_session_cookies(&mut self, session: &str, cx: &mut Context<Self>) {
        let name = session_store(session);
        let scope = CookieScope::Named(name.clone());
        // WebKit deletes only a store that no page uses.
        if self.web_pane.scope.as_ref() == Some(&scope) {
            self.web_pane.close();
        }
        if cfg!(test) {
            return;
        }
        if let Some(mtm) = MainThreadMarker::new() {
            cx.spawn(async move |_, cx| {
                let pause = async || cx.background_executor().timer(DELETE_PAUSE).await;
                let delete = async || CookieStore::delete(&name, mtm).await.unwrap_or(false);
                if !until_deleted(delete, pause).await {
                    vtcode_commons::diagnostics::stderr(format_args!(
                        "the cookies of a deleted session could not be deleted"
                    ));
                }
            })
            .detach();
        }
    }

    fn save_web_screenshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(live), Some(mtm)) = (&self.web_pane.live, MainThreadMarker::new()) else {
            return;
        };
        let taken = live.page.snapshot(mtm);
        let folder = dirs::picture_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("/"));
        cx.spawn_in(window, async move |view, cx| {
            let saved = async {
                let png = taken.await.ok().flatten().context("nothing to save")?.png;
                let chosen = cx.update(|_, cx| cx.prompt_for_new_path(&folder, Some("Screenshot.png")))?;
                let Some(path) = chosen.await?? else {
                    return anyhow::Ok(());
                };
                cx.background_spawn(async move { std::fs::write(path, png) }).await?;
                Ok(())
            }
            .await;
            if saved.is_err() {
                let _updated = view.update(cx, |view, cx| {
                    view.web_pane.notice = Some(WebNotice::ScreenshotFailed);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Servers on this computer that running commands say they started.
    fn running_local_servers(&self) -> Vec<PageUrl> {
        let mut found: Vec<PageUrl> = Vec::new();
        for item in self.transcript.items().rev().take(MAX_SEARCHED_ROWS) {
            if !item.is_command_run_row() {
                continue;
            }
            for server in browser::local_servers(&item.text) {
                if !found.iter().any(|known| known.origin() == server.origin()) {
                    found.push(server);
                }
            }
        }
        found.truncate(MAX_LOCAL_SERVERS);
        found
    }
}

const DELETE_ATTEMPTS: usize = 10;
const DELETE_PAUSE: Duration = Duration::from_millis(500);

/// Delete a cookie store. WebKit refuses while it still lets go of a page that
/// was just closed, so try again for a while. Returns whether it is gone.
async fn until_deleted(delete: impl AsyncFn() -> bool, pause: impl AsyncFn()) -> bool {
    for _ in 1..DELETE_ATTEMPTS {
        if delete().await {
            return true;
        }
        pause().await;
    }
    delete().await
}

/// Newest conversation rows searched for a server address.
const MAX_SEARCHED_ROWS: usize = 40;
const MAX_LOCAL_SERVERS: usize = 4;

async fn prepare_guards() -> anyhow::Result<Guards> {
    let mtm = MainThreadMarker::new().context("the browser needs the main thread")?;
    let egress = browser::Egress::start().await?;
    Ok((egress, browser::compile_rules(mtm).await?))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn a_store_still_in_use_is_deleted_later() {
        let run = |free_at: usize| {
            let (tries, pauses) = (Cell::new(0), Cell::new(0));
            let delete = async || {
                tries.set(tries.get() + 1);
                tries.get() >= free_at
            };
            let deleted = futures::executor::block_on(until_deleted(delete, async || pauses.set(pauses.get() + 1)));
            (deleted, tries.get(), pauses.get())
        };
        assert_eq!(run(1), (true, 1, 0));
        assert_eq!(run(2), (true, 2, 1));
        assert_eq!(run(DELETE_ATTEMPTS), (true, 10, 9));
        assert_eq!(run(DELETE_ATTEMPTS + 1), (false, 10, 9));
    }
}
