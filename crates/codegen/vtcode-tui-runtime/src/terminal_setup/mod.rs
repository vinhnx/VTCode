//! Terminal setup wizard for configuring terminal emulators for optimal VT Code experience.
//!
//! The wizard writes the Alacritty config and prints instructions for every other terminal.

mod backup;
mod config_writer;
mod iterm2;
pub mod terminal_app;
mod wizard;

pub use iterm2::{
    TerminalIconCommand, ensure_profile_icon, parse_terminal_icon_command, run_profile_icon_install,
    run_profile_icon_reset, run_terminal_icon_show, run_terminal_icon_switch,
};
pub use wizard::run_terminal_setup_wizard;
