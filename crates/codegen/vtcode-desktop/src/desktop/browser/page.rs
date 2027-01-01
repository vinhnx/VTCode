//! One live page.

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::NonNull;

use anyhow::{Context as _, Result};
use block2::RcBlock;
use futures::channel::{mpsc, oneshot};
use objc2::rc::Retained;
use objc2::{AnyThread as _, MainThreadMarker};
use objc2_foundation::{
    NSError, NSKeyValueObservingOptions, NSObjectNSKeyValueObserverRegistration as _, NSSize, NSString, NSURL,
    NSURLRequest, NSUUID,
};
use objc2_web_kit::{WKContentRuleList, WKSnapshotConfiguration, WKWebsiteDataStore};
use sha2::{Digest as _, Sha256};
use vtcode_browser_policy::PageUrl;

use super::delegate::{BrowserDelegate, PageEvent, shown};
use super::engine::{Egress, guarded_configuration};
use super::hands::{InputGuards, Picture};
use super::page_view::PageView;

/// Where cookies and site data live.
#[derive(Clone)]
pub(in crate::desktop) struct CookieStore(Retained<WKWebsiteDataStore>);

#[expect(unsafe_code, reason = "WebKit's data store is an Objective-C API")]
impl CookieStore {
    /// Memory only, gone when the last handle is dropped.
    pub(in crate::desktop) fn in_memory(mtm: MainThreadMarker) -> Self {
        // SAFETY: a plain constructor on the main thread.
        Self(unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) })
    }

    /// Kept on disk under a name the app chose.
    pub(in crate::desktop) fn named(name: &str, mtm: MainThreadMarker) -> Self {
        // SAFETY: a plain constructor on the main thread, with a valid UUID.
        Self(unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&store_id(name), mtm) })
    }

    /// Delete a named store that no page uses any more. Resolves to whether it
    /// is gone.
    pub(in crate::desktop) fn delete(name: &str, mtm: MainThreadMarker) -> oneshot::Receiver<bool> {
        let (done, deleted) = oneshot::channel();
        let done = Cell::new(Some(done));
        let completion = RcBlock::new(move |error: *mut NSError| {
            if let Some(done) = done.take() {
                let _delivered = done.send(error.is_null());
            }
        });
        // SAFETY: the block takes the one pointer WebKit documents.
        unsafe {
            WKWebsiteDataStore::removeDataStoreForIdentifier_completionHandler(&store_id(name), &completion, mtm)
        };
        deleted
    }

    /// Remove every cookie and all other site data.
    pub(in crate::desktop) fn clear(&self, mtm: MainThreadMarker) -> oneshot::Receiver<()> {
        let (done, cleared) = oneshot::channel();
        let done = Cell::new(Some(done));
        let completion = RcBlock::new(move || {
            if let Some(done) = done.take() {
                let _delivered = done.send(());
            }
        });
        // SAFETY: plain calls on the main thread; WebKit copies the block.
        unsafe {
            self.0.removeDataOfTypes_modifiedSince_completionHandler(
                &WKWebsiteDataStore::allWebsiteDataTypes(mtm),
                &objc2_foundation::NSDate::distantPast(),
                &completion,
            );
        }
        cleared
    }
}

/// The address WebKit will ask about. macOS escapes characters that the URL
/// standard leaves alone, such as `[` and `|` in a query.
fn as_webkit_spells(target: &NSURL, url: &PageUrl) -> PageUrl {
    target
        .absoluteString()
        .and_then(|spelled| PageUrl::parse(&spelled.to_string()).ok())
        .unwrap_or_else(|| url.clone())
}

/// A stable store id, so the same name finds the same cookies next time.
fn store_id(name: &str) -> Retained<NSUUID> {
    let digest = Sha256::digest(format!("vtcode-browser-store:{name}"));
    let hex: String = digest.iter().take(16).map(|byte| format!("{byte:02X}")).collect();
    let text = [0..8, 8..12, 12..16, 16..20, 20..32]
        .map(|part| hex.get(part).unwrap_or_default())
        .join("-");
    // The digest always spells a valid UUID; a fresh one would only mean an
    // empty store.
    NSUUID::initWithUUIDString(NSUUID::alloc(), &NSString::from_str(&text)).unwrap_or_default()
}

/// What the toolbar shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::desktop) struct PageStatus {
    /// The address of the content on screen, not of one still loading.
    pub(in crate::desktop) url: Option<PageUrl>,
    /// Chosen by the page, so untrusted.
    pub(in crate::desktop) title: String,
    pub(in crate::desktop) loading: bool,
    pub(in crate::desktop) can_go_back: bool,
    pub(in crate::desktop) can_go_forward: bool,
}

/// Properties whose changes the toolbar follows.
const OBSERVED: [&str; 5] = ["URL", "title", "loading", "canGoBack", "canGoForward"];

/// A live page. Dropping it stops the page.
pub(in crate::desktop) struct BrowserPage {
    pub(super) web: Retained<PageView>,
    pub(super) guards: InputGuards,
    delegate: Retained<BrowserDelegate>,
    /// Last, so the page is gone before its only way out is.
    _egress: Egress,
}

#[expect(unsafe_code, reason = "WebKit is an Objective-C API")]
impl BrowserPage {
    /// # Errors
    /// Fails when any guard is missing. No page exists then.
    pub(in crate::desktop) fn new(
        egress: Egress,
        rules: &WKContentRuleList,
        cookies: &CookieStore,
        mtm: MainThreadMarker,
    ) -> Result<(Self, mpsc::UnboundedReceiver<PageEvent>)> {
        let configuration = guarded_configuration(&egress, rules, &cookies.0, mtm)?;
        let (sender, events) = mpsc::unbounded();
        let web = PageView::new(&configuration, sender.clone(), mtm);
        let delegate = BrowserDelegate::new(sender, mtm);
        // SAFETY: WebKit holds delegates weakly and `Self` keeps this one. The
        // observer is removed in `Drop`, before either object goes away.
        unsafe {
            web.setNavigationDelegate(Some(delegate.as_navigation_delegate()));
            web.setUIDelegate(Some(delegate.as_ui_delegate()));
            for key in OBSERVED {
                web.addObserver_forKeyPath_options_context(
                    &delegate,
                    &NSString::from_str(key),
                    NSKeyValueObservingOptions::empty(),
                    std::ptr::null_mut(),
                );
            }
        }
        let page = Self {
            web,
            guards: InputGuards::new(),
            delegate,
            _egress: egress,
        };
        Ok((page, events))
    }

    /// The `NSView` to show. Live as long as `self`.
    pub(in crate::desktop) fn view_ptr(&self) -> NonNull<c_void> {
        NonNull::from(&*self.web).cast()
    }

    /// Load `url` because the user asked for it.
    pub(in crate::desktop) fn load(&self, url: &PageUrl) -> Result<()> {
        let target = NSURL::URLWithString(&NSString::from_str(url.as_str())).context("the address is not valid")?;
        self.delegate.open(as_webkit_spells(&target, url));
        // SAFETY: a plain call on a live object, on the main thread.
        let _navigation = unsafe { self.web.loadRequest(&NSURLRequest::requestWithURL(&target)) };
        Ok(())
    }

    /// Go one step through the history because the user asked for it.
    pub(in crate::desktop) fn step(&self, forward: bool) {
        // SAFETY: plain calls on live objects, on the main thread.
        unsafe {
            let history = self.web.backForwardList();
            let item = if forward {
                history.forwardItem()
            } else {
                history.backItem()
            };
            let Some(item) = item else {
                return;
            };
            if let Some(url) = item
                .URL()
                .absoluteString()
                .and_then(|url| PageUrl::parse(&url.to_string()).ok())
            {
                self.delegate.open(url);
            }
            let _navigation = self.web.goToBackForwardListItem(&item);
        }
    }

    /// Load the page again because the user asked for it.
    pub(in crate::desktop) fn reload(&self) {
        if let Some(url) = shown(&self.web) {
            self.delegate.open(url);
            // SAFETY: a plain call on a live object, on the main thread.
            let _navigation = unsafe { self.web.reload() };
        }
    }

    pub(in crate::desktop) fn stop(&self) {
        // SAFETY: a plain call on a live object, on the main thread.
        unsafe { self.web.stopLoading() };
        self.delegate.settle();
    }

    pub(in crate::desktop) fn status(&self) -> PageStatus {
        // SAFETY: plain getters on a live object, on the main thread.
        unsafe {
            PageStatus {
                url: shown(&self.web),
                title: self.web.title().map(|title| title.to_string()).unwrap_or_default(),
                loading: self.web.isLoading(),
                can_go_back: self.web.canGoBack(),
                can_go_forward: self.web.canGoForward(),
            }
        }
    }

    /// Whether the user gave input since the agent got the page.
    pub(in crate::desktop) fn user_acted(&self) -> bool {
        self.web.user_acted()
    }

    /// Whether a load is on its way that the page does not show yet.
    pub(in crate::desktop) fn pending(&self) -> bool {
        self.delegate.is_pending()
    }

    /// Lay the page out at `size` and draw it scaled to the room it gets, or
    /// lay it out for that room with `None`.
    pub(in crate::desktop) fn set_layout(&self, size: Option<(f64, f64)>) {
        self.web.set_layout(size.map(|(width, height)| NSSize::new(width, height)));
    }

    /// The visible part of the page as a PNG, or `None` when WebKit has nothing
    /// to draw. The agent cursor is not part of the page, so it is not in it.
    pub(in crate::desktop) fn snapshot(&self, mtm: MainThreadMarker) -> oneshot::Receiver<Option<Picture>> {
        // SAFETY: a plain constructor on the main thread.
        let configuration = unsafe { WKSnapshotConfiguration::new(mtm) };
        self.snapshot_with(&configuration)
    }
}

#[expect(unsafe_code, reason = "Objective-C observers must be removed by hand")]
impl Drop for BrowserPage {
    fn drop(&mut self) {
        // SAFETY: each key was added once in `new`, with this observer.
        unsafe {
            for key in OBSERVED {
                self.web.removeObserver_forKeyPath(&self.delegate, &NSString::from_str(key));
            }
            self.web.stopLoading();
            self.web.setNavigationDelegate(None);
            self.web.setUIDelegate(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_kept_as_webkit_spells_it() {
        for (asked, spelled) in [
            ("https://example.com/?f[x]=1|2", "https://example.com/?f%5Bx%5D=1%7C2"),
            ("https://example.com/a?b=c%20d", "https://example.com/a?b=c%20d"),
        ] {
            let url = PageUrl::parse(asked).unwrap();
            let target = NSURL::URLWithString(&NSString::from_str(url.as_str())).unwrap();
            assert_eq!(as_webkit_spells(&target, &url).as_str(), spelled);
        }
    }

    #[test]
    fn a_store_name_always_finds_the_same_store() {
        let id = |name| store_id(name).UUIDString().to_string();
        assert_eq!(id("session-a"), id("session-a"));
        assert_ne!(id("session-a"), id("session-b"));
        // Pinned: a new id would orphan every store already on disk.
        assert_eq!(id("shared"), "7690D529-9816-8F60-94CA-BDD9360DCF0A");
    }
}
