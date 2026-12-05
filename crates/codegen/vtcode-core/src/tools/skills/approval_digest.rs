//! Content digest used to scope `load_skill` approvals.

use std::path::Path;

use anyhow::{Context, bail};

use super::effective_codex_home;
use crate::skills::loader::{EnhancedSkill, EnhancedSkillLoader};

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
