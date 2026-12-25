use std::path::Path;
use std::time::Duration;

use serde_json::Value;
use url::Url;
use vtcode_commons::paths::normalize_path;
use vtcode_core::tools::ApprovalRecorder;

use super::shell_approval::ApprovalLearningTarget;

pub(super) const APPROVAL_RECORD_TIMEOUT: Duration = Duration::from_millis(500);

/// Record an approval decision and wait for in-memory state to update.
///
/// Records under every key the target contributes — the exact invocation
/// first, then any broader [`LearnedPattern`](super::shell_approval::LearnedPattern)
/// family key — so future equivalent invocations can hit the auto-approve
/// classifier on either match.
///
/// This must run synchronously (not detached) so the next permission check in
/// the same session observes the incremented approval count and the
/// auto-approve classifier (`ApprovalRecorder::should_auto_approve`) can
/// promote the next invocation to `HitlDecision::Approved` without prompting.
/// The short per-write timeout bounds the async-lock acquisition path; the
/// actual disk persistence happens behind a synchronous file write and is not
/// preempted by the timeout — the JSON cache is intentionally tiny.
pub(super) async fn record_approval_blocking(
    recorder: &ApprovalRecorder,
    approval_target: &ApprovalLearningTarget,
    approved: bool,
) {
    for (key, label) in approval_target.iter_keys() {
        match tokio::time::timeout(APPROVAL_RECORD_TIMEOUT, recorder.record_approval(key, Some(label), approved, None))
            .await
        {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                tracing::debug!(
                    approval_key = %key,
                    approved,
                    error = %err,
                    "Approval-pattern write failed"
                );
            }
            Err(_) => {
                tracing::debug!(
                    approval_key = %key,
                    approved,
                    timeout_ms = APPROVAL_RECORD_TIMEOUT.as_millis(),
                    "Approval-pattern write timed out"
                );
            }
        }
    }
}

/// Extract the domain from a `web_fetch` URL argument for cache key purposes.
///
/// Returns `Some("example.com")` for `https://example.com/path`, `None` if the
/// URL is missing or unparseable. The domain is normalised to lowercase so that
/// `https://Example.COM/` and `https://example.com/` share one cache entry.
/// Required, non-empty skill name for `load_skill`. Shared by the cache key
/// and the approval target so a session or permanent grant can never widen
/// from one skill to another via a bare tool-level key.
pub(super) fn load_skill_name(tool_args: Option<&Value>) -> Option<&str> {
    let name = tool_args?.get("name")?.as_str()?.trim();
    (!name.is_empty()).then_some(name)
}

pub(super) fn web_fetch_domain(tool_args: Option<&Value>) -> Option<String> {
    let url = tool_args?.as_object()?.get("url")?.as_str()?;
    let parsed = Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    if host.is_empty() {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

/// Name the directory a command runs in one way, so approvals compare it: no
/// key for the workspace root, else one `workdir` relative to the root. Like
/// the launch path, this resolves the directory lexically.
pub(super) fn canonical_run_directory(workspace_root: &Path, tool_name: &str, mut args: Value) -> Value {
    if !vtcode_core::tools::tool_intent::is_command_run_tool_call(tool_name, &args) {
        return args;
    }
    let Some(directory) = vtcode_core::tools::command_args::working_dir_text(&args) else {
        return args;
    };
    let root = normalize_path(workspace_root);
    let directory = normalize_path(&workspace_root.join(directory));
    let Some(fields) = args.as_object_mut() else {
        return args;
    };
    for key in ["working_dir", "cwd", "workdir"] {
        fields.remove(key);
    }
    if directory != root {
        let directory = directory.strip_prefix(&root).unwrap_or(&directory);
        fields.insert("workdir".to_string(), Value::String(directory.to_string_lossy().into_owned()));
    }
    args
}

pub(super) fn cache_key(tool_name: &str, tool_args: Option<&Value>, skill_digest: Option<&str>) -> String {
    // For non-shell tools, the shell suffix is None, so the key normally
    // degrades to the bare tool name.
    if let Some(suffix) = super::permission_prompt::shell_permission_cache_suffix(tool_name, tool_args) {
        return format!("{tool_name}:{suffix}");
    }

    use vtcode_core::config::constants::tools::{CODE_SEARCH, FETCH_URL, LOAD_SKILL, WEB_FETCH};

    if tool_name == CODE_SEARCH
        && let Some(args) = tool_args
        && let Some(identity) = vtcode_core::tools::normalised_code_search_identity(args)
    {
        return format!("{tool_name}:{identity}");
    }

    // For web_fetch / fetch_url, key by domain so that approving
    // `https://example.com` does not auto-approve `https://other.com`.
    if (tool_name == WEB_FETCH || tool_name == FETCH_URL)
        && let Some(domain) = web_fetch_domain(tool_args)
    {
        return format!("{tool_name}:{domain}");
    }

    // Skill content may be executable: an approval for one skill must not
    // auto-approve a different skill through a bare tool-level cache key, and
    // a session grant must not survive a rewrite of the skill's content.
    if tool_name == LOAD_SKILL
        && let Some(name) = load_skill_name(tool_args)
    {
        return super::shell_approval::skill_approval_key(name, skill_digest);
    }

    tool_name.to_string()
}

pub(super) fn session_approval_cache_keys<'a>(
    tool_name: &'a str,
    cache_key: &'a str,
    approval_learning_target: &'a ApprovalLearningTarget,
    exact_shell_approval_target: Option<&'a ApprovalLearningTarget>,
) -> impl Iterator<Item = &'a str> {
    // Include the bare tool name only when it differs from the cache key AND
    // the cache key is not already command-scoped. For command-run tools the
    // cache key embeds the exact command (`tool:command`), so also granting
    // the bare tool name would let a single "Approve once" for one command
    // silently approve every later invocation of that tool, regardless of
    // the command it runs.
    let command_scoped = cache_key.contains(':');
    let bare_if_different = if cache_key != tool_name && !command_scoped {
        Some(tool_name)
    } else {
        None
    };
    std::iter::once(cache_key)
        .chain(bare_if_different)
        .chain(std::iter::once(approval_learning_target.approval_key.as_str()))
        // Also grant the learned family key for "Session" decisions, so a safe
        // `awk`/`find`/`sed` family approved for the session covers equivalent
        // invocations whose exact arguments change (e.g. a new `awk` line range).
        .chain(approval_learning_target.pattern.iter().map(|pattern| pattern.key.as_str()))
        .chain(exact_shell_approval_target.map(|target| target.approval_key.as_str()))
}

/// Cache keys a permanent web-fetch approval may grant beyond the exact
/// host: the parent-domain key, so "fetch from <parent> and its subdomains"
/// covers sibling subdomains for the rest of the session. Kept out of
/// [`session_approval_cache_keys`] so an "Approve once" / "Allow for
/// Session" decision on one host can never silently widen to the parent
/// domain — only the explicit permanent row carries that scope.
pub(super) fn permanent_web_fetch_cache_keys(
    approval_learning_target: &ApprovalLearningTarget,
) -> impl Iterator<Item = &str> {
    approval_learning_target.parent_domain_key.iter().map(|key| key.as_str())
}
