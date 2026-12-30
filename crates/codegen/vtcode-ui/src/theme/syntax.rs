use super::code_themes::code_theme;
use super::scheme::is_light_theme;

/// Get the recommended syntax highlighting theme for a given UI theme.
///
/// A UI theme without a code theme of its own gets the neutral Base16 Ocean
/// theme of its lightness.
///
/// ```rust
/// use vtcode_ui::theme::{active_theme_id, get_syntax_theme_for_ui_theme};
///
/// let ui_theme = active_theme_id();
/// let syntax_theme = get_syntax_theme_for_ui_theme(&ui_theme);
/// assert!(!syntax_theme.is_empty());
/// ```
pub fn get_syntax_theme_for_ui_theme(ui_theme: &str) -> &'static str {
    let ui_theme = ui_theme.to_lowercase();
    match ui_theme.as_str() {
        "solarized-dark-hc" => "solarized-dark",
        "gruvbox-dark-hard" | "gruvbox-material" | "gruvbox-material-dark" => "gruvbox-dark",
        "gruvbox-light-hard" | "gruvbox-material-light" => "gruvbox-light",
        "github" => "github-light",
        "atom-one-dark" => "one-dark-pro",
        "atom-one-light" => "one-light",
        "monokai-classic" | "molokai-dark" => "monokai",
        "tokyo-storm" | "tokyo-moon" => "tokyo-night",
        "ciapre" => "ciapre-dark",
        "vitesse-light-soft" => "vitesse-light",
        "vitesse-dark-soft" | "vitesse-black" => "vitesse-dark",
        id => match code_theme(id) {
            Some(theme) => theme.id,
            None if is_light_theme(id) => "base16-ocean.light",
            None => "base16-ocean.dark",
        },
    }
}
