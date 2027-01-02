//! `/approvals` — inspect and forget remembered approvals.
//!
//! Remembered approvals trade prompt friction for silence: exact keys,
//! shell prefixes, and regexes in the persisted approval cache bypass
//! future prompts outright, and statistical patterns auto-approve after
//! repeated approvals. Both expire after the approval TTL and both are
//! listed here so the trade stays visible and reversible. `clear` is the
//! explicit, typed confirmation — no second prompt stands between the
//! user and forgetting.

use anyhow::Result;
use vtcode_core::tool_policy::{ApprovalCacheKind, epoch_secs_now};
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use super::{Session, SlashCommandControl};
use crate::agent::runloop::slash_commands::ApprovalsCommandAction;

pub(crate) async fn handle_manage_approvals(
    s: &mut Session<'_>,
    action: ApprovalsCommandAction,
) -> Result<SlashCommandControl> {
    match action {
        ApprovalsCommandAction::List => {
            // Merge disk state first: another running session may have
            // recorded patterns this process has not refreshed yet.
            s.execution.approval_recorder.reload().await;
            let entries = s.tool_registry.approval_cache_entries().await;
            let patterns = s.execution.approval_recorder.list_patterns().await;
            if entries.is_empty() && patterns.is_empty() {
                s.renderer.line(
                    MessageStyle::Info,
                    "No remembered approvals. Protected actions ask first until you approve a pattern.",
                )?;
                return Ok(SlashCommandControl::Continue);
            }
            let now = epoch_secs_now();
            s.renderer.line(
                MessageStyle::Info,
                "Remembered approvals (prompts they skip are not asked again until they expire or you clear them):",
            )?;
            for entry in &entries {
                s.renderer.line(
                    MessageStyle::Info,
                    &format!("  {}: {} ({})", kind_label(entry.kind), entry.key, age_label(entry.recorded_at, now)),
                )?;
            }
            for (key, pattern) in &patterns {
                let label = pattern.display_name(key);
                s.renderer.line(
                    MessageStyle::Info,
                    &format!(
                        "  pattern: {label} — {} approvals ({:.0}%), last {}",
                        pattern.approval_count(),
                        pattern.approval_rate() * 100.0,
                        age_label(pattern.last_decision_at, now)
                    ),
                )?;
            }
            s.renderer
                .line(MessageStyle::Info, "Run /approvals clear to forget all of the above.")?;
            Ok(SlashCommandControl::Continue)
        }
        ApprovalsCommandAction::Clear => {
            s.execution.approval_recorder.reload().await;
            let entries = s.tool_registry.approval_cache_entries().await;
            let patterns = s.execution.approval_recorder.list_patterns().await;
            if let Err(err) = s.tool_registry.clear_approval_cache().await {
                s.renderer
                    .line(MessageStyle::Error, &format!("Couldn't clear remembered approvals: {err}"))?;
                return Ok(SlashCommandControl::Continue);
            }
            if let Err(err) = s.execution.approval_recorder.clear_patterns().await {
                s.renderer
                    .line(MessageStyle::Error, &format!("Couldn't clear learned approval patterns: {err}"))?;
                return Ok(SlashCommandControl::Continue);
            }
            s.renderer.line(
                MessageStyle::Info,
                &format!(
                    "Cleared {} remembered approvals and {} learned patterns. Matching prompts will ask again.",
                    entries.len(),
                    patterns.len()
                ),
            )?;
            Ok(SlashCommandControl::Continue)
        }
    }
}

fn kind_label(kind: ApprovalCacheKind) -> &'static str {
    match kind {
        ApprovalCacheKind::Allowed => "key",
        ApprovalCacheKind::Prefix => "prefix",
        ApprovalCacheKind::Regex => "regex",
    }
}

fn age_label(recorded_at: Option<i64>, now: i64) -> String {
    let Some(recorded_at) = recorded_at else {
        return "recorded before tracking".to_owned();
    };
    let days = (now - recorded_at).max(0) / 86_400;
    match days {
        0 => "today".to_owned(),
        1 => "1 day ago".to_owned(),
        days => format!("{days} days ago"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn age_label_buckets() {
        let now = 100 * 86_400;
        assert_eq!(age_label(None, now), "recorded before tracking");
        assert_eq!(age_label(Some(now), now), "today");
        assert_eq!(age_label(Some(now - 86_400), now), "1 day ago");
        assert_eq!(age_label(Some(now - 12 * 86_400), now), "12 days ago");
        assert_eq!(age_label(Some(now + 86_400), now), "today", "future stamps (clock skew) read as today");
    }

    #[test]
    fn kind_labels_are_stable() {
        assert_eq!(kind_label(ApprovalCacheKind::Allowed), "key");
        assert_eq!(kind_label(ApprovalCacheKind::Prefix), "prefix");
        assert_eq!(kind_label(ApprovalCacheKind::Regex), "regex");
    }
}
