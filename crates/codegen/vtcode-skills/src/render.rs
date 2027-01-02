use crate::command_skills::is_model_catalog_eligible;
use crate::model::SkillMetadata;

/// Char budget for full skill catalog lines (~5k tokens at 4 chars/token,
/// matching MiniMax Code's `min(2% of window, 5,000)` description budget,
/// arXiv:2612.13801 Sec. 3.4/5.2; no window is known at render time, so the
/// fixed cap stands in for the percentage term). Every skill is always
/// listed by name; past the budget a skill contributes only its name line,
/// bounding the per-request holding cost of installed-but-unused skills.
pub(crate) const SKILL_CATALOG_CHAR_BUDGET: usize = 20_000;

/// Push the full catalog `line` while the running total stays within
/// [`SKILL_CATALOG_CHAR_BUDGET`]; past it, push a name-only line instead.
/// Alphabetical order is kept (deterministic, prefix-stable within a
/// segment); no usage-ranking since VT Code records none at render time.
fn push_catalog_line(lines: &mut Vec<String>, used_chars: &mut usize, line: String, name: &str) {
    if *used_chars + line.len() <= SKILL_CATALOG_CHAR_BUDGET {
        *used_chars += line.len() + 1;
        lines.push(line);
    } else {
        lines.push(format!("- {name}"));
    }
}

pub fn render_prompt_skills_section(skills: &[SkillMetadata]) -> Option<String> {
    let visible_skills = skills
        .iter()
        .filter(|skill| is_model_catalog_eligible(skill))
        .collect::<Vec<_>>();
    if visible_skills.is_empty() {
        return None;
    }

    let mut lines = Vec::new();
    lines.push("## Skills".to_string());
    lines.push(
        "Use a skill only when the user names it or the task clearly matches. Load details on demand.".to_string(),
    );

    let mut sorted_skills = visible_skills;
    sorted_skills.sort_by(|left, right| left.name.cmp(&right.name));

    // Every visible skill is named (discoverability bounds reuse); full
    // summaries only fill the char budget, then degrade to name-only lines.
    let mut used_chars = 0usize;
    for skill in sorted_skills {
        push_catalog_line(&mut lines, &mut used_chars, render_prompt_skill_line(skill), &skill.name);
    }

    Some(lines.join("\n"))
}

fn render_prompt_skill_line(skill: &SkillMetadata) -> String {
    format!("- {}: {}", skill.name, prompt_skill_summary(skill).trim_end_matches('.'))
}

fn prompt_skill_summary(skill: &SkillMetadata) -> String {
    let summary = skill
        .short_description
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .unwrap_or(skill.description.as_str())
        .trim();

    if summary.chars().count() <= 32 {
        return summary.to_string();
    }

    let truncated = summary.chars().take(32).collect::<String>();
    format!("{}...", truncated.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn test_render_prompt_skills_section_stays_lean() {
        let skill = SkillMetadata {
            name: "test-skill".to_string(),
            description: "A test skill with a longer description".to_string(),
            short_description: None,
            path: PathBuf::from("/path/to/skill"),
            scope: crate::model::SkillScope::User,
            manifest: None,
        };
        let output = render_prompt_skills_section(&[skill]).expect("prompt skills section");

        assert!(output.contains("## Skills"));
        assert!(output.contains("Use a skill only when the user names it"));
        assert!(output.contains("- test-skill:"));
        assert!(output.contains("A test skill with a longer"));
        assert!(!output.contains("Discovery: Available skills are listed"));
        assert!(!output.contains("Description as trigger"));
        assert!(!output.contains("scope:"));
        assert!(!output.contains("/path/to/skill"));
    }

    #[test]
    fn test_render_prompt_skills_section_hides_command_skills() {
        let hidden_skill = SkillMetadata {
            name: "hidden-skill".to_string(),
            description: "Hidden from model activation".to_string(),
            short_description: None,
            path: PathBuf::from("/path/to/hidden-skill"),
            scope: crate::model::SkillScope::System,
            manifest: Some(
                crate::types::SkillManifest {
                    name: "hidden-skill".to_string(),
                    description: "Hidden from model activation".to_string(),
                    disable_model_invocation: Some(true),
                    ..Default::default()
                }
                .into(),
            ),
        };
        let normal_skill = SkillMetadata {
            name: "repo-skill".to_string(),
            description: "A repo skill".to_string(),
            short_description: None,
            path: PathBuf::from("/path/to/repo-skill"),
            scope: crate::model::SkillScope::Repo,
            manifest: None,
        };

        let output = render_prompt_skills_section(&[hidden_skill, normal_skill]).expect("prompt skills section");

        assert!(output.contains("repo-skill"));
        assert!(!output.contains("hidden-skill"));
    }

    #[test]
    fn test_render_prompt_skills_section_prefers_short_description() {
        let skill = SkillMetadata {
            name: "codemod".to_string(),
            description: "Long description that should not be emitted in the prompt".to_string(),
            short_description: Some("Codemods and migrations".to_string()),
            path: PathBuf::from("/path/to/codemod"),
            scope: crate::model::SkillScope::Repo,
            manifest: None,
        };

        let output = render_prompt_skills_section(&[skill]).expect("prompt skills section");

        assert!(output.contains("- codemod: Codemods and migrations"));
        assert!(!output.contains("Long description"));
    }

    #[test]
    fn test_render_prompt_skills_section_stays_within_budget() {
        let skills = (0..8)
            .map(|index| SkillMetadata {
                name: format!("skill-{index}"),
                description: format!("Long description {index} that should be truncated in prompt"),
                short_description: Some(format!("Short skill {index}")),
                path: PathBuf::from(format!("/path/to/skill-{index}")),
                scope: crate::model::SkillScope::Repo,
                manifest: None,
            })
            .collect::<Vec<_>>();

        let output = render_prompt_skills_section(&skills).expect("prompt skills section");
        let approx_tokens = output.len() / 4;

        assert!(approx_tokens < 110, "got ~{approx_tokens} tokens");
        assert!(!output.contains("/path/to/skill"));
        // No skill is hidden behind an overflow count: every name is listed
        // (arXiv:2612.13801 Sec. 3.4), summaries just fit the char budget.
        for index in 0..8 {
            assert!(output.contains(&format!("skill-{index}")), "missing skill-{index}");
        }
        assert!(!output.contains("more skills available"));
    }

    #[test]
    fn test_render_prompt_skills_section_names_every_skill_past_budget() {
        // 600 skills with long summaries blow the full-line budget: every
        // name must still appear, later ones as name-only lines, and the
        // section stays bounded by budget + name lines.
        let skills = (0..600)
            .map(|index| SkillMetadata {
                name: format!("skill-{index:03}"),
                description: "A fairly long skill description that fills budget quickly".to_string(),
                short_description: None,
                path: PathBuf::from(format!("/path/to/skill-{index}")),
                scope: crate::model::SkillScope::Repo,
                manifest: None,
            })
            .collect::<Vec<_>>();

        let output = render_prompt_skills_section(&skills).expect("prompt skills section");

        for index in 0..600 {
            assert!(output.contains(&format!("skill-{index:03}")), "missing skill-{index:03}");
        }
        assert!(output.contains("- skill-000:"));
        assert!(output.contains("\n- skill-599\n") || output.ends_with("- skill-599"));
        assert!(!output.contains("more skills available"));
        assert!(output.len() <= SKILL_CATALOG_CHAR_BUDGET + 600 * 16, "section unbounded: {} chars", output.len());
    }
}
