pub mod provider;
pub mod syntax_highlighting;

pub use provider::{
    ConfigDefaultsProvider, WorkspacePathsDefaults, current_config_defaults, get_config_dir,
    install_config_defaults_provider, with_config_defaults,
};
pub use syntax_highlighting::SyntaxHighlightingDefaults;
