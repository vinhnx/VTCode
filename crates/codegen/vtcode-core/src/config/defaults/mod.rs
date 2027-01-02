pub use vtcode_config::defaults::{
    ConfigDefaultsProvider, SyntaxHighlightingDefaults, WorkspacePathsDefaults, current_config_defaults,
    get_config_dir, install_config_defaults_provider, with_config_defaults,
};

pub mod provider {
    pub use vtcode_config::defaults::provider::*;
}

pub mod syntax_highlighting {
    pub use vtcode_config::defaults::syntax_highlighting::*;
}
