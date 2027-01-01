//! Provider enum and core definitions shared across VT Code crates.
//!
//! This module provides the [`Provider`] enum and its pure methods. Methods
//! that depend on model catalogs or vtcode-config internals
//! (`supports_reasoning_effort`, `supports_service_tier`) remain in
//! `vtcode-config` as extension methods.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

mod external_acp;
pub use external_acp::ExternalAcpPresetId;

/// Legacy config provider id for the Codex app-server path.
///
/// This is intentionally not a [`Provider`] variant: it selects an auth and
/// transport route, not a model gateway. Config code that branches on the
/// string must reference this constant rather than re-spelling it.
pub(crate) const CODEX_PROVIDER_ID: &str = "codex";

/// Whether `provider` routes the session to an external agent harness (the
/// Codex app-server sidecar or an external ACP preset) rather than to a model
/// gateway. Harness routes own their model catalog and credentials, so VT Code
/// skips its model-catalog and API-key validation for them.
#[must_use]
pub fn is_harness_route(provider: &str) -> bool {
    provider.trim().eq_ignore_ascii_case(CODEX_PROVIDER_ID) || ExternalAcpPresetId::from_provider_id(provider).is_some()
}

/// Error returned when parsing a provider string fails.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProviderParseError {
    #[error("Invalid provider: '{}'. Supported providers: {}", .0, crate::provider::Provider::all_providers().iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", "))]
    InvalidProvider(String),
}

/// Supported AI model providers
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Provider {
    /// Google Gemini models
    Gemini,
    /// OpenAI GPT models
    #[default]
    OpenAI,
    /// Anthropic Claude models
    Anthropic,
    /// GitHub Copilot preview integration
    Copilot,
    /// DeepSeek native models
    DeepSeek,
    /// Official Meta AI Muse models
    Meta,
    /// OpenRouter marketplace models
    OpenRouter,
    /// Local Ollama models
    Ollama,
    /// Ollama Cloud hosted models (ollama.com)
    OllamaCloud,
    /// LM Studio local models
    LmStudio,
    /// llama.cpp local models
    LlamaCpp,
    /// Moonshot.ai models
    Moonshot,
    /// Z.AI GLM models
    ZAI,
    /// MiniMax models
    Minimax,
    /// Xiaomi MiMo models
    MiMo,
    /// Mistral AI models
    Mistral,
    /// Hugging Face Inference Providers
    HuggingFace,
    /// Alibaba Cloud Qwen models
    Qwen,
    /// StepFun models
    StepFun,
    /// xAI Grok models
    XAI,
    /// NVIDIA NIM OpenAI-compatible models
    NVIDIA,
    /// Merge Gateway multi-provider routing gateway
    MergeGateway,
    /// Vercel AI Gateway multi-provider routing gateway
    Vercel,
}

/// The fixed facts about one provider.
struct ProviderInfo {
    /// Canonical lowercase name, used in configuration and as the catalog key.
    name: &'static str,
    /// Other accepted lowercase spellings.
    aliases: &'static [&'static str],
    label: &'static str,
    /// Empty when the provider has no API key variable.
    api_key_env: &'static str,
    platform_url: Option<&'static str>,
}

const fn info(
    name: &'static str,
    aliases: &'static [&'static str],
    label: &'static str,
    api_key_env: &'static str,
    platform_url: Option<&'static str>,
) -> ProviderInfo {
    ProviderInfo { name, aliases, label, api_key_env, platform_url }
}

impl Provider {
    /// Every supported provider.
    pub(crate) const ALL: [Provider; 23] = [
        Provider::OpenAI,
        Provider::Anthropic,
        Provider::Copilot,
        Provider::Minimax,
        Provider::MiMo,
        Provider::Mistral,
        Provider::Gemini,
        Provider::DeepSeek,
        Provider::Meta,
        Provider::HuggingFace,
        Provider::OpenRouter,
        Provider::Ollama,
        Provider::OllamaCloud,
        Provider::LmStudio,
        Provider::LlamaCpp,
        Provider::Moonshot,
        Provider::ZAI,
        Provider::Qwen,
        Provider::StepFun,
        Provider::XAI,
        Provider::NVIDIA,
        Provider::MergeGateway,
        Provider::Vercel,
    ];

    const fn info(self) -> ProviderInfo {
        match self {
            Provider::OpenAI => {
                info("openai", &[], "OpenAI", "OPENAI_API_KEY", Some("https://platform.openai.com/api-keys"))
            }
            Provider::Anthropic => {
                info("anthropic", &[], "Anthropic", "ANTHROPIC_API_KEY", Some("https://console.anthropic.com"))
            }
            Provider::Copilot => info("copilot", &[], "GitHub Copilot", "", None),
            Provider::Minimax => {
                info("minimax", &[], "MiniMax", "MINIMAX_API_KEY", Some("https://platform.minimax.io/docs"))
            }
            Provider::MiMo => info(
                "mimo",
                &[],
                "Xiaomi MiMo",
                "MIMO_API_KEY",
                Some("https://platform.xiaomimimo.com/docs/en-US/welcome"),
            ),
            Provider::Mistral => info("mistral", &[], "Mistral", "MISTRAL_API_KEY", Some("https://console.mistral.ai")),
            Provider::Gemini => {
                info("gemini", &["google"], "Gemini", "GEMINI_API_KEY", Some("https://aistudio.google.com/app/apikey"))
            }
            Provider::DeepSeek => {
                info("deepseek", &[], "DeepSeek", "DEEPSEEK_API_KEY", Some("https://platform.deepseek.com"))
            }
            Provider::Meta => {
                info("meta", &["meta-ai"], "Meta AI", "META_API_KEY", Some("https://developer.meta.com/ai/models"))
            }
            Provider::HuggingFace => {
                info("huggingface", &[], "Hugging Face", "HF_TOKEN", Some("https://huggingface.co/settings/tokens"))
            }
            Provider::OpenRouter => info(
                "openrouter",
                &[],
                "OpenRouter",
                "OPENROUTER_API_KEY",
                Some("https://openrouter.ai/api/v1/auth/keys"),
            ),
            Provider::Ollama => info("ollama", &[], "Ollama", "OLLAMA_API_KEY", None),
            Provider::OllamaCloud => info(
                "ollama-cloud",
                &["ollamacloud", "ollama_cloud"],
                "Ollama Cloud",
                "OLLAMA_API_KEY",
                Some("https://ollama.com"),
            ),
            Provider::LmStudio => info("lmstudio", &["lm-studio", "lm_studio"], "LM Studio", "LMSTUDIO_API_KEY", None),
            Provider::LlamaCpp => info(
                "llamacpp",
                &["llama.cpp", "llama-cpp", "llama_cpp", "llama.app", "llama-app"],
                "llama.cpp",
                "LLAMACPP_API_KEY",
                None,
            ),
            Provider::Moonshot => {
                info("moonshot", &[], "Moonshot", "MOONSHOT_API_KEY", Some("https://platform.kimi.ai/console/api-keys"))
            }
            Provider::ZAI => info("zai", &[], "Z.AI", "ZAI_API_KEY", Some("https://z.ai/docs")),
            Provider::Qwen => info("qwen", &[], "Qwen", "QWEN_API_KEY", Some("https://dashscope.console.aliyun.com")),
            Provider::StepFun => {
                info("stepfun", &[], "StepFun", "STEPFUN_API_KEY", Some("https://platform.stepfun.com"))
            }
            Provider::XAI => info("xai", &[], "xAI", "XAI_API_KEY", Some("https://docs.x.ai")),
            Provider::NVIDIA => {
                info("nvidia", &["nvidia-nim"], "NVIDIA", "NVIDIA_API_KEY", Some("https://build.nvidia.com"))
            }
            Provider::MergeGateway => info(
                "merge-gateway",
                &["merge_gateway", "mergegateway"],
                "Merge Gateway",
                "MERGE_GATEWAY_API_KEY",
                Some("https://dashboard.merge.dev"),
            ),
            Provider::Vercel => info(
                "vercel",
                &["vercel-ai-gateway", "ai-gateway"],
                "Vercel AI Gateway",
                "AI_GATEWAY_API_KEY",
                Some("https://vercel.com/docs/ai-gateway/getting-started"),
            ),
        }
    }

    /// Canonical lowercase name.
    pub const fn name(self) -> &'static str {
        self.info().name
    }

    /// Whether `candidate` is this provider's name or one of its aliases, ignoring case.
    pub fn name_matches(&self, candidate: &str) -> bool {
        let info = self.info();
        candidate.eq_ignore_ascii_case(info.name)
            || info.aliases.iter().any(|alias| candidate.eq_ignore_ascii_case(alias))
    }

    /// Get the default API key environment variable for this provider
    pub fn default_api_key_env(&self) -> &'static str {
        self.info().api_key_env
    }

    /// Get all supported providers
    pub fn all_providers() -> Vec<Provider> {
        Self::ALL.to_vec()
    }

    /// Providers in model-picker display order: frontier labs first, then the
    /// open-source/local family, then every remaining provider in
    /// [`all_providers`](Provider::all_providers) relative order.
    ///
    /// The tail is derived from `all_providers()` rather than hardcoded, so a
    /// newly added provider always appears instead of silently vanishing from
    /// the picker. The result is always a permutation of `all_providers()`.
    pub fn picker_display_order() -> Vec<Provider> {
        const PINNED_HEAD: &[Provider] = &[
            Provider::OpenAI,
            Provider::Anthropic,
            Provider::HuggingFace,
            Provider::Ollama,
            Provider::OllamaCloud,
            Provider::LmStudio,
            Provider::LlamaCpp,
        ];
        let mut order = PINNED_HEAD.to_vec();
        order.extend(
            Self::all_providers()
                .into_iter()
                .filter(|provider| !PINNED_HEAD.contains(provider)),
        );
        order
    }

    /// Human-friendly label for display purposes
    pub fn label(&self) -> &'static str {
        self.info().label
    }

    pub fn is_dynamic(&self) -> bool {
        matches!(self, Provider::Copilot) || self.is_local()
    }

    pub fn is_local(&self) -> bool {
        matches!(self, Provider::Ollama | Provider::LmStudio | Provider::LlamaCpp)
    }

    pub fn local_install_instructions(&self) -> Option<&'static str> {
        match self {
            Provider::Ollama => Some(
                "Ollama server is not running. To start:\n  1. Install Ollama from https://ollama.com\n  2. Run 'ollama serve' in a terminal\n  3. Pull models using 'ollama pull <model-name>' (e.g., 'ollama pull inkling-2-mini:26b-a5b')",
            ),
            Provider::LmStudio => Some(
                "LM Studio server is not running. To start:\n  1. Install LM Studio from https://lmstudio.ai\n  2. Open LM Studio and start the Local Server on port 1234\n  3. Load the model you want to use",
            ),
            Provider::LlamaCpp => Some(
                "llama.cpp server is not running. To start:\n  1. Install llama.cpp from https://llama.app or your package manager\n  2. Run 'llama-server -m /path/to/model.gguf --port 8080'\n  3. Keep the server running while VT Code connects",
            ),
            _ => None,
        }
    }

    pub fn uses_managed_auth(&self) -> bool {
        matches!(self, Provider::Copilot)
    }

    pub fn platform_url(&self) -> Option<&'static str> {
        self.info().platform_url
    }
}

impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl AsRef<str> for Provider {
    fn as_ref(&self) -> &str {
        self.name()
    }
}

impl FromStr for Provider {
    type Err = ProviderParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|provider| provider.name_matches(s))
            .ok_or_else(|| ProviderParseError::InvalidProvider(s.to_string()))
    }
}

#[cfg(test)]
mod name_match_tests {
    use super::*;

    /// Test-only alias table mirroring `FromStr::from_str`. Kept here (not in
    /// production) so an edit on either side trips exactly one asymmetric
    /// assertion instead of two dependent ones.
    const PARSE_ALIASES: &[(&str, Provider)] = &[
        ("gemini", Provider::Gemini),
        ("google", Provider::Gemini),
        ("openai", Provider::OpenAI),
        ("anthropic", Provider::Anthropic),
        ("copilot", Provider::Copilot),
        ("deepseek", Provider::DeepSeek),
        ("meta", Provider::Meta),
        ("meta-ai", Provider::Meta),
        ("openrouter", Provider::OpenRouter),
        ("ollama", Provider::Ollama),
        ("ollama-cloud", Provider::OllamaCloud),
        ("ollamacloud", Provider::OllamaCloud),
        ("ollama_cloud", Provider::OllamaCloud),
        ("lmstudio", Provider::LmStudio),
        ("lm-studio", Provider::LmStudio),
        ("lm_studio", Provider::LmStudio),
        ("llamacpp", Provider::LlamaCpp),
        ("llama.cpp", Provider::LlamaCpp),
        ("llama-cpp", Provider::LlamaCpp),
        ("llama_cpp", Provider::LlamaCpp),
        ("llama.app", Provider::LlamaCpp),
        ("llama-app", Provider::LlamaCpp),
        ("moonshot", Provider::Moonshot),
        ("zai", Provider::ZAI),
        ("minimax", Provider::Minimax),
        ("mimo", Provider::MiMo),
        ("mistral", Provider::Mistral),
        ("huggingface", Provider::HuggingFace),
        ("qwen", Provider::Qwen),
        ("stepfun", Provider::StepFun),
        ("xai", Provider::XAI),
        ("nvidia", Provider::NVIDIA),
        ("nvidia-nim", Provider::NVIDIA),
        ("merge-gateway", Provider::MergeGateway),
        ("merge_gateway", Provider::MergeGateway),
        ("mergegateway", Provider::MergeGateway),
        ("vercel", Provider::Vercel),
        ("vercel-ai-gateway", Provider::Vercel),
        ("ai-gateway", Provider::Vercel),
    ];

    /// Three-way lockstep drift guard: every parse alias must be accepted by
    /// `name_matches`, and `name_matches` must never accept a spelling the
    /// parser rejects. A one-sided edit on either hand-written table fails
    /// here with the offending alias named.
    #[test]
    fn parse_aliases_and_name_matches_stay_in_lockstep() {
        for (alias, provider) in PARSE_ALIASES {
            assert!(provider.name_matches(alias), "{provider:?} does not match its parse alias {alias:?}");
            assert_eq!(Provider::from_str(alias).ok(), Some(*provider), "test table drifted from from_str: {alias:?}");
        }
    }

    /// Canonical `as_ref` identity must always match (the exact string this
    /// crate itself emits must never be rejected by callers keyed on it).
    #[test]
    fn as_ref_identity_always_matches() {
        for provider in Provider::all_providers() {
            let canonical = provider.as_ref();
            assert!(provider.name_matches(canonical), "{canonical} must match itself");
        }
    }

    /// Asymmetric both directions: case-insensitivity works, and unknown
    /// spellings never match — including cross-provider confusions.
    #[test]
    fn case_insensitive_matches_and_unknowns_reject() {
        assert!(Provider::Anthropic.name_matches("Anthropic"));
        assert!(Provider::MergeGateway.name_matches("MERGE-GATEWAY"));
        assert!(!Provider::Anthropic.name_matches("openai"));
        assert!(!Provider::OpenAI.name_matches("OpenAICompat"));
        assert!(!Provider::Anthropic.name_matches(""));
    }

    #[test]
    fn picker_display_order_pins_frontier_then_open_source() {
        let head: Vec<Provider> = Provider::picker_display_order().into_iter().take(7).collect();
        assert_eq!(
            head,
            [
                Provider::OpenAI,
                Provider::Anthropic,
                Provider::HuggingFace,
                Provider::Ollama,
                Provider::OllamaCloud,
                Provider::LmStudio,
                Provider::LlamaCpp,
            ]
        );
    }

    /// Totality guard: the picker order must cover every known provider
    /// exactly once, so adding a variant to `all_providers()` without wiring
    /// it into the picker fails here instead of hiding the provider.
    #[test]
    fn picker_display_order_is_permutation_of_all_providers() {
        let order = Provider::picker_display_order();
        let all = Provider::all_providers();
        assert_eq!(order.len(), all.len());
        assert!(all.iter().all(|provider| order.contains(provider)));
    }
}
