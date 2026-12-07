//! Request authorization: static API keys, custom-command token refresh, and
//! the authorized-send retry loop.

use super::*;

impl OpenAIProvider {
    pub(super) fn auth_retryable_status(status: StatusCode) -> bool {
        matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
    }

    pub(super) fn new_client_request_id() -> String {
        format!("vtcode-{}", Uuid::new_v4())
    }

    pub(super) fn format_network_error(&self, error: impl std::fmt::Display) -> provider::LLMError {
        let label = self.provider_display_override.as_deref().unwrap_or("OpenAI");
        provider::LLMError::Network {
            message: error_display::format_llm_error(label, &format!("Network error: {error}")),
            metadata: None,
        }
    }

    pub(super) fn format_auth_error(&self, error: impl std::fmt::Display) -> provider::LLMError {
        let label = self.provider_display_override.as_deref().unwrap_or("OpenAI");
        provider::LLMError::Authentication {
            message: error_display::format_llm_error(label, &format!("Authentication error: {error}")),
            metadata: None,
        }
    }

    pub(super) async fn current_api_key(&self) -> Result<String, provider::LLMError> {
        match &self.custom_provider_auth {
            Some(handle) => handle.current_token().await.map_err(|e| self.format_auth_error(e)),
            None => Ok(self.api_key.to_string()),
        }
    }

    pub(super) async fn current_request_auth(&self) -> Result<OpenAIRequestAuth, provider::LLMError> {
        Ok(OpenAIRequestAuth::bearer_token(self.current_api_key().await?))
    }

    pub(super) async fn refresh_api_key_for_retry(&self) -> Result<String, provider::LLMError> {
        match &self.custom_provider_auth {
            Some(handle) => handle.force_refresh().await.map_err(|e| self.format_auth_error(e)),
            None => Ok(self.api_key.to_string()),
        }
    }

    pub(super) async fn refresh_request_auth_for_retry(&self) -> Result<OpenAIRequestAuth, provider::LLMError> {
        Ok(OpenAIRequestAuth::bearer_token(self.refresh_api_key_for_retry().await?))
    }

    pub(super) async fn send_authorized<F>(&self, build_request: F) -> Result<reqwest::Response, provider::LLMError>
    where
        F: Fn(&OpenAIRequestAuth) -> reqwest::RequestBuilder,
    {
        let auth = self.current_request_auth().await?;
        let response = build_request(&auth).send().await.map_err(|e| self.format_network_error(e))?;

        if self.uses_refreshable_auth() && Self::auth_retryable_status(response.status()) {
            let retry_auth = self.refresh_request_auth_for_retry().await?;
            return build_request(&retry_auth)
                .send()
                .await
                .map_err(|e| self.format_network_error(e));
        }

        Ok(response)
    }
}
