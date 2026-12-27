//! Core provider configuration type.

use std::path::PathBuf;
use vtcode_config::auth::CopilotAuthConfig;
use vtcode_config::core::{AnthropicConfig, ModelConfig, OpenAIConfig, OpenRouterConfig, PromptCachingConfig};
use vtcode_config::{TimeoutsConfig, VTCodeConfig};

#[derive(Debug, Clone, Default)]
pub struct ProviderConfig {
    pub api_key: Option<String>,
    pub copilot_auth: Option<CopilotAuthConfig>,
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub prompt_cache: Option<PromptCachingConfig>,
    pub timeouts: Option<TimeoutsConfig>,
    pub openai: Option<OpenAIConfig>,
    pub anthropic: Option<AnthropicConfig>,
    pub openrouter: Option<OpenRouterConfig>,
    pub model_behavior: Option<ModelConfig>,
    pub workspace_root: Option<PathBuf>,
}

impl ProviderConfig {
    /// Fill in the provider settings that come from the loaded configuration.
    ///
    /// Every client that serves a configured session builds through this, so a
    /// new setting reaches all of them. Values the caller already set win.
    #[must_use]
    pub fn with_settings(mut self, provider_name: &str, settings: &VTCodeConfig) -> Self {
        self.base_url = self.base_url.or_else(|| settings.configured_base_url(provider_name));
        self.copilot_auth = self.copilot_auth.or_else(|| Some(settings.auth.copilot.clone()));
        self.timeouts = self.timeouts.or_else(|| Some(settings.timeouts.clone()));
        self.openai = self.openai.or_else(|| Some(settings.provider.openai.clone()));
        self.anthropic = self.anthropic.or_else(|| Some(settings.provider.anthropic.clone()));
        self.openrouter = self.openrouter.or_else(|| Some(settings.provider.openrouter.clone()));
        self.model_behavior = self.model_behavior.or_else(|| Some(settings.model.clone()));
        self
    }

    /// [`Self::with_settings`] for callers that may run without a configuration.
    #[must_use]
    pub fn with_optional_settings(self, provider_name: &str, settings: Option<&VTCodeConfig>) -> Self {
        match settings {
            Some(settings) => self.with_settings(provider_name, settings),
            None => self,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> VTCodeConfig {
        let mut settings = VTCodeConfig::default();
        settings.timeouts.default_ceiling_seconds = 45;
        settings.timeouts.streaming_ceiling_seconds = 1_200;
        settings.provider.openai.websocket_mode = true;
        settings.provider_overrides.entry("anthropic".to_string()).or_default().base_url =
            Some("https://gateway.example/v1".to_string());
        settings
    }

    #[test]
    fn settings_reach_the_provider_config() {
        let config = ProviderConfig::default().with_settings("anthropic", &settings());
        let timeouts = config.timeouts.expect("timeouts");
        assert_eq!((timeouts.default_ceiling_seconds, timeouts.streaming_ceiling_seconds), (45, 1_200));
        assert!(config.openai.expect("openai").websocket_mode);
        assert_eq!(config.base_url.as_deref(), Some("https://gateway.example/v1"));
    }

    /// Session content must not reach the default endpoint when the user
    /// configured a gateway for that provider.
    #[test]
    fn a_configured_endpoint_applies_to_its_own_provider_only() {
        let mut settings = settings();
        settings.provider_overrides.entry("OpenAI".to_string()).or_default().base_url =
            Some(" https://openai-gateway.example/v1 ".to_string());
        settings.provider_overrides.entry("gemini".to_string()).or_default().base_url = Some("  ".to_string());

        let endpoint = |provider| ProviderConfig::default().with_settings(provider, &settings).base_url;
        assert_eq!(endpoint("openai").as_deref(), Some("https://openai-gateway.example/v1"));
        assert_eq!(endpoint("anthropic").as_deref(), Some("https://gateway.example/v1"));
        assert_eq!(endpoint("gemini"), None);
        assert_eq!(endpoint("mistral"), None);
    }

    /// Validation accepts every spelling of a provider as an override key.
    #[test]
    fn an_override_applies_under_any_accepted_provider_name() {
        let mut settings = VTCodeConfig::default();
        let google = settings.provider_overrides.entry("google".to_string()).or_default();
        google.base_url = Some("https://gemini-gateway.example".to_string());
        google.api_key_env = Some("GATEWAY_KEY".to_string());

        assert_eq!(settings.configured_base_url("gemini").as_deref(), Some("https://gemini-gateway.example"));
        assert_eq!(settings.configured_api_key_env("gemini").as_deref(), Some("GATEWAY_KEY"));
        assert_eq!(settings.configured_base_url("openai"), None);
    }

    #[test]
    fn an_exact_override_key_wins_over_an_alias_key() {
        let mut settings = VTCodeConfig::default();
        settings.provider_overrides.entry("gemini".to_string()).or_default().base_url =
            Some("https://gemini.example".to_string());
        settings.provider_overrides.entry("google".to_string()).or_default().base_url =
            Some("https://google.example".to_string());

        assert_eq!(settings.configured_base_url("google").as_deref(), Some("https://google.example"));
        assert_eq!(settings.configured_base_url("gemini").as_deref(), Some("https://gemini.example"));
    }

    #[test]
    fn anthropic_endpoint_stays_with_anthropic_and_explicit_values_win() {
        assert_eq!(ProviderConfig::default().with_settings("openai", &settings()).base_url, None);

        let explicit = ProviderConfig {
            base_url: Some("https://explicit.example".to_string()),
            openai: Some(OpenAIConfig::default()),
            ..Default::default()
        }
        .with_settings("anthropic", &settings());
        assert_eq!(explicit.base_url.as_deref(), Some("https://explicit.example"));
        assert!(!explicit.openai.expect("openai").websocket_mode);
    }
}
