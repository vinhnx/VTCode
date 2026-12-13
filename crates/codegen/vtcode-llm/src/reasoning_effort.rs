//! Capability-driven reasoning validation before a provider request is sent.

use anyhow::Result;
use vtcode_config::types::ReasoningEffortLevel;

use crate::provider::LLMProvider;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReasoningEffortMapping {
    pub requested: ReasoningEffortLevel,
    pub effective: ReasoningEffortLevel,
}

impl ReasoningEffortMapping {
    pub fn degraded(self) -> bool {
        self.requested != self.effective
    }
}

/// A pre-request block, distinct from a retryable transport failure.
#[derive(Debug)]
pub struct ReasoningEffortUnsupported {
    pub requested: ReasoningEffortLevel,
    pub supported: compact_str::CompactString,
}

impl std::fmt::Display for ReasoningEffortUnsupported {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.supported.is_empty() {
            // Downgrade cannot help a route with no effort control at all.
            return write!(
                formatter,
                "Requested reasoning effort `{}` is unsupported: this route has no reasoning-effort control. Remove the effort setting or choose a model that supports it",
                self.requested
            );
        }
        write!(
            formatter,
            "Requested reasoning effort `{}` is unsupported by this route (supported: {}). Select a supported effort or explicitly enable agent.allow_reasoning_effort_downgrade",
            self.requested, self.supported
        )
    }
}

impl std::error::Error for ReasoningEffortUnsupported {}

pub struct ReasoningEffortMapper;

/// Warn once per (provider, model, requested, effective) triple: effort
/// resolution runs per turn, and an incompatible configured value must not
/// spam the log every turn of a long session.
fn warn_effort_resolution_once(
    provider: &str,
    model: &str,
    requested: ReasoningEffortLevel,
    effective: Option<ReasoningEffortLevel>,
    message: &str,
) {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static WARNED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let key = format!("{provider}|{model}|{requested}|{effective:?}");
    let first = WARNED
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .map(|mut warned| warned.insert(key))
        .unwrap_or(false);
    if first {
        tracing::warn!(
            provider,
            model,
            requested = %requested,
            effective = ?effective,
            "{message}"
        );
    }
}

impl ReasoningEffortMapper {
    fn supported_levels(provider: &dyn LLMProvider, model: &str) -> &'static [&'static str] {
        if let Some(levels) = crate::provider::catalog_reasoning_efforts(provider.name(), model) {
            levels
        } else if provider.supports_reasoning_effort(model) {
            provider.supported_reasoning_efforts(model)
        } else {
            &[]
        }
    }

    pub fn resolve(
        provider: &dyn LLMProvider,
        model: &str,
        requested: ReasoningEffortLevel,
        allow_downgrade: bool,
    ) -> Result<ReasoningEffortMapping> {
        let supported = Self::supported_levels(provider, model);
        Self::map(requested, supported, allow_downgrade)
    }

    /// Strict resolution for an explicit request that tolerates routes with no
    /// effort control: those return `Ok(None)` (omit the field, provider
    /// default) instead of blocking, because there is nothing to downgrade to.
    /// Routes that do expose levels keep the strict no-silent-downgrade rule.
    pub fn resolve_explicit(
        provider: &dyn LLMProvider,
        model: &str,
        requested: ReasoningEffortLevel,
        allow_downgrade: bool,
    ) -> Result<Option<ReasoningEffortMapping>> {
        let supported = Self::supported_levels(provider, model);
        if supported.is_empty() && requested != ReasoningEffortLevel::None {
            warn_effort_resolution_once(
                provider.name(),
                model,
                requested,
                None,
                "Route has no reasoning-effort control; omitting the requested effort",
            );
            return Ok(None);
        }
        Self::map(requested, supported, allow_downgrade).map(Some)
    }

    /// Best-effort counterpart to [`Self::resolve`] for session-persistent
    /// configuration.
    ///
    /// A configured effort can outlive the provider/model route that created
    /// it. Omit an incompatible value for this request so the provider can use
    /// its own default instead of blocking every subsequent turn.
    #[must_use]
    pub fn resolve_or_omit(
        provider: &dyn LLMProvider,
        model: &str,
        requested: ReasoningEffortLevel,
        allow_downgrade: bool,
    ) -> Option<ReasoningEffortMapping> {
        let supported = Self::supported_levels(provider, model);
        match Self::map(requested, supported, allow_downgrade) {
            Ok(mapping) => {
                if mapping.degraded() {
                    warn_effort_resolution_once(
                        provider.name(),
                        model,
                        requested,
                        Some(mapping.effective),
                        "Configured reasoning effort is unsupported on this route; using the closest supported level",
                    );
                }
                Some(mapping)
            }
            Err(_) => {
                warn_effort_resolution_once(
                    provider.name(),
                    model,
                    requested,
                    None,
                    "Configured reasoning effort is unsupported on this route; omitting it for this request",
                );
                None
            }
        }
    }

    /// Route-free variant for callers that already hold the supported levels.
    #[must_use]
    #[cfg(test)]
    pub(crate) fn map_or_omit(
        requested: ReasoningEffortLevel,
        supported: &[&str],
        allow_downgrade: bool,
    ) -> Option<ReasoningEffortMapping> {
        match Self::map(requested, supported, allow_downgrade) {
            Ok(mapping) => Some(mapping),
            Err(error) => {
                tracing::debug!(
                    requested = %requested,
                    error = %error,
                    "Configured reasoning effort is unsupported on this route; omitting it for this request"
                );
                None
            }
        }
    }

    pub fn map(
        requested: ReasoningEffortLevel,
        supported: &[&str],
        allow_downgrade: bool,
    ) -> Result<ReasoningEffortMapping> {
        if requested == ReasoningEffortLevel::None || supported.contains(&requested.as_str()) {
            return Ok(ReasoningEffortMapping { requested, effective: requested });
        }
        let ordered_levels = [
            ReasoningEffortLevel::Minimal,
            ReasoningEffortLevel::Low,
            ReasoningEffortLevel::Medium,
            ReasoningEffortLevel::High,
            ReasoningEffortLevel::XHigh,
            ReasoningEffortLevel::Max,
        ];
        if allow_downgrade
            && let Some(position) = ordered_levels.iter().position(|level| *level == requested)
            && let Some(effective) = ordered_levels
                .iter()
                .take(position)
                .rev()
                .find(|level| supported.contains(&level.as_str()))
        {
            return Ok(ReasoningEffortMapping { requested, effective: *effective });
        }
        Err(ReasoningEffortUnsupported { requested, supported: supported.join(", ").into() }.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sessions 20261023T162240Z/162643Z/162730Z: an empty supported list
    /// failed every exec run with advice to enable a downgrade that cannot work.
    #[test]
    fn empty_route_error_does_not_suggest_downgrade() {
        let error = ReasoningEffortMapper::map(ReasoningEffortLevel::High, &[], true).unwrap_err();
        let text = error.to_string();
        assert!(text.contains("no reasoning-effort control"), "{text}");
        assert!(!text.contains("allow_reasoning_effort_downgrade"), "{text}");
        let error = ReasoningEffortMapper::map(ReasoningEffortLevel::XHigh, &["low", "high"], false).unwrap_err();
        assert!(error.to_string().contains("allow_reasoning_effort_downgrade"));
    }

    #[test]
    fn actual_provider_reasoning_matrix_preserves_all_supported_levels() {
        use crate::providers::{AnthropicProvider, GeminiProvider, OpenAIProvider};
        use vtcode_config::constants::models;
        let providers: [(Box<dyn LLMProvider>, &str, &[&str]); 3] = [
            (
                Box::new(OpenAIProvider::new("offline-fixture".into())),
                models::openai::DEFAULT_MODEL,
                &["low", "medium", "high", "xhigh", "max", "persistent"],
            ),
            (
                Box::new(AnthropicProvider::new("offline-fixture".into())),
                models::anthropic::DEFAULT_MODEL,
                &["low", "medium", "high", "xhigh", "max"],
            ),
            (
                Box::new(GeminiProvider::new("offline-fixture".into())),
                models::google::DEFAULT_MODEL,
                &["low", "medium", "high"],
            ),
        ];
        for (provider, model, expected_levels) in providers {
            assert_eq!(provider.supported_reasoning_efforts(model), expected_levels);
            for requested in [
                ReasoningEffortLevel::None,
                ReasoningEffortLevel::Minimal,
                ReasoningEffortLevel::Low,
                ReasoningEffortLevel::Medium,
                ReasoningEffortLevel::High,
                ReasoningEffortLevel::XHigh,
                ReasoningEffortLevel::Max,
                ReasoningEffortLevel::Unknown,
            ] {
                let result = ReasoningEffortMapper::resolve(provider.as_ref(), model, requested, false);
                let expected = requested == ReasoningEffortLevel::None || expected_levels.contains(&requested.as_str());
                assert_eq!(result.is_ok(), expected, "{} {model} {requested}", provider.name());
                if let Ok(mapping) = result {
                    assert_eq!(mapping.requested, mapping.effective);
                } else {
                    assert!(result.unwrap_err().downcast_ref::<ReasoningEffortUnsupported>().is_some());
                }
            }
        }
    }

    #[test]
    fn unknown_route_fails_closed_for_active_reasoning() {
        let provider = crate::providers::OpenAIProvider::new("offline-fixture".into());
        assert!(ReasoningEffortMapper::resolve(&provider, "unknown-route", ReasoningEffortLevel::High, false).is_err());
    }

    #[test]
    fn known_structured_reasoning_route_does_not_inherit_generic_efforts() {
        let provider = crate::providers::MinimaxProvider::from_config(
            Some("offline-fixture".into()),
            Some("MiniMax-M3".into()),
            None,
            None,
            None,
            None,
            None,
        );

        assert!(provider.supports_reasoning("MiniMax-M3"));
        assert!(provider.supports_reasoning_effort("MiniMax-M3"));
        assert!(provider.supported_reasoning_efforts("MiniMax-M3").is_empty());
        assert!(
            ReasoningEffortMapper::resolve(&provider, "MiniMax-M3", ReasoningEffortLevel::High, false).is_err(),
            "structured reasoning without catalog effort levels must block configurable effort"
        );
        assert_eq!(
            ReasoningEffortMapper::resolve_or_omit(&provider, "MiniMax-M3", ReasoningEffortLevel::High, false),
            None,
            "session-persistent effort should be omitted instead of blocking the turn"
        );
    }

    #[test]
    fn minimax_m31_flash_exposes_catalog_efforts() {
        let provider = crate::providers::MinimaxProvider::from_config(
            Some("offline-fixture".into()),
            Some("MiniMax-M3.1-Flash".into()),
            None,
            None,
            None,
            None,
            None,
        );

        assert!(provider.supports_reasoning("MiniMax-M3.1-Flash"));
        assert_eq!(
            provider.supported_reasoning_efforts("MiniMax-M3.1-Flash"),
            ["low", "medium", "high", "xhigh", "max"]
        );
        assert!(
            ReasoningEffortMapper::resolve(&provider, "MiniMax-M3.1-Flash", ReasoningEffortLevel::High, false).is_ok()
        );
    }

    #[test]
    fn catalog_presence_wins_over_provider_generic_fallback() {
        assert_eq!(crate::provider::catalog_reasoning_efforts("minimax", "MiniMax-M3"), Some(&[][..]));
        assert!(crate::provider::catalog_or_generic_reasoning_efforts("minimax", "MiniMax-M3").is_empty());
        assert!(crate::provider::catalog_or_explicit_reasoning_efforts("minimax", "MiniMax-M3", true).is_empty());
    }

    #[test]
    fn custom_anthropic_effort_capability_uses_generic_levels() {
        let mut model_behavior = vtcode_config::core::ModelConfig::default();
        model_behavior.model_supports_reasoning_effort = Some(true);
        let provider = crate::providers::AnthropicProvider::from_config(
            Some("offline-fixture".into()),
            Some("custom-anthropic-model".into()),
            None,
            None,
            None,
            None,
            Some(model_behavior),
        );
        assert_eq!(provider.supported_reasoning_efforts("custom-anthropic-model"), &["low", "medium", "high"]);
        assert!(
            ReasoningEffortMapper::resolve(&provider, "custom-anthropic-model", ReasoningEffortLevel::High, false)
                .is_ok()
        );
        assert!(
            ReasoningEffortMapper::resolve(&provider, "custom-anthropic-model", ReasoningEffortLevel::Max, false)
                .is_err()
        );
    }

    #[test]
    fn reasoning_matrix_never_silently_loses_fidelity() {
        for supported in [
            &["low", "medium", "high", "xhigh", "max"][..],
            &["low", "medium", "high", "max"][..],
            &["minimal", "low", "medium", "high"][..],
        ] {
            for requested in [
                ReasoningEffortLevel::None,
                ReasoningEffortLevel::Minimal,
                ReasoningEffortLevel::Low,
                ReasoningEffortLevel::Medium,
                ReasoningEffortLevel::High,
                ReasoningEffortLevel::XHigh,
                ReasoningEffortLevel::Max,
                ReasoningEffortLevel::Unknown,
            ] {
                let strict = ReasoningEffortMapper::map(requested, supported, false);
                assert_eq!(
                    strict.is_ok(),
                    requested == ReasoningEffortLevel::None || supported.contains(&requested.as_str())
                );
                if let Ok(mapping) = strict {
                    assert!(!mapping.degraded());
                }
            }
        }
        assert_eq!(
            ReasoningEffortMapper::map(ReasoningEffortLevel::Max, &["high", "xhigh"], true)
                .unwrap()
                .effective,
            ReasoningEffortLevel::XHigh
        );
        assert_eq!(
            ReasoningEffortMapper::map(ReasoningEffortLevel::Max, &["high"], true)
                .unwrap()
                .effective,
            ReasoningEffortLevel::High
        );
        assert!(ReasoningEffortMapper::map(ReasoningEffortLevel::Unknown, &["high"], true).is_err());
    }

    #[test]
    fn persistent_mode_resolves_only_on_advertised_native_models() {
        use crate::providers::OpenAIProvider;
        use vtcode_config::constants::models;
        let provider = OpenAIProvider::new("offline-fixture".into());

        assert_eq!(
            provider.supported_reasoning_efforts(models::openai::GPT_6_3_ASTRA),
            ["low", "medium", "high", "xhigh", "max", "persistent"]
        );
        let mapping = ReasoningEffortMapper::resolve(
            &provider,
            models::openai::GPT_6_3_ASTRA,
            ReasoningEffortLevel::Persistent,
            false,
        )
        .expect("gpt-6.3-astra advertises persistent reasoning");
        assert_eq!(mapping.effective, ReasoningEffortLevel::Persistent);
        assert!(!mapping.degraded());

        for model in [
            models::openai::GPT_6_2_ASTRA,
            models::openai::GPT_6_ASTRA,
            "gpt-unknown",
        ] {
            assert!(
                ReasoningEffortMapper::resolve(&provider, model, ReasoningEffortLevel::Persistent, false).is_err(),
                "persistent must fail closed for {model}"
            );
            assert!(
                ReasoningEffortMapper::resolve(&provider, model, ReasoningEffortLevel::Persistent, true).is_err(),
                "persistent must never downgrade to a fixed effort for {model}"
            );
            assert_eq!(
                ReasoningEffortMapper::resolve_or_omit(&provider, model, ReasoningEffortLevel::Persistent, true),
                None,
                "session-persistent persistent effort should be omitted for {model}"
            );
        }

        // No fixed effort ever downgrades into persistent mode.
        assert!(
            ReasoningEffortMapper::map(ReasoningEffortLevel::Max, &["persistent"], true)
                .unwrap_err()
                .downcast_ref::<ReasoningEffortUnsupported>()
                .is_some(),
            "Max must not downgrade into persistent mode"
        );
        assert!(
            ReasoningEffortMapper::map(ReasoningEffortLevel::Persistent, &["low", "high"], true)
                .unwrap_err()
                .downcast_ref::<ReasoningEffortUnsupported>()
                .is_some(),
            "Persistent must not downgrade into a fixed effort"
        );
    }

    #[test]
    fn lenient_resolution_omits_unsupported_effort_instead_of_failing() {
        assert_eq!(ReasoningEffortMapper::map_or_omit(ReasoningEffortLevel::Max, &[], false), None);
        assert_eq!(ReasoningEffortMapper::map_or_omit(ReasoningEffortLevel::Unknown, &["low", "high"], false), None);
        assert_eq!(
            ReasoningEffortMapper::map_or_omit(ReasoningEffortLevel::High, &["low", "high"], false)
                .map(|mapping| mapping.effective),
            Some(ReasoningEffortLevel::High)
        );
    }
}
