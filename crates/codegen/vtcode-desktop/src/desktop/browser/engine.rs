//! What a page needs before it may load anything: the egress proxy, the block
//! rules, and a WebKit configuration that cannot go around either.

use std::cell::Cell;
use std::ffi::{CString, c_char};
use std::net::SocketAddr;

use anyhow::{Context as _, Result, anyhow, ensure};
use block2::RcBlock;
use futures::channel::oneshot;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{ClassType as _, MainThreadMarker, msg_send, sel};
use objc2_foundation::{NSArray, NSError, NSString};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKPreferences, WKWebViewConfiguration, WKWebsiteDataStore,
};
use vtcode_browser_policy::{EgressProxy, content_rules};

/// WebKit features that open connections of their own, past the proxy and the
/// block rules. There is no public switch for either.
const DISABLED_FEATURES: [&str; 2] = ["PeerConnectionEnabled", "WebTransportEnabled"];

const RULE_LIST_NAME: &str = "vtcode-browser";

/// The proxy, on a thread of its own because the app has no shared runtime.
/// Dropping this stops the proxy, and pages then load nothing.
pub(in crate::desktop) struct Egress {
    address: SocketAddr,
    _stop: tokio::sync::oneshot::Sender<()>,
}

impl Egress {
    pub(in crate::desktop) async fn start() -> Result<Self> {
        let (ready, started) = oneshot::channel();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let _thread = std::thread::Builder::new()
            .name("vtcode-desktop-egress".to_owned())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _delivered = ready.send(Err(anyhow!(error)));
                        return;
                    }
                };
                runtime.block_on(async move {
                    match EgressProxy::start().await {
                        Ok(proxy) => {
                            if ready.send(Ok(proxy.address())).is_ok() {
                                // Ends when `Egress` is dropped.
                                let _closed = stopped.await;
                            }
                        }
                        Err(error) => {
                            let _delivered = ready.send(Err(anyhow!(error)));
                        }
                    }
                });
            })
            .context("the network guard could not start")?;
        let address = started.await.context("the network guard stopped while starting")??;
        Ok(Self { address, _stop: stop })
    }
}

/// Compile the block rules. WebKit does this off the main thread.
#[expect(unsafe_code, reason = "WebKit's rule list store is an Objective-C API")]
pub(in crate::desktop) async fn compile_rules(mtm: MainThreadMarker) -> Result<Retained<WKContentRuleList>> {
    let (done, compiled) = oneshot::channel();
    {
        let done = Cell::new(Some(done));
        let completion = RcBlock::new(move |list: *mut WKContentRuleList, _error: *mut NSError| {
            if let Some(done) = done.take() {
                // SAFETY: WebKit passes a live rule list, or null on failure.
                let _delivered = done.send(unsafe { Retained::retain(list) });
            }
        });
        // SAFETY: called on the main thread, which `mtm` proves.
        let store = unsafe { WKContentRuleListStore::defaultStore(mtm) }.context("no rule list store")?;
        // SAFETY: the completion block takes the two pointers WebKit documents,
        // and WebKit copies it.
        unsafe {
            store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                Some(&NSString::from_str(RULE_LIST_NAME)),
                Some(&NSString::from_str(&content_rules())),
                Some(&completion),
            );
        }
    }
    compiled
        .await
        .context("the block rules were not compiled")?
        .context("WebKit rejected the block rules")
}

/// A configuration whose every request goes through `egress` or is blocked.
///
/// # Errors
/// Fails when WebKit does not offer or does not apply one of the switches this
/// relies on. The caller must then show no page at all.
#[expect(unsafe_code, reason = "WebKit configuration is an Objective-C API")]
pub(super) fn guarded_configuration(
    egress: &Egress,
    rules: &WKContentRuleList,
    store: &WKWebsiteDataStore,
    mtm: MainThreadMarker,
) -> Result<Retained<WKWebViewConfiguration>> {
    route_through(store, egress.address)?;
    // SAFETY: plain setters on fresh objects, on the main thread.
    let configuration = unsafe {
        let configuration = WKWebViewConfiguration::new(mtm);
        configuration.setWebsiteDataStore(store);
        configuration.userContentController().addContentRuleList(rules);
        let preferences = configuration.preferences();
        // A page may open a window only in answer to a click.
        preferences.setJavaScriptCanOpenWindowsAutomatically(false);
        preferences.setElementFullscreenEnabled(false);
        configuration
    };
    // SAFETY: a plain getter.
    let preferences = unsafe { configuration.preferences() };
    disable_features(&preferences)?;
    Ok(configuration)
}

#[expect(unsafe_code, reason = "Network.framework is a C API")]
#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_endpoint_create_host(hostname: *const c_char, port: *const c_char) -> *mut AnyObject;
    fn nw_proxy_config_create_http_connect(endpoint: *mut AnyObject, tls: *mut AnyObject) -> *mut AnyObject;
    fn nw_proxy_config_set_failover_allowed(config: *mut AnyObject, allowed: bool);
}

/// Send the store's traffic through the proxy, with no direct fallback.
#[expect(
    unsafe_code,
    reason = "the proxy setting is only reachable through C and Objective-C"
)]
fn route_through(store: &WKWebsiteDataStore, proxy: SocketAddr) -> Result<()> {
    let host = CString::new(proxy.ip().to_string())?;
    let port = CString::new(proxy.port().to_string())?;
    // SAFETY: both strings are NUL-terminated and outlive the call. Network
    // objects are Objective-C objects, returned with a reference we own.
    let endpoint = unsafe { Retained::from_raw(nw_endpoint_create_host(host.as_ptr(), port.as_ptr())) }
        .context("no proxy endpoint")?;
    // SAFETY: the endpoint is live, and a null TLS option means plain CONNECT.
    let config = unsafe {
        Retained::from_raw(nw_proxy_config_create_http_connect(
            Retained::as_ptr(&endpoint).cast_mut(),
            std::ptr::null_mut(),
        ))
    }
    .context("no proxy configuration")?;
    // SAFETY: the configuration is live.
    unsafe { nw_proxy_config_set_failover_allowed(Retained::as_ptr(&config).cast_mut(), false) };
    let configs = NSArray::from_retained_slice(&[config]);
    // SAFETY: public since macOS 14 and takes an array of proxy configurations.
    // The bindings leave it out because its element type is a C type.
    let applied: Option<Retained<NSArray<AnyObject>>> = unsafe {
        let _: () = msg_send![store, setProxyConfigurations: &*configs];
        msg_send![store, proxyConfigurations]
    };
    ensure!(applied.is_some_and(|applied| applied.count() == 1), "the proxy setting was not applied");
    Ok(())
}

/// Turn off [`DISABLED_FEATURES`], and prove that it worked.
///
/// These are private selectors, so each is looked up before it is called.
#[expect(unsafe_code, reason = "WebKit has no public switch for these features")]
fn disable_features(preferences: &WKPreferences) -> Result<()> {
    let class = WKPreferences::class();
    // SAFETY: `respondsToSelector:` takes a selector on any object.
    let available: bool = unsafe {
        let lists: bool = msg_send![class, respondsToSelector: sel!(_features)];
        let sets: bool = msg_send![preferences, respondsToSelector: sel!(_setEnabled:forFeature:)];
        let reads: bool = msg_send![preferences, respondsToSelector: sel!(_isEnabledForFeature:)];
        lists && sets && reads
    };
    ensure!(available, "WebKit no longer offers its feature switches");
    // SAFETY: the selector exists and returns an array of feature objects.
    let features: Retained<NSArray<AnyObject>> = unsafe { msg_send![class, _features] };
    for name in DISABLED_FEATURES {
        let feature = features
            .iter()
            .find(|feature| {
                // SAFETY: feature objects have a string `key`.
                let key: Option<Retained<NSString>> = unsafe { msg_send![&**feature, key] };
                key.is_some_and(|key| key.to_string() == name)
            })
            .with_context(|| format!("WebKit has no switch for {name}"))?;
        // SAFETY: both selectors exist and take a feature from this list.
        let still_on: bool = unsafe {
            let _: () = msg_send![preferences, _setEnabled: false, forFeature: &*feature];
            msg_send![preferences, _isEnabledForFeature: &*feature]
        };
        ensure!(!still_on, "WebKit kept {name} on");
    }
    Ok(())
}
