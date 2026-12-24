//! The reading of a command in which its unquoted expansions produce nothing.

/// `command` without the words that an unset variable would remove, or `None`
/// when it has no such word.
///
/// The shell drops an unquoted expansion that yields nothing, so
/// `git ${X} reset --hard` can run `git reset --hard`. A check that reads words
/// by position must hold for this reading as well as for the literal one.
pub fn without_vanishing_words(command: &[String]) -> Option<Vec<String>> {
    let kept: Vec<String> = command.iter().filter(|word| !may_vanish(word)).cloned().collect();
    (kept.len() < command.len()).then_some(kept)
}

/// Whether the word starts with an unquoted expansion. `$'...'` and `$"..."`
/// are quoted forms and always leave an argument.
fn may_vanish(word: &str) -> bool {
    match word.strip_prefix('$') {
        Some(rest) => !rest.is_empty() && !rest.starts_with(['\'', '"']),
        None => word.starts_with('`'),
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
            without_vanishing_words(&words(&["git", "$A", "${B}", "$(c)", "`d`", "push"])),
            Some(words(&["git", "push"]))
        );
        assert_eq!(without_vanishing_words(&words(&["git", "\"$A\"", "'$B'", "$'c'", "$\"d\"", "$", "x$E"])), None);
    }
}
