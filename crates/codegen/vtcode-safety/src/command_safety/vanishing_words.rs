//! The reading of a command in which its unquoted expansions produce nothing.

use std::iter::Peekable;
use std::str::Chars;

/// `command` as it runs when every expansion yields nothing, or `None` when it
/// has no expansion that could change its words.
///
/// The shell drops an unquoted expansion that yields nothing, so
/// `git ${X} reset --hard` and `git ${X}reset --hard` can both run
/// `git reset --hard`. A check that reads words by position must hold for this
/// reading as well as for the literal one.
pub fn without_vanishing_words(command: &[String]) -> Option<Vec<String>> {
    let kept: Vec<String> = command
        .iter()
        .filter_map(|word| match without_expansions(word) {
            Reading::Same => Some(word.clone()),
            Reading::Literal(rest) => Some(rest),
            Reading::Gone => None,
        })
        .collect();
    (kept != command).then_some(kept)
}

/// A word whose expansions yield nothing.
enum Reading {
    /// It has none, or only quotes are left, which keep an empty argument.
    Same,
    /// The text around the expansions.
    Literal(String),
    Gone,
}

fn without_expansions(word: &str) -> Reading {
    let mut chars = word.chars().peekable();
    let mut rest = String::new();
    let (mut expands, mut quoted, mut in_double) = (false, false, false);
    while let Some(character) = chars.next() {
        match character {
            '\'' if !in_double => {
                quoted = true;
                rest.extend(chars.by_ref().take_while(|&inner| inner != '\''));
            }
            '"' => {
                quoted = true;
                in_double = !in_double;
            }
            '\\' => rest.extend(chars.next()),
            '`' => {
                expands = true;
                skip_backticks(&mut chars);
            }
            // `$'...'` and `$"..."` are quoted text.
            '$' if !in_double && matches!(chars.peek(), Some('\'' | '"')) => {}
            '$' if skip_expansion(&mut chars) => expands = true,
            other => rest.push(other),
        }
    }
    match (expands, rest.is_empty()) {
        (false, _) => Reading::Same,
        (true, true) if quoted => Reading::Same,
        (true, true) => Reading::Gone,
        (true, false) => Reading::Literal(rest),
    }
}

/// Skip what follows a `$`. Returns whether it was an expansion.
fn skip_expansion(chars: &mut Peekable<Chars<'_>>) -> bool {
    match chars.peek().copied() {
        Some('{') => skip_group(chars, '{', '}'),
        Some('(') => skip_group(chars, '(', ')'),
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {
            while chars.next_if(|next| next.is_ascii_alphanumeric() || *next == '_').is_some() {}
        }
        Some(first) if first.is_ascii_digit() || "@*#?-$!".contains(first) => {
            let _parameter = chars.next();
        }
        _ => return false,
    }
    true
}

/// Skip up to the bracket that closes the one coming next.
fn skip_group(chars: &mut Peekable<Chars<'_>>, open: char, close: char) {
    let mut depth = 0_usize;
    while let Some(character) = chars.next() {
        match character {
            '\\' => {
                let _escaped = chars.next();
            }
            '\'' => while chars.next().is_some_and(|inner| inner != '\'') {},
            _ if character == open => depth += 1,
            _ if character == close => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return;
                }
            }
            _ => {}
        }
    }
}

fn skip_backticks(chars: &mut Peekable<Chars<'_>>) {
    while let Some(character) = chars.next() {
        match character {
            '\\' => {
                let _escaped = chars.next();
            }
            '`' => return,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::without_vanishing_words;

    fn words(command: &[&str]) -> Vec<String> {
        command.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn only_unquoted_expansions_are_removed() {
        assert_eq!(
            without_vanishing_words(&words(&["git", "$A", "${B}", "$(c)", "`d`", "$1", "push"])),
            Some(words(&["git", "push"]))
        );
        assert_eq!(without_vanishing_words(&words(&["git", "\"$A\"", "'$B'", "$'c'", "$\"d\"", "$", "5$"])), None);
    }

    #[test]
    fn text_around_an_expansion_stays() {
        for word in [
            "${X}reset",
            "$X\"reset\"",
            "re${X}set",
            "reset$X",
            "\"${X}reset\"",
            "$(echo \"${a}\")reset",
            "`true`reset",
            "${X:-${Y}}reset",
            "$1reset",
            "re$@set",
        ] {
            assert_eq!(
                without_vanishing_words(&words(&["git", word, "--hard"])),
                Some(words(&["git", "reset", "--hard"])),
                "{word}"
            );
        }
        // An expansion that never closes leaves nothing to read.
        assert_eq!(without_vanishing_words(&words(&["git", "${X"])), Some(words(&["git"])));
    }
}
