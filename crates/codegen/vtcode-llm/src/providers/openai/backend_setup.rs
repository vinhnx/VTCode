//! Backend/auth setup boundary for OpenAI-compatible request construction.
//!
//! Two backends remain: a static API key (the default, also used for
//! OpenAI-compatible base-URL overrides) and a custom provider whose bearer
//! token comes from a refreshable command. ChatGPT subscription access is not
//! served here: it goes through the official Codex sidecar
//! (`provider = "codex"`).

use crate::providers::common::override_base_url;
use reqwest::RequestBuilder;
use std::sync::Arc;
use vtcode_config::constants::{env_vars, urls};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OpenAIBackendKind {
    ApiKey,
    CustomCommand,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OpenAIBackendSetup {
    kind: OpenAIBackendKind,
    base_url: Arc<str>,
}

#[derive(Clone)]
pub(crate) struct OpenAIRequestAuth {
    pub bearer_token: String,
}

impl std::fmt::Debug for OpenAIRequestAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAIRequestAuth")
            .field("bearer_token", &"<redacted>")
            .finish()
    }
}

impl OpenAIRequestAuth {
    pub(crate) fn bearer_token(bearer_token: String) -> Self {
        Self { bearer_token }
    }
}

impl OpenAIBackendSetup {
    pub(crate) fn from_api_key_config(base_url: Option<String>) -> Self {
        let base_url = override_base_url(urls::OPENAI_API_BASE, base_url, Some(env_vars::OPENAI_BASE_URL));
        Self::api_key(base_url)
    }

    pub(crate) fn api_key(base_url: String) -> Self {
        Self {
            kind: OpenAIBackendKind::ApiKey,
            base_url: Arc::from(base_url.as_str()),
        }
    }

    pub(crate) fn with_custom_command_auth(mut self) -> Self {
        self.kind = OpenAIBackendKind::CustomCommand;
        self
    }

    pub(crate) fn base_url(&self) -> &str {
        &self.base_url
    }

    pub(crate) fn kind(&self) -> &OpenAIBackendKind {
        &self.kind
    }

    pub(crate) fn is_native_openai_api(&self) -> bool {
        matches!(self.kind(), OpenAIBackendKind::ApiKey) && self.base_url.contains("api.openai.com")
    }

    pub(crate) fn uses_refreshable_auth(&self) -> bool {
        matches!(self.kind(), OpenAIBackendKind::CustomCommand)
    }

    pub(crate) fn authorize_request(&self, builder: RequestBuilder, auth: &OpenAIRequestAuth) -> RequestBuilder {
        if auth.bearer_token.trim().is_empty() {
            builder
        } else {
            builder.bearer_auth(&auth.bearer_token)
        }
    }
}
