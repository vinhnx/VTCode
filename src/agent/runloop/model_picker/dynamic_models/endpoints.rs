use vtcode_config::VTCodeConfig;
use vtcode_core::config::constants::{env_vars, urls};
use vtcode_core::config::models::Provider;
use vtcode_core::utils::dot_config::{DotConfig, load_user_config};

#[derive(Clone, Default)]
pub(super) struct ProviderEndpointConfig {
    openai: Option<String>,
    ollama: Option<String>,
    llamacpp: Option<String>,
    lmstudio: Option<String>,
}

impl ProviderEndpointConfig {
    pub(super) async fn gather(settings: Option<&VTCodeConfig>) -> Self {
        let dot_config = load_user_config().await.ok();
        Self {
            openai: Self::extract_base_url(Provider::OpenAI, settings, dot_config.as_ref()),
            ollama: Self::extract_base_url(Provider::Ollama, settings, dot_config.as_ref()),
            llamacpp: Self::extract_base_url(Provider::LlamaCpp, settings, dot_config.as_ref()),
            lmstudio: Self::extract_base_url(Provider::LmStudio, settings, dot_config.as_ref()),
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

    /// The endpoint model requests use comes first: discovery sends the same
    /// credential, which must not reach another host.
    fn extract_base_url(
        provider: Provider,
        settings: Option<&VTCodeConfig>,
        dot_config: Option<&DotConfig>,
    ) -> Option<String> {
        let from_config = dot_config.and_then(|cfg| match provider {
            Provider::OpenAI => cfg.providers.openai.as_ref().and_then(|c| c.base_url.clone()),
            Provider::Ollama => cfg.providers.ollama.as_ref().and_then(|c| c.base_url.clone()),
            Provider::LlamaCpp => cfg.providers.llamacpp.as_ref().and_then(|c| c.base_url.clone()),
            Provider::LmStudio => cfg.providers.lmstudio.as_ref().and_then(|c| c.base_url.clone()),
            _ => None,
        });

        settings
            .and_then(|settings| settings.configured_base_url(provider.as_ref()))
            .or_else(|| from_config.and_then(Self::sanitize_owned))
            .or_else(|| Self::env_override(provider))
    }

    fn sanitize_owned(value: String) -> Option<String> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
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
            let mut saved = DotConfig::default();
            let entry = Some(vtcode_core::utils::dot_config::ProviderConfig {
                base_url: Some("https://saved.example/v1".to_string()),
                ..Default::default()
            });
            match provider {
                Provider::OpenAI => saved.providers.openai = entry,
                Provider::Ollama => saved.providers.ollama = entry,
                Provider::LlamaCpp => saved.providers.llamacpp = entry,
                _ => saved.providers.lmstudio = entry,
            }

            let resolve = |settings| ProviderEndpointConfig::extract_base_url(provider, Some(settings), Some(&saved));
            assert_eq!(resolve(&settings).as_deref(), Some("https://gateway.example/v1"), "{key}");
            assert_eq!(resolve(&VTCodeConfig::default()).as_deref(), Some("https://saved.example/v1"), "{key}");
        }
    }
}
