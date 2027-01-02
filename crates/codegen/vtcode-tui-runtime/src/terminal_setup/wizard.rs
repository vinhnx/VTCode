//! Interactive terminal setup wizard.
//!
//! Guides users through configuring their terminal emulator for VT Code.

use super::{backup, config_writer, iterm2};
use crate::utils::ansi::{AnsiRenderer, MessageStyle};
use anyhow::{Context, Result};
use std::path::PathBuf;
use vtcode_commons::fs::read_file_with_context_sync;
use vtcode_commons::terminal_detection::{TerminalFeature, TerminalType};

/// Settings written to the Alacritty config. The 256-color palette is interpolated in Lab space between the
/// background, the ANSI colors, and the foreground of the VT Code dark theme.
const ALACRITTY_CONFIG: &str = include_str!("templates/alacritty.toml");
const VSCODE_INSTRUCTIONS: &str = include_str!("templates/vscode.txt");
const ZED_INSTRUCTIONS: &str = include_str!("templates/zed.txt");

/// Run the interactive terminal setup wizard
pub async fn run_terminal_setup_wizard(renderer: &mut AnsiRenderer) -> Result<()> {
    // Step 1: Welcome and Detection
    display_welcome(renderer)?;

    let terminal_type = TerminalType::detect()?;
    run_setup_for_terminal(renderer, terminal_type, alacritty_config_path)
}

fn run_setup_for_terminal(
    renderer: &mut AnsiRenderer,
    terminal_type: TerminalType,
    resolve_config_path: impl FnOnce() -> Result<PathBuf>,
) -> Result<()> {
    renderer.line(MessageStyle::Status, &format!("Detected terminal: {}", terminal_type.name()))?;

    // Step 2: Feature Selection (for now, show what will be configured)
    renderer.line_if_not_empty(MessageStyle::Info)?;
    renderer.line(MessageStyle::Info, "Features to configure:")?;

    for feature in [
        TerminalFeature::Multiline,
        TerminalFeature::CopyPaste,
        TerminalFeature::ShellIntegration,
        TerminalFeature::ThemeSync,
        TerminalFeature::Notifications,
    ] {
        let supported = terminal_type.supports_feature(feature);
        let status = if supported { "✓" } else { "✗ (not supported)" };
        renderer.line(
            if supported {
                MessageStyle::Status
            } else {
                MessageStyle::Info
            },
            &format!("  {} {}", status, feature.name()),
        )?;
    }

    if let Some(text) = guidance(terminal_type) {
        renderer.line_if_not_empty(MessageStyle::Info)?;
        for line in text.lines() {
            renderer.line(MessageStyle::Info, line)?;
        }
        return Ok(());
    }

    // Get config path
    let config_path = match resolve_config_path() {
        Ok(path) => {
            renderer.line(MessageStyle::Info, &format!("Config file: {}", path.display()))?;
            path
        }
        Err(e) => {
            renderer.line(MessageStyle::Error, &format!("Failed to determine config path: {e}"))?;
            return Ok(());
        }
    };

    // Step 3: Backup existing config
    renderer.line_if_not_empty(MessageStyle::Info)?;

    let mut backup = None;
    if config_path.exists() {
        renderer.line(MessageStyle::Info, &format!("Creating backup of {}...", config_path.display()))?;

        match backup::backup_config(&config_path) {
            Ok(backup_path) => {
                renderer.line(MessageStyle::Status, &format!("  → Backup created: {}", backup_path.display()))?;
                backup = Some(backup_path);
            }
            Err(e) => {
                renderer.line(MessageStyle::Error, &format!("Failed to create backup: {e}"))?;
                return Ok(());
            }
        }
    } else {
        renderer.line(MessageStyle::Info, &format!("Config file does not exist yet: {}", config_path.display()))?;
        renderer.line(MessageStyle::Info, "A new config file will be created.")?;
    }

    // Step 4: Generate and apply configuration
    renderer.line_if_not_empty(MessageStyle::Info)?;
    renderer.line(MessageStyle::Info, "Generating configuration...")?;

    // Read existing config if it exists
    let existing_content = if config_path.exists() {
        read_file_with_context_sync(&config_path, "terminal config file")?
    } else {
        String::new()
    };

    let merged_config = config_writer::merge_with_markers(&existing_content, ALACRITTY_CONFIG)?;
    config_writer::write_atomic(&config_path, &merged_config)?;

    renderer.line(MessageStyle::Status, &format!("✓ Configuration written to {}", config_path.display()))?;

    // Step 5: Show completion message
    renderer.line_if_not_empty(MessageStyle::Info)?;
    renderer.line(MessageStyle::Status, "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━")?;
    renderer.line(MessageStyle::Status, "  Setup Complete!")?;
    renderer.line(MessageStyle::Status, "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━")?;
    renderer.line_if_not_empty(MessageStyle::Info)?;
    renderer.line(MessageStyle::Info, "Restart your terminal for changes to take effect.")?;

    if let Some(path) = backup {
        renderer.line_if_not_empty(MessageStyle::Info)?;
        renderer.line(MessageStyle::Info, &format!("Backup saved to: {}", path.display()))?;
    }

    Ok(())
}

fn alacritty_config_path() -> Result<PathBuf> {
    let config_dir = if cfg!(target_os = "windows") {
        PathBuf::from(std::env::var("APPDATA").context("APPDATA environment variable not set")?)
    } else {
        dirs::home_dir().context("Failed to determine home directory")?.join(".config")
    };
    Ok(config_dir.join("alacritty").join("alacritty.toml"))
}

/// What to tell the user for a terminal VT Code does not configure itself. `None` means its config is written.
fn guidance(terminal_type: TerminalType) -> Option<String> {
    let native = |rest: &str| {
        format!(
            "{} already supports multiline input without VT Code editing your terminal config.\n\
             Shift+Enter should work natively in this terminal.\n{rest}",
            terminal_type.name()
        )
    };
    let text = match terminal_type {
        TerminalType::Alacritty => return None,
        TerminalType::Zed => ZED_INSTRUCTIONS.to_string(),
        TerminalType::VSCode => VSCODE_INSTRUCTIONS.to_string(),
        TerminalType::ITerm2 => native(&format!(
            r#"Optional macOS shortcut: set Left/Right Option to "Esc+" in Profiles -> Keys.
1. OPEN: iTerm2 → Preferences → Profiles → Terminal
2. ENABLE: 'Silence bell' and 'Send escape sequence-generated alerts'
3. CONFIGURE: Set preferred notification delay
4. TEST: Run a long command followed by 'echo -e "\a"'

{}"#,
            iterm2::profile_icon_instructions().join("\n")
        )),
        TerminalType::Ghostty => native(
            "1. OPEN: Ghostty Settings
2. GO TO: Terminal → Bell section
3. ENABLE: 'Visual Bell' or 'Audible Bell' as preferred
4. CONFIGURE: Set 'Bell Duration' for visual notifications",
        ),
        TerminalType::WezTerm => native(
            r#"1. OPEN: WezTerm settings (~/.wezterm.lua)
2. ENABLE: Bell/alert behavior as preferred
3. TEST: Run 'echo -e "\a"'"#,
        ),
        TerminalType::Kitty => native(
            r#"1. CHECK: Documentation for Kitty
2. CONFIGURE: Terminal bell/notifications in preferences
3. TEST: Use 'echo -e "\a"' to test bell notification"#,
        ),
        TerminalType::Warp => native("Warp already provides multiline input and terminal notifications."),
        TerminalType::TerminalApp => r#"VT Code does not auto-configure Terminal.app.
Use Settings -> Profiles -> Keyboard and enable "Use Option as Meta Key" for Option+Enter workflows.
Configure notifications from Terminal -> Settings -> Profiles -> Advanced."#
            .to_string(),
        TerminalType::Xterm => "VT Code does not auto-configure xterm.
Configure Shift+Enter or newline shortcuts through X resources or your window manager.
Use your terminal bell settings if you want completion alerts."
            .to_string(),
        TerminalType::WindowsTerminal => r#"VT Code does not currently advertise guided setup for Windows Terminal.
Configure Shift+Enter or multiline bindings in Windows Terminal settings if you need them.
Use the terminal bell or profile alert settings for notifications.

TAB ICON (profile image):
1. Open Settings (Ctrl+,) → Open JSON file.
2. Add a profile entry (replace the icon path with your copy of resources/icons/vtcode-app-dynamic-128.png):
{
  "name": "VT Code",
  "commandline": "vtcode",
  "icon": "C:\\Tools\\vtcode-app-dynamic-128.png"
}"#
        .to_string(),
        TerminalType::Hyper => "VT Code does not currently advertise guided setup for Hyper.
Configure multiline bindings or plugins directly in `.hyper.js`.
Use Hyper plugins or bell settings if you want notifications."
            .to_string(),
        TerminalType::Tabby => "VT Code does not currently advertise guided setup for Tabby.
Configure multiline bindings in Tabby's terminal settings or config file.
Use Tabby's built-in notification or bell settings if needed."
            .to_string(),
        TerminalType::Unknown => r"Could not detect a supported terminal profile for automatic VT Code setup.
Use \ + Enter for multiline input, or configure your terminal to send a newline on Shift+Enter.
On macOS, Option+Enter is often the simplest fallback once Option is configured as Meta."
            .to_string(),
    };
    Some(text)
}

/// Display welcome message
fn display_welcome(renderer: &mut AnsiRenderer) -> Result<()> {
    renderer.line(MessageStyle::Info, "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━")?;
    renderer.line(MessageStyle::Info, "  VT Code Terminal Setup Wizard")?;
    renderer.line(MessageStyle::Info, "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━")?;
    renderer.line_if_not_empty(MessageStyle::Info)?;
    renderer.line(MessageStyle::Info, "This wizard helps you verify or configure your terminal for VT Code.")?;
    renderer.line_if_not_empty(MessageStyle::Info)?;
    renderer.line(MessageStyle::Info, "Features:")?;
    renderer.line(MessageStyle::Info, "  • Shift+Enter for multiline input")?;
    renderer.line(MessageStyle::Info, "  • Enhanced copy/paste integration")?;
    renderer.line(MessageStyle::Info, "  • Shell integration (working directory, command status)")?;
    renderer.line(MessageStyle::Info, "  • Theme synchronization")?;
    renderer.line_if_not_empty(MessageStyle::Info)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::guidance;
    use vtcode_commons::terminal_detection::TerminalType;

    #[test]
    fn only_alacritty_is_configured_by_vtcode() {
        assert_eq!(guidance(TerminalType::Alacritty), None);
        assert!(guidance(TerminalType::TerminalApp).unwrap().contains("Use Option as Meta Key"));
        assert!(
            guidance(TerminalType::WezTerm)
                .unwrap()
                .starts_with("WezTerm already supports multiline")
        );
        assert!(guidance(TerminalType::ITerm2).unwrap().contains("install-iterm2-icon"));
        assert!(!guidance(TerminalType::WezTerm).unwrap().contains("install-iterm2-icon"));
        assert!(
            guidance(TerminalType::WindowsTerminal)
                .unwrap()
                .contains(r#""C:\\Tools\\vtcode-app-dynamic-128.png""#)
        );
    }

    #[test]
    fn alacritty_settings_are_valid_toml_with_every_indexed_color() {
        let config: toml::Value = toml::from_str(super::ALACRITTY_CONFIG).unwrap();
        let indexes: Vec<_> = config["colors"]["indexed_colors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|color| color["index"].as_integer().unwrap())
            .collect();
        assert_eq!(indexes, (16..=255).collect::<Vec<_>>());
    }

    #[test]
    fn alacritty_setup_backs_up_and_keeps_user_settings() {
        let (sender, _receiver) = tokio::sync::mpsc::unbounded_channel();
        let handle = crate::ui::tui::InlineHandle::new_for_tests(sender);
        let mut renderer = crate::utils::ansi::AnsiRenderer::with_inline_ui(handle, Default::default());
        let sandbox = tempfile::tempdir().unwrap();
        let path = sandbox.path().join("alacritty.toml");
        std::fs::write(&path, "[window]\nopacity = 0.5\n").unwrap();
        super::run_setup_for_terminal(&mut renderer, TerminalType::Alacritty, || Ok(path.clone())).unwrap();
        let config: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(config["window"]["opacity"].as_float(), Some(0.5));
        assert_eq!(config["colors"]["primary"]["background"].as_str(), Some("#1e1e1e"));
        assert_eq!(std::fs::read_dir(sandbox.path()).unwrap().count(), 2);
    }

    #[test]
    fn zed_manual_setup_returns_before_path_resolution_or_file_operations() {
        use crate::ui::tui::InlineHandle;
        use crate::utils::ansi::AnsiRenderer;
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let mut renderer = AnsiRenderer::with_inline_ui(InlineHandle::new_for_tests(sender), Default::default());
        let sandbox = tempfile::tempdir().unwrap();
        let keymap = sandbox.path().join("keymap.json");
        std::fs::write(&keymap, "[{\"context\":\"Editor\",\"bindings\":{}}]").unwrap();
        super::run_setup_for_terminal(&mut renderer, TerminalType::Zed, || {
            panic!("manual setup must return before resolving any config path");
        })
        .unwrap();
        assert_eq!(std::fs::read_to_string(&keymap).unwrap(), "[{\"context\":\"Editor\",\"bindings\":{}}]");
        assert_eq!(std::fs::read_dir(sandbox.path()).unwrap().count(), 1);
        assert!(receiver.try_recv().is_ok(), "setup must emit instructions");
        let instructions = guidance(TerminalType::Zed).unwrap();
        assert!(instructions.contains("existing keymap array"));
        assert!(instructions.contains("terminal::SendText"));
    }
}
