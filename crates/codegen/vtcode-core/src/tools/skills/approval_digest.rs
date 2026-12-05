//! Content digest used to scope `load_skill` approvals.

use std::path::Path;

use anyhow::{Context, bail};

use super::effective_codex_home;
use crate::skills::loader::{EnhancedSkill, EnhancedSkillLoader};
use crate::skills::types::Skill;
use crate::tools::registry::ToolRegistry;

/// Resolve `name` exactly as `load_skill` would and fingerprint its directory.
///
/// Approval keys embed this digest so an "Always approve" or "Allow for
/// Session" grant covers only the reviewed content: rewriting the skill's
/// `SKILL.md` or a bundled script yields a new digest and a new prompt. Any
/// resolution or hashing failure returns `Err`; callers must then fall back to
/// a key that no saved approval can match.
pub async fn load_skill_content_digest(workspace_root: &Path, name: &str) -> anyhow::Result<String> {
    let codex_home = effective_codex_home(None)?;
    let mut loader = EnhancedSkillLoader::with_codex_home(workspace_root.to_path_buf(), codex_home);
    let skill_dir = match loader.get_skill(name).await? {
        EnhancedSkill::Traditional(skill) => skill.path,
        _ => bail!("skill '{name}' is not a traditional skill"),
    };
    tokio::task::spawn_blocking(move || vtcode_skills::content_digest::skill_content_digest(&skill_dir))
        .await
        .context("skill digest task failed")?
}

/// Refuse to activate a skill whose content changed after the user approved it.
///
/// Takes the approval pin the permission flow left on the registry. Runs after
/// the loader has read the skill: the directory must still match the approved
/// digest, and the manifest and instructions the loader parsed must equal
/// those parsed from the very `SKILL.md` bytes that digest covers. The second
/// check catches a rewrite that the loader read and that was reverted before
/// the fingerprint. Without a pin (no approval flow ran) the call proceeds.
pub(super) async fn ensure_skill_matches_approval(
    tool_registry: &ToolRegistry,
    name: &str,
    skill: &Skill,
) -> anyhow::Result<()> {
    let Some(approved_digest) = tool_registry.take_skill_approval(name) else {
        return Ok(());
    };
    let skill_dir = skill.path.clone();
    let snapshot =
        tokio::task::spawn_blocking(move || vtcode_skills::content_digest::skill_content_snapshot(&skill_dir))
            .await
            .context("skill digest task failed")?
            .with_context(|| format!("failed to fingerprint skill '{name}' before activation"))?;
    let loaded_reviewed_content = snapshot.digest == approved_digest
        && snapshot
            .skill_md
            .as_deref()
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .and_then(|content| vtcode_skills::manifest::parse_skill_content(content).ok())
            .is_some_and(|(manifest, instructions)| manifest == skill.manifest && instructions == skill.instructions);
    if !loaded_reviewed_content {
        bail!(
            "Skill '{name}' changed after it was approved, so it was not loaded. Call load_skill again to review the new content."
        );
    }
    Ok(())
}
