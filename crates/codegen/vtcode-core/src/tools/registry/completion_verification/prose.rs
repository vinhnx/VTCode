//! Separates tracker `verify` commands from sentences about past checks.

use crate::config::constants::tools;
use crate::tools::tool_intent;

/// Whether tracker `verify` text is a sentence rather than a shell command.
///
/// The harness runs required commands itself, so prose must never reach a
/// shell: fragments after a `;` would execute. Dropping it verifies nothing;
/// changed code still needs a passing check. Anything ambiguous, including a
/// tool that is not installed, stays required.
pub(super) fn is_prose_verifier(command: &str) -> bool {
    const SENTENCE_WORDS: [&str; 8] = ["the", "that", "is", "are", "was", "were", "and", "confirmed"];
    const CAPITALIZED_COMMANDS: [&str; 2] = ["R", "Rscript"];

    let words = shell_words::split(command).unwrap_or_else(|_| command.split_whitespace().map(str::to_owned).collect());
    let Some((head, rest)) = words.split_first() else {
        return false;
    };
    // Paths, assignments, flags, and shell syntax are never a sentence opener.
    if rest.is_empty() || !head.chars().all(|character| character.is_ascii_alphabetic()) {
        return false;
    }
    let mut letters = head.chars();
    let capitalized = letters.next().is_some_and(|first| first.is_ascii_uppercase())
        && letters.all(|letter| letter.is_ascii_lowercase())
        && !CAPITALIZED_COMMANDS.contains(&head.as_str());
    if capitalized {
        return true;
    }
    let args = serde_json::json!({"action":"run", "command":command});
    // Anything the classifier cannot name is a mutation; a check or a read-only
    // inspection it does name is a command, whatever words it searches for.
    let known_command =
        tool_intent::classify_shell_activity(tools::UNIFIED_EXEC, &args) != tool_intent::ShellActivity::Mutation;
    !known_command
        && !rest.iter().any(|word| word.starts_with('-'))
        && rest.iter().any(|word| SENTENCE_WORDS.contains(&word.as_str()))
}
