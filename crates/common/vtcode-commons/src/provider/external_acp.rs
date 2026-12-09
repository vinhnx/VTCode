//! Config provider ids that route a session to an external ACP agent binary.
//!
//! Like [`super::CODEX_PROVIDER_ID`], these are not [`super::Provider`]
//! variants: each one selects a vendor harness (its own loop, tools, auth and
//! quota) reached over the Agent Client Protocol, not a model gateway. The ids
//! are deliberately distinct from native provider ids (`gemini`, `copilot`,
//! `anthropic`, `codex`) so the two namespaces never collide.

use std::fmt;

/// Identity of an external ACP agent preset, keyed by its config provider id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExternalAcpPresetId {
    /// Google Gemini CLI (`gemini --acp`).
    GeminiCli,
    /// Google Antigravity CLI (`agy acp`).
    Antigravity,
    /// GitHub Copilot CLI (`copilot --acp --stdio`).
    CopilotCli,
    /// Claude Code through the `claude-agent-acp` adapter.
    ClaudeCode,
    /// Pi through the community `pi-acp` adapter.
    Pi,
    /// OpenAI Codex through the `codex-acp` adapter.
    CodexAcp,
}

impl ExternalAcpPresetId {
    /// Every preset, in documentation order.
    pub const ALL: [Self; 6] = [
        Self::GeminiCli,
        Self::Antigravity,
        Self::CopilotCli,
        Self::ClaudeCode,
        Self::Pi,
        Self::CodexAcp,
    ];

    /// The canonical config provider id.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GeminiCli => "gemini-cli",
            Self::Antigravity => "antigravity",
            Self::CopilotCli => "copilot-cli",
            Self::ClaudeCode => "claude-code",
            Self::Pi => "pi",
            Self::CodexAcp => "codex-acp",
        }
    }

    /// Resolve a config provider id, ignoring ASCII case and surrounding
    /// whitespace. Returns `None` for every other id, including native
    /// provider ids, so callers fall through to native resolution.
    #[must_use]
    pub fn from_provider_id(provider: &str) -> Option<Self> {
        let provider = provider.trim();
        Self::ALL
            .into_iter()
            .find(|preset| preset.as_str().eq_ignore_ascii_case(provider))
    }
}

impl fmt::Display for ExternalAcpPresetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::ExternalAcpPresetId;
    use crate::provider::{CODEX_PROVIDER_ID, Provider};
    use std::str::FromStr;

    #[test]
    fn external_acp_preset_ids_resolve_case_insensitively_and_round_trip() {
        assert_eq!(ExternalAcpPresetId::from_provider_id(" Copilot-CLI "), Some(ExternalAcpPresetId::CopilotCli));
        assert_eq!(ExternalAcpPresetId::from_provider_id("ANTIGRAVITY"), Some(ExternalAcpPresetId::Antigravity));
        for preset in ExternalAcpPresetId::ALL {
            assert_eq!(ExternalAcpPresetId::from_provider_id(preset.as_str()), Some(preset));
        }
    }

    #[test]
    fn external_acp_presets_and_codex_are_harness_routes_but_native_providers_are_not() {
        use crate::provider::is_harness_route;
        assert!(is_harness_route(" Codex "));
        for preset in ExternalAcpPresetId::ALL {
            assert!(is_harness_route(preset.as_str()), "{preset}");
        }
        for native in ["gemini", "copilot", "anthropic", "openai", "codex-cli", ""] {
            assert!(!is_harness_route(native), "{native}");
        }
    }

    #[test]
    fn external_acp_preset_ids_never_claim_native_provider_ids() {
        for native in [
            "gemini",
            "google",
            "copilot",
            "anthropic",
            "openai",
            CODEX_PROVIDER_ID,
            "",
        ] {
            assert_eq!(ExternalAcpPresetId::from_provider_id(native), None, "{native}");
        }
        for preset in ExternalAcpPresetId::ALL {
            assert!(Provider::from_str(preset.as_str()).is_err(), "{preset} parsed as a native provider");
        }
    }
}
