use super::*;
use assert_fs::TempDir;
use serial_test::serial;
use std::path::PathBuf;

struct TestAuthDirGuard {
    previous: Option<PathBuf>,
    temp_dir: Option<TempDir>,
}

impl TestAuthDirGuard {
    fn new() -> Self {
        let temp_dir = TempDir::new().expect("temp dir");
        let previous =
            crate::storage_paths::auth_storage_dir_override_for_tests().expect("read previous auth dir override");
        crate::storage_paths::set_auth_storage_dir_override_for_tests(Some(temp_dir.path().to_path_buf()))
            .expect("set auth dir override");
        Self { previous, temp_dir: Some(temp_dir) }
    }
}

impl Drop for TestAuthDirGuard {
    fn drop(&mut self) {
        crate::storage_paths::set_auth_storage_dir_override_for_tests(self.previous.clone())
            .expect("restore auth dir override");
        if let Some(temp_dir) = self.temp_dir.take() {
            drop(temp_dir.close());
        }
    }
}

fn read_http_request(stream: &mut std::net::TcpStream) -> String {
    use std::io::Read;
    let mut request = Vec::new();
    let mut chunk = [0_u8; 1024];
    loop {
        let count = stream.read(&mut chunk).expect("request");
        if count == 0 {
            break;
        }
        request.extend_from_slice(&chunk[..count]);
        let Some(header_end) = request.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let body_start = header_end + 4;
        let headers = String::from_utf8_lossy(&request[..header_end]);
        let content_length = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        if request.len() >= body_start + content_length {
            break;
        }
    }
    String::from_utf8_lossy(&request).into_owned()
}

fn sample_config() -> McpOAuthConfig {
    McpOAuthConfig {
        authorization_url: "https://example.com/oauth/authorize".to_string(),
        token_url: "https://example.com/oauth/token".to_string(),
        client_id: "client-123".to_string(),
        scopes: vec!["mcp:read".to_string(), "mcp:write".to_string()],
        audience: Some("mcp-api".to_string()),
        callback_port: 8123,
        flow_timeout_secs: 120,
        credentials_store_mode: AuthCredentialsStoreMode::File,
        extra_auth_params: BTreeMap::from([("prompt".to_string(), "consent".to_string())]),
        extra_token_params: BTreeMap::new(),
    }
}

#[test]
fn validate_rejects_dangerous_endpoint_schemes() {
    let mut config = sample_config();
    for (field, url) in [
        ("authorization_url", "javascript:alert(1)"),
        ("authorization_url", "data:text/html,<script>alert(1)</script>"),
        ("token_url", "file:///etc/passwd"),
        ("token_url", "vbscript:msgbox(1)"),
        ("token_url", "http://example.com/token"),
        ("authorization_url", "http://example.com/auth"),
    ] {
        let mut bad = config.clone();
        if field == "authorization_url" {
            bad.authorization_url = url.to_string();
        } else {
            bad.token_url = url.to_string();
        }
        let error = bad.validate("demo").expect_err("dangerous scheme must fail validation");
        let message = format!("{error:#}");
        if url.starts_with("http://") {
            assert!(message.contains("HTTPS"), "unexpected error for {url}: {message}");
        } else {
            assert!(message.contains("http(s) URL"), "unexpected error for {url}: {message}");
        }
    }
    config.token_url = "http://127.0.0.1:1/token".to_string();
    config.validate("demo").expect("loopback http stays allowed");
}

#[test]
fn prepare_login_for_resource_rejects_dangerous_resource_scheme() {
    let service = McpOAuthService::new();
    let error = service
        .prepare_login_for_resource("demo", &sample_config(), "javascript:alert(1)")
        .expect_err("dangerous resource scheme must fail");
    assert!(format!("{error:#}").contains("http(s) URL"), "unexpected error: {error:#}");
}

#[test]
fn prepare_login_builds_expected_auth_url() {
    let service = McpOAuthService::new();
    let prepared = service
        .prepare_login_for_resource("demo", &sample_config(), "https://mcp.example/api")
        .expect("prepare login");

    assert!(prepared.auth_url.contains("response_type=code"));
    assert!(prepared.auth_url.contains("client_id=client-123"));
    assert!(prepared.auth_url.contains("scope=mcp%3Aread+mcp%3Awrite"));
    assert!(prepared.auth_url.contains("audience=mcp-api"));
    assert!(prepared.auth_url.contains("prompt=consent"));
    assert!(prepared.auth_url.contains("code_challenge="));
    assert!(prepared.auth_url.contains("state="));
    assert!(prepared.auth_url.contains("resource=https%3A%2F%2Fmcp.example%2Fapi"));
    assert_eq!(prepared.callback_port, 8123);
    assert_eq!(prepared.timeout_secs, 120);
    // The CSRF state is a per-login secret: `Debug` must not render it.
    assert!(format!("{prepared:?}").contains("state: \"[REDACTED]\""));
}

#[tokio::test]
async fn login_completion_rejects_changed_configuration_before_exchange() {
    let service = McpOAuthService::new();
    let config = sample_config();
    let prepared = service
        .prepare_login_for_resource("demo", &config, "https://mcp.example/api")
        .expect("prepare");
    let mut changed = config.clone();
    changed.token_url = "http://127.0.0.1:1/unexpected".to_string();
    let error = service
        .complete_login("demo", &changed, &prepared, "code")
        .await
        .expect_err("reject changed config");
    assert!(format!("{error:#}").contains("configuration changed during login"));
}

#[tokio::test]
#[serial]
async fn bound_login_exchanges_and_resolves_for_the_same_resource() {
    use std::io::Write;
    let _guard = TestAuthDirGuard::new();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let address = listener.local_addr().expect("address");
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .expect("timeout");
        let request = read_http_request(&mut stream);
        assert!(request.starts_with("POST /token HTTP/1.1"));
        assert!(
            request.contains("resource=https%3A%2F%2Fmcp.example%2Fresource"),
            "token exchange must carry the protected resource: {request}"
        );
        let body = r#"{"access_token":"fixture-access","token_type":"Bearer","expires_in":3600}"#;
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).expect("response");
    });
    let mut config = sample_config();
    config.token_url = format!("http://{address}/token");
    let service = McpOAuthService::new();
    let resource = "https://mcp.example/resource";
    let prepared = service.prepare_login_for_resource("demo", &config, resource).expect("prepare");
    let completion = service
        .complete_login("demo", &config, &prepared, "fixture-code")
        .await
        .expect("complete");
    assert_eq!(completion.name, "demo");
    assert_eq!(
        service
            .resolve_access_token_for_resource("demo", &config, resource)
            .await
            .expect("resolve")
            .as_deref(),
        Some("fixture-access")
    );
    server.join().expect("server");
}

#[tokio::test]
#[serial]
async fn failed_refresh_points_the_user_at_relogin() {
    use std::io::Write;
    let _guard = TestAuthDirGuard::new();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let address = listener.local_addr().expect("address");
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .expect("timeout");
        let request = read_http_request(&mut stream);
        assert!(request.contains("grant_type=refresh_token"), "unexpected request: {request}");
        assert!(
            request.contains("resource=https%3A%2F%2Fmcp.example%2Fapi"),
            "refresh must stay bound to the resource: {request}"
        );
        let body = r#"{"error":"invalid_grant"}"#;
        write!(
            stream,
            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("response");
    });

    let mut config = sample_config();
    config.token_url = format!("http://{address}/token");
    let service = McpOAuthService::new();
    let resource = "https://mcp.example/api";
    let binding = McpOAuthBinding::new("demo", &config, resource).expect("binding");
    save_token(
        "demo",
        &McpOAuthToken {
            access_token: "stale".to_string(),
            refresh_token: Some("revoked".to_string()),
            token_type: Some("Bearer".to_string()),
            scope: None,
            obtained_at: 0,
            expires_at: Some(1),
            binding: Some(binding),
        },
        config.credentials_store_mode,
    )
    .expect("store expired token");

    let error = service
        .resolve_access_token_for_resource("demo", &config, resource)
        .await
        .expect_err("a refused refresh must not resolve");
    let message = format!("{error:#}");
    assert!(message.contains("Run `vtcode mcp login demo` again"), "the failure must name the fix: {message}");
    assert!(message.contains("HTTP 400"), "the underlying failure must stay visible: {message}");
    server.join().expect("server");
}

#[tokio::test]
async fn token_exchange_does_not_follow_redirects_or_echo_error_bodies() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let address = listener.local_addr().expect("address");
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut buffer = [0_u8; 4096];
        let _count = stream.read(&mut buffer).expect("request");
        let body = "sensitive-reflected-value";
        write!(stream, "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://127.0.0.1:1/steal\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).expect("response");
    });
    let error = send_token_request(&format!("http://{address}/token"), &[("code".into(), "secret".into())])
        .await
        .expect_err("redirect must fail");
    let message = format!("{error:#}");
    assert!(message.contains("307"), "{message}");
    assert!(!message.contains("sensitive-reflected-value"));
    server.join().expect("server");
}

#[test]
fn resource_binding_is_sent_on_authorization_and_token_requests() {
    let service = McpOAuthService::new();
    let config = sample_config();
    let resource = "https://mcp.example/api";

    let prepared = service.prepare_login_for_resource("demo", &config, resource).expect("prepare");
    assert!(
        prepared.auth_url.contains("resource=https%3A%2F%2Fmcp.example%2Fapi"),
        "authorization URL must carry the protected resource: {}",
        prepared.auth_url
    );

    let challenge = generate_pkce_challenge().expect("pkce");
    let form = code_exchange_form(&config, "code", &challenge, resource);
    assert_eq!(form.iter().filter(|(key, _)| key == "resource").count(), 1);
    assert!(form.iter().any(|(key, value)| key == "resource" && value == resource));

    let current = McpOAuthToken {
        access_token: "access".to_string(),
        refresh_token: Some("refresh".to_string()),
        token_type: Some("Bearer".to_string()),
        scope: None,
        obtained_at: now_secs(),
        expires_at: None,
        binding: None,
    };
    let form = refresh_form(&config, &current, resource).expect("refresh form");
    assert_eq!(form.iter().filter(|(key, _)| key == "resource").count(), 1);
    assert!(form.iter().any(|(key, value)| key == "resource" && value == resource));
}

#[test]
fn reserved_extra_params_cannot_override_the_request_binding() {
    let mut conflicting_token = sample_config();
    let _ = conflicting_token
        .extra_token_params
        .insert("Resource".to_string(), "https://explicit.example".to_string());
    let error = conflicting_token.validate("demo").expect_err("reserved token param must fail");
    assert!(
        format!("{error:#}").contains("must not set reserved parameter 'resource'"),
        "unexpected error: {error:#}"
    );

    let mut conflicting_auth = sample_config();
    let _ = conflicting_auth
        .extra_auth_params
        .insert("state".to_string(), "attacker-state".to_string());
    let error = conflicting_auth.validate("demo").expect_err("reserved auth param must fail");
    assert!(
        format!("{error:#}").contains("must not set reserved parameter 'state'"),
        "unexpected error: {error:#}"
    );

    // Non-reserved extras keep working, including refresh scope narrowing.
    let mut allowed = sample_config();
    let _ = allowed.extra_token_params.insert("scope".to_string(), "mcp:read".to_string());
    let _ = allowed
        .extra_token_params
        .insert("client_secret".to_string(), "secret".to_string());
    let _ = allowed.extra_auth_params.insert("prompt".to_string(), "consent".to_string());
    allowed.validate("demo").expect("non-reserved extras stay configurable");

    // Extra token params may hold a client secret, so Debug shows keys only.
    let debug = format!("{allowed:?}");
    assert!(debug.contains("client_secret"));
    assert!(!debug.contains("\"secret\""), "token param values must be redacted: {debug}");
    let binding = McpOAuthBinding::new("demo", &allowed, "https://mcp.example/api").expect("binding");
    let binding_debug = format!("{binding:?}");
    assert!(
        !binding_debug.contains("\"secret\""),
        "binding token param values must be redacted: {binding_debug}"
    );
}

#[test]
#[serial]
fn status_reflects_stored_token() {
    let _guard = TestAuthDirGuard::new();
    let service = McpOAuthService::new();
    let config = sample_config();
    let resource = "https://mcp.example/api";
    assert!(matches!(
        service.status_for_resource("demo", &config, resource).expect("status"),
        McpOAuthStatus::NotAuthenticated
    ));

    save_token(
        "demo",
        &McpOAuthToken {
            access_token: "access".to_string(),
            refresh_token: Some("refresh".to_string()),
            token_type: Some("Bearer".to_string()),
            scope: Some("mcp:read".to_string()),
            obtained_at: now_secs(),
            expires_at: Some(now_secs() + 3600),
            binding: Some(McpOAuthBinding::new("demo", &config, resource).expect("binding")),
        },
        config.credentials_store_mode,
    )
    .expect("save token");

    let status = service.status_for_resource("demo", &config, resource).expect("status");
    assert!(matches!(status, McpOAuthStatus::Authenticated { expires_in: Some(_), .. }));
}

#[tokio::test]
#[serial]
async fn token_resolution_requires_matching_resource_and_oauth_identity() {
    let _guard = TestAuthDirGuard::new();
    let service = McpOAuthService::new();
    let config = sample_config();
    let resource = "https://mcp.example/api";
    let binding = McpOAuthBinding::new("demo", &config, resource).expect("binding");
    let mut token = McpOAuthToken {
        access_token: "access".to_string(),
        refresh_token: Some("refresh".to_string()),
        token_type: None,
        scope: None,
        obtained_at: now_secs(),
        expires_at: None,
        binding: Some(binding),
    };
    let debug = format!("{token:?}");
    assert!(!debug.contains("\"access\""));
    assert!(!debug.contains("\"refresh\""));
    save_token("demo", &token, config.credentials_store_mode).expect("store token");
    assert_eq!(
        service
            .resolve_access_token_for_resource("demo", &config, resource)
            .await
            .expect("resolve")
            .as_deref(),
        Some("access")
    );
    // A mismatched expired token must be rejected before any refresh request.
    token.expires_at = Some(1);
    save_token("demo", &token, config.credentials_store_mode).expect("store expired token");
    let mut changed = config.clone();
    changed.token_url = "https://other.example/token".to_string();
    for (candidate, endpoint) in [(&changed, resource), (&config, "https://other.example/api")] {
        assert_eq!(
            service
                .resolve_access_token_for_resource("demo", candidate, endpoint)
                .await
                .expect("resolve"),
            None
        );
        assert!(matches!(
            service.status_for_resource("demo", candidate, endpoint).expect("status"),
            McpOAuthStatus::NotAuthenticated
        ));
    }
    let mut changed_client = config.clone();
    changed_client.client_id = "other-client".to_string();
    assert_eq!(
        service
            .resolve_access_token_for_resource("demo", &changed_client, resource)
            .await
            .expect("resolve"),
        None
    );
    let mut changed_auth = config.clone();
    changed_auth.authorization_url = "https://other.example/authorize".to_string();
    assert_eq!(
        service
            .resolve_access_token_for_resource("demo", &changed_auth, resource)
            .await
            .expect("resolve"),
        None
    );
    assert_eq!(
        service
            .resolve_access_token_for_resource("demo_", &config, resource)
            .await
            .expect("resolve"),
        None
    );
    token.binding = None;
    save_token("demo", &token, config.credentials_store_mode).expect("store unbound token");
    assert_eq!(
        service
            .resolve_access_token_for_resource("demo", &config, resource)
            .await
            .expect("resolve"),
        None
    );
}

#[test]
#[serial]
fn legacy_and_colliding_provider_names_are_not_reused() {
    let _guard = TestAuthDirGuard::new();
    let legacy = CredentialStorage::new("vtcode", "mcp_oauth_a_b");
    legacy
        .store_with_mode("old-unbound-token", AuthCredentialsStoreMode::File)
        .expect("legacy token");
    assert!(load_token("a/b", AuthCredentialsStoreMode::File).expect("first load").is_none());
    assert!(
        load_token("a_b", AuthCredentialsStoreMode::File)
            .expect("second load")
            .is_none()
    );
    let token = McpOAuthToken {
        access_token: "first".to_string(),
        refresh_token: None,
        token_type: None,
        scope: None,
        obtained_at: now_secs(),
        expires_at: None,
        binding: None,
    };
    save_token("a/b", &token, AuthCredentialsStoreMode::File).expect("first token");
    assert!(
        load_token("a_b", AuthCredentialsStoreMode::File)
            .expect("second load")
            .is_none()
    );
    clear_token("a_b", AuthCredentialsStoreMode::File).expect("clear second");
    assert_eq!(
        load_token("a/b", AuthCredentialsStoreMode::File)
            .expect("first load")
            .expect("first token")
            .access_token,
        "first"
    );
}

#[test]
#[serial]
fn logout_clears_stored_token() {
    let _guard = TestAuthDirGuard::new();
    let service = McpOAuthService::new();
    let storage_mode = AuthCredentialsStoreMode::File;
    save_token(
        "demo",
        &McpOAuthToken {
            access_token: "access".to_string(),
            refresh_token: None,
            token_type: Some("Bearer".to_string()),
            scope: None,
            obtained_at: now_secs(),
            expires_at: None,
            binding: None,
        },
        storage_mode,
    )
    .expect("save token");

    drop(service.logout("demo", storage_mode).expect("logout"));
    assert!(load_token("demo", storage_mode).expect("load").is_none());
}

#[tokio::test]
async fn token_response_requires_bearer_and_non_empty_access_token() {
    use std::io::{Read, Write};

    for (body, expected) in [
        (r#"{"access_token":"token","token_type":"DPoP"}"#, "unsupported token type"),
        (r#"{"access_token":"   ","token_type":"Bearer"}"#, "did not include an access token"),
        (r#"{"access_token":"token","token_type":"mac"}"#, "unsupported token type"),
    ] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
        let address = listener.local_addr().expect("address");
        let body = body.to_string();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buffer = [0_u8; 4096];
            let _ = stream.read(&mut buffer).expect("request");
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .expect("response");
        });
        let error = send_token_request(&format!("http://{address}/token"), &[])
            .await
            .expect_err("token response must be rejected");
        assert!(format!("{error:#}").contains(expected), "unexpected error: {error:#}");
        server.join().expect("server");
    }

    // Bearer is case-insensitive and the access token is normalized.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let address = listener.local_addr().expect("address");
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut buffer = [0_u8; 4096];
        let _ = stream.read(&mut buffer).expect("request");
        let body = r#"{"access_token":" token ","token_type":"bearer","expires_in":60}"#;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("response");
    });
    let token = send_token_request(&format!("http://{address}/token"), &[])
        .await
        .expect("bearer token accepted");
    assert_eq!(token.access_token, "token");
    server.join().expect("server");
}

#[tokio::test]
#[serial]
async fn status_reports_expired_unrefreshable_tokens_as_signed_out() {
    let _guard = TestAuthDirGuard::new();
    let service = McpOAuthService::new();
    let config = sample_config();
    let resource = "https://mcp.example/api";
    let binding = McpOAuthBinding::new("demo", &config, resource).expect("binding");
    let mut token = McpOAuthToken {
        access_token: "access".to_string(),
        refresh_token: None,
        token_type: Some("Bearer".to_string()),
        scope: None,
        obtained_at: now_secs().saturating_sub(120),
        expires_at: Some(now_secs().saturating_sub(60)),
        binding: Some(binding),
    };
    save_token("demo", &token, config.credentials_store_mode).expect("save expired token");

    assert!(matches!(
        service.status_for_resource("demo", &config, resource).expect("status"),
        McpOAuthStatus::NotAuthenticated
    ));
    // Resolution points the user at the re-login command instead of failing on
    // a malformed refresh request.
    let error = service
        .resolve_access_token_for_resource("demo", &config, resource)
        .await
        .expect_err("expired token without a refresh token must not resolve");
    assert!(format!("{error:#}").contains("Run `vtcode mcp login demo` again"), "unexpected error: {error:#}");

    // A blank refresh token is not a refresh token.
    token.refresh_token = Some("   ".to_string());
    save_token("demo", &token, config.credentials_store_mode).expect("save blank refresh token");
    assert!(matches!(
        service.status_for_resource("demo", &config, resource).expect("status"),
        McpOAuthStatus::NotAuthenticated
    ));
    let error = service
        .resolve_access_token_for_resource("demo", &config, resource)
        .await
        .expect_err("blank refresh token must not resolve");
    assert!(format!("{error:#}").contains("Run `vtcode mcp login demo` again"), "unexpected error: {error:#}");

    // With a real refresh token the expired credential is recoverable.
    token.refresh_token = Some("refresh".to_string());
    save_token("demo", &token, config.credentials_store_mode).expect("save refreshable token");
    assert!(matches!(
        service.status_for_resource("demo", &config, resource).expect("status"),
        McpOAuthStatus::Authenticated { expires_in: Some(0), .. }
    ));
}

#[tokio::test]
#[serial]
async fn stored_non_bearer_tokens_are_treated_as_signed_out() {
    let _guard = TestAuthDirGuard::new();
    let service = McpOAuthService::new();
    let config = sample_config();
    let resource = "https://mcp.example/api";
    let binding = McpOAuthBinding::new("demo", &config, resource).expect("binding");
    save_token(
        "demo",
        &McpOAuthToken {
            access_token: "access".to_string(),
            refresh_token: Some("refresh".to_string()),
            token_type: Some("DPoP".to_string()),
            scope: None,
            obtained_at: now_secs(),
            expires_at: None,
            binding: Some(binding),
        },
        config.credentials_store_mode,
    )
    .expect("store non-bearer token");

    // A token issued before strict validation must not be replayed as Bearer.
    assert!(matches!(
        service.status_for_resource("demo", &config, resource).expect("status"),
        McpOAuthStatus::NotAuthenticated
    ));
    assert_eq!(
        service
            .resolve_access_token_for_resource("demo", &config, resource)
            .await
            .expect("resolve"),
        None
    );
}
