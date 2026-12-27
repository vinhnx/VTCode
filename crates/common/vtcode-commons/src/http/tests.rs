use super::*;

#[test]
fn default_timeouts_match_historical_constants() {
    let defaults = HttpTimeouts::default();
    assert_eq!(defaults.connect, Some(Duration::from_secs(5)));
    assert_eq!(defaults.request, Some(Duration::from_secs(30)));
    assert_eq!(defaults.download, Some(Duration::from_secs(300)));
}

#[test]
fn zero_seconds_disables_the_phase() {
    let timeouts = HttpTimeouts::from_seconds(0, 0, 0);
    assert_eq!(timeouts.connect, None);
    assert_eq!(timeouts.request, None);
    assert_eq!(timeouts.download, None);
}

#[test]
fn from_seconds_preserves_explicit_values() {
    let timeouts = HttpTimeouts::from_seconds(12, 45, 900);
    assert_eq!(timeouts.connect, Some(Duration::from_secs(12)));
    assert_eq!(timeouts.request, Some(Duration::from_secs(45)));
    assert_eq!(timeouts.download, Some(Duration::from_secs(900)));
}

#[test]
fn installing_http_timeouts_prefers_post_quantum_tls() {
    install_http_timeouts(HttpTimeouts::default());
    let provider = rustls::crypto::CryptoProvider::get_default().expect("startup must install a TLS provider");
    assert_eq!(
        provider.kx_groups.first().map(|group| group.name()),
        Some(rustls::NamedGroup::X25519MLKEM768),
        "reqwest falls back to ring without an installed provider"
    );
}

#[test]
fn strict_tls_provider_allows_only_hybrid_kem_and_aes_256() {
    let provider = crypto_provider(PostQuantumTlsPolicy::Require).expect("strict provider should be available");

    assert_eq!(provider.kx_groups.len(), 1);
    let group = provider.kx_groups.first().expect("strict KEX group");
    assert_eq!(group.name(), rustls::NamedGroup::X25519MLKEM768);
    assert!(group.usable_for_version(rustls::ProtocolVersion::TLSv1_3));
    assert!(!group.usable_for_version(rustls::ProtocolVersion::TLSv1_2));

    assert_eq!(provider.cipher_suites.len(), 1);
    assert_eq!(
        provider.cipher_suites.first().expect("strict cipher suite").suite(),
        rustls::CipherSuite::TLS13_AES_256_GCM_SHA384
    );
}

#[test]
fn strict_tls_rejects_an_existing_classical_fallback_provider() {
    let provider = rustls::crypto::aws_lc_rs::default_provider();

    assert!(validate_strict_provider(&provider).is_err());
}

/// `Require` filters the provider to one TLS 1.3 cipher suite. reqwest asks
/// rustls for TLS 1.2 + 1.3 by default, so this guards the filtered provider
/// against breaking reqwest's config build — a failure there falls through
/// `build_client` to `Client::new()`, which panics. Nextest's process-per-test
/// isolation is what makes installing `Require` here safe.
#[test]
fn require_policy_builds_reqwest_clients() {
    install_http_tls_policy(PostQuantumTlsPolicy::Require).expect("strict policy installs");
    let client = try_build_client(|builder| builder).expect("reqwest client builds under Require");
    drop(client);
    drop(create_default_client());
    drop(create_origin_bound_streaming_client_with_timeouts(Duration::from_secs(5), Duration::from_secs(30)));
}

#[test]
fn tls_policy_may_not_change_after_provider_installation() {
    assert!(validate_policy_change(None, PostQuantumTlsPolicy::Require).is_ok());
    assert!(validate_policy_change(Some(PostQuantumTlsPolicy::Require), PostQuantumTlsPolicy::Require).is_ok());
    assert!(validate_policy_change(Some(PostQuantumTlsPolicy::Prefer), PostQuantumTlsPolicy::Require).is_err());
}

/// Restores the process-global defaults on drop so a failing assertion
/// cannot leak installed timeouts into sibling tests.
struct InstalledTimeoutsGuard(HttpTimeouts);

impl InstalledTimeoutsGuard {
    fn recording_current() -> Self {
        Self(http_timeouts())
    }
}

impl Drop for InstalledTimeoutsGuard {
    fn drop(&mut self) {
        install_http_timeouts(self.0);
    }
}

// These two tests mutate process-global state; `serial` keeps them from
// interleaving with each other under nextest's parallel threads.
#[test]
#[serial_test::serial]
fn installing_timeouts_is_observable_and_restorable() {
    let _guard = InstalledTimeoutsGuard::recording_current();

    install_http_timeouts(HttpTimeouts::from_seconds(0, 7, 11));
    assert_eq!(http_timeouts().connect, None);
    assert_eq!(http_timeouts().request, Some(Duration::from_secs(7)));
    assert_eq!(http_timeouts().download, Some(Duration::from_secs(11)));
}

#[test]
#[serial_test::serial]
fn clients_build_for_every_timeout_shape() {
    let _guard = InstalledTimeoutsGuard::recording_current();

    // Disabled phases must not panic or install a zero deadline.
    for timeouts in [
        HttpTimeouts::default(),
        HttpTimeouts::from_seconds(0, 0, 0),
        HttpTimeouts::from_seconds(1, 1, 1),
    ] {
        install_http_timeouts(timeouts);
        drop(create_default_client());
        drop(create_client_with_timeout(Duration::from_secs(3)));
        drop(create_streaming_client());
        drop(create_origin_bound_streaming_client_with_timeouts(Duration::from_secs(5), Duration::from_secs(30)));
        drop(create_client_with_user_agent("vtcode-test"));
        drop(create_download_client("vtcode-test"));
        let origin_bound = create_default_client_without_redirects().expect("client without redirects should build");
        drop(origin_bound);
    }
}

/// Reserved, unroutable TEST-NET-2 address (RFC 5737): connection attempts
/// stall in (or fail fast from) the handshake without any live server.
const UNROUTABLE_URL: &str = "http://198.51.100.1:9/hang";

/// Outer bound for every stall test: the client budget must fire long
/// before this guard, which exists only to fail (never hang) the suite
/// if a timeout regresses.
const STALL_TEST_OUTER_GUARD: Duration = Duration::from_secs(15);

/// Bind an ephemeral localhost fixture listener. Returns `None` when the
/// sandbox forbids binding (callers skip): mirrors the OAuth
/// callback-server tests, which cannot assume socket access either.
fn bind_fixture_listener() -> Option<std::net::TcpListener> {
    match std::net::TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => Some(listener),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => None,
        Err(err) => panic!("bind fixture listener: {err}"),
    }
}

/// Fixture for request-budget tests: a bound listener that is never
/// accepted, so the kernel completes the TCP handshake via the backlog
/// and the request stalls waiting for a response. The listener must stay
/// alive for the whole request.
fn stalled_listener() -> Option<std::net::TcpListener> {
    bind_fixture_listener()
}

/// Serve exactly one minimal `200 OK` on a background thread, then exit.
/// The handle is deliberately detached, never joined: joining would hang
/// the suite if the client errored before sending.
fn respond_once(listener: std::net::TcpListener) {
    drop(std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept test connection");
        use std::io::{Read, Write};
        let mut request = [0u8; 4096];
        let request_bytes = stream.read(&mut request).expect("read test request");
        assert!(request_bytes > 0, "client must send the request");
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .expect("write test response");
    }));
}

#[tokio::test]
#[serial_test::serial]
async fn default_client_request_budget_bounds_an_accept_then_stall_server() {
    let _guard = InstalledTimeoutsGuard::recording_current();
    install_http_timeouts(HttpTimeouts::from_seconds(5, 2, 300));

    let Some(listener) = stalled_listener() else { return };
    let addr = listener.local_addr().expect("listener address");

    let client = create_default_client();
    let started = std::time::Instant::now();
    let outcome = tokio::time::timeout(STALL_TEST_OUTER_GUARD, client.get(format!("http://{addr}/hang")).send()).await;
    let elapsed = started.elapsed();

    let error = outcome
        .expect("request budget must fire before the outer guard")
        .expect_err("a stalled server must not succeed");
    assert!(error.is_timeout(), "expected a timeout error, got: {error}");
    assert!(elapsed >= Duration::from_secs(2), "2s budget returned after {elapsed:?}");
}

#[tokio::test]
#[serial_test::serial]
async fn default_client_connect_phase_cannot_hang_on_unroutable_host() {
    let _guard = InstalledTimeoutsGuard::recording_current();
    install_http_timeouts(HttpTimeouts::from_seconds(2, 30, 300));

    let client = create_default_client();
    let outcome = tokio::time::timeout(STALL_TEST_OUTER_GUARD, client.get(UNROUTABLE_URL).send()).await;

    // No `is_timeout`/elapsed asserts here: some environments fail fast
    // with "unreachable" instead of timing out. The guarantee under test
    // is that the connect phase always resolves bounded with a diagnostic.
    let error = outcome
        .expect("connect phase must resolve before the outer guard")
        .expect_err("an unroutable endpoint must not succeed");
    assert!(!error.to_string().is_empty(), "failure must carry a diagnostic");
}

#[tokio::test]
#[serial_test::serial]
async fn origin_bound_client_request_budget_bounds_a_stalled_server() {
    let _guard = InstalledTimeoutsGuard::recording_current();
    install_http_timeouts(HttpTimeouts::from_seconds(5, 2, 300));

    let Some(listener) = stalled_listener() else { return };
    let addr = listener.local_addr().expect("listener address");

    let client = create_default_client_without_redirects().expect("origin-bound client builds");
    let started = std::time::Instant::now();
    let outcome = tokio::time::timeout(STALL_TEST_OUTER_GUARD, client.get(format!("http://{addr}/hang")).send()).await;
    let elapsed = started.elapsed();

    let error = outcome
        .expect("request budget must fire before the outer guard")
        .expect_err("a stalled server must not succeed");
    assert!(error.is_timeout(), "expected a timeout error, got: {error}");
    assert!(elapsed >= Duration::from_secs(2), "2s budget returned after {elapsed:?}");
}

#[tokio::test]
#[serial_test::serial]
async fn bounded_clients_still_succeed_against_a_healthy_server() {
    let _guard = InstalledTimeoutsGuard::recording_current();
    install_http_timeouts(HttpTimeouts::from_seconds(5, 5, 300));

    let Some(listener) = bind_fixture_listener() else {
        return;
    };
    let addr = listener.local_addr().expect("listener address");
    respond_once(listener);

    let outcome =
        tokio::time::timeout(STALL_TEST_OUTER_GUARD, create_default_client().get(format!("http://{addr}/")).send())
            .await;
    let body = outcome
        .expect("healthy server must answer before the outer guard")
        .expect("bounded client must succeed")
        .text()
        .await
        .expect("read healthy body");
    assert_eq!(body, "ok");
}

#[tokio::test]
#[serial_test::serial]
async fn apply_connect_timeout_bounds_an_explicit_builder() {
    let _guard = InstalledTimeoutsGuard::recording_current();
    install_http_timeouts(HttpTimeouts::from_seconds(2, 30, 300));

    let client = apply_connect_timeout(Client::builder())
        .build()
        .expect("explicit builder builds");
    let outcome = tokio::time::timeout(STALL_TEST_OUTER_GUARD, client.get(UNROUTABLE_URL).send()).await;

    // Same robustness caveat as the unroutable-host test: the guarantee
    // under test is a bounded connect phase with a diagnostic.
    let error = outcome
        .expect("connect phase must resolve before the outer guard")
        .expect_err("an unroutable endpoint must not succeed");
    assert!(!error.to_string().is_empty(), "failure must carry a diagnostic");
}

/// Serve a scripted sequence of statuses on a background thread, one per
/// connection. Detached like [`respond_once`]: never joined.
fn respond_scripted(listener: std::net::TcpListener, statuses: Vec<u16>) {
    drop(std::thread::spawn(move || {
        use std::io::{Read, Write};
        for status in statuses {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut request = [0u8; 4096];
            if stream.read(&mut request).is_err() {
                break;
            }
            let response = format!("HTTP/1.1 {status} Test\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            if stream.write_all(response.as_bytes()).is_err() {
                break;
            }
        }
    }));
}

/// Reserve an ephemeral port and release it, so connections are refused
/// fast. Returns `None` when the sandbox forbids binding (callers skip).
fn reserve_refused_port() -> Option<u16> {
    match std::net::TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => Some(listener.local_addr().expect("listener address").port()),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => None,
        Err(err) => panic!("reserve refused port: {err}"),
    }
}

fn retry_test_policy() -> RetryPolicy {
    RetryPolicy::from_retries(2, Duration::from_millis(1), Duration::from_millis(5), 2.0)
        .with_jitter(RetryPolicy::DEFAULT_JITTER)
}

fn retry_test_client() -> Client {
    create_client_with_timeouts(Duration::from_secs(5), Duration::from_secs(5))
}

#[tokio::test]
async fn retryable_status_is_retried_until_success() {
    let Some(listener) = bind_fixture_listener() else {
        return;
    };
    let addr = listener.local_addr().expect("listener address");
    respond_scripted(listener, vec![503, 429, 200]);

    let client = retry_test_client();
    let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let policy = retry_test_policy();
    let outcome = tokio::time::timeout(
        STALL_TEST_OUTER_GUARD,
        send_with_retry(&policy, || {
            let _ = attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            client.get(format!("http://{addr}/")).send()
        }),
    )
    .await
    .expect("scripted server must answer before the outer guard")
    .expect("503,429,200 must recover");

    assert_eq!(outcome.status().as_u16(), 200);
    assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 3);
}

#[tokio::test]
async fn exhausted_status_budget_returns_the_final_response() {
    let Some(listener) = bind_fixture_listener() else {
        return;
    };
    let addr = listener.local_addr().expect("listener address");
    respond_scripted(listener, vec![503, 503, 503, 503]);

    let client = retry_test_client();
    let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let policy = retry_test_policy();
    let outcome = tokio::time::timeout(
        STALL_TEST_OUTER_GUARD,
        send_with_retry(&policy, || {
            let _ = attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            client.get(format!("http://{addr}/")).send()
        }),
    )
    .await
    .expect("scripted server must answer before the outer guard")
    .expect("exhaustion returns the response, not an error");

    // The helper reports; the caller decides: a terminal 503 arrives as a
    // response for `error_for_status` handling, not a transport error.
    assert_eq!(outcome.status().as_u16(), 503);
    assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 3);
}

#[tokio::test]
async fn non_retryable_status_returns_immediately() {
    let Some(listener) = bind_fixture_listener() else {
        return;
    };
    let addr = listener.local_addr().expect("listener address");
    respond_scripted(listener, vec![404, 200]);

    let client = retry_test_client();
    let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let policy = retry_test_policy();
    let outcome = tokio::time::timeout(
        STALL_TEST_OUTER_GUARD,
        send_with_retry(&policy, || {
            let _ = attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            client.get(format!("http://{addr}/")).send()
        }),
    )
    .await
    .expect("scripted server must answer before the outer guard")
    .expect("404 must arrive as a response");

    // Asymmetric partner to the 503/429 recovery: 404 never retries, so the
    // scripted 200 is never consumed.
    assert_eq!(outcome.status().as_u16(), 404);
    assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn transport_failure_is_retried_then_returned() {
    let Some(port) = reserve_refused_port() else {
        return;
    };

    let client = retry_test_client();
    let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let policy = retry_test_policy();
    let outcome = tokio::time::timeout(
        STALL_TEST_OUTER_GUARD,
        send_with_retry(&policy, || {
            let _ = attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            client.get(format!("http://127.0.0.1:{port}/")).send()
        }),
    )
    .await
    .expect("refused connections must resolve before the outer guard");

    assert!(outcome.is_err(), "a refused port must not succeed");
    assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 3);
}

#[tokio::test]
async fn builder_error_fails_fast_without_retry() {
    let client = retry_test_client();
    let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let policy = retry_test_policy();
    let outcome = send_with_retry(&policy, || {
        let _ = attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        client.get("http://exa mple.invalid/").send()
    })
    .await;

    // A malformed request can never succeed on retry: one attempt, and the
    // error must be recognizable as a construction failure.
    let error = outcome.expect_err("a malformed URL must not succeed");
    assert!(error.is_builder(), "expected a builder error, got: {error}");
    assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn transport_only_helper_ignores_retryable_status() {
    let Some(listener) = bind_fixture_listener() else {
        return;
    };
    let addr = listener.local_addr().expect("listener address");
    respond_scripted(listener, vec![503, 200]);

    let client = retry_test_client();
    let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let policy = RetryPolicy::from_retries(1, Duration::from_millis(1), Duration::from_millis(5), 2.0)
        .with_jitter(RetryPolicy::DEFAULT_JITTER);
    let outcome = tokio::time::timeout(
        STALL_TEST_OUTER_GUARD,
        send_with_retry_transport_only(&policy, || {
            let _ = attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            client.get(format!("http://{addr}/")).send()
        }),
    )
    .await
    .expect("scripted server must answer before the outer guard")
    .expect("503 must arrive as a response");

    assert_eq!(outcome.status().as_u16(), 503);
    assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn transport_only_helper_still_retries_transport_failure() {
    let Some(port) = reserve_refused_port() else {
        return;
    };

    let client = retry_test_client();
    let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let policy = RetryPolicy::from_retries(1, Duration::from_millis(1), Duration::from_millis(5), 2.0)
        .with_jitter(RetryPolicy::DEFAULT_JITTER);
    let outcome = tokio::time::timeout(
        STALL_TEST_OUTER_GUARD,
        send_with_retry_transport_only(&policy, || {
            let _ = attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            client.get(format!("http://127.0.0.1:{port}/")).send()
        }),
    )
    .await
    .expect("refused connections must resolve before the outer guard");

    assert!(outcome.is_err(), "a refused port must not succeed");
    assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[test]
fn redirect_target_allowed_keeps_credentials_within_origin() {
    let allowed = [
        ("http://api.example/v1", "http://api.example/v1/"),
        ("http://api.example/v1", "http://api.example:80/v1/"),
        ("http://api.example/v1", "https://api.example/v1"),
        ("https://api.example/v1", "https://api.example/v2"),
        ("http://127.0.0.1:8080/a", "http://127.0.0.1:8080/b"),
    ];
    for (previous, next) in allowed {
        let previous = reqwest::Url::parse(previous).unwrap();
        let next = reqwest::Url::parse(next).unwrap();
        assert!(redirect_target_allowed(&next, &previous), "must follow {previous} -> {next}");
    }

    let denied = [
        ("http://api.example/v1", "http://evil.example/v1"),
        ("http://api.example/v1", "http://api.example:8080/v1"),
        ("https://api.example/v1", "http://api.example/v1"),
        ("https://api.example/v1", "http://api.example:443/v1"),
        ("https://api.example/v1", "https://api.example:8443/v1"),
        ("http://api.example/v1", "file:///etc/passwd"),
    ];
    for (previous, next) in denied {
        let previous = reqwest::Url::parse(previous).unwrap();
        let next = reqwest::Url::parse(next).unwrap();
        assert!(!redirect_target_allowed(&next, &previous), "must stop {previous} -> {next}");
    }
}

/// Accept one connection and return the first line the client sends.
fn first_request_line(listener: std::net::TcpListener) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        use std::io::{BufRead, Write};
        let (stream, _) = listener.accept().expect("connection");
        let mut line = String::new();
        let read = std::io::BufReader::new(&stream).read_line(&mut line).expect("request line");
        assert_ne!(read, 0, "client closed without a request");
        (&stream)
            .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
            .expect("response");
        line
    })
}

fn client_with_environment(variables: &[(&str, String)]) -> Client {
    let lookup = |name: &str| variables.iter().find(|(key, _)| *key == name).map(|(_, value)| value.clone());
    environment_proxies(lookup)
        .into_iter()
        .fold(ClientBuilder::new().no_proxy().timeout(Duration::from_secs(5)), ClientBuilder::proxy)
        .build()
        .expect("client")
}

#[tokio::test]
async fn environment_proxy_carries_remote_requests() {
    for (name, url, expected) in [
        ("HTTP_PROXY", "http://remote.invalid/path", "GET http://remote.invalid/path HTTP/1.1"),
        ("all_proxy", "http://remote.invalid/path", "GET http://remote.invalid/path HTTP/1.1"),
        ("https_proxy", "https://remote.invalid/path", "CONNECT remote.invalid:443 HTTP/1.1"),
    ] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address");
        let server = first_request_line(listener);
        let client = client_with_environment(&[(name, format!("http://{address}"))]);
        // The stub proxy cannot complete a TLS tunnel, so only the request it received matters.
        drop(client.get(url).send().await);
        assert_eq!(server.join().expect("server").trim_end(), expected, "{name}");
    }
}

#[tokio::test]
async fn loopback_requests_bypass_the_environment_proxy() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = listener.local_addr().expect("address");
    let server = first_request_line(listener);
    let client = client_with_environment(&[
        ("HTTP_PROXY", "http://proxy.invalid:9".to_owned()),
        ("NO_PROXY", "internal.example".to_owned()),
    ]);
    let response = client
        .get(format!("http://{address}/tags"))
        .send()
        .await
        .expect("direct request");
    assert_eq!(response.status(), 204);
    assert_eq!(server.join().expect("server").trim_end(), "GET /tags HTTP/1.1");
}

#[test]
fn unsupported_proxies_are_skipped() {
    let count = |value: &str| environment_proxies(|name| (name == "ALL_PROXY").then(|| value.to_owned())).len();
    assert_eq!(count("http://proxy.example:3128"), 2);
    assert_eq!(count("socks5://proxy.example:1080"), 0);
    assert_eq!(count("  "), 0);
}
