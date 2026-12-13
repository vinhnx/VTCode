mod subagent_section;

use std::path::Path;
pub(crate) use subagent_section::{SubagentPromptSection, SubagentRoster, SubagentRosterEntry};
use vtcode_core::config::constants::prompt_budget as prompt_budget_constants;
use vtcode_core::config::loader::ConfigManager;
use vtcode_core::config::types::SystemPromptMode;
use vtcode_core::prompts::PromptContext;
use vtcode_core::prompts::system::{
    SystemPromptReport, compose_runtime_base_instruction_with_report, default_lightweight_prompt,
    default_system_prompt, minimal_system_prompt, specialized_system_prompt,
};

/// Seed system prompt used on the interactive critical path before full
/// workspace prompt composition finishes after the first UI frame.
/// Missing config follows `SystemPromptMode::default()` (Minimal).
pub(crate) fn fallback_base_system_prompt(vt_cfg: Option<&vtcode_core::config::VTCodeConfig>) -> &'static str {
    match vt_cfg.map(|cfg| cfg.agent.system_prompt_mode).unwrap_or_default() {
        SystemPromptMode::Minimal => minimal_system_prompt(),
        SystemPromptMode::Lightweight => default_lightweight_prompt(),
        SystemPromptMode::Specialized => specialized_system_prompt(),
        SystemPromptMode::Default => default_system_prompt(),
    }
}

/// The session's composed base system prompt.
pub(crate) struct ComposedSystemPrompt {
    pub(crate) prompt: String,
    pub(crate) report: SystemPromptReport,
    /// Both role variants of the appended Subagents section; `prompt`
    /// carries the ordinary one, which each turn swaps for the active role.
    pub(crate) subagent_section: Option<SubagentPromptSection>,
}

pub(crate) async fn read_system_prompt(
    workspace: &Path,
    session_addendum: Option<&str>,
    subagent_roster: Option<&SubagentRoster>,
) -> ComposedSystemPrompt {
    let mut prompt_context = PromptContext::from_workspace_tools(workspace, std::iter::empty::<String>());
    prompt_context.load_available_skills();

    let vt_cfg = ConfigManager::load_from_workspace(workspace)
        .ok()
        .map(|manager| manager.config().clone());

    let (mut prompt, mut report) =
        compose_runtime_base_instruction_with_report(workspace, vt_cfg.as_ref(), Some(&prompt_context)).await;

    if prompt.is_empty() {
        prompt = fallback_base_system_prompt(vt_cfg.as_ref()).to_string();
        let max_tokens = vt_cfg
            .as_ref()
            .map(|cfg| cfg.agent.max_system_prompt_tokens)
            .unwrap_or(prompt_budget_constants::DEFAULT_MAX_SYSTEM_PROMPT_TOKENS);
        report = SystemPromptReport::measure(&prompt, max_tokens);
    }

    let max_tokens = vt_cfg
        .as_ref()
        .map(|cfg| cfg.agent.max_system_prompt_tokens)
        .unwrap_or(prompt_budget_constants::DEFAULT_MAX_SYSTEM_PROMPT_TOKENS);
    let remaining_budget = max_tokens.saturating_sub(report.token_estimate);

    if let Some(addendum) = session_addendum {
        let trimmed = addendum.trim();
        if !trimmed.is_empty() {
            let budgeted = budget_addendum(trimmed, remaining_budget);
            if !budgeted.is_empty() {
                prompt.push_str("\n\n");
                prompt.push_str(&budgeted);
            }
        }
    }

    prompt.push_str(
        "\n\nEffective runtime controller, tool, permission, model, reasoning, and temporal state is supplied in request runtime state.",
    );

    let subagent_section = subagent_roster.map(|roster| {
        let max_chars =
            usize::try_from(remaining_budget.saturating_mul(vtcode_commons::tokens::CHARS_PER_TOKEN as u64))
                .unwrap_or(usize::MAX);
        let section = roster.render(max_chars);
        prompt.push_str(subagent_section::SECTION_SEPARATOR);
        prompt.push_str(section.ordinary());
        section
    });

    let token_estimate = vtcode_commons::estimate_tokens(&prompt) as u64;
    let over_budget = token_estimate > max_tokens;
    let trimmed_sections = report.trimmed_sections.clone();
    let section_token_estimates = report.section_token_estimates.clone();
    // Session appendices change the total but not the layer contribution.
    let layer_token_estimate = report.layer_token_estimate;
    ComposedSystemPrompt {
        prompt,
        report: SystemPromptReport {
            token_estimate,
            over_budget,
            trimmed_sections,
            layer_token_estimate,
            section_token_estimates,
        },
        subagent_section,
    }
}

fn budget_addendum(addendum: &str, remaining_budget_tokens: u64) -> String {
    let addendum_tokens = vtcode_commons::estimate_tokens(addendum) as u64;
    if addendum_tokens <= remaining_budget_tokens {
        return addendum.to_string();
    }

    const TRUNCATION_MARKER: &str = "...";
    let marker_tokens = vtcode_commons::estimate_tokens(TRUNCATION_MARKER) as u64;
    if remaining_budget_tokens <= marker_tokens {
        return vtcode_commons::truncate_to_tokens(
            TRUNCATION_MARKER,
            usize::try_from(remaining_budget_tokens).unwrap_or(usize::MAX),
        );
    }
    let content_budget = usize::try_from(remaining_budget_tokens - marker_tokens).unwrap_or(usize::MAX);
    let truncated = vtcode_commons::truncate_to_tokens(addendum, content_budget);
    format!("{truncated}{TRUNCATION_MARKER}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use vtcode_core::config::VTCodeConfig;
    use vtcode_core::config::types::SystemPromptMode;

    #[test]
    fn test_fallback_base_system_prompt_defaults_to_enum_default() {
        // Missing config must follow SystemPromptMode::default() (Minimal).
        assert_eq!(SystemPromptMode::default(), SystemPromptMode::Minimal);
        assert_eq!(fallback_base_system_prompt(None), minimal_system_prompt());
    }

    #[test]
    fn test_fallback_base_system_prompt_uses_explicit_default_mode() {
        let mut config = VTCodeConfig::default();
        config.agent.system_prompt_mode = SystemPromptMode::Default;

        assert_eq!(fallback_base_system_prompt(Some(&config)), default_system_prompt());
    }

    #[test]
    fn test_fallback_base_system_prompt_uses_minimal_mode() {
        let mut config = VTCodeConfig::default();
        config.agent.system_prompt_mode = SystemPromptMode::Minimal;

        assert_eq!(fallback_base_system_prompt(Some(&config)), minimal_system_prompt());
    }

    #[test]
    fn test_fallback_base_system_prompt_uses_lightweight_mode() {
        let mut config = VTCodeConfig::default();
        config.agent.system_prompt_mode = SystemPromptMode::Lightweight;

        assert_eq!(fallback_base_system_prompt(Some(&config)), default_lightweight_prompt());
    }

    #[test]
    fn test_fallback_base_system_prompt_uses_specialized_mode() {
        let mut config = VTCodeConfig::default();
        config.agent.system_prompt_mode = SystemPromptMode::Specialized;

        assert_eq!(fallback_base_system_prompt(Some(&config)), specialized_system_prompt());
    }

    #[tokio::test]
    async fn test_read_system_prompt_appends_the_subagent_roster_only_when_delegable() {
        let workspace = tempfile::TempDir::new().expect("workspace");
        let entries = vec![SubagentRosterEntry {
            name: "explorer".to_string(),
            description: "Read-only repo explorer".to_string(),
            read_only: true,
        }];
        let limits = vtcode_config::subagents::SubagentRuntimeLimits::default();
        let roster = SubagentRoster::for_root(entries, &limits).expect("roster");

        let ComposedSystemPrompt { prompt, report, subagent_section } =
            read_system_prompt(workspace.path(), None, Some(&roster)).await;
        let section = subagent_section.expect("rendered section");
        assert!(prompt.ends_with(section.ordinary()));
        assert!(prompt.contains("## Subagents"));
        assert!(prompt.contains("- explorer: Read-only repo explorer (read-only)"));
        assert!(prompt.contains(&format!("up to {} children run at once", limits.effective_max_concurrent())));
        assert_eq!(report.token_estimate, vtcode_commons::estimate_tokens(&prompt) as u64);

        let without = read_system_prompt(workspace.path(), None, None).await;
        assert!(!without.prompt.contains("## Subagents"));
        assert!(without.subagent_section.is_none());
    }

    #[test]
    fn budget_addendum_uses_token_boundary_for_large_input() {
        let addendum = "Use the repository guidance carefully. ".repeat(2_000);
        let budget = 32;

        let result = budget_addendum(&addendum, budget);

        assert!(result.ends_with("..."));
        assert!(result.len() < addendum.len());
        assert!(vtcode_commons::estimate_tokens(&result) <= usize::try_from(budget + 1).unwrap());
        assert!(budget_addendum(&addendum, 0).is_empty());
    }
}
