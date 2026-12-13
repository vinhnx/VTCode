//! Pure helper functions for loop detection: tool classification, argument
//! normalization, and read-target extraction.
//!
//! These functions have no dependency on [`LoopDetector`](super::LoopDetector)
//! state, which keeps them independently unit-testable and keeps the detector
//! facade focused on state + budget bookkeeping. The root module re-exports
//! them via `pub(crate) use self::normalization::*;` so existing call sites and
//! tests keep working unchanged.

use crate::config::constants::tools;
use crate::tools::tool_intent;

use super::{LEGACY_GREP_FILE, LEGACY_LIST_FILES, LEGACY_SEARCH_TOOLS};

/// Return the base tool name, stripping a `::action` suffix (e.g.
/// `unified_file::read` -> `unified_file`).
#[inline]
pub(super) fn base_tool_name(tool_name: &str) -> &str {
    tool_name.split_once("::").map(|(base, _)| base).unwrap_or(tool_name)
}

pub(super) use tool_intent::is_command_session_tool as is_command_tool_name;

/// Returns `true` when the tool is a file-mutating tool. Write/edit tools are
/// excluded from identical-call enforcement because their normalized hash nulls
/// the content payload, so distinct edits to the same path would collide.
#[inline]
pub(super) fn is_write_tool_name(tool_name: &str) -> bool {
    let base_name = base_tool_name(tool_name);
    matches!(
        base_name,
        tools::WRITE_FILE
            | tools::CREATE_FILE
            | tools::EDIT_FILE
            | tools::APPLY_PATCH
            | tools::DELETE_FILE
            | tools::MOVE_FILE
            | tools::COPY_FILE
            | tools::SEARCH_REPLACE
    ) || (base_name == tools::UNIFIED_FILE && !tool_name.ends_with("::read"))
}

/// Split a compound shell command into trimmed segments on `;`, newline,
/// `|`, `&&`, and `||` boundaries. Borrows slices unless `&&`/`||`
/// normalization requires an owned copy.
fn command_segments(command: &str) -> Vec<std::borrow::Cow<'_, str>> {
    use std::borrow::Cow;
    if command.contains("&&") || command.contains("||") {
        let normalized = command.replace("&&", "\n").replace("||", "\n");
        return normalized
            .split([';', '\n', '|'])
            .map(|segment| Cow::<'_, str>::Owned(segment.trim().to_string()))
            .filter(|segment| !segment.is_empty())
            .collect();
    }
    command
        .split([';', '\n', '|'])
        .map(|segment| Cow::<'_, str>::Borrowed(segment.trim()))
        .filter(|segment| !segment.is_empty())
        .collect()
}

/// True when the command contains a segment separator, i.e. is compound.
fn is_compound_command(command: &str) -> bool {
    command.contains("&&") || command.contains([';', '\n', '|'])
}

fn is_shell_assignment(token: &str) -> bool {
    match token.split_once('=') {
        Some((key, _)) => {
            !key.is_empty()
                && key.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        }
        None => false,
    }
}

fn clean_path_token(token: &str) -> String {
    token.trim_matches(|c| c == '\'' || c == '"').to_string()
}

/// Classify one shell segment: read-only verification segments yield their
/// primary target path (if any) plus a canonical key verb; anything else
/// (mutating verbs, file redirection, unknown shapes) is `Other`.
fn segment_readonly(tokens: &[&str]) -> Option<(Option<String>, String)> {
    if tokens.is_empty() {
        return None;
    }
    // Substitution, process substitution, or backgrounding can hide a
    // mutation inside an otherwise read-only-looking segment: fail closed.
    if tokens.iter().any(|token| {
        token.contains("$(")
            || token.contains("<(")
            || token.contains(">(")
            || token.contains('`')
            || (token.contains('&') && *token != "2>&1" && !token.contains("&&"))
    }) {
        return None;
    }
    // Redirection to a file mutates; the stderr dup `2>&1` is benign.
    if tokens.iter().any(|token| token.contains('>') && *token != "2>&1") {
        return None;
    }
    // Skip leading VAR=val assignments and env/time/nice/sudo prefixes.
    // Assignments that steer execution (loader/PATH/pager/config hooks)
    // fail closed instead of being skipped: they can hijack the verb.
    if tokens.iter().take_while(|token| is_shell_assignment(token)).any(|token| {
        let key = token.split('=').next().unwrap_or_default();
        key == "PATH"
            || key.starts_with("LD_")
            || key.starts_with("DYLD_")
            || key.ends_with("_PAGER")
            || key.ends_with("_CONFIG_PATH")
            || key.contains("PRELOAD")
    }) {
        return None;
    }
    let mut start = 0;
    loop {
        match tokens.get(start).copied() {
            Some(token) if is_shell_assignment(token) => start += 1,
            Some("env") => {
                start += 1;
                while start < tokens.len() && is_shell_assignment(tokens[start]) {
                    start += 1;
                }
            }
            Some("time" | "nice") => start += 1,
            Some("sudo") if tokens.get(start + 1).is_some_and(|next| !next.starts_with('-')) => start += 1,
            _ => break,
        }
        if start >= tokens.len() {
            return None;
        }
    }
    // Path-qualified verbs are trusted only from known system dirs; a
    // workspace-local executable named like a read verb stays unclassified.
    let verb_token = tokens[start];
    let verb = match verb_token.rsplit_once('/') {
        Some((dir, base)) if !base.is_empty() && matches!(dir, "/bin" | "/usr/bin" | "/usr/local/bin") => base,
        Some(_) => return None,
        None => verb_token,
    };
    let rest = &tokens[start + 1..];
    let nonflag: Vec<&str> = rest.iter().copied().filter(|token| !token.starts_with('-')).collect();
    let last_target = || nonflag.last().map(|token| clean_path_token(token));
    let first_target = || nonflag.first().map(|token| clean_path_token(token));
    // Discriminating operand for verbs whose first operand is not the
    // target (grep pattern, head/tail count): keeps distinct compound
    // probes on one target from collapsing to a single canonical key.
    let operand_suffix = |target: &Option<String>| -> String {
        match first_target() {
            Some(first) if Some(&first) != target.as_ref() => format!(":{first}"),
            _ => String::new(),
        }
    };
    match verb {
        "cat" | "wc" | "stat" | "file" | "du" => Some((last_target(), verb.to_string())),
        "head" | "tail" => {
            let target = last_target();
            let key = format!("{verb}{}", operand_suffix(&target));
            Some((target, key))
        }
        "ls" => Some((first_target(), verb.to_string())),
        "find" => {
            // Mutating actions (delete/exec/write-out) are not verification.
            let mutating = rest.iter().any(|token| {
                token.starts_with("-exec")
                    || token.starts_with("-ok")
                    || token.starts_with("-fprint")
                    || matches!(*token, "-delete" | "-fls")
            });
            if mutating {
                None
            } else {
                Some((first_target(), verb.to_string()))
            }
        }
        "grep" => {
            let target = last_target();
            let key = format!("{verb}{}", operand_suffix(&target));
            Some((target, key))
        }
        "rg" => {
            // `--pre` runs an arbitrary preprocessor command.
            if rest.iter().any(|token| *token == "--pre" || token.starts_with("--pre=")) {
                None
            } else {
                let target = last_target();
                let key = format!("{verb}{}", operand_suffix(&target));
                Some((target, key))
            }
        }
        // No `sed` arm: distinct `sed -n '{n}p'` paging reads are legitimate
        // exploration and must not accumulate the navigation streak.
        "echo" | "pwd" => Some((None, verb.to_string())),
        "git" => {
            // `--output` writes a file; `-c` can inject config (e.g. a
            // pager command): both fail closed. `-C`/`--no-pager` are inert
            // prefixes and are skipped to the subcommand.
            if rest.iter().any(|token| token.starts_with("--output") || *token == "-c") {
                return None;
            }
            let mut index = 0;
            while let Some(token) = rest.get(index).copied() {
                match token {
                    "-C" => index += 2,
                    "--no-pager" => index += 1,
                    _ => break,
                }
            }
            match rest.get(index).copied() {
                Some(sub @ ("status" | "log" | "diff" | "show" | "rev-parse" | "ls-files")) => {
                    Some((None, format!("git-{sub}")))
                }
                _ => None,
            }
        }
        "command" if matches!(rest.first().copied(), Some("-v")) => Some((None, "command-v".to_string())),
        "which" => Some((None, "which".to_string())),
        _ => None,
    }
}

/// If every segment of a (possibly compound) shell command is read-only
/// verification, return `(primary_target, canonical_key)`: the first
/// segment's target path and the `+`-joined segment verbs. Any mutating
/// or unrecognized segment yields `None`.
pub(super) fn verification_command_target(command: &str) -> Option<(Option<String>, String)> {
    let segments = command_segments(command);
    if segments.is_empty() {
        return None;
    }
    let mut primary: Option<String> = None;
    let mut keys = Vec::with_capacity(segments.len());
    for segment in &segments {
        let tokens: Vec<&str> = segment.split_whitespace().collect();
        let (target, key) = segment_readonly(&tokens)?;
        if primary.is_none() {
            primary = target;
        }
        keys.push(key);
    }
    Some((primary, keys.join("+")))
}

/// Canonicalize shell commands for loop detection.
///
/// Collapses semantically equivalent verification and read commands so the
/// identical-call detector catches patterns like:
/// - `command -v rg` / `which rg` / `rg --help` → `__verify__:rg`
/// - `cat file.txt` / `head file.txt` → `__read__:file.txt`
/// - compound all-read-only verifications (`cat x; wc -l x`) → primary target
///
/// Returns `None` to hash by raw args. Compound commands are decided by
/// segment classification alone (see below); single-segment commands keep
/// the legacy shapes so legitimately distinct probes (`grep a f` vs
/// `grep b f`) never collapse into one another.
pub(super) fn canonicalize_command_for_detection(command: &str) -> Option<String> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Compound commands: segment classification decides alone, so a
    // mutating tail can never hide behind a legacy single-segment prefix
    // pattern (`which rg; rm x` must not canonicalize as a probe). The key
    // carries every segment's full normalized tokens, so distinct compound
    // probes never collapse for identical-call enforcement; varied-shape
    // thrash on one target is still caught by the navigation/read-target
    // streaks, which key on `verification_command_target` directly.
    if is_compound_command(trimmed) {
        verification_command_target(trimmed)?;
        let normalized_segments: Vec<String> = command_segments(trimmed)
            .iter()
            .map(|segment| segment.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        return Some(format!("__compound__:{}", normalized_segments.join(";")));
    }

    // Split into tokens, respecting basic quoting
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }

    // Fail closed on hidden-mutation shapes the legacy patterns below
    // cannot see (redirect tails like `echo x > y --help`): the legacy
    // shapes only ever describe pure probes.
    if tokens.iter().any(|token| {
        (token.contains('&') && *token != "2>&1" && !token.contains("&&"))
            || token.contains("$(")
            || token.contains("<(")
            || token.contains(">(")
            || token.contains('`')
            || (token.contains('>') && *token != "2>&1")
    }) {
        return None;
    }

    // `command -v <tool>` or `which <tool>` (flags like `which -a` skipped)
    if (tokens[0] == "command" && tokens.len() >= 3 && tokens[1] == "-v") || tokens[0] == "which" {
        let after = if tokens[0] == "command" {
            &tokens[2..]
        } else {
            &tokens[1..]
        };
        if let Some(tool) = after.iter().find(|token| !token.starts_with('-')) {
            // Strip path prefix (e.g., /usr/bin/rg → rg)
            let basename = tool.rsplit('/').next().unwrap_or(tool);
            return Some(format!("__verify__:{basename}"));
        }
    }

    // `<tool> --help`, `<tool> -h`, `<tool> --version`, `<tool> -V`
    // Also handles `env VAR=val <tool> --help` by skipping env prefix.
    if tokens.len() >= 2 {
        // SAFETY: tokens.len() >= 2 is checked above, so .last() is guaranteed Some
        let last = tokens.last().expect("tokens.len() >= 2 checked above");
        if matches!(*last, "--help" | "-h" | "--version" | "-V" | "version") {
            // Skip leading `env` and its VAR=val flags to find the actual tool
            let tool_token = if tokens[0] == "env" {
                tokens.iter().skip(1).find(|t| !t.contains('=')).unwrap_or(&tokens[0])
            } else {
                &tokens[0]
            };
            let basename = tool_token.rsplit('/').next().unwrap_or(tool_token);
            if !basename.is_empty() {
                return Some(format!("__verify__:{basename}"));
            }
        }
    }

    // `cat <path>`, `head <path>`, `tail <path>` (simple single-file forms)
    if tokens.len() == 2 && matches!(tokens[0], "cat" | "head" | "tail") {
        let path = tokens[1].trim_matches(|c| c == '\'' || c == '"');
        return Some(format!("__read__:{path}"));
    }

    None
}

/// Compute a normalized hash of tool arguments for loop detection without
/// cloning the entire JSON object. Skips expensive large values (like `content`)
/// that are irrelevant to loop detection, and normalizes key aliases in-place
/// via the hash computation.
///
/// This eliminates the O(size_of_args) deep-clone that `normalize_args_for_detection`
/// performs, replacing it with an O(relevant_keys) walk.
pub(super) fn hash_normalized_args(tool_name: &str, args: &serde_json::Value) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let base_name = base_tool_name(tool_name);
    let mut hasher = DefaultHasher::new();

    if base_name == tools::CODE_SEARCH {
        hash_normalized_code_search_args(args, &mut hasher);
        return hasher.finish();
    }

    if let Some(obj) = args.as_object() {
        let is_read_tool =
            base_name == tools::READ_FILE || (base_name == tools::UNIFIED_FILE && tool_name.ends_with("::read"));
        let is_write_tool = base_name == tools::WRITE_FILE
            || base_name == tools::CREATE_FILE
            || base_name == tools::EDIT_FILE
            || base_name == tools::APPLY_PATCH
            || (base_name == tools::UNIFIED_FILE && !tool_name.ends_with("::read"));
        let is_list_tool = base_name == LEGACY_LIST_FILES;
        let is_command_tool = is_command_tool_name(base_name);

        // Keys to skip entirely
        let irrelevant_keys: &[&str] = &["page", "per_page", "encoding", "action"];

        // For read tools: alias keys that should map to canonical names
        let read_aliases: &[(&str, &str)] = &[
            ("file_path", "path"),
            ("filepath", "path"),
            ("target_path", "path"),
            ("file", "path"),
            ("offset_lines", "offset"),
            ("line_start", "offset"),
            ("offset_bytes", "offset"),
            ("start_line", "offset"),
            ("max_lines", "limit"),
            ("chunk_lines", "limit"),
            ("limit_lines", "limit"),
            ("page_size_lines", "limit"),
        ];

        // For list tools: normalize root path markers
        fn is_root_marker(v: &serde_json::Value) -> bool {
            if let Some(s) = v.as_str() {
                let trimmed = s.trim();
                trimmed.is_empty() || trimmed.trim_matches(|c: char| c == '.' || c == '/').is_empty()
            } else {
                false
            }
        }

        // Collect normalized entries
        let mut entries: Vec<(String, serde_json::Value)> = Vec::with_capacity(obj.len());

        for (key, value) in obj {
            if irrelevant_keys.contains(&key.as_str())
                && !(matches!(base_name, tools::MATRIX | tools::TASK_TRACKER) && key == "action")
            {
                continue;
            }

            // For write tools, skip large content fields
            if is_write_tool && matches!(key.as_str(), "content" | "new_content" | "diff") {
                entries.push((key.clone(), serde_json::Value::Null));
                continue;
            }

            // For read tools: normalize alias keys to canonical names
            if is_read_tool {
                if let Some((_, canonical)) = read_aliases.iter().find(|(alias, _)| *alias == key.as_str()) {
                    let canonical = canonical.to_string();
                    // Only insert if canonical key not already present
                    if !entries.iter().any(|(k, _)| *k == canonical) {
                        entries.push((canonical, value.clone()));
                    }
                    continue;
                }
            }

            entries.push((key.clone(), value.clone()));
        }

        // For list tools: normalize root path
        if is_list_tool {
            if let Some(pos) = entries.iter().position(|(k, _)| k == "path") {
                if is_root_marker(&entries[pos].1) {
                    entries[pos].1 = serde_json::Value::Null; // sentinel for __ROOT__
                }
            } else {
                entries.push(("path".to_string(), serde_json::Value::Null));
            }
        }

        // For read tools: handle line_end/end_line → offset + limit computation
        if is_read_tool {
            // Remove line_end/end_line and compute limit from offset + end_line
            let line_end_val = entries
                .iter()
                .position(|(k, _)| k == "line_end" || k == "end_line")
                .and_then(|pos| {
                    let val = entries.remove(pos).1;
                    val.as_u64()
                });

            if let Some(end) = line_end_val {
                if !entries.iter().any(|(k, _)| k == "limit") {
                    let start = entries
                        .iter()
                        .find(|(k, _)| k == "offset")
                        .and_then(|(_, v)| v.as_u64())
                        .unwrap_or(1);
                    let limit = end.saturating_sub(start).saturating_add(1);
                    entries.push(("limit".to_string(), serde_json::Value::Number(limit.into())));
                }
            }

            // Ensure canonical offset and limit are present
            if !entries.iter().any(|(k, _)| k == "offset") {
                entries.push(("offset".to_string(), serde_json::Value::Number(1.into())));
            }
            if !entries.iter().any(|(k, _)| k == "limit") {
                entries.push(("limit".to_string(), serde_json::Value::Null));
            }
        }

        // For command tools: canonicalize verification commands
        // (exec_command uses the `cmd` key; pty/dispatcher tools use `command`).
        if is_command_tool {
            if let Some(pos) = entries.iter().position(|(k, _)| k == "cmd" || k == "command") {
                if let serde_json::Value::String(cmd) = &entries[pos].1 {
                    if let Some(canonical) = canonicalize_command_for_detection(cmd) {
                        entries[pos].1 = serde_json::Value::String(canonical);
                    }
                }
            }
        }

        // Sort for consistent hashing (HashMap iteration order is random)
        entries.sort_by(|a, b| a.0.cmp(&b.0));

        for (key, value) in &entries {
            key.hash(&mut hasher);
            value.hash(&mut hasher);
        }
    } else {
        args.hash(&mut hasher);
    }

    hasher.finish()
}

fn hash_normalized_code_search_args(args: &serde_json::Value, hasher: &mut impl std::hash::Hasher) {
    use std::hash::Hash;

    crate::tools::normalised_code_search_loop_identity(args)
        .unwrap_or_else(|| args.to_string())
        .hash(hasher);
}

/// Normalize tool arguments for consistent loop detection (kept for backward
/// compatibility with callers that need the actual normalized Value).
///
/// Prefer [`hash_normalized_args`] in hot paths to avoid the deep-clone cost.
#[cfg(test)]
pub(super) fn normalize_args_for_detection(tool_name: &str, args: &serde_json::Value) -> serde_json::Value {
    let base_name = base_tool_name(tool_name);
    if let Some(obj) = args.as_object() {
        let mut normalized = obj.clone();

        // Remove pagination params that shouldn't affect loop detection
        normalized.remove("page");
        normalized.remove("per_page");

        // For list_files: normalize root path variations
        if base_name == LEGACY_LIST_FILES {
            if let Some(path) = normalized.get("path").and_then(|v| v.as_str()) {
                let trimmed = path.trim();
                let only_root_markers = trimmed.trim_matches(|c| c == '.' || c == '/').is_empty();
                if trimmed.is_empty() || only_root_markers {
                    normalized.insert("path".into(), serde_json::json!("__ROOT__"));
                }
            } else {
                normalized.insert("path".into(), serde_json::json!("__ROOT__"));
            }
        }

        // For read-file tools: normalize parameter aliases so cycling through
        // offset_lines/line_start, max_lines/chunk_lines/limit_lines/limit, encoding, action
        // all hash to the same canonical form.
        let is_read_tool =
            base_name == tools::READ_FILE || (base_name == tools::UNIFIED_FILE && tool_name.ends_with("::read"));
        if is_read_tool {
            // Normalize path aliases to "path"
            for alias in ["file_path", "filepath", "target_path", "file"] {
                if let Some(val) = normalized.remove(alias)
                    && !normalized.contains_key("path")
                {
                    normalized.insert("path".into(), val);
                }
            }

            // Normalize offset aliases to "offset"
            // line_start=N → offset=N, offset_lines=N → offset=N, start_line=N → offset=N
            for alias in ["offset_lines", "line_start", "offset_bytes", "start_line"] {
                if let Some(val) = normalized.remove(alias)
                    && !normalized.contains_key("offset")
                {
                    normalized.insert("offset".into(), val);
                }
            }

            // Normalize limit aliases to "limit"
            // max_lines, chunk_lines, limit_lines, page_size_lines, line_end, end_line → limit
            // For line_end/end_line: compute limit from offset + end_line
            if let Some(line_end) = normalized.remove("line_end").or_else(|| normalized.remove("end_line")) {
                // start_line/end_line or line_start/line_end → offset + limit
                if !normalized.contains_key("limit") {
                    let start = normalized.get("offset").and_then(|v| v.as_u64()).unwrap_or(1);
                    let end = line_end.as_u64().unwrap_or(start);
                    let limit = end.saturating_sub(start).saturating_add(1);
                    normalized.insert("limit".into(), serde_json::json!(limit));
                }
            }
            for alias in ["max_lines", "chunk_lines", "limit_lines", "page_size_lines"] {
                if let Some(val) = normalized.remove(alias) {
                    normalized.entry(String::from("limit")).or_insert(val);
                }
            }

            // Canonicalize omitted offsets to the first line.
            normalized.entry(String::from("offset")).or_insert(serde_json::json!(1));

            // Remove noise params that don't change semantic intent
            normalized.remove("encoding");
            normalized.remove("action");
        }

        // For command tools: canonicalize verification and read commands
        // so `command -v rg` / `which rg` / `rg --help`
        // all hash to the same `__verify__:rg` token.
        if is_command_tool_name(base_name) {
            if let Some(cmd) = normalized.get("command").and_then(|v| v.as_str()) {
                if let Some(canonical) = canonicalize_command_for_detection(cmd) {
                    normalized.insert("command".into(), serde_json::Value::String(canonical));
                }
            }
        }

        serde_json::Value::Object(normalized)
    } else {
        args.clone()
    }
}

/// Extract the file path a read-only tool call is targeting, if any.
///
/// Used to track navigation streaks and repetitive-read-target detection:
/// consecutive reads of *different* files are exploration, while the same
/// target being read repeatedly is a loop.
pub(super) fn read_target_for_tool_call(tool_name: &str, args: &serde_json::Value) -> Option<String> {
    let base_name = base_tool_name(tool_name);

    // For command tools: extract file target from simple read commands
    // (`cat file`, `head file`, `tail file`) and normalized `__read__:path` commands.
    if is_command_tool_name(base_name) {
        // exec_command uses the `cmd` key; pty/dispatcher tools use `command`.
        if let Some(cmd) = args.get("cmd").or_else(|| args.get("command")).and_then(|v| v.as_str()) {
            // Check normalized form first
            if let Some(path) = cmd.strip_prefix("__read__:") {
                let trimmed = path.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
            // Simple cat/head/tail commands (before normalization), then
            // compound all-read-only verifications (`cat x; wc -l x`).
            let tokens: Vec<&str> = cmd.split_whitespace().collect();
            if tokens.len() == 2 && matches!(tokens[0], "cat" | "head" | "tail") {
                let path = tokens[1].trim_matches(|c| c == '\'' || c == '"');
                if !path.is_empty() {
                    return Some(path.to_string());
                }
            }
            if let Some((Some(target), _)) = verification_command_target(cmd)
                && !target.is_empty()
            {
                return Some(target);
            }
        }
        return None;
    }

    let read_tool = base_name == tools::READ_FILE
        || base_name == tools::CODE_SEARCH
        || (base_name == tools::UNIFIED_FILE && is_file_operation_read(tool_name, args));
    if !read_tool {
        return None;
    }

    let obj = args.as_object()?;
    let keys: &[&str] = &["path", "file_path", "filepath", "target_path", "file"];
    for key in keys {
        if let Some(path) = obj.get(*key).and_then(|v| v.as_str()) {
            let trimmed = path.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Returns `true` when `(tool_name, args)` represent a `file_operation` read
/// invocation — either via the legacy `::read` suffix or the modern
/// `action: "read"` argument.
fn is_file_operation_read(tool_name: &str, args: &serde_json::Value) -> bool {
    tool_name.ends_with("::read") || matches!(args.get("action").and_then(|v| v.as_str()), Some("read"))
}

/// Suggest alternatives for stuck tools (extracted to static method for efficiency)
/// Called only on the cold path (loop already detected); marked `#[cold]`
/// and `#[inline(never)]` so LLVM does not inline it into the hot caller.
#[cold]
#[inline(never)]
pub(super) fn suggest_alternative_for_tool(tool_name: &str) -> String {
    match base_tool_name(tool_name) {
        LEGACY_LIST_FILES => "Instead of listing repeatedly:\n\
             • Use code_search with a specific query and narrow file_types for code patterns\n\
             • Use exec_command.cmd with rg for raw text, docs, or logs\n\
             • Target specific subdirectories (e.g., 'src/', 'tests/')\n\
             • Use exec_command.cmd with sed or cat if you know the exact file path"
            .to_string(),
        LEGACY_GREP_FILE => "Instead of grepping repeatedly:\n\
             • If syntax matters, switch to code_search and request definition or usage results\n\
             • Refine your text pattern or narrow the path when grep is the right tool\n\
             • Use exec_command.cmd with sed or cat to examine specific files\n\
             • Consider a small script through exec_command.cmd for complex filtering"
            .to_string(),
        tools::READ_FILE => "Instead of reading files repeatedly:\n\
             • Use code_search with a specific query, path, and result_types for code lookups\n\
             • Use exec_command.cmd with rg to find specific content first\n\
             • Read specific line ranges with sed through exec_command.cmd\n\
             • Consider if you already have the information needed"
            .to_string(),
        LEGACY_SEARCH_TOOLS => "Instead of searching tools repeatedly:\n\
             • Review the tools you've already discovered\n\
             • Use the dedicated MCP or deferred discovery affordance when available\n\
             • Check if you need a different approach to the task"
            .to_string(),
        _ => "Shift focus to root cause analysis rather than patching symptoms. Re-evaluate planning assumptions specifically regarding environmental constraints. Consider:\n\
             • Verifying environment state (`env`, `ls -la`, `which <cmd>`) before more code edits\n\
             • Breaking down the problem into smaller, verifiable sub-tasks\n\
             • Checking if a recent change introduced a regression (run existing tests)\n\
             • Asking for user guidance if strategic direction is ambiguous"
            .to_string(),
    }
}
