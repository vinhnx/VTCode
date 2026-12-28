//! Command safety detection module
//!
//! Implements granular command safety evaluation based on subcommands and options,
//! following patterns from OpenAI's Codex project.
//!
//! Features:
//! - Safe-by-default subcommand allowlists (e.g., `git` only allows `branch|status|log`)
//! - Per-option blacklists (e.g., `find` forbids `-delete`, `-exec`)
//! - Shell chain parsing for `bash -lc "..."` scripts
//! - Windows/PowerShell-specific dangerous command detection
//! - Recursive dangerous command detection with `sudo` unwrapping
//! - Audit logging for compliance
//! - LRU caching for performance

pub mod audit;
pub mod cache;
pub mod dangerous_commands;
pub mod rm_approval;
pub mod safe_command_registry;
pub mod shell_parser;
pub mod unified;
mod vanishing_words;
#[cfg(windows)]
pub mod windows;
#[cfg(windows)]
pub mod windows_cmdlet_db;
#[cfg(windows)]
pub mod windows_com_analyzer;
#[cfg(windows)]
pub mod windows_enhanced;
#[cfg(windows)]
pub mod windows_registry_filter;

#[cfg(test)]
mod integration_tests;

pub use audit::{AuditEntry, SafetyAuditLogger};
pub use cache::SafetyDecisionCache;
pub use dangerous_commands::{
    command_might_be_dangerous, command_requires_approval, git_global_option_requires_prompt,
};
pub use rm_approval::recursive_rm_targets_require_approval_in_directory;
pub use safe_command_registry::{SafeCommandRegistry, SafetyDecision};
pub use shell_parser::{is_inline_script_shell, parse_bash_lc_commands, shell_inline_script};
pub use unified::{EvaluationReason, EvaluationResult, UnifiedCommandEvaluator};
pub use vanishing_words::without_vanishing_words;
#[cfg(windows)]
pub use windows_cmdlet_db::{CmdletCategory, CmdletDatabase, CmdletInfo, CmdletSeverity};
#[cfg(windows)]
pub use windows_com_analyzer::{ComObjectAnalyzer, ComObjectContext, ComObjectInfo, ComRiskLevel};
#[cfg(windows)]
pub use windows_enhanced::is_dangerous_windows_enhanced;
#[cfg(windows)]
pub use windows_registry_filter::{RegistryAccessFilter, RegistryAccessPattern, RegistryPathInfo, RegistryRiskLevel};

/// Evaluates if a command is safe to execute.
/// Returns true if the command passes all safety checks.
#[cfg(test)]
fn is_safe_command(registry: &SafeCommandRegistry, command: &[String]) -> bool {
    if command.is_empty() {
        return false;
    }

    // Check dangerous commands first
    if command_might_be_dangerous(command) {
        return false;
    }

    // Check safe command registry
    matches!(registry.is_safe(command), SafetyDecision::Allow)
}

/// Evaluate a shell command string by parsing it into subcommands and checking
/// each with the centralized dangerous-command detector.
///
/// Falls back to whitespace tokenization when structured parsing fails.
pub fn shell_string_might_be_dangerous(command: &str) -> bool {
    find_dangerous_subcommand(command).is_some() || whole_line_might_be_dangerous(command)
}

/// First parsed subcommand of a shell string that the dangerous-command
/// detector matches, so a rejection can explain that subcommand.
fn find_dangerous_subcommand(command: &str) -> Option<Vec<String>> {
    shell_parser::parse_shell_commands(command)
        .ok()?
        .into_iter()
        .find(|cmd| !cmd.is_empty() && command_might_be_dangerous(cmd))
}

/// Fail-closed scan of the whole line split on whitespace. It ignores
/// subcommand boundaries, so a match says nothing about which one is at fault.
fn whole_line_might_be_dangerous(command: &str) -> bool {
    let tokens: Vec<String> = command.split_whitespace().map(ToString::to_string).collect();
    !tokens.is_empty() && command_might_be_dangerous(&tokens)
}

/// Validates that a command is safe to execute.
///
/// Combines the centralized dangerous-command detector with injection pattern
/// detection and additional dangerous-pattern checks (wget, curl, rmdir, etc.).
/// This is the single entry point for command safety validation.
pub fn validate_command_safety(command: &str) -> anyhow::Result<()> {
    use anyhow::bail;

    if command.len() < 3 {
        return Ok(());
    }

    if shell_parser::contains_dynamic_find_syntax(command) {
        bail!("dynamic shell expansion in find commands is not allowed");
    }

    shell_parser::validate_redirection_paths(command)?;
    let segments = shell_parser::split_shell_segments(command)?;

    if let Some(dangerous) = find_dangerous_subcommand(command) {
        return Err(dangerous_command_rejection(&dangerous));
    }
    if whole_line_might_be_dangerous(command) {
        bail!(DANGEROUS_COMMAND_DETECTED);
    }

    for segment in segments {
        if let Some(pattern) = shell_parser::additional_dangerous_pattern(&segment) {
            bail!("Potential dangerous command: {pattern}");
        }
    }

    Ok(())
}

/// Validate an explicit argv command without flattening argument boundaries
/// into shell text. Only an explicit shell `-c`/`-lc` argument is parsed as a
/// script; metacharacters in ordinary argv values remain literal.
pub fn validate_command_argv(command: &[String]) -> anyhow::Result<()> {
    use anyhow::bail;

    if command.is_empty() {
        bail!("empty command");
    }
    if command_might_be_dangerous(command) {
        return Err(dangerous_command_rejection(command));
    }

    let Some(unwrapped) = dangerous_commands::unwrap_command_prefix(command) else {
        bail!("dynamic or malformed executable prefix");
    };
    if let Some(script) = shell_inline_script(unwrapped) {
        validate_shell_script(script)?;
    }
    Ok(())
}

/// Validate an explicitly requested shell script through the Bash AST while
/// retaining legitimate compound-command boundaries. This is distinct from
/// [`validate_command_safety`], whose raw-string compatibility API rejects
/// unquoted chaining before execution intent is known.
pub fn validate_shell_script(script: &str) -> anyhow::Result<()> {
    use anyhow::bail;

    if shell_parser::contains_dynamic_find_syntax(script) {
        bail!("dynamic shell expansion in find commands is not allowed");
    }
    if let Some((kind, byte_idx)) = find_command_substitution(script) {
        return Err(shell_parser::substitution_error(kind, byte_idx));
    }
    shell_parser::validate_redirection_paths(script)?;
    let commands = shell_parser::parse_shell_commands(script)
        .map_err(|error| anyhow::anyhow!("invalid explicit shell script: {error}"))?;
    for command in commands {
        if command_might_be_dangerous(&command) {
            return Err(dangerous_command_rejection(&command));
        }
        let display = command.join(" ");
        if let Some(pattern) = shell_parser::additional_dangerous_pattern(&display) {
            bail!("Potential dangerous command: {pattern}");
        }
    }
    Ok(())
}

const DANGEROUS_COMMAND_DETECTED: &str = "Potential dangerous command detected";

/// Preflight rejection for classified-dangerous commands. When the command
/// matches a guarded git pattern, dumps the environment, or hides its program
/// behind an expansion, name the remedy so the caller can correct course instead
/// of retrying the identical invocation.
fn dangerous_command_rejection(command: &[String]) -> anyhow::Error {
    match dangerous_commands::dangerous_command_reason(command) {
        Some(reason) => anyhow::anyhow!("{DANGEROUS_COMMAND_DETECTED}: {reason}"),
        None => anyhow::anyhow!(DANGEROUS_COMMAND_DETECTED),
    }
}

fn contains_command_substitution(script: &str) -> bool {
    find_command_substitution(script).is_some()
}

/// Locate the first live-shell command substitution, if any.
///
/// Returns the construct and the byte offset of its trigger (the backtick or
/// the `$` of `$(`) so rejections can name the exact span. Shares its scan
/// with [`contains_command_substitution`] so the predicate and the error can
/// never disagree about what counts as substitution.
fn find_command_substitution(script: &str) -> Option<(shell_parser::SubstitutionKind, usize)> {
    let mut in_single_quote = false;
    let mut in_double_quote = false;
    let mut escaped = false;
    // Delimiter of a `<<'EOF'`-shaped heredoc whose opener line has not ended
    // yet. The opener line stays live shell; the body is skipped at the
    // unquoted opener newline.
    let mut pending_heredoc: Option<String> = None;
    let mut characters = script.char_indices().peekable();
    while let Some((byte_idx, character)) = characters.next() {
        if escaped {
            escaped = false;
            continue;
        }
        if character == '\\' && !in_single_quote {
            escaped = true;
            continue;
        }
        if character == '\'' && !in_double_quote {
            in_single_quote.toggle();
            continue;
        }
        if character == '"' && !in_single_quote {
            in_double_quote.toggle();
            continue;
        }
        if !in_single_quote {
            // A quoted heredoc delimiter arms the literal-body skip, keeping
            // `cat <<'EOF'` payloads with backticks/`$()` from looking like
            // command substitution (session-vtcode-20260925). Everything after
            // the delimiter on the opener line is live shell — a second command
            // or `$()` placed there executes in bash — so the skip only starts
            // at the unquoted opener newline. A heredoc never starts inside a
            // double-quoted string while substitution stays active there.
            if character == '<' && !in_double_quote && matches!(characters.peek(), Some((_, '<'))) {
                // Probe without mutating so an unquoted `<<` keeps both marks.
                let mut probe = characters.clone();
                let _ = probe.next(); // second '<'
                let rest: String = probe.map(|(_, c)| c).collect();
                if let Some((delim, token_len)) = shell_parser::quoted_heredoc_delim(&rest) {
                    let _ = characters.next(); // second '<'
                    let mut consumed = 0usize;
                    while consumed < token_len
                        && let Some((_, ch)) = characters.next()
                    {
                        consumed += ch.len_utf8();
                    }
                    pending_heredoc = Some(delim);
                    continue;
                }
            }
            if character == '`' {
                return Some((shell_parser::SubstitutionKind::Backtick, byte_idx));
            }
            if character == '$' && shell_parser::dollar_paren_is_substitution(&characters) {
                return Some((shell_parser::SubstitutionKind::DollarParen, byte_idx));
            }
        }
        if character == '\n'
            && !in_single_quote
            && !in_double_quote
            && let Some(delim) = pending_heredoc.take()
        {
            // Quoted heredoc body: literal data, skipped through the closing
            // delimiter line. Without a closing delimiter the body keeps
            // being scanned, so executable content in it is still detected.
            let rest: String = characters.clone().map(|(_, c)| c).collect();
            if let Some(skip) = shell_parser::heredoc_body_skip_len(&rest, &delim) {
                let mut consumed = 0usize;
                while consumed < skip
                    && let Some((_, ch)) = characters.next()
                {
                    consumed += ch.len_utf8();
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;
