//! Skill discovery bounds shared by the skill loaders.

/// Maximum recursion depth when walking a skill location.
///
/// The Agent Skills client guide recommends 4-6 levels; kept at 10 for backward
/// compatibility with deeply nested plugin layouts. Dependency and build-output
/// trees are excluded separately via [`SKIPPED_DISCOVERY_DIRS`].
pub const MAX_DISCOVERY_DEPTH: usize = 10;

/// Maximum directories visited per discovery walk.
///
/// Bounds runaway scans of huge trees (monorepos, home directories) per the
/// Agent Skills client guide's directory budget.
pub const MAX_DISCOVERY_DIRS: usize = 2000;

/// Directory names never descended into during skill discovery.
///
/// Build output, VCS metadata, and dependency trees cannot contain skills and
/// dominate scan time in large repos (notably `node_modules`).
pub const SKIPPED_DISCOVERY_DIRS: &[&str] = &[".git", ".hg", ".svn", "node_modules", "target"];

/// Whether a directory name is skipped during skill discovery.
pub fn discovery_dir_skipped(file_name: &str) -> bool {
    SKIPPED_DISCOVERY_DIRS.contains(&file_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_discovery_dir_skip_list() {
        for skipped in [".git", ".hg", ".svn", "node_modules", "target"] {
            assert!(discovery_dir_skipped(skipped), "{skipped} must be skipped");
        }
        for scanned in ["my-skill", "skills", ".agents", "docs"] {
            assert!(!discovery_dir_skipped(scanned), "{scanned} must be scanned");
        }
    }
}
