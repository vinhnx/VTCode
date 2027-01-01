use std::str::FromStr;

use anyhow::Result;
use vtcode_config::api_keys::{CredentialSource, DiscoveredProvider, find_discovered};
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::models::Provider;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::ui::interactive_list::SelectionEntry;

use super::common::{prompt_with_placeholder, run_selection, select_numbered_option};

/// Pick the initial provider for the wizard.
///
/// Order of preference:
/// 1. The provider already recorded in `vtcode.toml` (if valid).
/// 2. The first provider with a discoverable credential (env var, OS keyring,
///    OAuth, managed auth, or local) — so a user who already exports, say,
///    `OPENROUTER_API_KEY` is not defaulted into OpenAI (which they may have
///    no key for).
/// 3. The built-in default provider.
fn whitelist_has_only_custom_providers(config: &VTCodeConfig) -> bool {
    if config.providers_whitelist.is_empty() {
        return false;
    }
    config.providers_whitelist.iter().all(|w| {
        Provider::from_str(w).is_err() && config.custom_providers.iter().any(|cp| cp.name.eq_ignore_ascii_case(w))
    })
}

pub(crate) fn resolve_initial_provider(config: &VTCodeConfig, discovered: &[DiscoveredProvider]) -> Provider {
    let configured = config.agent.provider.trim();
    let hardcoded_default =
        Provider::from_str(vtcode_core::config::constants::defaults::DEFAULT_PROVIDER).unwrap_or(Provider::Anthropic);

    if !configured.is_empty() {
        // Custom provider names don't have a Provider enum variant.
        // If the configured provider is a custom provider, return the
        // hardcoded default as the UI cursor default; the runtime will
        // resolve the actual provider string from config directly.
        if config
            .custom_providers
            .iter()
            .any(|cp| cp.name.eq_ignore_ascii_case(configured))
        {
            return hardcoded_default;
        }
        let parsed = Provider::from_str(configured).unwrap_or(hardcoded_default);
        if config.providers_whitelist.is_empty()
            || config
                .providers_whitelist
                .iter()
                .any(|w| w.eq_ignore_ascii_case(parsed.as_ref()))
        {
            return parsed;
        }
    }

    // When the whitelist only contains custom provider names (no built-in
    // Provider variants match), treat it as non-restrictive for the
    // built-in provider picker since custom providers are handled separately.
    if whitelist_has_only_custom_providers(config) {
        if let Some(first_ready) = discovered
            .iter()
            .find(|d| !matches!(d.source, CredentialSource::Local | CredentialSource::ManagedAuth))
        {
            return first_ready.provider;
        }
        return hardcoded_default;
    }

    if config.providers_whitelist.is_empty() {
        if let Some(first_ready) = discovered
            .iter()
            .find(|d| !matches!(d.source, CredentialSource::Local | CredentialSource::ManagedAuth))
        {
            return first_ready.provider;
        }
        return hardcoded_default;
    }

    let whitelisted: Vec<Provider> = Provider::all_providers()
        .into_iter()
        .filter(|p| config.providers_whitelist.iter().any(|w| w.eq_ignore_ascii_case(p.as_ref())))
        .collect();

    if let Some(first_ready) = discovered.iter().find(|d| {
        !matches!(d.source, CredentialSource::Local | CredentialSource::ManagedAuth)
            && whitelisted.contains(&d.provider)
    }) {
        return first_ready.provider;
    }

    if let Some(first_ready) = discovered.iter().find(|d| whitelisted.contains(&d.provider)) {
        return first_ready.provider;
    }

    whitelisted.into_iter().next().unwrap_or(hardcoded_default)
}

/// Prompt for the default provider. `custom_provider` is the name of an
/// explicitly configured custom provider; when present the picker offers a
/// "keep" choice so an explicit `vtcode setup` rerun cannot silently replace
/// it with a built-in default. `Ok(None)` means "keep the custom provider".
pub(crate) fn prompt_provider(
    renderer: &mut AnsiRenderer,
    default: Provider,
    discovered: &[DiscoveredProvider],
    whitelist: &[String],
    custom_provider: Option<&str>,
) -> Result<Option<Provider>> {
    renderer.line(MessageStyle::Status, "Choose your default provider:")?;
    let all = Provider::all_providers();
    let available: Vec<Provider> = if whitelist.is_empty() {
        all
    } else {
        all.into_iter()
            .filter(|p| whitelist.iter().any(|w| w.eq_ignore_ascii_case(p.as_ref())))
            .collect()
    };
    let providers = sort_providers_by_readiness(available, discovered);

    match select_provider_with_ratatui(&providers, default, discovered, custom_provider) {
        Ok(provider) => Ok(provider),
        Err(error) => {
            renderer.line(
                MessageStyle::Warning,
                &format!("Interactive setup could not continue. Enter the value manually.\n{error}"),
            )?;
            prompt_provider_text(renderer, &providers, default, discovered, custom_provider)
        }
    }
}

/// Reorder providers so ready ones come first, in three tiers:
/// 0. Real credential ready (env var / OS keyring / OAuth) — the ones the
///    user can pick and use immediately.
/// 1. Nominal ready (managed auth / local) — always "ready" but rarely the
///    default a user wants on first run.
/// 2. Not ready (no credential discovered).
///
/// Stable within each tier (preserves the input order, which is
/// `Provider::all_providers()`).
fn sort_providers_by_readiness(providers: Vec<Provider>, discovered: &[DiscoveredProvider]) -> Vec<Provider> {
    let mut tiered: Vec<(u8, usize, Provider)> = providers
        .into_iter()
        .enumerate()
        .map(|(idx, provider)| {
            let tier = match find_discovered(discovered, provider).map(|d| d.source) {
                Some(
                    CredentialSource::Env
                    | CredentialSource::Workspace
                    | CredentialSource::SecureStorage
                    | CredentialSource::OAuth,
                ) => 0,
                Some(CredentialSource::ManagedAuth | CredentialSource::Local) => 1,
                None => 2,
            };
            (tier, idx, provider)
        })
        .collect();
    tiered.sort_by_key(|(tier, idx, _)| (*tier, *idx));
    tiered.into_iter().map(|(_, _, p)| p).collect()
}

fn provider_entries(providers: &[Provider], discovered: &[DiscoveredProvider]) -> Vec<SelectionEntry> {
    providers
        .iter()
        .map(|provider| {
            let subtitle = find_discovered(discovered, *provider).map(|entry| ready_subtitle(*provider, entry));
            SelectionEntry::new(provider.label(), subtitle)
        })
        .collect()
}

/// Where the picker's cursor starts. A custom provider's "keep" row is the
/// announced default, so it must own the cursor; otherwise the cursor follows
/// the first ready (env/workspace/keyring/OAuth) provider so Enter accepts a
/// key the user already exported. Pure so both branches can be pinned.
fn provider_default_index(
    providers: &[Provider],
    default: Provider,
    discovered: &[DiscoveredProvider],
    keep_custom: bool,
) -> usize {
    if keep_custom {
        return 0;
    }
    discovered
        .iter()
        .find(|d| {
            matches!(
                d.source,
                CredentialSource::Env
                    | CredentialSource::Workspace
                    | CredentialSource::SecureStorage
                    | CredentialSource::OAuth
            )
        })
        .and_then(|d| providers.iter().position(|p| *p == d.provider))
        .unwrap_or_else(|| providers.iter().position(|provider| *provider == default).unwrap_or(0))
}

/// Build the per-provider readiness marker shown under the provider name.
/// Surfaces the *specific* env var that was discovered so the user knows
/// exactly what vtcode read (e.g. `GOOGLE_API_KEY` vs `GEMINI_API_KEY`).
fn ready_subtitle(provider: Provider, entry: &DiscoveredProvider) -> String {
    let mark = match entry.source {
        CredentialSource::Env
        | CredentialSource::Workspace
        | CredentialSource::SecureStorage
        | CredentialSource::OAuth => "✓",
        CredentialSource::ManagedAuth | CredentialSource::Local => "•",
    };
    let detail = match entry.source {
        CredentialSource::Env => match entry.env_var {
            Some(var) => format!("found {var} in environment"),
            None => entry.source.describe(provider).to_string(),
        },
        CredentialSource::Workspace => match entry.env_var {
            Some(var) => format!("found {var} in workspace .env"),
            None => entry.source.describe(provider).to_string(),
        },
        _ => entry.source.describe(provider).to_string(),
    };
    format!("{mark} {detail}")
}

fn prompt_provider_text(
    renderer: &mut AnsiRenderer,
    providers: &[Provider],
    default: Provider,
    discovered: &[DiscoveredProvider],
    custom_provider: Option<&str>,
) -> Result<Option<Provider>> {
    if let Some(name) = custom_provider {
        renderer.line(MessageStyle::Info, &format!("   0. Keep current custom provider ({name})"))?;
    }
    for (index, provider) in providers.iter().enumerate() {
        let marker = match find_discovered(discovered, *provider).map(|d| d.source) {
            Some(
                CredentialSource::Env
                | CredentialSource::Workspace
                | CredentialSource::SecureStorage
                | CredentialSource::OAuth,
            ) => " ✓",
            Some(_) => " •",
            None => "",
        };
        renderer.line(MessageStyle::Info, &format!("  {:>2}. {}{marker}", index + 1, provider.label()))?;
    }

    let default_label = custom_provider.map_or_else(|| default.to_string(), |name| format!("keep {name}"));

    loop {
        let input = prompt_with_placeholder(&format!("Provider [{default_label}]"))?;
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Ok(if custom_provider.is_some() { None } else { Some(default) });
        }
        if custom_provider.is_some() && matches!(trimmed, "0" | "k" | "keep") {
            return Ok(None);
        }

        if let Some(provider) = select_numbered_option(providers, trimmed) {
            return Ok(Some(*provider));
        }

        match Provider::from_str(trimmed) {
            Ok(provider) => return Ok(Some(provider)),
            Err(err) => {
                renderer.line(MessageStyle::Error, &format!("{err}. Please choose a valid provider."))?;
            }
        }
    }
}

fn select_provider_with_ratatui(
    providers: &[Provider],
    default: Provider,
    discovered: &[DiscoveredProvider],
    custom_provider: Option<&str>,
) -> Result<Option<Provider>> {
    let keep_offset = usize::from(custom_provider.is_some());
    let mut entries = Vec::with_capacity(providers.len() + keep_offset);
    if let Some(name) = custom_provider {
        entries.push(SelectionEntry::new(
            format!("Keep current custom provider ({name})"),
            Some("No provider change".to_owned()),
        ));
    }
    entries.extend(provider_entries(providers, discovered));

    let default_index = provider_default_index(providers, default, discovered, custom_provider.is_some());
    let default_label = custom_provider
        .map(|name| format!("keep {name}"))
        .unwrap_or_else(|| default.label().to_owned());
    let instructions = format!(
        "Default: {default_label}. Use ↑/↓ or j/k to choose, Enter to confirm, Esc to keep the default. ✓ = ready to use, • = ready (local/managed)."
    );
    let selected_index = run_selection("Providers", &instructions, &entries, default_index)?;
    if keep_offset == 1 && selected_index == 0 {
        return Ok(None);
    }
    Ok(providers.get(selected_index - keep_offset).copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_config() -> VTCodeConfig {
        VTCodeConfig::default()
    }

    #[test]
    fn provider_entries_mark_discovered_providers() {
        // In CI/debug, discovery includes at least the local + managed-auth
        // providers. Build a synthetic discovery list to assert the description.
        let discovered = vec![
            DiscoveredProvider {
                provider: Provider::OpenRouter,
                source: CredentialSource::Env,
                env_var: Some("OPENROUTER_API_KEY"),
            },
            DiscoveredProvider {
                provider: Provider::Ollama,
                source: CredentialSource::Local,
                env_var: None,
            },
        ];
        let entries = provider_entries(&[Provider::OpenAI, Provider::OpenRouter, Provider::Ollama], &discovered);

        assert_eq!(entries[0].title, "OpenAI");
        assert!(entries[0].description.is_none(), "OpenAI has no credential, description must be None");

        assert_eq!(entries[1].title, "OpenRouter");
        let or_desc = entries[1].description.as_ref().expect("OpenRouter should be marked ready");
        assert!(or_desc.starts_with("✓"), "OpenRouter description should start with ✓: {or_desc}");
        assert!(or_desc.contains("OPENROUTER_API_KEY"), "OpenRouter description should name the env var: {or_desc}");

        assert_eq!(entries[2].title, "Ollama");
        let ollama_desc = entries[2].description.as_ref().expect("Ollama should be marked");
        assert!(ollama_desc.starts_with("•"), "Ollama (local) description should start with •: {ollama_desc}");
    }

    #[test]
    fn custom_provider_keep_row_owns_the_default_cursor() {
        let providers = [Provider::Anthropic, Provider::OpenAI, Provider::Ollama];
        let ready = vec![DiscoveredProvider {
            provider: Provider::OpenAI,
            source: CredentialSource::Env,
            env_var: Some("OPENAI_API_KEY"),
        }];

        assert_eq!(provider_default_index(&providers, Provider::Anthropic, &ready, true), 0);
        assert_eq!(provider_default_index(&providers, Provider::Anthropic, &ready, false), 1);
        assert_eq!(provider_default_index(&providers, Provider::Anthropic, &[], false), 0);
    }

    #[test]
    fn ready_subtitle_surfaces_alternate_env_var_name() {
        // When discovery used the alternate GOOGLE_API_KEY, the subtitle must
        // report *that* name, not the primary GEMINI_API_KEY.
        let entry = DiscoveredProvider {
            provider: Provider::Gemini,
            source: CredentialSource::Env,
            env_var: Some("GOOGLE_API_KEY"),
        };
        let subtitle = ready_subtitle(Provider::Gemini, &entry);
        assert!(subtitle.contains("GOOGLE_API_KEY"), "subtitle should name the alternate env var: {subtitle}");
        assert!(!subtitle.contains("GEMINI_API_KEY"), "subtitle must not name the primary var: {subtitle}");
    }

    #[test]
    fn sort_providers_by_readiness_puts_ready_first() {
        let all = Provider::all_providers();
        let discovered = vec![
            DiscoveredProvider {
                provider: Provider::OpenRouter,
                source: CredentialSource::Env,
                env_var: Some("OPENROUTER_API_KEY"),
            },
            DiscoveredProvider {
                provider: Provider::Ollama,
                source: CredentialSource::Local,
                env_var: None,
            },
        ];
        let sorted = sort_providers_by_readiness(all, &discovered);

        // Tier 0 (OpenRouter) must come before tier 1 (Ollama) and tier 2
        // (everything else, e.g. OpenAI which has no credential here).
        let or_pos = sorted.iter().position(|p| *p == Provider::OpenRouter).unwrap();
        let openai_pos = sorted.iter().position(|p| *p == Provider::OpenAI).unwrap();
        let ollama_pos = sorted.iter().position(|p| *p == Provider::Ollama).unwrap();
        assert!(or_pos < openai_pos, "ready OpenRouter must come before unconfigured OpenAI");
        assert!(or_pos < ollama_pos, "tier-0 OpenRouter must come before tier-1 Ollama");
        assert!(ollama_pos < openai_pos, "tier-1 Ollama must come before tier-2 OpenAI");
    }

    #[test]
    fn sort_providers_by_readiness_is_stable_within_tier() {
        // Two ready providers must keep their `all_providers()` relative order.
        let all = Provider::all_providers();
        let discovered = vec![
            DiscoveredProvider {
                provider: Provider::OpenRouter,
                source: CredentialSource::Env,
                env_var: Some("OPENROUTER_API_KEY"),
            },
            DiscoveredProvider {
                provider: Provider::Anthropic,
                source: CredentialSource::Env,
                env_var: Some("ANTHROPIC_API_KEY"),
            },
        ];
        let sorted = sort_providers_by_readiness(all, &discovered);
        let or_pos = sorted.iter().position(|p| *p == Provider::OpenRouter).unwrap();
        let anthropic_pos = sorted.iter().position(|p| *p == Provider::Anthropic).unwrap();
        // In `all_providers()`, Anthropic (index 1) comes before OpenRouter
        // (index 9), so Anthropic must still come first within tier 0.
        assert!(anthropic_pos < or_pos, "stable sort must preserve all_providers() order within a tier");
    }

    #[test]
    fn resolve_initial_provider_prefers_configured_value() {
        let mut config = base_config();
        config.agent.provider = "anthropic".to_string();

        let discovered = [DiscoveredProvider {
            provider: Provider::OpenAI,
            source: CredentialSource::Env,
            env_var: Some("OPENAI_API_KEY"),
        }];

        assert_eq!(resolve_initial_provider(&config, &discovered), Provider::Anthropic);
    }

    #[test]
    fn resolve_initial_provider_falls_back_to_hardcoded_default_when_nothing_ready() {
        // With no discovered remote credential, the hardcoded default provider
        // must be returned — not a local/managed-auth provider. Clear the
        // configured provider so we actually exercise the discovered-list
        // fallback branch (rather than the configured-value short-circuit).
        let mut config = base_config();
        config.agent.provider = String::new();
        let discovered: Vec<DiscoveredProvider> = vec![
            DiscoveredProvider {
                provider: Provider::Ollama,
                source: CredentialSource::Local,
                env_var: None,
            },
            DiscoveredProvider {
                provider: Provider::Copilot,
                source: CredentialSource::ManagedAuth,
                env_var: None,
            },
        ];

        let expected = Provider::from_str(vtcode_core::config::constants::defaults::DEFAULT_PROVIDER)
            .unwrap_or(Provider::Anthropic);

        let resolved = resolve_initial_provider(&config, &discovered);
        assert_eq!(
            resolved, expected,
            "should fall back to the hardcoded default when no remote credential is discovered"
        );
    }

    #[test]
    fn resolve_initial_provider_prefers_first_ready_remote_provider() {
        let mut config = base_config();
        config.agent.provider = String::new();
        let discovered = vec![
            DiscoveredProvider {
                provider: Provider::Ollama,
                source: CredentialSource::Local,
                env_var: None,
            },
            DiscoveredProvider {
                provider: Provider::OpenRouter,
                source: CredentialSource::Env,
                env_var: Some("OPENROUTER_API_KEY"),
            },
        ];

        assert_eq!(resolve_initial_provider(&config, &discovered), Provider::OpenRouter);
    }
}
