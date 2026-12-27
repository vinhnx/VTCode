use vtcode_config::VTCodeConfig;
use vtcode_core::config::constants::{env_vars, urls};
use vtcode_core::config::models::Provider;

#[derive(Clone, Default)]
pub(super) struct ProviderEndpointConfig {
    openai: Option<String>,
    ollama: Option<String>,
    llamacpp: Option<String>,
    lmstudio: Option<String>,
}

impl ProviderEndpointConfig {
    pub(super) fn gather(settings: Option<&VTCodeConfig>) -> Self {
        Self {
            openai: Self::extract_base_url(Provider::OpenAI, settings),
            ollama: Self::extract_base_url(Provider::Ollama, settings),
            llamacpp: Self::extract_base_url(Provider::LlamaCpp, settings),
            lmstudio: Self::extract_base_url(Provider::LmStudio, settings),
        }
    }

    pub(super) fn base_url(&self, provider: Provider) -> Option<String> {
        match provider {
            Provider::OpenAI => self.openai.clone(),
            Provider::Ollama => self.ollama.clone(),
            Provider::LlamaCpp => self.llamacpp.clone(),
            Provider::LmStudio => self.lmstudio.clone(),
            _ => None,
        }
    }

    pub(super) fn resolved_base_url(&self, provider: Provider) -> String {
        self.base_url(provider)
            .unwrap_or_else(|| default_provider_base(provider).to_string())
    }

    /// The endpoint model requests use, from the same sources in the same
    /// order: discovery sends the same credential, which must not reach
    /// another host.
    fn extract_base_url(provider: Provider, settings: Option<&VTCodeConfig>) -> Option<String> {
        settings
            .and_then(|settings| settings.configured_base_url(provider.as_ref()))
            .or_else(|| Self::env_override(provider))
    }

    fn env_override(provider: Provider) -> Option<String> {
        let key = match provider {
            Provider::OpenAI => env_vars::OPENAI_BASE_URL,
            Provider::Ollama => env_vars::OLLAMA_BASE_URL,
            Provider::LlamaCpp => env_vars::LLAMACPP_BASE_URL,
            Provider::LmStudio => env_vars::LMSTUDIO_BASE_URL,
            _ => return None,
        };
        std::env::var(key)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    }
}

pub(super) fn default_provider_base(provider: Provider) -> &'static str {
    match provider {
        Provider::OpenAI => urls::OPENAI_API_BASE,
        Provider::Ollama => urls::OLLAMA_API_BASE,
        Provider::LlamaCpp => urls::LLAMACPP_API_BASE,
        Provider::LmStudio => urls::LMSTUDIO_API_BASE,
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_uses_the_endpoint_model_requests_use() {
        for (provider, key) in [
            (Provider::OpenAI, "openai"),
            (Provider::Ollama, "ollama"),
            (Provider::LlamaCpp, "llamacpp"),
            (Provider::LmStudio, "lmstudio"),
        ] {
            let mut settings = VTCodeConfig::default();
            settings.provider_overrides.entry(key.to_string()).or_default().base_url =
                Some("https://gateway.example/v1".to_string());
            let endpoints = ProviderEndpointConfig::gather(Some(&settings));
            assert_eq!(endpoints.base_url(provider).as_deref(), Some("https://gateway.example/v1"), "{key}");
        }
    }
}
