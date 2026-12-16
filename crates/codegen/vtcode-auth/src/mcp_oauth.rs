//! OAuth support for HTTP MCP providers.

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::credentials::{AuthCredentialsStoreMode, CredentialStorage};
use crate::pkce::{PkceChallenge, generate_pkce_challenge};

const DEFAULT_CALLBACK_PORT: u16 = 8768;
const DEFAULT_FLOW_TIMEOUT_SECS: u64 = 300;
const REFRESH_SKEW_SECS: u64 = 60;

/// Configuration for OAuth-enabled MCP HTTP providers.
#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct McpOAuthConfig {
    /// OAuth authorization endpoint. Must be an http(s) URL with a host.
    pub authorization_url: String,
    /// OAuth token endpoint. Must be an http(s) URL with a host.
    pub token_url: String,
    /// OAuth client identifier.
    pub client_id: String,
    /// Requested scopes.
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Optional audience hint sent with the auth and token requests. The
    /// protected endpoint is sent separately as the RFC 8707 `resource`.
    #[serde(default)]
    audience: Option<String>,
    /// Local callback server port.
    pub callback_port: u16,
    /// Browser-flow timeout in seconds.
    flow_timeout_secs: u64,
    /// Credential storage backend for this provider's token.
    #[serde(default)]
    pub credentials_store_mode: AuthCredentialsStoreMode,
    /// Extra query parameters appended to the authorization URL. Parameters
    /// that VT Code sets itself (PKCE, state, resource, client fields) are
    /// rejected so the request cannot drift from the stored token binding.
    #[serde(default)]
    extra_auth_params: BTreeMap<String, String>,
    /// Extra form fields appended to token exchanges and refreshes. Parameters
    /// that VT Code sets itself (grant, code, resource, audience, client
    /// fields) are rejected; `scope` stays available for refresh narrowing.
    #[serde(default)]
    extra_token_params: BTreeMap<String, String>,
}

impl Default for McpOAuthConfig {
    fn default() -> Self {
        Self {
            authorization_url: String::new(),
            token_url: String::new(),
            client_id: String::new(),
            scopes: Vec::new(),
            audience: None,
            callback_port: DEFAULT_CALLBACK_PORT,
            flow_timeout_secs: DEFAULT_FLOW_TIMEOUT_SECS,
            credentials_store_mode: AuthCredentialsStoreMode::default(),
            extra_auth_params: BTreeMap::new(),
            extra_token_params: BTreeMap::new(),
        }
    }
}

/// Renders parameter names without their values: `extra_token_params` can hold
/// a `client_secret`, so it must never reach a log through `Debug`.
struct RedactedParams<'a>(&'a BTreeMap<String, String>);

impl std::fmt::Debug for RedactedParams<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_map()
            .entries(self.0.keys().map(|key| (key, "[REDACTED]")))
            .finish()
    }
}

impl std::fmt::Debug for McpOAuthConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpOAuthConfig")
            .field("authorization_url", &self.authorization_url)
            .field("token_url", &self.token_url)
            .field("client_id", &self.client_id)
            .field("scopes", &self.scopes)
            .field("audience", &self.audience)
            .field("callback_port", &self.callback_port)
            .field("flow_timeout_secs", &self.flow_timeout_secs)
            .field("credentials_store_mode", &self.credentials_store_mode)
            .field("extra_auth_params", &self.extra_auth_params)
            .field("extra_token_params", &RedactedParams(&self.extra_token_params))
            .finish()
    }
}

/// Allowlist-based endpoint check: only `http(s)` URLs with a host.
///
/// Configured OAuth endpoints and the protected resource all pass through
/// here so a `javascript:`/`data:`/shell-metachar URL fails at prepare time,
/// never at `webbrowser::open` or `reqwest` time.
fn validate_endpoint_url(what: &str, provider_name: &str, raw: &str) -> Result<Url> {
    vtcode_commons::validation::validate_secure_http_url(raw, &format!("MCP provider '{provider_name}' {what}"))
}

/// Authorization-request parameters VT Code builds itself. Letting a config
/// inject them would duplicate them or silently break the state/PKCE checks.
const RESERVED_AUTH_PARAMS: &[&str] = &[
    "response_type",
    "client_id",
    "redirect_uri",
    "code_challenge",
    "code_challenge_method",
    "state",
    "scope",
    "audience",
    "resource",
];

/// Token-request parameters VT Code builds itself. `scope` is intentionally
/// absent: RFC 6749 §6 lets a refresh request narrow the granted scope.
const RESERVED_TOKEN_PARAMS: &[&str] = &[
    "grant_type",
    "client_id",
    "code",
    "redirect_uri",
    "code_verifier",
    "refresh_token",
    "audience",
    "resource",
];

impl McpOAuthConfig {
    fn validate(&self, provider_name: &str) -> Result<()> {
        if self.authorization_url.trim().is_empty() {
            bail!("MCP provider '{provider_name}' is missing oauth.authorization_url");
        }
        if self.token_url.trim().is_empty() {
            bail!("MCP provider '{provider_name}' is missing oauth.token_url");
        }
        if self.client_id.trim().is_empty() {
            bail!("MCP provider '{provider_name}' is missing oauth.client_id");
        }
        drop(validate_endpoint_url("oauth.authorization_url", provider_name, &self.authorization_url)?);
        drop(validate_endpoint_url("oauth.token_url", provider_name, &self.token_url)?);
        reject_reserved_params(&self.extra_auth_params, RESERVED_AUTH_PARAMS, provider_name, "extra_auth_params")?;
        reject_reserved_params(&self.extra_token_params, RESERVED_TOKEN_PARAMS, provider_name, "extra_token_params")?;
        Ok(())
    }

    fn callback_url(&self) -> String {
        format!("http://localhost:{}/auth/callback", self.callback_port)
    }
}

fn reject_reserved_params(
    params: &BTreeMap<String, String>,
    reserved: &[&str],
    provider_name: &str,
    field: &str,
) -> Result<()> {
    for key in params.keys() {
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        if let Some(reserved) = reserved.iter().find(|reserved| key.eq_ignore_ascii_case(reserved)) {
            bail!(
                "MCP provider '{provider_name}' oauth.{field} must not set reserved parameter '{reserved}'; VT Code sets it"
            );
        }
    }
    Ok(())
}

/// Stored OAuth token for an MCP HTTP provider.
#[derive(Clone, Serialize, Deserialize)]
pub struct McpOAuthToken {
    access_token: String,
    refresh_token: Option<String>,
    token_type: Option<String>,
    scope: Option<String>,
    obtained_at: u64,
    expires_at: Option<u64>,
    #[serde(default)]
    binding: Option<McpOAuthBinding>,
}

impl std::fmt::Debug for McpOAuthToken {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpOAuthToken")
            .field("access_token", &"[REDACTED]")
            .field("refresh_token", &self.refresh_token.as_ref().map(|_| "[REDACTED]"))
            .field("token_type", &self.token_type)
            .field("scope", &self.scope)
            .field("obtained_at", &self.obtained_at)
            .field("expires_at", &self.expires_at)
            .field("binding", &self.binding.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct McpOAuthBinding {
    provider: String,
    authorization_url: String,
    token_url: String,
    client_id: String,
    audience: Option<String>,
    scopes: Vec<String>,
    extra_auth_params: BTreeMap<String, String>,
    extra_token_params: BTreeMap<String, String>,
    resource: String,
}

impl std::fmt::Debug for McpOAuthBinding {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpOAuthBinding")
            .field("provider", &self.provider)
            .field("authorization_url", &self.authorization_url)
            .field("token_url", &self.token_url)
            .field("client_id", &self.client_id)
            .field("audience", &self.audience)
            .field("scopes", &self.scopes)
            .field("extra_auth_params", &self.extra_auth_params)
            .field("extra_token_params", &RedactedParams(&self.extra_token_params))
            .field("resource", &self.resource)
            .finish()
    }
}

impl McpOAuthBinding {
    fn new(provider: &str, config: &McpOAuthConfig, resource: &str) -> Result<Self> {
        config.validate(provider)?;
        let resource = validate_endpoint_url("protected resource URL", provider, resource)?;
        Ok(Self {
            provider: provider.to_owned(),
            authorization_url: config.authorization_url.clone(),
            token_url: config.token_url.clone(),
            client_id: config.client_id.clone(),
            audience: config.audience.clone(),
            scopes: config.scopes.clone(),
            extra_auth_params: config.extra_auth_params.clone(),
            extra_token_params: config.extra_token_params.clone(),
            resource: resource.to_string(),
        })
    }
}

impl McpOAuthToken {
    fn is_refresh_due(&self) -> bool {
        self.expires_at
            .is_some_and(|expires_at| now_secs().saturating_add(REFRESH_SKEW_SECS) >= expires_at)
    }

    fn has_refresh_token(&self) -> bool {
        self.refresh_token.as_deref().is_some_and(|token| !token.trim().is_empty())
    }

    /// An expired token without a refresh token cannot authorize a request.
    /// Reporting it as authenticated would only defer the failure to the next
    /// MCP connection, so status calls treat it as signed out.
    fn is_expired_unrefreshable(&self) -> bool {
        self.expires_at.is_some_and(|expires_at| now_secs() >= expires_at) && !self.has_refresh_token()
    }

    /// Tokens stored before token-type validation may still name a scheme the
    /// MCP client cannot send; treat them as signed out instead of replaying
    /// them as a bearer credential.
    fn is_usable(&self) -> bool {
        !self.is_expired_unrefreshable() && is_bearer_token_type(self.token_type.as_deref())
    }

    fn authenticated_status(&self) -> McpOAuthStatus {
        let now = now_secs();
        McpOAuthStatus::Authenticated {
            age_seconds: now.saturating_sub(self.obtained_at),
            expires_in: self.expires_at.map(|expires_at| expires_at.saturating_sub(now)),
        }
    }
}

/// Status for an MCP provider's stored OAuth token.
#[derive(Debug, Clone)]
pub enum McpOAuthStatus {
    Authenticated { age_seconds: u64, expires_in: Option<u64> },
    NotAuthenticated,
}

/// Prepared browser-login flow for an MCP OAuth provider.
#[derive(Clone)]
pub struct McpOAuthPreparedLogin {
    pub auth_url: String,
    pub callback_port: u16,
    pub timeout_secs: u64,
    pkce: PkceChallenge,
    state: String,
    binding: McpOAuthBinding,
}

impl std::fmt::Debug for McpOAuthPreparedLogin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpOAuthPreparedLogin")
            .field("auth_url", &self.auth_url)
            .field("callback_port", &self.callback_port)
            .field("timeout_secs", &self.timeout_secs)
            .field("pkce", &self.pkce)
            .field("state", &"[REDACTED]")
            .field("binding", &self.binding)
            .finish()
    }
}

impl McpOAuthPreparedLogin {
    #[must_use]
    pub fn expected_state(&self) -> &str {
        &self.state
    }
}

/// Completion payload kept intentionally close to Codex app-server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthLoginCompletion {
    pub name: String,
    success: bool,
    error: Option<String>,
}

/// Service for loading, refreshing, and persisting MCP OAuth tokens.
#[derive(Debug, Clone, Default)]
pub struct McpOAuthService;

impl McpOAuthService {
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// Prepare a login bound to the HTTP resource that will receive the token.
    ///
    /// The resource is also sent to the authorization server as the RFC 8707
    /// `resource` parameter, so a conforming server can restrict the issued
    /// token's audience to this one MCP endpoint.
    pub fn prepare_login_for_resource(
        &self,
        provider_name: &str,
        config: &McpOAuthConfig,
        resource: &str,
    ) -> Result<McpOAuthPreparedLogin> {
        let binding = McpOAuthBinding::new(provider_name, config, resource)?;
        let pkce = generate_pkce_challenge()?;
        let state = crate::oauth_server::generate_oauth_state()?;
        let auth_url = build_auth_url(config, &pkce, &state, &binding.resource)?;
        Ok(McpOAuthPreparedLogin {
            auth_url,
            callback_port: config.callback_port,
            timeout_secs: config.flow_timeout_secs,
            pkce,
            state,
            binding,
        })
    }

    pub async fn complete_login(
        &self,
        provider_name: &str,
        config: &McpOAuthConfig,
        prepared: &McpOAuthPreparedLogin,
        code: &str,
    ) -> Result<McpOAuthLoginCompletion> {
        let binding = &prepared.binding;
        if *binding != McpOAuthBinding::new(provider_name, config, &binding.resource)? {
            bail!("MCP OAuth configuration changed during login; start login again");
        }
        let mut token = exchange_code_for_token(config, code, &prepared.pkce, &binding.resource).await?;
        token.binding = Some(binding.clone());
        save_token(provider_name, &token, config.credentials_store_mode)?;
        Ok(McpOAuthLoginCompletion {
            name: provider_name.to_string(),
            success: true,
            error: None,
        })
    }

    /// Report authentication only when the stored binding matches the configured resource.
    pub fn status_for_resource(
        &self,
        provider_name: &str,
        config: &McpOAuthConfig,
        resource: &str,
    ) -> Result<McpOAuthStatus> {
        let binding = McpOAuthBinding::new(provider_name, config, resource)?;
        let Some(token) = load_token(provider_name, config.credentials_store_mode)? else {
            return Ok(McpOAuthStatus::NotAuthenticated);
        };
        if token.binding.as_ref() != Some(&binding) || !token.is_usable() {
            return Ok(McpOAuthStatus::NotAuthenticated);
        }
        Ok(token.authenticated_status())
    }

    /// Resolve only a token bound to the current authorization and resource configuration.
    pub async fn resolve_access_token_for_resource(
        &self,
        provider_name: &str,
        config: &McpOAuthConfig,
        resource: &str,
    ) -> Result<Option<String>> {
        let binding = McpOAuthBinding::new(provider_name, config, resource)?;
        let Some(mut token) = load_token(provider_name, config.credentials_store_mode)? else {
            return Ok(None);
        };

        if token.binding.as_ref() != Some(&binding) || !is_bearer_token_type(token.token_type.as_deref()) {
            return Ok(None);
        }

        if token.is_refresh_due() {
            if token.has_refresh_token() {
                token = refresh_token(config, &token, &binding.resource).await.with_context(|| {
                    format!(
                        "Stored MCP OAuth token for '{provider_name}' could not be refreshed. Run `vtcode mcp login {provider_name}` again."
                    )
                })?;
                token.binding = Some(binding);
                save_token(provider_name, &token, config.credentials_store_mode)?;
            } else {
                bail!(
                    "Stored MCP OAuth token for '{provider_name}' expired and cannot be refreshed. Run `vtcode mcp login {provider_name}` again."
                );
            }
        }

        Ok(Some(token.access_token))
    }

    pub fn logout(
        &self,
        provider_name: &str,
        storage_mode: AuthCredentialsStoreMode,
    ) -> Result<McpOAuthLoginCompletion> {
        clear_token(provider_name, storage_mode)?;
        Ok(McpOAuthLoginCompletion {
            name: provider_name.to_string(),
            success: true,
            error: None,
        })
    }
}

#[expect(
    unused_results,
    reason = "URL query builder methods mutate the serializer and return a fluent reference."
)]
fn build_auth_url(config: &McpOAuthConfig, challenge: &PkceChallenge, state: &str, resource: &str) -> Result<String> {
    let mut url = Url::parse(&config.authorization_url).context("invalid oauth.authorization_url")?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("response_type", "code");
        query.append_pair("client_id", &config.client_id);
        query.append_pair("redirect_uri", &config.callback_url());
        query.append_pair("code_challenge", &challenge.code_challenge);
        query.append_pair("code_challenge_method", &challenge.code_challenge_method);
        query.append_pair("state", state);
        if !config.scopes.is_empty() {
            query.append_pair("scope", &config.scopes.join(" "));
        }
        if let Some(audience) = config.audience.as_deref()
            && !audience.trim().is_empty()
        {
            query.append_pair("audience", audience);
        }
        // RFC 8707: bind the authorization request to the exact MCP endpoint
        // that will receive the token. `resource` is reserved in
        // `extra_auth_params`, so the value here always matches the binding.
        query.append_pair("resource", resource);
        for (key, value) in &config.extra_auth_params {
            if !key.trim().is_empty() {
                query.append_pair(key, value);
            }
        }
    }
    Ok(url.to_string())
}

fn push_audience(form: &mut Vec<(String, String)>, config: &McpOAuthConfig) {
    if let Some(audience) = config.audience.as_deref()
        && !audience.trim().is_empty()
    {
        form.push(("audience".to_string(), audience.to_string()));
    }
}

/// Add the RFC 8707 `resource` parameter. Sending it lets the authorization
/// server scope the access token to this MCP endpoint instead of issuing a
/// broadly reusable one. `resource` is reserved in `extra_token_params`, so it
/// always matches the locally stored binding.
fn push_resource(form: &mut Vec<(String, String)>, resource: &str) {
    form.push(("resource".to_string(), resource.to_string()));
}

fn push_extra_token_params(form: &mut Vec<(String, String)>, config: &McpOAuthConfig) {
    form.extend(
        config
            .extra_token_params
            .iter()
            .filter(|(key, _)| !key.trim().is_empty())
            .map(|(key, value)| (key.clone(), value.clone())),
    );
}

fn code_exchange_form(
    config: &McpOAuthConfig,
    code: &str,
    challenge: &PkceChallenge,
    resource: &str,
) -> Vec<(String, String)> {
    let mut form = vec![
        ("grant_type".to_string(), "authorization_code".to_string()),
        ("client_id".to_string(), config.client_id.clone()),
        ("code".to_string(), code.to_string()),
        ("redirect_uri".to_string(), config.callback_url()),
        ("code_verifier".to_string(), challenge.code_verifier.to_string()),
    ];
    push_audience(&mut form, config);
    push_resource(&mut form, resource);
    push_extra_token_params(&mut form, config);
    form
}

async fn exchange_code_for_token(
    config: &McpOAuthConfig,
    code: &str,
    challenge: &PkceChallenge,
    resource: &str,
) -> Result<McpOAuthToken> {
    let form = code_exchange_form(config, code, challenge, resource);
    send_token_request(&config.token_url, &form).await
}

fn refresh_form(config: &McpOAuthConfig, current: &McpOAuthToken, resource: &str) -> Result<Vec<(String, String)>> {
    let refresh_token = current
        .refresh_token
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| anyhow!("Stored MCP OAuth token does not include a refresh token"))?;
    let mut form = vec![
        ("grant_type".to_string(), "refresh_token".to_string()),
        ("client_id".to_string(), config.client_id.clone()),
        ("refresh_token".to_string(), refresh_token.to_string()),
    ];
    push_audience(&mut form, config);
    push_resource(&mut form, resource);
    push_extra_token_params(&mut form, config);
    Ok(form)
}

async fn refresh_token(config: &McpOAuthConfig, current: &McpOAuthToken, resource: &str) -> Result<McpOAuthToken> {
    let form = refresh_form(config, current, resource)?;
    let refreshed = send_token_request(&config.token_url, &form).await?;
    Ok(McpOAuthToken {
        refresh_token: refreshed.refresh_token.or_else(|| current.refresh_token.clone()),
        ..refreshed
    })
}

async fn send_token_request(token_url: &str, form: &[(String, String)]) -> Result<McpOAuthToken> {
    // Bounded by the installed HTTP defaults: a token endpoint that accepts the
    // connection and then stalls must not block session startup forever.
    let token_client =
        vtcode_commons::http::create_default_client_without_redirects().context("failed to create MCP OAuth client")?;
    let response = vtcode_commons::http::send_with_retry_transport_only(&crate::oauth_token_retry_policy(), || {
        token_client
            .post(token_url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .form(form)
            .send()
    })
    .await
    .map_err(|error| anyhow!("failed to send MCP OAuth request: {}", error.without_url()))?;
    let status = response.status();
    let body = vtcode_commons::http_body::read_control_text(response).await?;

    if !status.is_success() {
        bail!("MCP OAuth request failed (HTTP {status})");
    }

    let payload: TokenResponse = serde_json::from_str(&body).context("failed to parse MCP OAuth token response")?;
    let access_token = payload.access_token.trim();
    if access_token.is_empty() {
        bail!("MCP OAuth token response did not include an access token");
    }
    if !is_bearer_token_type(payload.token_type.as_deref()) {
        let token_type = payload.token_type.as_deref().unwrap_or_default().trim();
        bail!("MCP OAuth token response used unsupported token type '{token_type}'");
    }
    let now = now_secs();
    Ok(McpOAuthToken {
        access_token: access_token.to_string(),
        refresh_token: payload.refresh_token,
        token_type: payload.token_type,
        scope: payload.scope,
        obtained_at: now,
        expires_at: payload.expires_in.map(|secs| now.saturating_add(secs)),
        binding: None,
    })
}

/// The MCP client always sends `Authorization: Bearer`, so any other scheme
/// (for example a DPoP-bound token) must not be stored or replayed. An absent
/// or blank type is treated as Bearer, matching servers that omit the field.
fn is_bearer_token_type(token_type: Option<&str>) -> bool {
    token_type.is_none_or(|token_type| {
        let token_type = token_type.trim();
        token_type.is_empty() || token_type.eq_ignore_ascii_case("bearer")
    })
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

fn save_token(provider_name: &str, token: &McpOAuthToken, storage_mode: AuthCredentialsStoreMode) -> Result<()> {
    let serialized = serde_json::to_string(token).context("failed to serialize MCP OAuth token")?;
    token_storage(provider_name).store_with_mode(&serialized, storage_mode)
}

fn load_token(provider_name: &str, storage_mode: AuthCredentialsStoreMode) -> Result<Option<McpOAuthToken>> {
    let Some(serialized) = token_storage(provider_name).load_with_mode(storage_mode)? else {
        return Ok(None);
    };
    serde_json::from_str(&serialized)
        .context("failed to parse stored MCP OAuth token")
        .map(Some)
}

fn clear_token(provider_name: &str, storage_mode: AuthCredentialsStoreMode) -> Result<()> {
    token_storage(provider_name).clear_with_mode(storage_mode)
}

fn token_storage(provider_name: &str) -> CredentialStorage {
    let encoded_provider = URL_SAFE_NO_PAD.encode(provider_name.as_bytes());
    CredentialStorage::new("vtcode", format!("mcp_oauth:v2:{encoded_provider}"))
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
