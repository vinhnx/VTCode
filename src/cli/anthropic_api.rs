use anyhow::Result;

#[cfg(feature = "anthropic-api")]
pub(super) async fn handle_anthropic_api_command(
    core_cfg: vtcode_core::config::types::AgentConfig,
    vt_cfg: &vtcode_core::config::VTCodeConfig,
    port: u16,
    host: String,
) -> Result<()> {
    use std::net::SocketAddr;

    let app = router(&core_cfg, vt_cfg)?;

    let addr = format!("{host}:{port}")
        .parse::<SocketAddr>()
        .map_err(|e| anyhow::anyhow!("Invalid address {host}:{port}: {e}"))?;

    println!("Anthropic API server starting on http://{addr}");
    println!("Compatible with Anthropic Messages API at /v1/messages");
    println!("Press Ctrl+C to stop the server");

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| anyhow::anyhow!("Failed to bind to address {addr}: {e}"))?;

    ::axum::serve(listener, app)
        .with_graceful_shutdown(vtcode_core::shutdown::shutdown_signal_logged("server"))
        .await
        .map_err(|e| anyhow::anyhow!("Server error: {e}"))?;

    Ok(())
}

/// The server's routes, backed by the provider the user configured.
#[cfg(feature = "anthropic-api")]
fn router(
    core_cfg: &vtcode_core::config::types::AgentConfig,
    vt_cfg: &vtcode_core::config::VTCodeConfig,
) -> Result<::axum::Router> {
    use vtcode_core::llm::providers::anthropic::api::{AnthropicApiServerState, create_router};

    let provider = crate::agent::runloop::unified::session_setup::create_provider_client(core_cfg, Some(vt_cfg))?;
    Ok(create_router(AnthropicApiServerState::new(std::sync::Arc::from(provider), core_cfg.model.clone())))
}

#[cfg(not(feature = "anthropic-api"))]
pub(super) async fn handle_anthropic_api_command(
    _core_cfg: vtcode_core::config::types::AgentConfig,
    _vt_cfg: &vtcode_core::config::VTCodeConfig,
    _port: u16,
    _host: String,
) -> Result<()> {
    Err(anyhow::anyhow!("Anthropic API server is not enabled. Recompile with --features anthropic-api"))
}

#[cfg(all(test, feature = "anthropic-api"))]
mod tests {
    use serde_json::{Value, json};
    use vtcode_core::config::VTCodeConfig;

    async fn serve(app: ::axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        let _server = tokio::spawn(async move { ::axum::serve(listener, app).await });
        format!("http://{address}")
    }

    /// The model name alone cannot select the provider here, so only the
    /// configured provider and endpoint can produce this answer.
    #[tokio::test]
    async fn the_server_forwards_to_the_configured_provider_and_endpoint() {
        let upstream = ::axum::Router::new().route(
            "/v1/chat/completions",
            ::axum::routing::post(|| async {
                ::axum::Json(json!({
                    "id": "x", "object": "chat.completion", "model": "private-model",
                    "choices": [{ "index": 0, "finish_reason": "stop",
                        "message": { "role": "assistant", "content": "from the gateway" } }],
                    "usage": { "prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2 }
                }))
            }),
        );
        let mut settings = VTCodeConfig::default();
        settings.provider_overrides.entry("mistral".to_string()).or_default().base_url =
            Some(format!("{}/v1", serve(upstream).await));
        let mut config = crate::cli::tests::runtime_config();
        config.provider = "mistral".to_string();
        config.model = "private-model".to_string();
        config.api_key = "fixture-key".to_string();

        let server = serve(super::router(&config, &settings).expect("router")).await;
        let response = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("client")
            .post(format!("{server}/v1/messages"))
            .header("origin", "https://attacker.example")
            .json(&json!({
                "model": "private-model", "max_tokens": 16,
                "messages": [{ "role": "user", "content": "hello" }]
            }))
            .send()
            .await
            .expect("response");
        assert_eq!(response.status(), 200);
        // The server spends the user's credential, so no website may read it.
        assert!(response.headers().get("access-control-allow-origin").is_none());
        let body: Value =
            vtcode_commons::http_body::read_json_limited(response, vtcode_commons::http_body::API_BODY_LIMIT_BYTES)
                .await
                .expect("message");
        assert_eq!(body["content"][0]["text"], "from the gateway", "{body}");
    }
}
