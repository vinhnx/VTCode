#![expect(
    clippy::indexing_slicing,
    clippy::string_slice,
    reason = "Shell parsing tracks byte offsets at character boundaries while validating operator pairs."
)]

//! Shell script parser for `bash -lc` and similar commands.
//!
//! This module parses shell commands like:
//! ```sh
//! bash -lc "git status && cargo check"
//! ```
//!
//! Into individual command vectors for independent safety checking:
//! ```text
//! [["git", "status"], ["cargo", "check"]]
//! ```
//!
//! **Phase 4 Implementation**: Uses tree-sitter for accurate bash AST parsing.
//! Falls back to basic tokenization for minimal shell syntax.

mod ast;

use anyhow::Result;

#[cfg(test)]
pub(crate) use ast::bash_grammar_has_command_substitution;
pub use ast::{BashNode, BashTree, prewarm_bash_parser};

/// Parses a shell script into individual commands using tree-sitter bash grammar
///
/// # Example
/// ```text
/// Input:  "git status && cargo check"
/// Output: Ok([["git", "status"], ["cargo", "check"]])
/// ```
///
/// # Fallback
/// Upstream tree-sitter-bash #337: the bash external scanner SIGSEGVs when a
/// `{` is followed anywhere later in the input by a 4-byte UTF-8 lead byte
/// (0xF0..=0xF7) — e.g. `{` + U+2FA8E — crashing the whole process instead of
/// returning an error. The minimal reproducer is two characters. A safety
/// classifier may never crash the agent that calls it, so inputs with that
/// shape skip the scanner and parse with the basic tokenizer directly.
fn scanner_crash_shape(script: &str) -> bool {
    let mut saw_open_brace = false;
    for byte in script.as_bytes() {
        match byte {
            b'{' => saw_open_brace = true,
            0xF0..=0xF7 if saw_open_brace => return true,
            _ => {}
        }
    }
    false
}

/// Parse a shell script into command/argument lists.
///
/// If tree-sitter parsing fails, falls back to simple tokenization.
pub fn parse_shell_commands(script: &str) -> Result<Vec<Vec<String>>, String> {
    // Try tree-sitter parsing first; crash-shape input is rejected inside
    // parse_with_tree_sitter and lands in the basic tokenizer via the Err arm.
    match parse_with_tree_sitter(script, false) {
        Ok(commands) if !commands.is_empty() => return Ok(commands),
        Ok(_) => {} // Empty result, fall through to basic parsing
        Err(e) => {
            tracing::debug!("Tree-sitter bash parsing failed: {}, falling back to basic tokenization", e);
        }
    }

    // Fallback to simple tokenization
    parse_with_basic_tokenization(script)
}

/// Parses a shell script using tree-sitter bash grammar only (no fallback tokenization).
///
/// Use this when caller behavior must be strictly gated on bash grammar validity.
pub fn parse_shell_commands_tree_sitter(script: &str) -> Result<Vec<Vec<String>>, String> {
    parse_with_tree_sitter(script, true)
}

/// Returns whether a shell command contains syntax whose meaning depends on
/// shell expansion rather than the literal argument text.
///
/// Safety-sensitive classification must only operate on static command
/// shapes. Parameter expansion, command substitution, brace expansion,
/// globbing, and unquoted backslash escapes can otherwise turn a
/// harmless-looking token into a different executable argument at runtime.
/// Backslash escapes inside double-quoted arguments are consumed as literal
/// argument syntax so patterns such as `rg -n "\\[profile"` remain classifiable.
pub fn contains_dynamic_shell_syntax(command: &str) -> bool {
    enum ShellQuote {
        Single,
        Double,
    }

    let mut quote: Option<ShellQuote> = None;
    let mut characters = command.chars();

    while let Some(character) = characters.next() {
        match quote {
            Some(ShellQuote::Single) => {
                if character == '\'' {
                    quote = None;
                }
            }
            Some(ShellQuote::Double) => match character {
                '"' => quote = None,
                '$' | '`' => return true,
                '\\'
                    // Backslash escapes inside double quotes are literal
                    // argument syntax. Consume the escaped character so an
                    // escaped quote cannot incorrectly end the quoted region;
                    // unquoted escapes remain rejected below because they can
                    // alter the command token or its shell structure.
                    if characters.next().is_none() => {
                        return true;
                    }
                _ => {}
            },
            None => match character {
                '\'' => quote = Some(ShellQuote::Single),
                '"' => quote = Some(ShellQuote::Double),
                '\\' | '$' | '`' | '{' | '}' | '*' | '?' | '[' | ']' => return true,
                _ => {}
            },
        }
    }

    quote.is_some()
}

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
            count_find_words(script) > spans.len() && contains_dynamic_shell_syntax(script)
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

/// Returns whether every redirection in a static shell script only routes
/// command output. Input, heredoc, and descriptor-closing redirections remain
/// unsupported so progress classification can fail closed.
pub fn has_only_output_redirections(script: &str) -> bool {
    if contains_dynamic_shell_syntax(script) {
        return false;
    }
    if contains_background_operator(script) {
        return false;
    }

    let Ok(tree) = BashTree::parse(script) else {
        return false;
    };
    if tree.has_error() {
        return false;
    }

    let mut saw_redirection = false;
    if !collect_output_redirections(tree.root(), &mut saw_redirection) {
        return false;
    }
    saw_redirection
}

/// Validate literal file-redirection targets before command classification drops them.
/// Descriptor routing carries no path; unresolved shell expansion fails closed.
pub(crate) fn validate_redirection_paths(script: &str) -> Result<()> {
    use anyhow::{Context, anyhow, ensure};
    if !script.contains(['<', '>']) {
        return Ok(());
    }
    let tree = BashTree::parse(script).map_err(|error| anyhow!("failed to parse shell redirections: {error}"))?;
    ensure!(!tree.has_error(), "cannot validate malformed shell redirections");
    let mut pending = vec![tree.root()];
    while let Some(node) = pending.pop() {
        if node.kind() == "file_redirect" {
            let text = node.text();
            let operator = text.trim_start_matches(|character: char| character.is_ascii_digit());
            let descriptor_route = operator.starts_with(">&") || operator.starts_with("<&");
            for destination in node.field_children("destination") {
                let raw = destination.text();
                ensure!(!contains_dynamic_shell_syntax(raw), "dynamic redirection destination is not allowed");
                let words = shell_words::split(raw).context("invalid quoted redirection destination")?;
                ensure!(words.len() == 1, "redirection destination must be one literal path");
                let path = words.first().context("missing redirection destination")?;
                if descriptor_route && (path == "-" || path.chars().all(|character| character.is_ascii_digit())) {
                    continue;
                }
                // `sh` expands a leading `~` after validation, so treating it
                // as a relative literal would let a redirection escape the
                // workspace (for example, `> ~/.config`). Require callers to
                // provide an explicit, policy-checked destination instead.
                ensure!(!path.starts_with('~'), "home-directory redirection destinations are not allowed");
                // The null sink is the one intentional device path used by normal commands.
                if path == "/dev/null" {
                    continue;
                }
                vtcode_commons::paths::validate_path_safety(path)
                    .with_context(|| format!("unsafe shell redirection destination: {path}"))?;
            }
        }
        pending.extend(node.named_children());
    }
    Ok(())
}

fn contains_background_operator(script: &str) -> bool {
    let chars = script.chars().collect::<Vec<_>>();
    let mut index = 0;
    let mut in_single_quote = false;
    let mut in_double_quote = false;

    while index < chars.len() {
        let character = chars[index];
        if character == '\'' && !in_double_quote {
            in_single_quote.toggle();
            index += 1;
            continue;
        }
        if character == '"' && !in_single_quote {
            in_double_quote.toggle();
            index += 1;
            continue;
        }
        if in_single_quote || in_double_quote {
            index += 1;
            continue;
        }

        if character == '&' {
            let previous = index.checked_sub(1).and_then(|position| chars.get(position));
            let next = chars.get(index + 1);
            if next == Some(&'&') {
                index += 2;
                continue;
            }
            let part_of_allowed_operator = next == Some(&'&')
                || next == Some(&'>')
                || previous == Some(&'>')
                || previous == Some(&'|')
                || previous == Some(&'<');
            if !part_of_allowed_operator {
                return true;
            }
        }
        index += 1;
    }

    false
}

fn collect_output_redirections(node: BashNode<'_>, saw_redirection: &mut bool) -> bool {
    match node.kind() {
        "file_redirect" => {
            *saw_redirection = true;
            if !is_output_redirection(node.text()) {
                return false;
            }
        }
        "heredoc_redirect" | "herestring_redirect" => return false,
        _ => {}
    }

    node.children()
        .iter()
        .all(|child| collect_output_redirections(*child, saw_redirection))
}

fn is_output_redirection(text: &str) -> bool {
    let redirect = text.trim_start_matches(|character: char| character.is_ascii_digit());
    if redirect.starts_with("&>") {
        return !redirect.starts_with("&>-");
    }
    if let Some(destination) = redirect.strip_prefix(">&") {
        return destination.trim().chars().all(|character| character.is_ascii_digit());
    }

    redirect.starts_with('>') && !redirect.starts_with(">&-")
}

/// Literal file paths that a static shell script opens for writing.
///
/// Command classification cannot see redirections (`cat > .git/config` looks
/// like a read), so the sandbox preflight uses these destinations to check
/// writes against the active policy. Descriptor routing (`2>&1`), input and
/// heredoc redirections carry no file target and are ignored. Dynamic
/// destinations are skipped because [`validate_redirection_paths`] rejects
/// them before execution — never guess a path from an unresolved expansion.
/// Malformed scripts yield no destinations; the strict validators fail closed
/// on them before this function is reached.
pub fn output_redirection_destinations(script: &str) -> Vec<String> {
    let mut destinations = Vec::new();
    collect_output_destinations(script, &mut destinations, 0);
    destinations
}

/// Bound the recursion for nested `sh -c` scripts: a script that generates
/// another shell script with an ever-growing payload must not hang preflight.
const MAX_NESTED_SHELL_DEPTH: u8 = 2;

fn collect_output_destinations(script: &str, destinations: &mut Vec<String>, depth: u8) {
    if !script.contains('>') {
        return;
    }
    let Ok(tree) = BashTree::parse(script) else {
        return;
    };
    if tree.has_error() {
        return;
    }

    // Depth-first pre-order: named children are in source order and the stack
    // is pushed in reverse, so the caller reports blocked targets stably.
    let mut pending = vec![tree.root()];
    while let Some(node) = pending.pop() {
        if node.kind() == "file_redirect" && is_output_redirection(node.text()) {
            for destination in node.field_children("destination") {
                let raw = destination.text();
                if contains_dynamic_shell_syntax(raw) {
                    continue;
                }
                let Ok(words) = shell_words::split(raw) else {
                    continue;
                };
                if let [path] = words.as_slice()
                    && !path.is_empty()
                    && !path.bytes().all(|byte| byte.is_ascii_digit())
                    && path != "-"
                    // Process substitution (`>(cmd)`) and globbing are not
                    // literal file paths. Never guess where they write.
                    && !path.contains(['$', '`', '(', ')', '<', '>', '|', ';', '&', '*', '?', '['])
                {
                    destinations.push(path.clone());
                }
            }
        }
        for child in node.named_children().into_iter().rev() {
            pending.push(child);
        }
    }

    // A nested interpreter keeps its redirections inside a quoted argument, so
    // the AST walk above cannot see them. Use the canonical command extractor
    // (which already unwraps loops/conditionals) and descend into literal shell
    // invocations, sharing prefix unwrapping with command-safety classification.
    if depth >= MAX_NESTED_SHELL_DEPTH {
        return;
    }
    for command in parse_shell_commands(script).unwrap_or_default() {
        let Some(script) = shell_inline_script(&command) else {
            continue;
        };
        if contains_dynamic_shell_syntax(script) {
            continue;
        }
        let inner = super::dangerous_commands::strip_nested_script_quotes(script);
        collect_output_destinations(inner, destinations, depth + 1);
    }
}

/// Shell programs whose `-c` argument is an inline script.
///
/// This is the one shell-name list for the safety perimeter. Recognition only
/// widens scrutiny, so a shell with a different grammar (`fish`) is included:
/// its script is still analyzed, and anything the Bash grammar cannot parse
/// fails closed.
const INLINE_SCRIPT_SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "fish"];

/// Whether `executable` (a bare name or a path) names a shell that accepts an
/// inline script through `-c`.
pub fn is_inline_script_shell(executable: &str) -> bool {
    let name = std::path::Path::new(executable)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(executable);
    INLINE_SCRIPT_SHELLS.contains(&name)
}

/// Return the inline script of a literal shell invocation (see
/// [`is_inline_script_shell`]).
///
/// Shell short options cluster freely (`-c`, `-lc`, `-ilc`, `-lic`, `-icl`,
/// `-x -c`), so matching a fixed list misses valid forms. In every cluster the
/// `c` option marks the invocation as inline. The script is the first argument
/// after it that is not itself an option, so `bash -c -x '…'`,
/// `bash -c -o pipefail '…'` and `bash -c -- '…'` expose the real script and
/// not the option. A bare `-` ends option parsing just like `--` (the next
/// token is the script even when it starts with a dash), and a bare `+` is a
/// short-option toggle to skip. Program runner prefixes are unwrapped with the
/// shared helper so a wrapped interpreter (`env bash -c '…'`) is not skipped
/// either.
pub fn shell_inline_script(command: &[String]) -> Option<&str> {
    let command = super::dangerous_commands::unwrap_command_prefix(command)?;
    if !is_inline_script_shell(command.first()?) {
        return None;
    }
    for (index, argument) in command.iter().enumerate().skip(1) {
        let Some(flags) = argument.strip_prefix('-') else {
            continue;
        };
        // Long options never bundle `c`; only short-option clusters do.
        if flags.starts_with('-') {
            continue;
        }
        if flags.contains('c') {
            return first_script_operand(&command[index + 1..], option_value_count(flags));
        }
    }
    None
}

/// Number of following arguments a short-option cluster consumes as values
/// (`-o pipefail`, `-O extglob`).
fn option_value_count(flags: &str) -> usize {
    flags.chars().filter(|flag| matches!(flag, 'o' | 'O')).count()
}

/// First non-option argument: the shell reads options up to it, and it is the
/// command string when `-c` was given.
fn first_script_operand(arguments: &[String], mut pending_values: usize) -> Option<&str> {
    let mut remaining = arguments.iter();
    while let Some(argument) = remaining.next() {
        let argument = argument.as_str();
        if pending_values > 0 {
            pending_values -= 1;
            continue;
        }
        // A bare `-` ends option parsing exactly like `--`: bash runs the very
        // next token as the command string even when it looks like a flag
        // (`bash -c -- '-x'`). Treating it as the script would hide a real
        // command, e.g. `bash -c - 'rm -rf /'` analyzed as script `-`.
        if argument == "--" || argument == "-" {
            return remaining.next().map(String::as_str);
        }
        // `+` toggles shell options and carries no value; skip it as a flag.
        if argument == "+" {
            continue;
        }
        let is_option = argument.len() > 1 && (argument.starts_with('-') || argument.starts_with('+'));
        if !is_option {
            return Some(argument);
        }
        let flags = &argument[1..];
        if !flags.starts_with('-') {
            pending_values += option_value_count(flags);
        }
    }
    None
}

/// Parses shell script using tree-sitter bash grammar.
fn parse_with_tree_sitter(script: &str, reject_syntax_errors: bool) -> Result<Vec<Vec<String>>, String> {
    // Never hand the scanner an input upstream tree-sitter-bash #337 crashes
    // on: the guard covers both the lenient route (parse_shell_commands falls
    // back to basic tokenization on Err) and every strict caller, which
    // already handle Err fail-closed.
    if scanner_crash_shape(script) {
        return Err("shell script matches the tree-sitter-bash #337 scanner crash shape".to_string());
    }
    let tree = BashTree::parse(script)?;

    let mut commands = Vec::new();
    if reject_syntax_errors && tree.has_error() {
        return Err("Shell script contains syntax errors".to_string());
    }

    // Walk the full tree so commands inside loops/conditionals are remembered
    // for approval and checked for safety.  Top-level-only extraction misses
    // common read loops such as `for f in ...; do grep ...; done`.
    collect_commands_from_node(tree.root(), &mut commands);

    Ok(commands)
}

fn collect_commands_from_node(node: BashNode<'_>, commands: &mut Vec<Vec<String>>) {
    match node.kind() {
        "command" | "simple_command" => {
            if let Some(cmd) = extract_command_from_node(node)
                && !cmd.is_empty()
            {
                commands.push(cmd);
            }
        }
        _ => {
            for child in node.children() {
                collect_commands_from_node(child, commands);
            }
        }
    }
}

/// Extracts a command vector from a bash AST node
fn extract_command_from_node(node: BashNode<'_>) -> Option<Vec<String>> {
    let mut command = Vec::new();

    // For pipeline nodes, extract the first command in the pipeline
    if node.kind() == "pipeline" {
        for child in node.children() {
            if child.kind() == "command" || child.kind() == "simple_command" {
                return extract_command_from_node(child);
            }
        }
    }

    // Extract arguments from command node
    for child in node.children() {
        if child.kind() == "command_name" {
            let trimmed = child.text().trim();
            if !trimmed.is_empty() {
                command.push(trimmed.to_string());
            }
            continue;
        }

        // Leading `KEY=value` prefixes and concatenated assignment values
        // (`NODE_OPTIONS='--require ./x'`) are part of the command's
        // environment contract. Keep them as one word so intent/activity
        // classification can inspect injection keys;
        // `command_words_after_environment_prefix` still strips them before
        // locating the executable. `concatenation` must use the full span
        // text — its children are only the `NAME=` and quoted value pieces.
        if matches!(child.kind(), "variable_assignment" | "concatenation") {
            let trimmed = child.text().trim();
            if !trimmed.is_empty() {
                command.push(trimmed.to_string());
            }
            continue;
        }

        if matches!(
            child.kind(),
            "word" | "string" | "raw_string" | "ansi_c_string" | "simple_expansion" | "variable_expansion"
        ) {
            let trimmed = child.text().trim();
            if !trimmed.is_empty() {
                command.push(trimmed.to_string());
            }
        }
    }

    if command.is_empty() { None } else { Some(command) }
}

/// Fallback: Parses shell script with simple tokenization
fn parse_with_basic_tokenization(script: &str) -> Result<Vec<Vec<String>>, String> {
    let mut commands = Vec::new();
    let mut current_command = String::new();
    let mut in_quotes = false;
    let mut quote_char = ' ';
    let mut escaped = false;

    for ch in script.chars() {
        if escaped {
            current_command.push(ch);
            escaped = false;
            continue;
        }

        match ch {
            '\\' => {
                escaped = true;
            }
            '\'' | '"' if !in_quotes => {
                in_quotes = true;
                quote_char = ch;
            }
            c if c == quote_char && in_quotes => {
                in_quotes = false;
            }
            '&' | '|' | ';' if !in_quotes => {
                if !current_command.trim().is_empty()
                    && let Ok(cmd) = tokenize_command(&current_command)
                {
                    commands.push(cmd);
                }
                current_command.clear();
            }
            _ => current_command.push(ch),
        }
    }

    if !current_command.trim().is_empty()
        && let Ok(cmd) = tokenize_command(&current_command)
    {
        commands.push(cmd);
    }

    Ok(commands)
}

/// Splits a command string into arguments
/// Respects quoted strings and escapes
fn tokenize_command(cmd: &str) -> Result<Vec<String>, String> {
    shell_words::split(cmd).map_err(|err| format!("failed to tokenize command: {err}"))
}

/// Parses `bash -lc "script"` style invocations
///
/// # Example
/// ```text
/// Input:  vec!["bash", "-lc", "git status && rm /"]
/// Output: Some([["git", "status"], ["rm", "/"]])
/// ```
pub fn parse_bash_lc_commands(command: &[String]) -> Option<Vec<Vec<String>>> {
    parse_shell_commands(shell_inline_script(command)?).ok()
}

mod segments;
pub(crate) use segments::{
    SubstitutionKind, dollar_paren_is_substitution, heredoc_body_skip_len, quoted_heredoc_delim, split_shell_segments,
    substitution_error,
};

/// Check for additional dangerous patterns not covered by the central dangerous-command detector.
pub(crate) fn additional_dangerous_pattern(segment: &str) -> Option<&'static str> {
    let segment_lower = segment.to_ascii_lowercase();
    if segment_lower.starts_with(":(){:|:&};:") {
        return Some(":(){:|:&};:");
    }

    let tokens =
        shell_words::split(segment).unwrap_or_else(|_| segment.split_whitespace().map(ToString::to_string).collect());
    let first = tokens.first()?;
    let command_name = base_command_name(strip_wrapping_quotes(first)).to_ascii_lowercase();

    match command_name.as_str() {
        "rmdir" => Some("rmdir"),
        "wget" => Some("wget"),
        "curl" => Some("curl"),
        "chmod" if tokens.iter().skip(1).any(|arg| strip_wrapping_quotes(arg).starts_with("777")) => Some("chmod 777"),
        "chown"
            if tokens.iter().skip(1).any(|arg| {
                let arg = strip_wrapping_quotes(arg).to_ascii_lowercase();
                arg == "root" || arg.starts_with("root:")
            }) =>
        {
            Some("chown root")
        }
        _ => None,
    }
}

fn strip_wrapping_quotes(token: &str) -> &str {
    token
        .strip_prefix('\'')
        .and_then(|token| token.strip_suffix('\''))
        .or_else(|| token.strip_prefix('"').and_then(|token| token.strip_suffix('"')))
        .unwrap_or(token)
}

fn base_command_name(command: &str) -> &str {
    std::path::Path::new(command)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(command)
}
#[cfg(test)]
mod crash_regression {
    use super::*;

    /// tree-sitter-bash #337: `{` + U+2FA8E (the delta-minimal reproducer,
    /// found by fuzzing on linux) SIGSEGV'd the external scanner and killed
    /// the process; the guard routes such input to the basic tokenizer.
    #[test]
    fn parse_survives_brace_plus_astral_input() {
        let parsed = parse_shell_commands("{\u{2FA8E}");
        assert!(parsed.is_ok(), "parse must not fail: {parsed:?}");

        // A real command containing the crash shape keeps its tokens, and a
        // following command survives too.
        let parsed = parse_shell_commands("echo {\u{2FA8E}} && echo done").expect("two commands");
        assert_eq!(parsed.len(), 2, "both commands must survive: {parsed:?}");
        assert!(parsed[0].contains(&"echo".to_string()), "first command tokens: {parsed:?}");
        assert_eq!(parsed[1].last().map(String::as_str), Some("done"));
    }

    #[test]
    fn strict_parse_rejects_crash_shape_instead_of_crashing() {
        // parse_shell_commands_tree_sitter has no fallback: strict callers
        // (validate_bang_shell_command, is_valid_bash_grammar,
        // looks_like_shell_command) handle Err fail-closed.
        let result = parse_shell_commands_tree_sitter("{\u{2FA8E}");
        assert!(result.is_err(), "strict path must reject, not crash: {result:?}");
    }

    #[test]
    fn scanner_crash_shape_matches_issue_337_shape() {
        assert!(scanner_crash_shape("{\u{2FA8E}"));
        assert!(scanner_crash_shape("echo {a}\u{1F574}"));
        assert!(scanner_crash_shape("{x} \u{1F847}"));
        // No brace before the 4-byte lead: safe for the scanner.
        assert!(!scanner_crash_shape("\u{2FA8E}{"));
        // No 4-byte lead at all.
        assert!(!scanner_crash_shape("{hello}"));
        // 3-byte and 2-byte leads do not trigger the upstream crash.
        assert!(!scanner_crash_shape("{\u{CAF}\u{9bf}"));
    }
}

#[cfg(test)]
mod tests;
