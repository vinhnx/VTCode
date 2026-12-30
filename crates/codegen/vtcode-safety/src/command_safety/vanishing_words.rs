//! The readings of a command in which its unquoted expansions produce nothing.

use std::str::Chars;

/// `command` as it runs when every expansion yields nothing. Empty when it has
/// no expansion that could change its words, and two readings when Bash and Zsh
/// end one of them at different places.
///
/// The shell drops an unquoted expansion that yields nothing, so
/// `git ${X} reset --hard` and `git ${X}reset --hard` can both run
/// `git reset --hard`. A check that reads words by position must hold for these
/// readings as well as for the literal one.
pub fn without_vanishing_words(command: &[String]) -> Vec<Vec<String>> {
    let mut readings = Vec::new();
    for shell in [Shell::Bash, Shell::Zsh] {
        let kept: Vec<String> = command
            .iter()
            .filter_map(|word| match without_expansions(word, shell) {
                Reading::Same => Some(word.clone()),
                Reading::Literal(rest) => Some(rest),
                Reading::Gone => None,
            })
            .collect();
        if kept != command && !readings.contains(&kept) {
            readings.push(kept);
        }
    }
    readings
}

/// `command` as the shell looks it up, with the quotes gone from every word.
/// `None` when that changes nothing.
///
/// A word that holds blanks once unquoted stays as it is: it is data or a
/// nested script, whose own quotes still count.
pub(super) fn without_quotes(command: &[String]) -> Option<Vec<String>> {
    let unquoted: Vec<String> = command
        .iter()
        .map(|word| {
            let text = unquote(word);
            if text.contains(char::is_whitespace) {
                word.clone()
            } else {
                text
            }
        })
        .collect();
    (unquoted != command).then_some(unquoted)
}

/// `word` without its quotes and escapes.
pub(super) fn unquote(word: &str) -> String {
    let mut text = Scanner { chars: word.chars(), shell: Shell::Bash, nested: 0 };
    let mut rest = String::new();
    let mut in_double = false;
    while let Some(character) = text.chars.next() {
        match character {
            '\'' if !in_double => rest.extend(text.chars.by_ref().take_while(|&inner| inner != '\'')),
            '"' => in_double = !in_double,
            '\\' => match text.chars.next() {
                Some('\n') | None => {}
                Some(escaped) => {
                    if in_double && !"$`\"\\".contains(escaped) {
                        rest.push('\\');
                    }
                    rest.push(escaped);
                }
            },
            '$' if !in_double && text.peek() == Some('\'') => {
                let _quote = text.chars.next();
                push_ansi_c(&mut text.chars, &mut rest);
            }
            other => rest.push(other),
        }
    }
    rest
}

/// Decode the rest of a `$'...'` onto `rest`, whose escapes can spell any text.
fn push_ansi_c(chars: &mut Chars<'_>, rest: &mut String) {
    // A program sees nothing after a NUL.
    let mut ended = false;
    while let Some(character) = chars.next() {
        let decoded = match character {
            '\'' => return,
            '\\' => match chars.next() {
                Some('x') => coded_character(chars, 16, 2, 0),
                Some('u') => coded_character(chars, 16, 4, 0),
                Some('U') => coded_character(chars, 16, 8, 0),
                Some(digit @ '0'..='7') => coded_character(chars, 8, 2, digit.to_digit(8).unwrap_or(0)),
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                Some(other) => other,
                None => return,
            },
            other => other,
        };
        ended |= decoded == '\0';
        if !ended {
            rest.push(decoded);
        }
    }
}

/// The character that up to `most` digits after `first` stand for.
fn coded_character(chars: &mut Chars<'_>, radix: u32, most: usize, first: u32) -> char {
    let mut code = first;
    for _ in 0..most {
        let Some(digit) = chars.clone().next().and_then(|next| next.to_digit(radix)) else {
            break;
        };
        let _digit = chars.next();
        code = code.wrapping_mul(radix).wrapping_add(digit);
    }
    char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER)
}

/// A word whose expansions yield nothing.
enum Reading {
    /// It has none, or only quotes are left, which keep an empty argument.
    Same,
    /// The text around the expansions.
    Literal(String),
    Gone,
}

fn without_expansions(word: &str, shell: Shell) -> Reading {
    let mut text = Scanner { chars: word.chars(), shell, nested: 0 };
    let mut rest = String::new();
    let (mut expands, mut quoted, mut in_double) = (false, false, false);
    while let Some(character) = text.chars.next() {
        match character {
            '\'' if !in_double => {
                quoted = true;
                rest.extend(text.chars.by_ref().take_while(|&inner| inner != '\''));
            }
            '"' => {
                quoted = true;
                in_double = !in_double;
            }
            '\\' => rest.extend(text.chars.next()),
            '`' => {
                expands = true;
                text.skip_until('`');
            }
            // `$'...'` and `$"..."` are quoted text.
            '$' if !in_double && matches!(text.peek(), Some('\'' | '"')) => {}
            '$' if text.skip_expansion(in_double) => expands = true,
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

/// The shells that end `${...}` at different places.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shell {
    /// Ends it at the first `}`, and pairs single quotes inside double ones.
    Bash,
    /// Pairs bare braces, and reads a single quote inside double ones as text.
    Zsh,
}

/// Deepest nesting that is followed. Beyond it the rest of the word is dropped,
/// so a hostile word cannot exhaust the stack.
const MAX_NESTING: usize = 64;

/// Words after which a command, and so a `case`, can start.
const COMMAND_FOLLOWS: &[&str] = &[
    "{", "!", "if", "then", "elif", "else", "while", "until", "do", "in", "time",
];

/// Finds where an expansion ends. Quotes, comments, `case` patterns and other
/// expansions in it can hold its closing bracket. One that never closes takes
/// the rest of the word.
///
/// The Bash grammar cannot do this: it misreads forms that shells accept, such
/// as `${X+ \}}`.
struct Scanner<'a> {
    chars: Chars<'a>,
    shell: Shell,
    nested: usize,
}

impl Scanner<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.clone().next()
    }

    /// Skip what follows a `$`. Returns whether it was an expansion.
    fn skip_expansion(&mut self, in_double: bool) -> bool {
        let Some(first) = self.peek() else { return false };
        match first {
            '{' | '(' => {
                let _open = self.chars.next();
                self.nested += 1;
                if self.nested > MAX_NESTING {
                    self.chars = "".chars();
                } else if first == '{' {
                    self.skip_parameter(in_double);
                } else {
                    self.skip_command();
                }
                self.nested -= 1;
            }
            _ if first.is_ascii_alphabetic() || first == '_' => {
                while self.peek().is_some_and(|next| next.is_ascii_alphanumeric() || next == '_') {
                    let _name = self.chars.next();
                }
            }
            _ if first.is_ascii_digit() || "@*#?-$!".contains(first) => {
                let _parameter = self.chars.next();
            }
            _ => return false,
        }
        true
    }

    /// Skip the rest of `${...}`.
    fn skip_parameter(&mut self, in_double: bool) {
        let single_quotes = !in_double || self.shell == Shell::Bash;
        let pairs_braces = !in_double && self.shell == Shell::Zsh;
        let mut depth = 1_usize;
        while let Some(character) = self.chars.next() {
            match character {
                '{' if pairs_braces => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return;
                    }
                }
                '\'' if !single_quotes => {}
                other => self.skip_quoted(other, in_double),
            }
        }
    }

    /// Skip the rest of `$(...)`.
    fn skip_command(&mut self) {
        let mut depth = 1_usize;
        // The depth of each open `case`, whose patterns end with a lone `)`.
        let mut cases = Vec::new();
        let mut word = String::new();
        let mut at_command = true;
        while let Some(character) = self.chars.next() {
            let ends_word = character.is_whitespace() || ";|&()<>".contains(character);
            if ends_word && !word.is_empty() {
                if at_command && word == "case" {
                    cases.push(depth);
                } else if at_command && word == "esac" && cases.last() == Some(&depth) {
                    let _closed = cases.pop();
                }
                at_command = COMMAND_FOLLOWS.contains(&word.as_str());
                word.clear();
            }
            at_command |= "\n;|&()".contains(character);
            match character {
                '#' if word.is_empty() => {
                    let _comment = self.chars.by_ref().find(|&next| next == '\n');
                    at_command = true;
                }
                '(' => depth += 1,
                ')' if cases.last() == Some(&depth) => {}
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return;
                    }
                }
                _ if ends_word => {}
                other => {
                    word.push(other);
                    self.skip_quoted(other, false);
                }
            }
        }
    }

    /// Skip what `character` escapes, quotes or expands, if it does.
    fn skip_quoted(&mut self, character: char, in_double: bool) {
        match character {
            '\\' => {
                let _escaped = self.chars.next();
            }
            '\'' => {
                let _text = self.chars.by_ref().find(|&next| next == '\'');
            }
            '"' => {
                while let Some(inner) = self.chars.next() {
                    match inner {
                        '"' => return,
                        '\'' => {}
                        other => self.skip_quoted(other, true),
                    }
                }
            }
            '`' => self.skip_until('`'),
            // `$'...'` knows escapes, unlike other single quotes.
            '$' if !in_double && self.peek() == Some('\'') => {
                let _quote = self.chars.next();
                self.skip_until('\'');
            }
            '$' => {
                let _expands = self.skip_expansion(in_double);
            }
            _ => {}
        }
    }

    /// Skip up to the next `end` that has no backslash before it.
    fn skip_until(&mut self, end: char) {
        while let Some(character) = self.chars.next() {
            if character == '\\' {
                let _escaped = self.chars.next();
            } else if character == end {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::without_vanishing_words;

    fn words(command: &[&str]) -> Vec<String> {
        command.iter().map(ToString::to_string).collect()
    }

    const NONE: [Vec<String>; 0] = [];

    #[test]
    fn only_unquoted_expansions_are_removed() {
        assert_eq!(
            without_vanishing_words(&words(&["git", "$A", "${B}", "$(c)", "`d`", "$1", "push"])),
            [words(&["git", "push"])]
        );
        assert_eq!(without_vanishing_words(&words(&["git", "\"$A\"", "'$B'", "$'c'", "$\"d\"", "$", "5$"])), NONE);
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
            // A bracket or quote inside quotes, a comment, or a `case` pattern
            // does not close or open anything.
            "${X+\"}\"}reset",
            "${X+\"'\"}reset",
            "${X+'}'}reset",
            "\"${X+\"}\"}reset\"",
            "$(echo \")\")reset",
            "$(: \"'\")reset",
            "\"$(: \")\")reset\"",
            "$(: # )\n)reset",
            "$(case x in x) ;; esac)reset",
            // Bash ends this at the first brace, Zsh at the matching one.
            "${X+a{b}reset",
            "${X+a{b}c}reset",
            "${X+{{}}}reset",
            "\"${X+'}reset\"",
            "\"${X+'}'}reset\"",
            "${X+$'\\'}'}reset",
            "$(if :; then case x in (x) ;; y) ;; esac; fi)reset",
            "$(echo case)reset",
            "$(echo a#b)reset",
            "`echo \\`:\\``reset",
            // Forms that the Bash grammar misreads.
            "${X+ \\}}reset",
            "\"${X+{\\}}\"reset",
            "${X^^}reset",
            "${X@Q}reset",
            "${!X}reset",
            "${=X}reset",
            "${(j:,:)X}reset",
        ] {
            let readings = without_vanishing_words(&words(&["git", word, "--hard"]));
            assert!(readings.contains(&words(&["git", "reset", "--hard"])), "{word}: {readings:?}");
        }
        // An expansion that never closes leaves nothing to read.
        assert_eq!(without_vanishing_words(&words(&["git", "${X"])), [words(&["git"])]);
        // Nor does one that nests too deep to follow.
        let deep = "$(".repeat(100_000);
        assert_eq!(without_vanishing_words(&words(&["git", &deep])), [words(&["git"])]);
    }
}
