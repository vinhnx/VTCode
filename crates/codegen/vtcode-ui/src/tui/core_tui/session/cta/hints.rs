//! Reads the keys out of a hint line such as `Enter run · Esc close`.
//!
//! Hint lines come from this crate and from the host. A segment becomes
//! clickable only when it names exactly one key followed by a label; anything
//! unclear (`↑↓ select`, `type to filter`, prose) stays plain text.

use ratatui::crossterm::event::{KeyCode, KeyModifiers};

use crate::tui::core_tui::session::action::parse_key_binding;
use crate::tui::core_tui::session::text_utils::display_width;

const SEPARATORS: [&str; 5] = [" · ", " • ", " | ", ", ", "  "];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct KeyHint {
    /// Display columns of the whole segment, end exclusive.
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) code: KeyCode,
    pub(super) modifiers: KeyModifiers,
}

pub(super) fn parse_key_hints(text: &str) -> Vec<KeyHint> {
    let mut hints = Vec::new();
    let mut offset = 0;
    while offset < text.len() {
        let rest = &text[offset..];
        let (length, separator) = SEPARATORS
            .iter()
            .filter_map(|separator| rest.find(separator).map(|at| (at, separator.len())))
            .min()
            .unwrap_or((rest.len(), 0));
        let segment = &rest[..length];
        if let Some((code, modifiers)) = segment_key(segment) {
            let leading = segment.len() - segment.trim_start().len();
            let start = display_width(&text[..offset + leading]);
            hints.push(KeyHint {
                start,
                end: start + display_width(segment.trim()),
                code,
                modifiers,
            });
        }
        offset += length + separator;
    }
    hints
}

/// The one key that `segment` names, if it reads `[Press] <key> <label>`.
fn segment_key(segment: &str) -> Option<(KeyCode, KeyModifiers)> {
    let mut words = segment.split_whitespace().peekable();
    words.next_if(|word| word.eq_ignore_ascii_case("press"));
    let mut token = words.next()?.to_owned();
    // `ctrl + n` spells one chord in three words.
    while words.next_if_eq(&"+").is_some() {
        token.push('+');
        token.push_str(words.next()?);
    }
    let key = parse_key_token(&token)?;
    // `tab or esc to clear`: both keys do the same thing.
    if words.next_if_eq(&"or").is_some() {
        parse_key_token(words.next()?)?;
    }
    let labelled = words
        .peek()
        .is_some_and(|word| word.starts_with(|first: char| first.is_alphabetic()));
    // A second key in the label means that the segment covers two commands.
    (labelled && !words.any(names_special_key)).then_some(key)
}

fn names_special_key(word: &str) -> bool {
    word.chars().count() > 1 && parse_key_token(word).is_some_and(|(code, _)| code != KeyCode::Char(' '))
}

fn parse_key_token(token: &str) -> Option<(KeyCode, KeyModifiers)> {
    // `q/Esc close` lists alternatives; Esc works wherever a letter would.
    if token.chars().count() > 1 && token.contains('/') {
        let has_escape = token.split('/').any(|part| part.eq_ignore_ascii_case("esc"));
        return has_escape.then_some((KeyCode::Esc, KeyModifiers::NONE));
    }
    let spelled = token
        .replace('⌥', "alt")
        .replace('⇧', "shift")
        .replace('⌘', "cmd")
        .replace('↑', "up")
        .replace('↓', "down")
        .replace('←', "left")
        .replace('→', "right");
    let lower = spelled.to_ascii_lowercase();
    let spelled = ["ctrl-", "alt-", "shift-"]
        .iter()
        .find_map(|prefix| {
            lower
                .strip_prefix(prefix)
                .map(|key| format!("{}+{key}", prefix.trim_end_matches('-')))
        })
        .unwrap_or(lower);
    let (code, modifiers) = parse_key_binding(&spelled)?;
    if code == KeyCode::Tab && modifiers == KeyModifiers::SHIFT {
        // Terminals report Shift+Tab as its own key.
        return Some((KeyCode::BackTab, modifiers));
    }
    let bare = modifiers.is_empty();
    let is_key = match code {
        KeyCode::Enter | KeyCode::Tab | KeyCode::Esc | KeyCode::Backspace | KeyCode::F(_) => true,
        // `up` and `left` are also words, so bare arrows must be drawn as arrows.
        KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right => {
            !bare || !token.chars().any(char::is_alphabetic)
        }
        KeyCode::Char(' ') => true,
        // `a` and `i` are also words, and digits also count things.
        KeyCode::Char(character) => !bare || !(matches!(character, 'a' | 'i') || character.is_ascii_digit()),
        _ => !bare,
    };
    let is_punctuation = matches!(code, KeyCode::Char(character) if !character.is_ascii_graphic() && character != ' ');
    (is_key && !is_punctuation).then_some((code, modifiers))
}
