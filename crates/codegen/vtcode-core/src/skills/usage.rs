//! Per-session record of skill activations and runs, shown by `/skills doctor`.

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;
use vtcode_skills::types::SkillVariety;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillUsage {
    pub(crate) kind: SkillVariety,
    pub(crate) runs: u64,
    pub(crate) successes: u64,
    total_ms: u128,
    last_used: DateTime<Utc>,
}

#[derive(Debug, Default)]
struct Log {
    removed: u64,
    active: BTreeMap<String, SkillUsage>,
}

#[derive(Debug, Default)]
pub struct SkillUsageLog(Mutex<Log>);

impl SkillUsageLog {
    /// Start tracking a skill. A skill that is already tracked keeps its history.
    pub fn record_activated(&self, name: &str, kind: SkillVariety) {
        self.0.lock().active.entry(name.to_owned()).or_insert_with(|| SkillUsage {
            kind,
            runs: 0,
            successes: 0,
            total_ms: 0,
            last_used: Utc::now(),
        });
    }

    pub(crate) fn record_removed(&self, name: &str) {
        let mut log = self.0.lock();
        if log.active.remove(name).is_some() {
            log.removed += 1;
        }
    }

    pub fn record_run(&self, name: &str, elapsed: Duration, success: bool) {
        if let Some(usage) = self.0.lock().active.get_mut(name) {
            usage.runs += 1;
            usage.successes += u64::from(success);
            usage.total_ms += elapsed.as_millis();
            usage.last_used = Utc::now();
        }
    }

    #[cfg(test)]
    pub(crate) fn usage(&self, name: &str) -> Option<SkillUsage> {
        self.0.lock().active.get(name).cloned()
    }

    /// Plain-text report: one row per skill, then the skills below half of the
    /// mean usage as prune-or-merge candidates.
    #[must_use]
    pub fn report(&self) -> String {
        let log = self.0.lock();
        if log.active.is_empty() {
            return "No skills tracked yet this session.".to_string();
        }
        let active = log.active.len() as u64;
        let runs: u64 = log.active.values().map(|usage| usage.runs).sum();
        let mut report = format!(
            "Skill health: {active} active, {} removed ({} total) | {runs} executions | reuse ratio {:.1}\n\
             name | kind | execs | success | avg ms | last used\n",
            log.removed,
            active + log.removed,
            runs as f64 / active as f64,
        );
        for (name, usage) in &log.active {
            let _ = writeln!(
                report,
                "{name} | {} | {} | {:.0}% | {} | {}",
                usage.kind.as_str(),
                usage.runs,
                usage.successes as f64 * 100.0 / usage.runs.max(1) as f64,
                usage.total_ms / u128::from(usage.runs.max(1)),
                usage.last_used.format("%Y-%m-%d %H:%M:%S UTC")
            );
        }
        let quiet: Vec<_> = log.active.iter().filter(|(_, usage)| usage.runs * 2 * active < runs).collect();
        if quiet.is_empty() {
            report.push_str("Underutilized: none.");
        } else {
            report.push_str("Underutilized (below 50% of mean usage) - prune or merge candidates:\n");
            for (name, usage) in quiet {
                let _ = writeln!(report, "- {name} ({} execs)", usage.runs);
            }
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Duration = Duration::from_millis(100);

    #[test]
    fn repeated_activation_keeps_history() {
        let log = SkillUsageLog::default();
        log.record_activated("alpha", SkillVariety::AgentSkill);
        log.record_run("alpha", STEP, true);
        log.record_run("alpha", STEP, false);
        log.record_activated("alpha", SkillVariety::BuiltIn);

        let usage = log.usage("alpha").expect("tracked");
        assert_eq!((usage.kind, usage.runs, usage.successes), (SkillVariety::AgentSkill, 2, 1));
    }

    #[test]
    fn removal_forgets_the_skill_but_counts_it() {
        let log = SkillUsageLog::default();
        log.record_activated("gone", SkillVariety::AgentSkill);
        log.record_activated("kept", SkillVariety::AgentSkill);
        log.record_removed("gone");
        log.record_removed("never-tracked");

        assert_eq!(log.usage("gone"), None);
        assert!(log.report().contains("1 active, 1 removed (2 total)"), "{}", log.report());
    }

    #[test]
    fn report_without_skills_says_so() {
        assert_eq!(SkillUsageLog::default().report(), "No skills tracked yet this session.");
    }

    #[test]
    fn report_sorts_rows_and_flags_only_the_quiet_skill() {
        let log = SkillUsageLog::default();
        log.record_activated("quiet", SkillVariety::BuiltIn);
        log.record_activated("busy", SkillVariety::AgentSkill);
        for _ in 0..10 {
            log.record_run("busy", STEP, true);
        }
        log.record_run("busy", STEP, false);
        log.record_run("quiet", STEP / 2, true);

        let report = log.report();
        assert!(report.contains("2 active") && report.contains("12 executions"), "{report}");
        // busy 10/11 rounds to 91%, quiet 1/1 is 100%.
        let busy = report.find("busy | agent_skill | 11 | 91% | 100 |").expect("busy row");
        let quiet = report.find("quiet | built_in | 1 | 100% | 50 |").expect("quiet row");
        assert!(busy < quiet, "{report}");
        assert!(report.contains("- quiet (1 execs)") && !report.contains("- busy ("), "{report}");
    }

    #[test]
    fn report_without_runs_names_no_candidates() {
        let log = SkillUsageLog::default();
        log.record_activated("idle", SkillVariety::AgentSkill);

        let report = log.report();
        assert!(report.contains("idle | agent_skill | 0 | 0% | 0 |"), "{report}");
        assert!(report.contains("Underutilized: none."), "{report}");
    }
}
