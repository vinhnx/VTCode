//! Detection of `find` commands whose option tokens depend on shell expansion.

use std::borrow::Cow;
use std::ops::Range;

use super::super::dangerous_commands::unwrap_command_prefix;
use super::ast::tree_contains_kind;
use super::{BashNode, BashTree, base_command_name, contains_dynamic_shell_syntax, extract_command_from_node};

/// Returns whether a `find` command contains shell syntax that can change the
/// literal option tokens after approval-time tokenization.
pub fn contains_dynamic_find_syntax(script: &str) -> bool {
    // A clean grammar parse makes per-command verdicts authoritative: only a
    // find command's own text can implicate it, so a glob in a neighboring
    // `;`-segment (session 20261202T051141Z: a static find chained with an
    // `rg dir-*/` tail) no longer blocks the whole script. Raw command spans
    // — not extracted words — are scanned so node kinds the extractor drops
    // (brace expansion) stay covered.
    match BashTree::parse(script) {
        Ok(tree) if !tree.has_error() => {
            let mut spans = Vec::new();
            collect_find_command_spans(tree.root(), &mut spans);
            if spans.iter().any(|span| contains_dynamic_shell_syntax(span)) {
                return true;
            }
            // A find word with no bare-command span (sudo/command/env wrapper,
            // nested `sh -c` script, find-as-argument) escapes the span walk:
            // stay conservative for exactly that residue. On a clean parse
            // every bare find contributes one span, so any surplus find word
            // proves an unwalkable shape.
            let shell_text = without_interpreter_heredoc_bodies(script, tree.root());
            count_find_words(&shell_text) > spans.len() && contains_dynamic_shell_syntax(&shell_text)
        }
        // Be conservative when the grammar cannot identify the command shape:
        // a raw script containing a find invocation and dynamic syntax must
        // not pass preflight just because parsing was incomplete.
        _ => fallback_dynamic_find_syntax(script),
    }
}

/// Raw source spans of every `find` command in the tree, nested commands
/// included. Spans (rather than extracted words) keep brace expansion and
/// other dropped node kinds visible to the dynamic-syntax scan.
fn collect_find_command_spans<'a>(node: BashNode<'a>, spans: &mut Vec<&'a str>) {
    if matches!(node.kind(), "command" | "simple_command")
        && node
            .children()
            .iter()
            .any(|child| child.kind() == "command_name" && base_command_name(child.text().trim()) == "find")
    {
        spans.push(node.text());
    }
    for child in node.children() {
        collect_find_command_spans(child, spans);
    }
}

/// Interpreters whose stdin program is not shell text.
const NON_SHELL_INTERPRETERS: &[&str] = &["node", "perl", "php", "python", "python3", "ruby"];

/// `script` without the quoted heredoc bodies that only a non-shell interpreter
/// reads (`python3 <<'PY'`).
///
/// A quoted delimiter makes the body literal for the outer shell, and these
/// interpreters do not parse it as shell either, so a "find" in a Python
/// comment is not a command. A body stays visible whenever a shell could still
/// receive it: another reader (`bash`, or `cat` piped into one), interpreter
/// output that feeds a command, or a script that redefines names.
fn without_interpreter_heredoc_bodies<'a>(script: &'a str, root: BashNode<'_>) -> Cow<'a, str> {
    if ["function_definition", "process_substitution"]
        .iter()
        .any(|kind| tree_contains_kind(root, kind))
    {
        return Cow::Borrowed(script);
    }
    // Only top-level statements qualify: the output of a nested one can be
    // consumed by the construct around it (`$(...)`, `{ ...; } | bash`).
    let bodies: Vec<Range<usize>> = root
        .children()
        .into_iter()
        .filter(|node| {
            node.kind() == "redirected_statement" && node.field("body").is_some_and(runs_non_shell_interpreter)
        })
        .flat_map(|statement| statement.children())
        .filter(|redirect| redirect.kind() == "heredoc_redirect")
        .filter_map(literal_unpiped_heredoc_body)
        .collect();
    if bodies.is_empty() {
        return Cow::Borrowed(script);
    }
    let mut shell_text = String::with_capacity(script.len());
    let mut kept_until = 0;
    for body in bodies {
        shell_text.push_str(&script[kept_until..body.start]);
        kept_until = body.end;
    }
    shell_text.push_str(&script[kept_until..]);
    Cow::Owned(shell_text)
}

/// Byte range of a heredoc body whose delimiter is quoted and whose opener line
/// holds nothing but plain redirections. The grammar nests the rest of that
/// line (`| bash`) inside the redirect node.
fn literal_unpiped_heredoc_body(redirect: BashNode<'_>) -> Option<Range<usize>> {
    let mut is_literal = false;
    let mut body = None;
    for part in redirect.children() {
        match part.kind() {
            "<<" | "<<-" | "heredoc_end" | "file_redirect" => {}
            "heredoc_start" => is_literal = part.text().starts_with(['\'', '"']),
            "heredoc_body" => body = Some(part.start_byte()..part.start_byte() + part.text().len()),
            _ => return None,
        }
    }
    body.filter(|_| is_literal)
}

fn runs_non_shell_interpreter(statement: BashNode<'_>) -> bool {
    if statement.kind() != "command" {
        return false;
    }
    let Some(words) = extract_command_from_node(statement) else {
        return false;
    };
    unwrap_command_prefix(&words)
        .and_then(<[String]>::first)
        // A path could name any program, whatever its last component.
        .is_some_and(|program| NON_SHELL_INTERPRETERS.contains(&program.as_str()))
}

/// Script-wide fallback for input the grammar cannot parse: any find word
/// plus any dynamic syntax anywhere rejects.
fn fallback_dynamic_find_syntax(script: &str) -> bool {
    count_find_words(script) > 0 && contains_dynamic_shell_syntax(script)
}

/// Whitespace words resolving to the `find` command (absolute paths unwrapped,
/// surrounding punctuation trimmed).
fn count_find_words(script: &str) -> usize {
    script
        .split_whitespace()
        .filter(|word| {
            let command = word.trim_matches(|character: char| !character.is_ascii_alphanumeric() && character != '/');
            base_command_name(command) == "find"
        })
        .count()
}
