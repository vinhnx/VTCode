//! WebKit callbacks, and the web view itself.

use std::cell::RefCell;
use std::ffi::c_void;

use block2::DynBlock;
use futures::channel::mpsc::UnboundedSender;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSHTTPURLResponse, NSString, NSURL};
use objc2_web_kit::{
    WKDownload, WKFrameInfo, WKMediaCaptureType, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationDelegate, WKNavigationResponse, WKNavigationResponsePolicy, WKOpenPanelParameters,
    WKPermissionDecision, WKSecurityOrigin, WKUIDelegate, WKWebView, WKWebViewConfiguration, WKWindowFeatures,
};
use vtcode_browser_policy::PageUrl;

use super::gate::{NavigationGate, Refusal, Target, is_attachment};

/// What the page tells the app. None of these carry page text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum PageEvent {
    /// The address, title, history, or loading state may have changed.
    Changed,
    Refused(Refusal),
    /// The same for a frame inside the page. The page itself goes on.
    FrameRefused(Refusal),
    Failed(LoadFailure),
    /// The page's process ended. The view is blank until a reload.
    Crashed,
    /// The user clicked, scrolled, or typed in the page while watched.
    UserInput,
}

/// Why a page did not load, in terms a person can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum LoadFailure {
    Offline,
    NotFound,
    TimedOut,
    /// Connected to nothing, or the network guard refused the address.
    Unreachable,
    Certificate,
    Other,
}

impl PageEvent {
    fn refused(target: Target, refusal: Refusal) -> Self {
        match target {
            Target::Page => Self::Refused(refusal),
            Target::Frame => Self::FrameRefused(refusal),
        }
    }
}

impl LoadFailure {
    /// `None` for an error that only says a load was replaced or refused, which
    /// has already been reported or needs no report.
    fn from_error(domain: &str, code: isize) -> Option<Self> {
        match (domain, code) {
            // Cancelled, and "frame load interrupted by policy change".
            ("NSURLErrorDomain", -999) | ("WebKitErrorDomain", 102) => None,
            ("NSURLErrorDomain", -1009) => Some(Self::Offline),
            ("NSURLErrorDomain", -1003 | -1006) => Some(Self::NotFound),
            ("NSURLErrorDomain", -1001) => Some(Self::TimedOut),
            ("NSURLErrorDomain", -1206..=-1200) => Some(Self::Certificate),
            // 310 is a refused proxy tunnel; 104 is a block rule.
            ("NSURLErrorDomain", -1004 | -1005) | ("kCFErrorDomainCFNetwork", 310) | ("WebKitErrorDomain", 104) => {
                Some(Self::Unreachable)
            }
            _ => Some(Self::Other),
        }
    }
}

pub(super) struct DelegateState {
    events: UnboundedSender<PageEvent>,
    gate: RefCell<NavigationGate>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and there is no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VTCodeBrowserDelegate"]
    #[ivars = DelegateState]
    pub(super) struct BrowserDelegate;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for BrowserDelegate {}

    impl BrowserDelegate {
        #[expect(unsafe_code, reason = "WebKit calls are Objective-C")]
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(
            &self,
            _key_path: Option<&NSString>,
            object: Option<&AnyObject>,
            _change: Option<&NSDictionary<NSString, AnyObject>>,
            _context: *mut c_void,
        ) {
            if let Some(web) = object.and_then(|object| object.downcast_ref::<WKWebView>())
                // SAFETY: a plain getter on the main thread.
                && !unsafe { web.isLoading() }
                && let Some(address) = shown(web)
            {
                self.ivars().gate.borrow_mut().arrived(&address);
            }
            self.emit(PageEvent::Changed);
        }
    }

    // SAFETY: the signatures match the protocol, checked by the bindings.
    unsafe impl WKNavigationDelegate for BrowserDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_navigation(
            &self,
            web: &WKWebView,
            action: &WKNavigationAction,
            decide: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let policy = match self.decide(web, action) {
                Ok(()) => WKNavigationActionPolicy::Allow,
                Err(refused) => {
                    self.emit(refused);
                    WKNavigationActionPolicy::Cancel
                }
            };
            decide.call((policy,));
        }

        #[expect(unsafe_code, reason = "WebKit calls are Objective-C")]
        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(
            &self,
            _web: &WKWebView,
            response: &WKNavigationResponse,
            decide: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let policy = if is_download(response) {
                // SAFETY: a plain getter on a live object, on the main thread.
                let target = if unsafe { response.isForMainFrame() } {
                    self.settle();
                    Target::Page
                } else {
                    Target::Frame
                };
                self.emit(PageEvent::refused(target, Refusal::Download));
                WKNavigationResponsePolicy::Cancel
            } else {
                WKNavigationResponsePolicy::Allow
            };
            decide.call((policy,));
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn did_commit(&self, _web: &WKWebView, _navigation: Option<&WKNavigation>) {
            self.ivars().gate.borrow_mut().shown();
            self.emit(PageEvent::Changed);
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_before_commit(
            &self,
            web: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.failed(web, error);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail_after_commit(
            &self,
            web: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.failed(web, error);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn page_process_ended(&self, _web: &WKWebView) {
            self.ivars().gate.borrow_mut().settle();
            self.emit(PageEvent::Crashed);
        }

        // Nothing here asks for a download. If WebKit starts one anyway, having
        // no download delegate cancels it, and the user still hears about it.
        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn navigation_became_download(
            &self,
            _web: &WKWebView,
            _action: &WKNavigationAction,
            download: &WKDownload,
        ) {
            self.cancel(download);
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn response_became_download(
            &self,
            _web: &WKWebView,
            _response: &WKNavigationResponse,
            download: &WKDownload,
        ) {
            self.cancel(download);
        }
    }

    // SAFETY: the signatures match the protocol, checked by the bindings.
    unsafe impl WKUIDelegate for BrowserDelegate {
        /// There is one page, so a new window opens in it. The navigation was
        /// already allowed, and is decided again when it loads here.
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        #[expect(unsafe_code, reason = "WebKit calls are Objective-C")]
        fn open_window(
            &self,
            web: &WKWebView,
            _configuration: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            // SAFETY: plain calls on live objects, on the main thread.
            let _navigation = unsafe { web.loadRequest(&action.request()) };
            None
        }

        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn decide_media_capture(
            &self,
            _web: &WKWebView,
            _origin: &WKSecurityOrigin,
            _frame: &WKFrameInfo,
            _kind: WKMediaCaptureType,
            decide: &DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            decide.call((WKPermissionDecision::Deny,));
        }

        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        fn open_file_panel(
            &self,
            _web: &WKWebView,
            _parameters: &WKOpenPanelParameters,
            _frame: &WKFrameInfo,
            choose: &DynBlock<dyn Fn(*mut NSArray<NSURL>)>,
        ) {
            self.emit(PageEvent::Refused(Refusal::Upload));
            choose.call((std::ptr::null_mut(),));
        }
    }
);

#[expect(unsafe_code, reason = "WebKit calls are Objective-C")]
impl BrowserDelegate {
    pub(super) fn new(events: UnboundedSender<PageEvent>, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateState { events, gate: RefCell::default() });
        // SAFETY: `init` on a freshly allocated NSObject subclass instance.
        unsafe { msg_send![super(this), init] }
    }

    pub(super) fn as_navigation_delegate(&self) -> &ProtocolObject<dyn WKNavigationDelegate> {
        ProtocolObject::from_ref(self)
    }

    pub(super) fn as_ui_delegate(&self) -> &ProtocolObject<dyn WKUIDelegate> {
        ProtocolObject::from_ref(self)
    }

    /// The user asked for `url`.
    pub(super) fn open(&self, url: PageUrl) {
        self.ivars().gate.borrow_mut().open(url);
    }

    pub(super) fn settle(&self) {
        self.ivars().gate.borrow_mut().settle();
    }

    pub(super) fn is_pending(&self) -> bool {
        self.ivars().gate.borrow().is_pending()
    }

    fn emit(&self, event: PageEvent) {
        // The receiver is gone only while the page is being torn down.
        let _delivered = self.ivars().events.unbounded_send(event);
    }

    fn decide(&self, web: &WKWebView, action: &WKNavigationAction) -> Result<(), PageEvent> {
        // SAFETY: plain getters on live objects, on the main thread.
        let (download, target, destination, source) = unsafe {
            (
                action.shouldPerformDownload(),
                match action.targetFrame() {
                    Some(frame) if !frame.isMainFrame() => Target::Frame,
                    _ => Target::Page,
                },
                address_of(&action.request()),
                action.sourceFrame().and_then(|frame| site_of(&frame, web)),
            )
        };
        if download {
            return Err(PageEvent::refused(target, Refusal::Download));
        }
        self.ivars()
            .gate
            .borrow_mut()
            .decide(target, source.as_deref(), destination.as_deref().unwrap_or_default(), shown(web).as_ref())
            .map_err(|refusal| PageEvent::refused(target, refusal))
    }

    fn failed(&self, web: &WKWebView, error: &NSError) {
        let failure = LoadFailure::from_error(&error.domain().to_string(), error.code());
        // A load that was replaced leaves its successor on the way.
        // SAFETY: a plain getter on the main thread.
        if failure.is_some() || !unsafe { web.isLoading() } {
            self.settle();
        }
        if let Some(failure) = failure {
            self.emit(PageEvent::Failed(failure));
        }
        self.emit(PageEvent::Changed);
    }

    fn cancel(&self, download: &WKDownload) {
        // SAFETY: the completion handler is optional.
        unsafe { download.cancel(None) };
        self.emit(PageEvent::Refused(Refusal::Download));
    }
}

/// The address of the content on screen. WebKit's public `URL` can already name
/// a page that has not answered yet. Without this getter no address is known,
/// and then the agent cannot use the page.
#[expect(unsafe_code, reason = "a private WebKit getter is an Objective-C API")]
pub(super) fn shown(web: &WKWebView) -> Option<PageUrl> {
    let getter = sel!(_committedURL);
    if !web.respondsToSelector(getter) {
        return None;
    }
    // SAFETY: a getter that returns an NSURL or null, called only when this
    // macOS has it.
    let address: Option<Retained<NSURL>> = unsafe { msg_send![web, _committedURL] };
    PageUrl::parse(&address?.absoluteString()?.to_string()).ok()
}

/// The site of the content in a frame, or `None` for content without one, such
/// as a `data:` page.
#[expect(unsafe_code, reason = "WebKit calls are Objective-C")]
fn site_of(frame: &WKFrameInfo, web: &WKWebView) -> Option<String> {
    // SAFETY: plain getters on live objects, on the main thread.
    let (is_page, scheme, host, port) = unsafe {
        let origin = frame.securityOrigin();
        (frame.isMainFrame(), origin.protocol(), origin.host().to_string(), origin.port())
    };
    if host.is_empty() {
        // WebKit can still describe the empty page that came before the first
        // one, so ask what the page itself shows.
        return shown(web).filter(|_| is_page).map(|page| page.as_str().to_owned());
    }
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host
    };
    // Port 0 stands for the default of the scheme.
    Some(match port {
        0 => format!("{scheme}://{host}/"),
        port => format!("{scheme}://{host}:{port}/"),
    })
}

fn address_of(request: &objc2_foundation::NSURLRequest) -> Option<String> {
    Some(request.URL()?.absoluteString()?.to_string())
}

#[expect(unsafe_code, reason = "WebKit calls are Objective-C")]
fn is_download(response: &WKNavigationResponse) -> bool {
    // SAFETY: plain getters on live objects, on the main thread.
    let (shown, response) = unsafe { (response.canShowMIMEType(), response.response()) };
    let disposition = response
        .downcast_ref::<NSHTTPURLResponse>()
        .and_then(|response| response.valueForHTTPHeaderField(&NSString::from_str("Content-Disposition")));
    !shown || is_attachment(disposition.map(|value| value.to_string()).as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_errors_map_to_what_the_user_can_do() {
        for (domain, code, expected) in [
            ("NSURLErrorDomain", -999, None),
            ("WebKitErrorDomain", 102, None),
            ("NSURLErrorDomain", -1009, Some(LoadFailure::Offline)),
            ("NSURLErrorDomain", -1003, Some(LoadFailure::NotFound)),
            ("NSURLErrorDomain", -1001, Some(LoadFailure::TimedOut)),
            ("NSURLErrorDomain", -1199, Some(LoadFailure::Other)),
            ("NSURLErrorDomain", -1200, Some(LoadFailure::Certificate)),
            ("NSURLErrorDomain", -1206, Some(LoadFailure::Certificate)),
            ("NSURLErrorDomain", -1207, Some(LoadFailure::Other)),
            ("NSURLErrorDomain", -1004, Some(LoadFailure::Unreachable)),
            ("kCFErrorDomainCFNetwork", 310, Some(LoadFailure::Unreachable)),
            ("WebKitErrorDomain", 104, Some(LoadFailure::Unreachable)),
            ("SomethingElse", 102, Some(LoadFailure::Other)),
        ] {
            assert_eq!(LoadFailure::from_error(domain, code), expected, "{domain} {code}");
        }
    }
}
