//! HTTP client utilities
//!
//! Timeouts here are **defaults, not laws**. A 5-second connect timeout is fine
//! for a warm cache next to the registry and wrong for a first-ever TLS
//! handshake over a slow link; a 30-second request timeout is generous for a
//! metadata fetch and fatal for a cold-start local model. Callers that know
//! better can pass explicit values, and users can override the defaults through
//! `[timeouts] http_connect_seconds` / `http_request_seconds` /
//! `http_download_seconds` (or the `VTCODE_HTTP_*_TIMEOUT_SECS` env vars), which
//! reach this module via [`install_http_timeouts`].
//!
//! This module is the home of the timeout policy, so it is the one place that
//! may build a bare `ClientBuilder`. Every other crate must go through the
//! helpers below so the installed budgets apply.

#![allow(
    clippy::disallowed_methods,
    reason = "This module implements the shared timeout policy; bare builders are the policy's own building blocks."
)]

use anyhow::anyhow;
use reqwest::{Client, ClientBuilder};
use std::future::Future;
use std::sync::LazyLock;
use std::time::Duration;

use crate::retry::RetryPolicy;

/// Default connect timeout for outbound HTTP clients.
const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Default whole-request timeout for outbound HTTP clients.
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Default timeout for large artifact transfers (release downloads, assets).
const DEFAULT_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

/// Resolved HTTP timeout defaults shared by every outbound client.
///
/// `None` means "no timeout of this kind" — reqwest then leaves the phase
/// unbounded, which is the documented meaning of a `0` in `[timeouts]`. Keeping
/// the distinction in the type (rather than a `Duration::ZERO` sentinel) means
/// call sites cannot accidentally install a zero deadline that fails instantly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpTimeouts {
    /// Timeout for the TCP/TLS connect phase.
    pub connect: Option<Duration>,
    /// Timeout for the whole request, including the response body.
    pub request: Option<Duration>,
    /// Timeout for large artifact transfers.
    pub download: Option<Duration>,
}

/// Post-quantum TLS key-exchange policy for Rustls clients.
///
/// `Require` enforces hybrid ML-KEM key exchange and AES-256-GCM. It does not
/// provide post-quantum certificate authentication; Rustls still verifies
/// certificates with its configured signature algorithms.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum PostQuantumTlsPolicy {
    /// Prefer hybrid ML-KEM while retaining classical interoperability.
    #[default]
    Prefer,
    /// Reject handshakes that cannot use hybrid ML-KEM and AES-256-GCM.
    Require,
}

impl Default for HttpTimeouts {
    fn default() -> Self {
        Self {
            connect: Some(DEFAULT_CONNECT_TIMEOUT),
            request: Some(DEFAULT_REQUEST_TIMEOUT),
            download: Some(DEFAULT_DOWNLOAD_TIMEOUT),
        }
    }
}

impl HttpTimeouts {
    /// Resolve a configured number of `[timeouts]` seconds into an optional
    /// duration, where `0` disables the phase.
    #[must_use]
    pub const fn from_seconds(connect: u64, request: u64, download: u64) -> Self {
        Self {
            connect: duration_or_disabled(connect),
            request: duration_or_disabled(request),
            download: duration_or_disabled(download),
        }
    }

    /// Apply the connect and request phases to a builder, skipping disabled
    /// phases instead of installing a zero deadline.
    fn apply_to(self, mut builder: ClientBuilder) -> ClientBuilder {
        if let Some(request) = self.request {
            builder = builder.timeout(request);
        }
        if let Some(connect) = self.connect {
            builder = builder.connect_timeout(connect);
        }
        builder
    }
}

/// `0` means "disabled" throughout `[timeouts]`; keep that convention here so an
/// explicit `0` never turns into an instant-fail `Duration::ZERO` deadline.
const fn duration_or_disabled(seconds: u64) -> Option<Duration> {
    if seconds == 0 {
        None
    } else {
        Some(Duration::from_secs(seconds))
    }
}

static HTTP_TIMEOUTS: LazyLock<arc_swap::ArcSwap<HttpTimeouts>> =
    LazyLock::new(|| arc_swap::ArcSwap::from_pointee(HttpTimeouts::default()));

static HTTP_TLS_POLICY: LazyLock<std::sync::Mutex<Option<PostQuantumTlsPolicy>>> =
    LazyLock::new(|| std::sync::Mutex::new(None));

/// Install the process-wide Rustls policy before creating outbound clients.
///
/// reqwest uses `CryptoProvider::get_default()` when one is installed and
/// otherwise falls back to `ring`, which has no ML-KEM support. aws-lc-rs
/// offers the X25519MLKEM768 hybrid exchange. `Require` filters the provider to
/// that key exchange and TLS 1.3 AES-256-GCM; its lack of a TLS 1.2-capable key
/// exchange prevents a classical protocol downgrade.
///
/// The process-wide Rustls provider cannot be replaced after installation.
/// Changing the configured policy therefore requires restarting the process.
pub fn install_http_tls_policy(policy: PostQuantumTlsPolicy) -> anyhow::Result<()> {
    let mut installed_policy = HTTP_TLS_POLICY
        .lock()
        .map_err(|error| anyhow!("HTTP TLS policy state is poisoned: {error}"))?;

    validate_policy_change(*installed_policy, policy)?;
    if installed_policy.is_some() {
        return Ok(());
    }

    install_crypto_provider(policy)?;
    *installed_policy = Some(policy);
    Ok(())
}

fn validate_policy_change(
    installed: Option<PostQuantumTlsPolicy>,
    requested: PostQuantumTlsPolicy,
) -> anyhow::Result<()> {
    if installed.is_some_and(|installed| installed != requested) {
        return Err(anyhow!(
            "HTTP TLS policy cannot change from {:?} to {requested:?} after startup; restart VT Code",
            installed
        ));
    }
    Ok(())
}

/// The effective process-wide Rustls policy; defaults to `Prefer` before setup.
pub fn post_quantum_tls_policy() -> anyhow::Result<PostQuantumTlsPolicy> {
    let installed_policy = HTTP_TLS_POLICY
        .lock()
        .map_err(|error| anyhow!("HTTP TLS policy state is poisoned: {error}"))?;
    Ok((*installed_policy).unwrap_or_default())
}

/// Build the aws-lc-rs provider used by VT Code's custom Rustls clients.
///
/// Custom clients must use this function rather than constructing an
/// unfiltered provider so `Require` cannot be bypassed.
pub fn rustls_crypto_provider() -> anyhow::Result<rustls::crypto::CryptoProvider> {
    crypto_provider(post_quantum_tls_policy()?)
}

fn crypto_provider(policy: PostQuantumTlsPolicy) -> anyhow::Result<rustls::crypto::CryptoProvider> {
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    if policy == PostQuantumTlsPolicy::Require {
        provider
            .kx_groups
            .retain(|group| group.name() == rustls::NamedGroup::X25519MLKEM768);
        provider
            .cipher_suites
            .retain(|suite| suite.suite() == rustls::CipherSuite::TLS13_AES_256_GCM_SHA384);
        validate_strict_provider(&provider)?;
    }
    Ok(provider)
}

fn validate_strict_provider(provider: &rustls::crypto::CryptoProvider) -> anyhow::Result<()> {
    if provider.kx_groups.len() != 1
        || provider
            .kx_groups
            .first()
            .is_none_or(|group| group.name() != rustls::NamedGroup::X25519MLKEM768)
        || provider.cipher_suites.len() != 1
        || provider
            .cipher_suites
            .first()
            .is_none_or(|suite| suite.suite() != rustls::CipherSuite::TLS13_AES_256_GCM_SHA384)
    {
        return Err(anyhow!("strict post-quantum TLS requires only X25519MLKEM768 and TLS13_AES_256_GCM_SHA384"));
    }
    Ok(())
}

fn install_crypto_provider(policy: PostQuantumTlsPolicy) -> anyhow::Result<()> {
    if let Some(provider) = rustls::crypto::CryptoProvider::get_default() {
        return if policy == PostQuantumTlsPolicy::Require {
            validate_strict_provider(provider)
        } else {
            Ok(())
        };
    }

    let provider = crypto_provider(policy)?;
    if provider.clone().install_default().is_ok() {
        return Ok(());
    }

    let installed = rustls::crypto::CryptoProvider::get_default()
        .ok_or_else(|| anyhow!("Rustls default provider installation failed"))?;
    if policy == PostQuantumTlsPolicy::Require {
        validate_strict_provider(installed)?;
    }
    Ok(())
}

fn initialize_default_tls_policy() -> anyhow::Result<()> {
    let mut installed_policy = HTTP_TLS_POLICY
        .lock()
        .map_err(|error| anyhow!("HTTP TLS policy state is poisoned: {error}"))?;
    if installed_policy.is_none() {
        install_crypto_provider(PostQuantumTlsPolicy::Prefer)?;
        *installed_policy = Some(PostQuantumTlsPolicy::Prefer);
    }
    Ok(())
}

/// Install process-wide HTTP timeout defaults and the post-quantum TLS provider.
///
/// Called once at startup from the loaded configuration and again on live
/// reload, so `[timeouts]` edits apply without a restart. Clients already built
/// keep the values they were created with; new clients pick these up. This
/// compatibility entry point initializes the TLS policy to `Prefer` if no
/// explicit policy has been installed.
pub fn install_http_timeouts(timeouts: HttpTimeouts) {
    if let Err(error) = initialize_default_tls_policy() {
        tracing::error!(%error, "failed to initialize the default HTTP TLS policy");
    }
    HTTP_TIMEOUTS.store(std::sync::Arc::new(timeouts));
}

/// Current process-wide HTTP timeout defaults.
#[must_use]
pub fn http_timeouts() -> HttpTimeouts {
    **HTTP_TIMEOUTS.load()
}

fn apply_platform_proxy_policy(builder: ClientBuilder) -> ClientBuilder {
    #[cfg(target_os = "macos")]
    {
        // Avoid system proxy discovery on macOS because it can panic in restricted environments.
        // `no_proxy` also drops the proxy environment variables, so add those back explicitly.
        environment_proxies(|name| std::env::var(name).ok())
            .into_iter()
            .fold(builder.no_proxy(), ClientBuilder::proxy)
    }
    #[cfg(not(target_os = "macos"))]
    {
        builder
    }
}

/// Loopback hosts never go through a proxy: local model servers are unreachable from one.
#[cfg(any(target_os = "macos", test))]
const LOOPBACK_NO_PROXY: &str = "localhost,127.0.0.0/8,::1";

/// Proxies named by `HTTPS_PROXY`, `HTTP_PROXY`, and `ALL_PROXY`, honoring `NO_PROXY`.
///
/// Each name is also read in lowercase. Unusable values are skipped with a warning that leaves the
/// value out, because proxy URLs can carry credentials.
#[cfg(any(target_os = "macos", test))]
fn environment_proxies(lookup: impl Fn(&str) -> Option<String>) -> Vec<reqwest::Proxy> {
    let read = |name: &str| {
        [name.to_owned(), name.to_ascii_lowercase()]
            .iter()
            .find_map(|name| lookup(name).filter(|value| !value.trim().is_empty()))
    };
    let bypass = match read("NO_PROXY") {
        Some(hosts) => format!("{hosts},{LOOPBACK_NO_PROXY}"),
        None => LOOPBACK_NO_PROXY.to_owned(),
    };
    let proxy = |name: &'static str, build: fn(String) -> reqwest::Result<reqwest::Proxy>| {
        let (source, value) = read(name)
            .map(|value| (name, value))
            .or_else(|| read("ALL_PROXY").map(|value| ("ALL_PROXY", value)))?;
        let value = value.trim();
        // The `socks` feature is off, and reqwest would treat the proxy as an HTTP one.
        let proxy = (!value.to_ascii_lowercase().starts_with("socks"))
            .then(|| build(value.to_owned()).ok())
            .flatten();
        if proxy.is_none() {
            tracing::warn!(variable = source, "Ignoring an unsupported or invalid proxy; use an http or https URL");
        }
        proxy.map(|proxy| proxy.no_proxy(reqwest::NoProxy::from_string(&bypass)))
    };
    [
        proxy("HTTPS_PROXY", reqwest::Proxy::https::<String>),
        proxy("HTTP_PROXY", reqwest::Proxy::http::<String>),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Try to build an HTTP client, returning an error if both primary and fallback builders fail.
///
/// This is the fallible version of `build_client`. Use this when you want to handle
/// the error gracefully (e.g., return an error to the caller) instead of panicking.
fn try_build_client<F>(configure: F) -> Result<Client, reqwest::Error>
where
    F: Fn(ClientBuilder) -> ClientBuilder,
{
    let primary_builder = configure(apply_platform_proxy_policy(ClientBuilder::new()));
    match primary_builder.build() {
        Ok(client) => Ok(client),
        Err(primary_err) => {
            let fallback_builder = HttpTimeouts::default().apply_to(apply_platform_proxy_policy(ClientBuilder::new()));
            match fallback_builder.build() {
                Ok(client) => Ok(client),
                Err(fallback_err) => {
                    tracing::error!(
                        primary_error = %primary_err,
                        fallback_error = %fallback_err,
                        "HTTP client creation failed with both primary and fallback configurations"
                    );
                    Err(fallback_err)
                }
            }
        }
    }
}

/// Create a default HTTP client with standard timeouts.
///
/// Falls back to a bare default client if the configured builder and its
/// fallback both fail (e.g., TLS misconfiguration, resource exhaustion).
/// The fallback mirrors the resilience pattern in `http_client_pool`: a
/// `tracing::error!` is logged so the failure is observable, but the process
/// does not crash — callers get a working (if unconfigured) client.
fn build_client<F>(configure: F) -> Client
where
    F: Fn(ClientBuilder) -> ClientBuilder,
{
    try_build_client(configure).unwrap_or_else(|e| {
        tracing::error!(
            error = %e,
            "HTTP client build failed (primary + fallback); falling back to bare default client. \
             This usually indicates a TLS configuration issue or system resource exhaustion."
        );
        Client::new()
    })
}

/// Create a default HTTP client with the installed timeout defaults.
pub fn create_default_client() -> Client {
    build_client(|builder| http_timeouts().apply_to(builder))
}

/// Create an HTTP client with a custom request timeout.
///
/// The connect phase keeps the installed default so a stalled TCP/TLS handshake
/// never inherits the (usually much longer) request budget.
pub fn create_client_with_timeout(timeout: Duration) -> Client {
    let connect = http_timeouts().connect;
    build_client(move |builder| {
        let builder = builder.timeout(timeout);
        match connect {
            Some(connect) => builder.connect_timeout(connect),
            None => builder,
        }
    })
}

/// Create an HTTP client with custom connect and request timeouts.
pub fn create_client_with_timeouts(connect_timeout: Duration, request_timeout: Duration) -> Client {
    build_client(|builder| builder.timeout(request_timeout).connect_timeout(connect_timeout))
}

/// Maximum followed redirects in the same-origin policy (mirrors reqwest's default limit).
const SAME_ORIGIN_REDIRECT_LIMIT: usize = 10;

/// Redirect policy that follows only same-origin redirects without a scheme downgrade.
///
/// Credentialed API clients must not follow cross-origin redirects: reqwest strips only the
/// `Authorization`/`Cookie`-family headers there, so custom key headers (`x-api-key`,
/// `x-goog-api-key`, `anthropic-version`) would replay to the redirect target. Same-origin
/// redirects (trailing-slash normalization, `http`→`https` upgrades on self-hosted gateways)
/// stay within the origin the caller already trusts with the key, so they are followed.
/// Cross-origin targets, `https`→`http` downgrades, and redirect loops stop with the 3xx
/// response instead of an error, matching `Policy::none` surfacing so provider error paths
/// handle both uniformly.
pub fn same_origin_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() > SAME_ORIGIN_REDIRECT_LIMIT {
            return attempt.stop();
        }
        let next = attempt.url();
        let allowed = attempt
            .previous()
            .last()
            .is_some_and(|previous| redirect_target_allowed(next, previous));
        if allowed { attempt.follow() } else { attempt.stop() }
    })
}

/// Whether a redirect from `previous` to `next` may be followed with credentials attached.
///
/// Same host and same effective port (mirroring reqwest's own cross-host notion), except the
/// standard `http`→`https` upgrade; `https`→`http` downgrades never qualify. A missing host
/// fails closed.
fn redirect_target_allowed(next: &reqwest::Url, previous: &reqwest::Url) -> bool {
    if next.host_str().is_none() || next.host_str() != previous.host_str() {
        return false;
    }
    if previous.scheme() == "https" && next.scheme() == "http" {
        return false;
    }
    next.port_or_known_default() == previous.port_or_known_default()
        || (previous.scheme() == "http" && next.scheme() == "https")
}

/// Shared origin-bound builder: platform proxy policy, both timeout phases, and the
/// same-origin redirect policy. Streaming variants layer pool/keepalive settings on top.
fn origin_bound_builder(connect_timeout: Duration, request_timeout: Duration) -> ClientBuilder {
    apply_platform_proxy_policy(ClientBuilder::new())
        .timeout(request_timeout)
        .connect_timeout(connect_timeout)
        .redirect(same_origin_redirect_policy())
}

/// Shared no-redirect builder base for credentialed callers that must never follow redirects.
fn no_redirect_builder() -> ClientBuilder {
    apply_platform_proxy_policy(ClientBuilder::new()).redirect(reqwest::redirect::Policy::none())
}

/// Build an origin-bound client, retrying with the default budgets before degrading to a bare one.
///
/// `configure` layers pool, keepalive, and idle settings on the timed builder. Every fallback keeps
/// the redirect policy: a timeout misconfiguration must not silently re-enable following.
fn build_origin_bound_client(
    connect_timeout: Duration,
    request_timeout: Duration,
    configure: impl Fn(ClientBuilder) -> ClientBuilder,
) -> Client {
    let build = |connect: Duration, request: Duration| configure(origin_bound_builder(connect, request)).build();
    build(connect_timeout, request_timeout).unwrap_or_else(|primary_err| {
        build(DEFAULT_CONNECT_TIMEOUT, DEFAULT_REQUEST_TIMEOUT).unwrap_or_else(|fallback_err| {
            tracing::error!(
                primary_error = %primary_err,
                fallback_error = %fallback_err,
                "Origin-bound HTTP client creation failed; falling back to a bare origin-bound client"
            );
            ClientBuilder::new()
                .redirect(same_origin_redirect_policy())
                .build()
                .unwrap_or_else(|_| Client::new())
        })
    })
}

/// Pool and keepalive settings for LLM completions: they are long-lived and sequential per
/// provider, so a deeper pool than one idle connection per host only holds stale sockets.
fn completion_pool_settings(builder: ClientBuilder) -> ClientBuilder {
    builder
        .pool_idle_timeout(Some(Duration::from_secs(90)))
        .pool_max_idle_per_host(1)
        .tcp_keepalive(Some(Duration::from_secs(60)))
}

/// Create an origin-bound HTTP client with custom connect and request timeouts.
///
/// Credentials never leave the configured origin: same-origin redirects are followed while
/// cross-origin targets stop (see [`same_origin_redirect_policy`]).
pub fn create_origin_bound_client_with_timeouts(connect_timeout: Duration, request_timeout: Duration) -> Client {
    build_origin_bound_client(connect_timeout, request_timeout, |builder| builder)
}

/// Create an origin-bound client that serves both streaming and non-streaming completions.
///
/// `idle_timeout` bounds silence: the wait for response headers and each gap between body chunks.
/// `total_timeout` bounds the whole exchange. One total deadline cannot do both jobs, because the
/// value that catches a hung server quickly also cuts off a healthy long stream.
pub fn create_origin_bound_completion_client(
    connect_timeout: Duration,
    idle_timeout: Duration,
    total_timeout: Duration,
) -> Client {
    build_origin_bound_client(connect_timeout, total_timeout, |builder| builder.read_timeout(idle_timeout))
}

/// Build an origin-bound client without a fallback that could enable redirects.
pub fn create_client_without_redirects(
    connect_timeout: Duration,
    request_timeout: Duration,
) -> Result<Client, reqwest::Error> {
    no_redirect_builder()
        .timeout(request_timeout)
        .connect_timeout(connect_timeout)
        .build()
}

/// Build an origin-bound client without redirects, using the installed defaults.
///
/// For call sites that must not follow redirects (credentials could otherwise be
/// replayed to a new origin) but still need a bounded request.
pub fn create_default_client_without_redirects() -> Result<Client, reqwest::Error> {
    let timeouts = http_timeouts();
    let mut builder = no_redirect_builder();
    if let Some(request) = timeouts.request {
        builder = builder.timeout(request);
    }
    if let Some(connect) = timeouts.connect {
        builder = builder.connect_timeout(connect);
    }
    builder.build()
}

/// Create an HTTP client with a specific user agent.
pub fn create_client_with_user_agent(user_agent: &str) -> Client {
    let timeouts = http_timeouts();
    build_client(move |mut builder| {
        builder = builder.user_agent(user_agent);
        timeouts.apply_to(builder)
    })
}

/// Create an origin-bound streaming HTTP client.
///
/// Same credential-replay rationale as [`create_origin_bound_client_with_timeouts`]:
/// streaming LLM responses carry API-key headers on the initiating request, so cross-origin
/// redirects stop instead of replaying them. No whole-request timeout by design (see
/// [`create_streaming_client`]); the connect phase stays bounded.
pub fn create_origin_bound_streaming_client() -> Client {
    let connect = http_timeouts().connect;
    let build = |builder: ClientBuilder| {
        let builder = builder
            .tcp_keepalive(Some(Duration::from_secs(60)))
            .redirect(same_origin_redirect_policy());
        match connect {
            Some(connect) => builder.connect_timeout(connect),
            None => builder,
        }
    };
    match build(apply_platform_proxy_policy(ClientBuilder::new())).build() {
        Ok(client) => client,
        Err(primary_err) => {
            tracing::error!(
                primary_error = %primary_err,
                "Origin-bound streaming HTTP client creation failed; using bare origin-bound client"
            );
            ClientBuilder::new()
                .redirect(same_origin_redirect_policy())
                .build()
                .unwrap_or_else(|_| Client::new())
        }
    }
}

/// Create an origin-bound streaming client with explicit connect and request budgets.
///
/// Same credential-replay rationale as [`create_origin_bound_streaming_client`], for callers
/// whose request budget comes from their own config rather than the installed defaults.
pub fn create_origin_bound_streaming_client_with_timeouts(
    connect_timeout: Duration,
    request_timeout: Duration,
) -> Client {
    build_origin_bound_client(connect_timeout, request_timeout, completion_pool_settings)
}

/// Create an HTTP client optimized for streaming.
///
/// Streaming intentionally has **no** whole-request timeout: a chat completion
/// that trickles tokens for longer than the request budget is healthy, not hung.
/// The connect phase stays bounded, and callers that need a stall detector should
/// set an idle/`read_timeout` instead of a total deadline.
///
/// This variant follows redirects. Credentialed callers must use
/// [`create_origin_bound_streaming_client`] instead.
pub fn create_streaming_client() -> Client {
    let connect = http_timeouts().connect;
    build_client(move |builder| {
        let builder = builder.tcp_keepalive(Some(Duration::from_secs(60)));
        match connect {
            Some(connect) => builder.connect_timeout(connect),
            None => builder,
        }
    })
}

/// Create a client for large artifact transfers (release downloads, assets).
///
/// Uses the installed `download` budget instead of the request budget: a
/// multi-megabyte archive on a cold cache routinely needs longer than the
/// interactive request default, and failing it silently is how installers end up
/// "hanging for 60 seconds and dying" on slower connections.
pub fn create_download_client(user_agent: &str) -> Client {
    let timeouts = http_timeouts();
    build_client(move |mut builder| {
        builder = builder.user_agent(user_agent).tcp_keepalive(Some(Duration::from_secs(60)));
        if let Some(download) = timeouts.download {
            builder = builder.timeout(download);
        }
        if let Some(connect) = timeouts.connect {
            builder = builder.connect_timeout(connect);
        }
        builder
    })
}

/// Apply the installed connect budget to an explicit client builder.
///
/// Prefer the `create_*` constructors; use this only where a call site needs
/// builder options they do not offer (redirect or retry policy tweaks).
/// A `None` budget (the phase was disabled) leaves the builder untouched.
pub fn apply_connect_timeout(builder: ClientBuilder) -> ClientBuilder {
    match http_timeouts().connect {
        Some(connect) => builder.connect_timeout(connect),
        None => builder,
    }
}

/// Send one request per attempt with capped exponential backoff and jitter.
///
/// The caller rebuilds the request on every attempt via `make_request` (a
/// `RequestBuilder` is consumed by `send()`, so it cannot be reused).
/// Transport failures (connect errors, timeouts) are retried; builder errors
/// fail fast because retrying a malformed request can never succeed.
/// Responses with a retryable status (429/500/502/503/504 per
/// [`RetryPolicy::classify_status`]) are retried while attempts remain;
/// otherwise the final response is returned for the caller to handle.
///
/// This is the shared helper for idempotent background fetches (release
/// metadata, asset downloads, catalog refreshes). Interactive LLM requests
/// must NOT use it: the runloop already retries those under its own budget,
/// and stacking a transport retry underneath would multiply dispatches and
/// provider billing.
///
/// What this does NOT do: it never honors `Retry-After` (policy backoff
/// only; `Retry-After` cooperation stays at the tool-registry layer where the
/// server relationship exists), and it never retries a response body failure —
/// only the initial `send()`.
pub async fn send_with_retry<F, Fut>(policy: &RetryPolicy, make_request: F) -> Result<reqwest::Response, reqwest::Error>
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<reqwest::Response, reqwest::Error>>,
{
    send_with_retry_inner(policy, true, make_request).await
}

/// Retry only when no response was received (transport failure), never on an
/// HTTP status. For non-idempotent OAuth token POSTs: an authorization code
/// may already be consumed when a 5xx arrives, so a status-triggered retry
/// would just burn the login; a transport error means the server likely never
/// saw the request, making one more attempt strictly better than failing.
pub async fn send_with_retry_transport_only<F, Fut>(
    policy: &RetryPolicy,
    make_request: F,
) -> Result<reqwest::Response, reqwest::Error>
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<reqwest::Response, reqwest::Error>>,
{
    send_with_retry_inner(policy, false, make_request).await
}

async fn send_with_retry_inner<F, Fut>(
    policy: &RetryPolicy,
    retry_status: bool,
    make_request: F,
) -> Result<reqwest::Response, reqwest::Error>
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<reqwest::Response, reqwest::Error>>,
{
    // Termination variant: `attempt` rises toward `attempts`, and the `last`
    // arm returns on the final iteration, so the loop always exits.
    let attempts = policy.max_attempts.max(1);
    let mut attempt: u32 = 0;
    loop {
        if attempt > 0 {
            tokio::time::sleep(policy.delay_for_attempt(attempt - 1)).await;
        }
        let last = attempt + 1 >= attempts;
        match make_request().await {
            Ok(response) if !retry_status || last || !policy.classify_status(response.status().as_u16()).retryable => {
                return Ok(response);
            }
            Ok(_) => {}
            Err(error) if error.is_builder() || last => return Err(error),
            Err(_) => {}
        }
        attempt += 1;
    }
}

#[cfg(test)]
mod tests;
