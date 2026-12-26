use super::CompiledPermissionRule;
use std::path::Path;

/// Returns the rules that fail to compile and therefore enforce nothing.
///
/// A rule that compiles to nothing (unparseable syntax, empty string) is
/// silently dropped by `compile_rules` with only a warning log. Since a
/// typo in `deny` usually means a missing denial, surface these at
/// diagnostics/startup so they cannot weaken policy unnoticed.
#[must_use = "invalid rules must be surfaced to the user"]
pub fn invalid_permission_rules(rules: &[String], workspace_root: &Path, current_dir: &Path) -> Vec<String> {
    rules
        .iter()
        .filter(|rule| CompiledPermissionRule::compile(rule, workspace_root, current_dir).is_none())
        .cloned()
        .collect()
}
