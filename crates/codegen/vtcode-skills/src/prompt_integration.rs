//! Skills prompt integration
//!
//! Dynamically injects available skills information into system prompt,
//! similar to OpenAI Codex's approach.

use crate::model::SkillMetadata;
use crate::render::SKILL_CATALOG_CHAR_BUDGET;
use std::fmt::Write;

// Re-export PromptFormat from config for consistency
pub use vtcode_config::core::skills::PromptFormat;

/// Rendering mode for skills section
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SkillsRenderMode {
    /// Full metadata: lean fields plus `compatibility` and `allowed-tools` when present.
    Full,
    /// Lean mode: only name + description + file path (Codex-style, 40-60% token savings)
    #[default]
    Lean,
}

/// Generate skills prompt in XML format (Agent Skills spec recommendation for LLM models)
///
/// Wraps skills in `<available_skills>` tags for improved safety and isolation.
/// This is the recommended format per the Agent Skills specification.
pub fn generate_skills_prompt_xml(skills: &[SkillMetadata]) -> String {
    if skills.is_empty() {
        return String::new();
    }

    let mut xml = String::from("\n<available_skills>\n");

    // Sort skills by name for stable ordering. Every skill is named;
    // full entries only fill the shared char budget (measured on the
    // entry's rendered size), then degrade to name-only entries.
    let mut skill_list: Vec<_> = skills.iter().collect();
    skill_list.sort_by_key(|skill| &skill.name);

    let mut used_chars = 0usize;
    for skill in skill_list {
        // Build the full entry first so the budget measures rendered size.
        let mut entry = String::from("  <skill>\n");
        let _ = writeln!(entry, "    <name>{}</name>", vtcode_commons::untrusted_xml::escape_xml(&skill.name));
        let _ = writeln!(
            entry,
            "    <description>{}</description>",
            vtcode_commons::untrusted_xml::escape_xml(&skill.description)
        );
        let _ = writeln!(
            entry,
            "    <location>{}</location>",
            vtcode_commons::untrusted_xml::escape_xml(&skill.path.display().to_string())
        );

        // Optional fields per Agent Skills spec
        if let Some(manifest) = &skill.manifest {
            if let Some(ref compatibility) = manifest.compatibility {
                let _ = writeln!(
                    entry,
                    "    <compatibility>{}</compatibility>",
                    vtcode_commons::untrusted_xml::escape_xml(compatibility)
                );
            }

            if let Some(ref allowed_tools) = manifest.allowed_tools {
                let _ = writeln!(
                    entry,
                    "    <allowed-tools>{}</allowed-tools>",
                    vtcode_commons::untrusted_xml::escape_xml(allowed_tools)
                );
            }
        }

        entry.push_str("  </skill>\n");
        if used_chars + entry.len() <= SKILL_CATALOG_CHAR_BUDGET {
            used_chars += entry.len();
            xml.push_str(&entry);
        } else {
            // Name-only entry: the skill stays discoverable, its
            // description/location stop costing per-request tokens.
            let _ = writeln!(
                xml,
                "  <skill>\n    <name>{}</name>\n  </skill>",
                vtcode_commons::untrusted_xml::escape_xml(&skill.name)
            );
        }
    }

    xml.push_str("</available_skills>\n");
    xml
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SkillScope;
    use std::path::PathBuf;

    #[test]
    fn test_xml_generation() {
        use crate::types::SkillManifest;
        let mut skills = Vec::new();
        use hashbrown::HashMap as StdHashMap;

        let mut metadata = StdHashMap::new();
        metadata.insert("author".to_string(), serde_json::json!("Test Author"));

        let manifest = SkillManifest {
            name: "test-xml-skill".to_string(),
            description: "Test XML generation".to_string(),
            allowed_tools: Some("Read Write Bash".to_string()),
            compatibility: Some("Designed for VT Code".to_string()),
            metadata: Some(metadata),
            ..Default::default()
        };

        let skill = SkillMetadata {
            name: manifest.name.clone(),
            description: manifest.description.clone(),
            short_description: None,
            path: PathBuf::from("/tmp/test-xml-skill"),
            scope: SkillScope::User,
            manifest: Some(manifest.into()),
        };

        skills.push(skill);

        let xml_prompt = generate_skills_prompt_xml(&skills);

        // Should be wrapped in XML tags
        assert!(xml_prompt.contains("<available_skills>"));
        assert!(xml_prompt.contains("</available_skills>"));
        assert!(xml_prompt.contains("<skill>"));
        assert!(xml_prompt.contains("</skill>"));

        // Should include required fields
        assert!(xml_prompt.contains("<name>test-xml-skill</name>"));
        assert!(xml_prompt.contains("<description>Test XML generation</description>"));
        assert!(xml_prompt.contains("<location>/tmp/test-xml-skill</location>"));

        // Should include optional fields
        assert!(xml_prompt.contains("<compatibility>Designed for VT Code</compatibility>"));
        assert!(xml_prompt.contains("<allowed-tools>Read Write Bash</allowed-tools>"));
    }

    #[test]
    fn test_xml_escaping() {
        use crate::types::SkillManifest;
        let mut skills = Vec::new();

        let manifest = SkillManifest {
            name: "test-escape".to_string(),
            description: "Test <special> & \"characters\"".to_string(),
            ..Default::default()
        };

        let skill = SkillMetadata {
            name: manifest.name.clone(),
            description: manifest.description.clone(),
            short_description: None,
            path: PathBuf::from("/tmp/test"),
            scope: SkillScope::User,
            manifest: Some(manifest.into()),
        };

        skills.push(skill);

        let xml_prompt = generate_skills_prompt_xml(&skills);

        // XML special characters should be escaped
        assert!(xml_prompt.contains("&lt;special&gt;"));
        assert!(xml_prompt.contains("&amp;"));
        assert!(xml_prompt.contains("&quot;"));
    }

    fn many_skills(count: usize) -> Vec<SkillMetadata> {
        (0..count)
            .map(|index| SkillMetadata {
                name: format!("skill-{index:03}"),
                description: "A fairly long skill description that fills the catalog budget quickly".to_string(),
                short_description: None,
                path: PathBuf::from(format!("/path/to/skill-{index}")),
                scope: SkillScope::Repo,
                manifest: None,
            })
            .collect()
    }

    #[test]
    fn xml_catalog_names_every_skill_past_budget() {
        let xml = generate_skills_prompt_xml(&many_skills(250));

        for index in 0..250 {
            assert!(xml.contains(&format!("<name>skill-{index:03}</name>")), "missing skill-{index:03}");
        }
        let descriptions = xml.matches("<description>").count();
        assert!(descriptions > 0 && descriptions < 250, "later entries must degrade, got {descriptions}");
        assert!(!xml.contains("more skills available"));
        assert!(xml.len() <= SKILL_CATALOG_CHAR_BUDGET + 250 * 64, "xml catalog unbounded: {} chars", xml.len());
    }
}
