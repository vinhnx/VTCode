use crate::config::VTCodeConfig;
use vtcode_commons::VtCodePaths;

/// Apply backward-compatible defaults for new config sections.
pub fn apply_migration_defaults(config: &mut VTCodeConfig) {
    if config.tools.plugins.manifests.is_empty() {
        let plugin_root = VtCodePaths::resolve()
            .map(|paths| paths.plugins_dir().display().to_string())
            .unwrap_or_else(|_| String::from("data/vtcode/plugins"));
        config.tools.plugins.manifests = vec![plugin_root];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_missing_defaults() {
        let mut config = VTCodeConfig::default();
        apply_migration_defaults(&mut config);
        assert!(!config.tools.plugins.manifests.is_empty());
    }
}
