//! Content digest used to scope `load_skill` approvals.

use std::path::Path;

use anyhow::{Context, bail};

use super::effective_codex_home;
use crate::skills::loader::{EnhancedSkill, EnhancedSkillLoader};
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
/// the loader has read the skill, so a rewrite that lands before or during that
/// read changes the digest and fails here instead of activating content the
/// user never reviewed. Without a pin (no approval flow ran) there is nothing
/// to compare against and the call proceeds.
pub(super) async fn ensure_skill_matches_approval(
    tool_registry: &ToolRegistry,
    name: &str,
    skill_dir: &Path,
) -> anyhow::Result<()> {
    let Some(approved_digest) = tool_registry.take_skill_approval(name) else {
        return Ok(());
    };
    let skill_dir = skill_dir.to_path_buf();
    let current = tokio::task::spawn_blocking(move || vtcode_skills::content_digest::skill_content_digest(&skill_dir))
        .await
        .context("skill digest task failed")?
        .with_context(|| format!("failed to fingerprint skill '{name}' before activation"))?;
    if current != approved_digest {
        bail!(
            "Skill '{name}' changed after it was approved, so it was not loaded. Call load_skill again to review the new content."
        );
    }
    Ok(())
}
