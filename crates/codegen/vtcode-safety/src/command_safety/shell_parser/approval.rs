//! Splits a script into the commands a saved approval can cover.

use super::{BashNode, BashTree, scanner_crash_shape};

/// The exact source text of every command `script` runs, or `None` when the
/// commands alone do not describe it.
///
/// Saved approvals are matched per command, so anything this walk cannot
/// attribute to one must force a new review: a file redirection, a standalone
/// assignment (`PATH=./bin; git status`), a function definition, or malformed
/// input. Accepting known node kinds, rather than rejecting bad ones, keeps
/// grammar additions closed by default. Text is never unquoted, so a quoted
/// operator (`'&&'`) stays an argument and `'$(x)'` never matches `$(x)`.
pub fn approvable_commands(script: &str) -> Option<Vec<String>> {
    if scanner_crash_shape(script) {
        return None;
    }
    let tree = BashTree::parse(script).ok()?;
    if tree.has_error() {
        return None;
    }
    let mut commands = Vec::new();
    (collect(tree.root(), &mut commands) && !commands.is_empty()).then_some(commands)
}

fn collect<'a>(node: BashNode<'a>, commands: &mut Vec<String>) -> bool {
    match node.kind() {
        "command" => {
            commands.push(node.text().trim().to_owned());
            !has_file_redirection(node)
        }
        "file_redirect" => is_harmless_redirection(node.text()),
        "program"
        | "list"
        | "pipeline"
        | "negated_command"
        | "redirected_statement"
        | "subshell"
        | "compound_statement"
        | "do_group"
        | "for_statement"
        | "while_statement"
        | "if_statement"
        | "elif_clause"
        | "else_clause"
        | "test_command"
        | "command_substitution" => node.named_children().into_iter().all(|child| collect(child, commands)),
        "comment" | "variable_name" | "word" | "number" | "raw_string" | "simple_expansion" | "unary_expression"
        | "binary_expression" | "test_operator" => !contains_command(node),
        "string" | "concatenation" => !contains_command(node),
        _ => false,
    }
}

/// Redirections attached to the command itself, not ones inside a
/// substitution: those stay part of the matched text.
fn has_file_redirection(command: BashNode<'_>) -> bool {
    command.named_children().into_iter().any(|child| {
        child.kind().ends_with("_redirect")
            && !(child.kind() == "file_redirect" && is_harmless_redirection(child.text()))
    })
}

fn contains_command(node: BashNode<'_>) -> bool {
    matches!(node.kind(), "command" | "command_substitution" | "process_substitution")
        || node.named_children().into_iter().any(contains_command)
}

/// Descriptor routing and the null sink touch no file.
fn is_harmless_redirection(text: &str) -> bool {
    let redirect: String = text.chars().filter(|character| !character.is_whitespace()).collect();
    matches!(
        redirect.trim_start_matches(|character: char| character.is_ascii_digit()),
        ">&1" | ">&2" | ">/dev/null" | ">>/dev/null" | "&>/dev/null" | "</dev/null"
    )
}

#[cfg(test)]
mod tests {
    use super::approvable_commands;

    #[test]
    fn every_command_keeps_its_source_text() {
        for (script, expected) in [
            ("git status && cargo check", &["git status", "cargo check"][..]),
            ("echo safe '&&' rm -rf build", &["echo safe '&&' rm -rf build"]),
            ("git status\nrm -rf build", &["git status", "rm -rf build"]),
            ("git status & rm -rf build", &["git status", "rm -rf build"]),
            ("cargo check 2>&1 | tail -5", &["cargo check", "tail -5"]),
            ("ls missing 2>/dev/null || pwd", &["ls missing", "pwd"]),
            ("PATH=./bin git status", &["PATH=./bin git status"]),
            ("echo $(rm -rf build)", &["echo $(rm -rf build)"]),
            ("for f in $(ls src); do cat \"$f\"; done", &["ls src", "cat \"$f\""]),
        ] {
            assert_eq!(approvable_commands(script).unwrap_or_default(), expected, "{script}");
        }
    }

    #[test]
    fn a_script_its_commands_do_not_describe_is_refused() {
        for script in [
            "",
            "git status > notes.txt",
            "git status && cargo check >> notes.txt",
            "cat < secrets.txt",
            "cat <<< text",
            "cat <<EOF\ntext\nEOF",
            "PATH=./bin; git status",
            "export PATH=./bin; git status",
            "git() { rm -rf build; }; git status",
            "for f in \"$(rm -rf build)\"; do pwd; done",
            "git status && (",
            "{ \u{2FA8E}",
        ] {
            assert_eq!(approvable_commands(script), None, "{script}");
        }
    }
}
