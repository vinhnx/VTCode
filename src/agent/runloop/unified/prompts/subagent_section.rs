//! The `## Subagents` system-prompt section.
//!
//! The section advertises delegation through the canonical `agent` tool and
//! states the live limits the controller enforces, so the model plans around
//! them instead of discovering them from spawn errors. The tool schema owns
//! per-action argument rules (`send_input` delivery, `ids` bounds); this
//! section carries only when to delegate and the session's effective caps.

use vtcode_commons::formatting::truncate_byte_budget;
use vtcode_config::subagents::SubagentRuntimeLimits;
use vtcode_core::config::constants::tools;

/// Most agents listed with their descriptions; larger rosters list names only.
const MAX_DESCRIBED_AGENTS: usize = 8;
/// Byte cap for one listed description.
const MAX_DESCRIPTION_BYTES: usize = 200;

/// One delegable agent as the main thread sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubagentRosterEntry {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) read_only: bool,
}

/// Delegable agents plus the limits the root controller enforces on them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubagentRoster {
    entries: Vec<SubagentRosterEntry>,
    max_concurrent: usize,
    max_depth: usize,
    proactive_read_only: bool,
}

impl SubagentRoster {
    /// Roster for the root thread, or `None` when it cannot delegate at all
    /// (no agents, subagents disabled, or a zero concurrency/depth cap), so
    /// the prompt never advertises a capability the controller would refuse.
    pub(crate) fn for_root(entries: Vec<SubagentRosterEntry>, limits: &SubagentRuntimeLimits) -> Option<Self> {
        if entries.is_empty() || !limits.can_spawn_at_depth(0) {
            return None;
        }
        Some(Self {
            entries,
            max_concurrent: limits.effective_max_concurrent(),
            max_depth: limits.max_depth,
            proactive_read_only: limits.auto_delegate_read_only,
        })
    }

    /// Render the section within `max_chars`. The guidance is always kept;
    /// the agent list degrades from described entries to names only to a
    /// truncated name list as the budget shrinks.
    pub(crate) fn render(&self, max_chars: usize) -> String {
        let mut section = self.guidance();
        let budget = max_chars.saturating_sub(section.len());
        if self.entries.len() <= MAX_DESCRIBED_AGENTS {
            let described = self.described_entries();
            if described.len() <= budget {
                section.push_str(&described);
                return section;
            }
        }
        section.push_str(&self.named_entries(budget));
        section
    }

    fn guidance(&self) -> String {
        let agent = tools::AGENT;
        let policy = if self.proactive_read_only {
            "Spawn read-only agents proactively when a description matches, such as broad exploration or code \
             search; write-capable agents need an explicit delegation request from the user."
        } else {
            "Spawn only when the current user turn explicitly asks for delegation, an agent, or parallel work."
        };
        let nesting = if self.max_depth <= 1 {
            "children cannot spawn their own subagents".to_owned()
        } else {
            format!("write-capable children may delegate further, up to {} levels deep", self.max_depth)
        };
        let max_concurrent = self.max_concurrent;
        format!(
            "## Subagents\n\
             Delegate to child agents with the `{agent}` tool. Treat the main thread as the controller: keep the \
             next blocking step local, and delegate only bounded independent work worth a separate context, such as \
             a broad search or a self-contained change. Checking your own work is not independent work, so run that \
             check yourself.\n\
             {policy}\n\
             Users can target an agent with natural language or an `@agent-<name>` mention. When the user selects \
             one, delegate to it with `action=spawn` instead of handling the task here.\n\
             Steer a running child with `action=send_input` instead of spawning another. Use `action=wait` before \
             you depend on a child's result, then join it into the parent flow. Use `action=close` for a child you \
             no longer need.\n\
             Limits: up to {max_concurrent} children run at once, and {nesting}. When a spawn hits a limit, wait \
             for a running child or do the work yourself."
        )
    }

    fn described_entries(&self) -> String {
        let mut list = String::new();
        for entry in &self.entries {
            let description = truncate_byte_budget(entry.description.trim(), MAX_DESCRIPTION_BYTES, "...");
            list.push_str(&format!("\n- {}: {description} ({})", entry.name, access_label(entry.read_only)));
        }
        list
    }

    fn named_entries(&self, budget: usize) -> String {
        let mut list = String::from("\nAgents:");
        for (index, entry) in self.entries.iter().enumerate() {
            let separator = if index == 0 { " " } else { ", " };
            let item = format!("{separator}{} ({})", entry.name, access_label(entry.read_only));
            let remaining = self.entries.len() - index;
            let overflow = format!(", and {remaining} more; the user can list them with `/agent`.");
            // Reserve room for the overflow note unless this is the last item.
            let reserve = if remaining > 1 { overflow.len() } else { 1 };
            if list.len() + item.len() + reserve > budget {
                if index == 0 {
                    return format!("\n{} agents available; the user can list them with `/agent`.", remaining);
                }
                list.push_str(&overflow);
                return list;
            }
            list.push_str(&item);
        }
        list.push('.');
        list
    }
}

const fn access_label(read_only: bool) -> &'static str {
    if read_only { "read-only" } else { "write-capable" }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, description: &str, read_only: bool) -> SubagentRosterEntry {
        SubagentRosterEntry {
            name: name.to_owned(),
            description: description.to_owned(),
            read_only,
        }
    }

    fn builtin_entries() -> Vec<SubagentRosterEntry> {
        vec![
            entry("default", "General delegated agent.", false),
            entry("explorer", "Read-only exploration specialist.", true),
            entry("worker", "Write-capable execution subagent.", false),
        ]
    }

    fn limits(max_concurrent: usize, max_depth: usize, proactive: bool) -> SubagentRuntimeLimits {
        SubagentRuntimeLimits {
            max_concurrent,
            max_depth,
            auto_delegate_read_only: proactive,
            ..SubagentRuntimeLimits::default()
        }
    }

    #[test]
    fn advertises_the_canonical_tool_and_live_limits() {
        let roster = SubagentRoster::for_root(builtin_entries(), &limits(4, 1, true)).expect("roster");
        let section = roster.render(usize::MAX);

        assert!(section.contains("with the `agent` tool"));
        assert!(!section.contains("spawn_agent"), "hidden aliases must not be advertised");
        assert!(section.contains("action=spawn"));
        assert!(section.contains("action=send_input"));
        assert!(section.contains("action=wait"));
        assert!(section.contains("action=close"));
        assert!(section.contains("up to 4 children run at once"));
        assert!(section.contains("children cannot spawn their own subagents"));
        assert!(section.contains("- explorer: Read-only exploration specialist. (read-only)"));
        assert!(section.contains("- worker: Write-capable execution subagent. (write-capable)"));
    }

    #[test]
    fn concurrency_is_clamped_to_the_hard_limit_and_nesting_reflects_depth() {
        let roster = SubagentRoster::for_root(builtin_entries(), &limits(50, 3, true)).expect("roster");
        let section = roster.render(usize::MAX);

        assert!(section.contains("up to 5 children run at once"));
        assert!(section.contains("up to 3 levels deep"));
    }

    #[test]
    fn policy_follows_the_auto_delegate_flag() {
        let proactive = SubagentRoster::for_root(builtin_entries(), &limits(3, 1, true))
            .expect("roster")
            .render(usize::MAX);
        let explicit = SubagentRoster::for_root(builtin_entries(), &limits(3, 1, false))
            .expect("roster")
            .render(usize::MAX);

        assert!(proactive.contains("Spawn read-only agents proactively"));
        assert!(!explicit.contains("proactively"));
        assert!(explicit.contains("Spawn only when the current user turn explicitly asks"));
    }

    #[test]
    fn no_section_when_the_root_cannot_delegate() {
        let disabled = SubagentRuntimeLimits { enabled: false, ..SubagentRuntimeLimits::default() };
        assert!(SubagentRoster::for_root(builtin_entries(), &disabled).is_none());
        assert!(SubagentRoster::for_root(builtin_entries(), &limits(0, 1, true)).is_none());
        assert!(SubagentRoster::for_root(builtin_entries(), &limits(3, 0, true)).is_none());
        assert!(SubagentRoster::for_root(Vec::new(), &limits(3, 1, true)).is_none());
    }

    #[test]
    fn large_rosters_keep_every_name_when_descriptions_do_not_fit() {
        let mut entries = builtin_entries();
        entries.extend((0..8).map(|i| entry(&format!("custom-{i}"), "Custom agent.", i % 2 == 0)));
        let roster = SubagentRoster::for_root(entries, &limits(3, 1, true)).expect("roster");
        let section = roster.render(usize::MAX);

        assert!(section.contains("Agents: default (write-capable), explorer (read-only)"));
        assert!(section.contains("custom-7 (write-capable)."));
        assert!(!section.contains("Custom agent."), "descriptions are dropped past the described cap");
    }

    #[test]
    fn tight_budgets_truncate_names_but_keep_guidance() {
        let entries = (0..6).map(|i| entry(&format!("agent-{i}"), "Description.", true)).collect();
        let roster = SubagentRoster::for_root(entries, &limits(3, 1, true)).expect("roster");
        let guidance_len = roster.guidance().len();

        let section = roster.render(guidance_len + 110);
        assert!(section.contains("Limits: up to 3 children run at once"));
        assert!(section.contains("Agents: agent-0 (read-only), agent-1 (read-only), and 4 more"));
        assert!(section.contains("more; the user can list them with `/agent`."));
        assert!(!section.contains("agent-5"));
        assert!(section.len() <= guidance_len + 110);

        let starved = roster.render(guidance_len);
        assert!(starved.ends_with("6 agents available; the user can list them with `/agent`."));
    }

    #[test]
    fn long_descriptions_are_bounded_on_a_char_boundary() {
        let long = "é".repeat(400);
        let roster = SubagentRoster::for_root(vec![entry("wide", &long, true)], &limits(3, 1, true)).expect("roster");
        let section = roster.render(usize::MAX);

        let line = section.lines().find(|line| line.starts_with("- wide:")).expect("entry line");
        assert!(line.len() < MAX_DESCRIPTION_BYTES + 40);
        assert!(line.ends_with("... (read-only)"));
    }
}
