//! Which keys the agent may press, and what macOS calls them. No WebKit here,
//! so every rule is testable without a window.

/// A key press the page may receive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum PageKey {
    /// Pages get this as an editing command, not as a key.
    SelectAll,
    Stroke(Stroke),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct Stroke {
    pub(super) characters: String,
    pub(super) code: u16,
    pub(super) held: Held,
}

/// Modifier keys held down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) struct Held {
    pub(super) shift: bool,
    pub(super) option: bool,
    pub(super) command: bool,
}

const TAB: u16 = 48;
pub(super) const ESCAPE: u16 = 53;

impl PageKey {
    /// Whether the key can only leave a field, so it is safe in one that holds
    /// a secret.
    pub(in crate::desktop) fn leaves_field(&self) -> bool {
        matches!(self, Self::Stroke(Stroke { code: TAB | ESCAPE, .. }))
    }

    pub(in crate::desktop) fn enter() -> Self {
        Self::plain("\r", 36)
    }

    pub(in crate::desktop) fn tab() -> Self {
        Self::plain("\t", TAB)
    }

    /// One character, as typed without modifiers.
    pub(in crate::desktop) fn character(character: char) -> Self {
        let code = letter_code(character.to_ascii_lowercase());
        let held = Held {
            shift: character.is_ascii_uppercase(),
            ..Held::default()
        };
        Self::Stroke(Stroke { characters: character.to_string(), code, held })
    }

    fn plain(characters: &str, code: u16) -> Self {
        Self::Stroke(Stroke {
            characters: characters.to_owned(),
            code,
            held: Held::default(),
        })
    }

    /// Read a chord such as `["ctrl", "a"]`. Both providers name keys their own
    /// way. `None` for anything a page must not receive: shortcuts reach the
    /// clipboard, the app, and the browser.
    pub(in crate::desktop) fn parse(keys: &[String]) -> Option<Self> {
        let (last, modifiers) = keys.split_last()?;
        let mut held = Held::default();
        let mut shortcut = false;
        for modifier in modifiers {
            match normal(modifier).as_str() {
                "shift" => held.shift = true,
                "alt" | "option" => held.option = true,
                "ctrl" | "control" | "cmd" | "command" | "super" | "meta" | "win" => shortcut = true,
                _ => return None,
            }
        }
        let name = normal(last);
        if let Some((characters, code)) = named(&name) {
            let arrow = matches!(code, 123..=126);
            if shortcut && !arrow {
                return None;
            }
            held.command = shortcut;
            return Some(Self::Stroke(Stroke { characters: characters.into(), code, held }));
        }
        if shortcut {
            return (name == "a" && !held.shift && !held.option).then_some(Self::SelectAll);
        }
        let character = match name.as_str() {
            "plus" => '+',
            "minus" => '-',
            "slash" => '/',
            "comma" => ',',
            "period" => '.',
            _ => {
                let mut characters = last.chars();
                let character = characters.next()?;
                if characters.next().is_some() || character.is_control() {
                    return None;
                }
                if held.shift {
                    character.to_ascii_uppercase()
                } else {
                    character
                }
            }
        };
        let Self::Stroke(mut stroke) = Self::character(character) else {
            return None;
        };
        stroke.held.shift |= held.shift;
        stroke.held.option = held.option;
        Some(Self::Stroke(stroke))
    }
}

/// Read the modifiers of a click. Command and Control change what a click
/// does, so they are not allowed.
pub(in crate::desktop) fn click_modifiers(names: &[String]) -> Option<Held> {
    let mut held = Held::default();
    for name in names {
        match normal(name).as_str() {
            "shift" => held.shift = true,
            "alt" | "option" => held.option = true,
            _ => return None,
        }
    }
    Some(held)
}

fn normal(name: &str) -> String {
    if name.chars().count() == 1 {
        return name.to_lowercase();
    }
    let name: String = name.chars().filter(|c| !matches!(c, '_' | '-' | ' ')).collect();
    let name = name.to_lowercase();
    name.strip_prefix("arrow").map(str::to_owned).unwrap_or(name)
}

/// Characters and key code of a key with a name.
fn named(name: &str) -> Option<(&'static str, u16)> {
    Some(match name {
        "enter" | "return" | "kpenter" => ("\r", 36),
        "tab" => ("\t", TAB),
        "space" => (" ", 49),
        "backspace" => ("\u{7f}", 51),
        "escape" | "esc" => ("\u{1b}", ESCAPE),
        "delete" | "del" => ("\u{f728}", 117),
        "home" => ("\u{f729}", 115),
        "end" => ("\u{f72b}", 119),
        "pageup" | "prior" => ("\u{f72c}", 116),
        "pagedown" | "next" => ("\u{f72d}", 121),
        "left" => ("\u{f702}", 123),
        "right" => ("\u{f703}", 124),
        "down" => ("\u{f701}", 125),
        "up" => ("\u{f700}", 126),
        _ => return None,
    })
}

/// Position on a US keyboard, which pages see as `code`. Zero is also `a`; the
/// character itself never depends on it.
fn letter_code(character: char) -> u16 {
    const CODES: [(char, u16); 47] = [
        ('a', 0),
        ('s', 1),
        ('d', 2),
        ('f', 3),
        ('h', 4),
        ('g', 5),
        ('z', 6),
        ('x', 7),
        ('c', 8),
        ('v', 9),
        ('b', 11),
        ('q', 12),
        ('w', 13),
        ('e', 14),
        ('r', 15),
        ('y', 16),
        ('t', 17),
        ('1', 18),
        ('2', 19),
        ('3', 20),
        ('4', 21),
        ('6', 22),
        ('5', 23),
        ('=', 24),
        ('9', 25),
        ('7', 26),
        ('-', 27),
        ('8', 28),
        ('0', 29),
        (']', 30),
        ('o', 31),
        ('u', 32),
        ('[', 33),
        ('i', 34),
        ('p', 35),
        ('l', 37),
        ('j', 38),
        ('\'', 39),
        ('k', 40),
        (';', 41),
        ('\\', 42),
        (',', 43),
        ('/', 44),
        ('n', 45),
        ('m', 46),
        ('.', 47),
        (' ', 49),
    ];
    CODES.iter().find(|(known, _)| *known == character).map_or(0, |(_, code)| *code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(chord: &str) -> Option<PageKey> {
        PageKey::parse(&chord.split('+').map(str::to_owned).collect::<Vec<_>>())
    }

    fn stroke(chord: &str) -> Stroke {
        match parse(chord) {
            Some(PageKey::Stroke(stroke)) => stroke,
            other => panic!("{chord}: {other:?}"),
        }
    }

    #[test]
    fn both_providers_names_find_the_same_key() {
        for (one, other) in [
            ("Return", "ENTER"),
            ("Page_Down", "PAGEDOWN"),
            ("Left", "ArrowLeft"),
            ("Escape", "ESC"),
            ("BackSpace", "backspace"),
            ("shift+Tab", "SHIFT+TAB"),
        ] {
            assert!(parse(one).is_some(), "{one}");
            assert_eq!(parse(one), parse(other), "{one}");
        }
    }

    #[test]
    fn shortcuts_are_refused_except_select_all_and_arrows() {
        for modifier in ["ctrl", "cmd", "super", "META"] {
            assert_eq!(parse(&format!("{modifier}+a")), Some(PageKey::SelectAll));
            assert!(stroke(&format!("{modifier}+Right")).held.command);
            for key in [
                "c",
                "v",
                "x",
                "q",
                "w",
                "l",
                "z",
                "Return",
                "Tab",
                "shift",
                "shift+a",
                "BackSpace",
            ] {
                assert_eq!(parse(&format!("{modifier}+{key}")), None, "{modifier}+{key}");
            }
            // A second modifier must not hide the first.
            assert_eq!(parse(&format!("{modifier}+shift+v")), None);
            assert_eq!(parse(&format!("shift+{modifier}+v")), None);
        }
    }

    #[test]
    fn unknown_names_are_refused() {
        for chord in ["F5", "fn+a", "XF86Back", "shift", "ctrl", "ab", "\u{3}"] {
            assert_eq!(parse(chord), None, "{chord:?}");
        }
        assert_eq!(PageKey::parse(&[]), None);
    }

    #[test]
    fn characters_keep_their_case_and_place() {
        assert_eq!(stroke("shift+k").characters, "K");
        assert_eq!((stroke("k").characters.as_str(), stroke("k").code), ("k", 40));
        assert!(stroke("K").held.shift);
        assert_eq!(stroke("é").characters, "é");
        assert_eq!(stroke("plus").characters, "+");
    }

    #[test]
    fn only_tab_and_escape_leave_a_field() {
        for chord in ["Tab", "shift+Tab", "Escape"] {
            assert!(parse(chord).unwrap().leaves_field(), "{chord}");
        }
        for chord in ["Return", "a", "ctrl+a", "Delete", "space"] {
            assert!(!parse(chord).unwrap().leaves_field(), "{chord}");
        }
    }

    #[test]
    fn a_click_takes_only_shift_and_option() {
        let names = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect::<Vec<_>>();
        assert_eq!(click_modifiers(&[]), Some(Held::default()));
        let both = click_modifiers(&names(&["SHIFT", "alt"])).unwrap();
        assert!(both.shift && both.option && !both.command);
        for refused in ["ctrl", "cmd", "super", "a"] {
            assert_eq!(click_modifiers(&names(&["shift", refused])), None, "{refused}");
        }
    }
}
