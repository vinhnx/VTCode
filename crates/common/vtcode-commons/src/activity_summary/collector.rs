//! Collects [`ActivityFacts`] from calls, so every surface counts alike.
//!
//! Files count once by identity: repeated reads or edits of one file are one
//! file, and a file created and then edited is a created file.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use super::{ActivityFacts, FileTally, is_test_command};

/// What one call did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallActivity<'a> {
    /// A command, with its text when known.
    Command(Option<Cow<'a, str>>),
    /// An edit whose changed files are not known otherwise.
    Edit(NamedEdit<'a>),
    /// An edit already reported through [`ActivityCollector::changed_file`].
    RecordedEdit,
    /// A read of the file with this identity, normally its path.
    Read(Cow<'a, str>),
    Search,
    TaskUpdate,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedEdit<'a> {
    /// Identity of the edited file: its path, or the call when no file is known.
    pub key: Cow<'a, str>,
    /// Name to show when it is the only edited file.
    pub name: Option<String>,
    /// Added and deleted lines, when known.
    pub lines: Option<(u64, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallOutcome {
    Succeeded,
    Failed,
    Interrupted,
}

/// What finally happened to a changed file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileFate {
    Created,
    Updated,
    Deleted,
}

#[derive(Clone, Debug, Default)]
pub struct ActivityCollector<'a> {
    /// Counts that need no identity. File tallies stay empty until `facts`.
    facts: ActivityFacts,
    changed: HashMap<Cow<'a, str>, FileFate>,
    /// Edits whose change was not recorded, with the file's name.
    unrecorded: HashMap<Cow<'a, str>, Option<String>>,
    read: HashSet<Cow<'a, str>>,
    editing: HashMap<Cow<'a, str>, Option<String>>,
    reading: HashSet<Cow<'a, str>>,
    lines: (u64, u64),
    unknown_lines: bool,
}

impl<'a> ActivityCollector<'a> {
    /// Add a call that returned.
    pub fn finished(&mut self, activity: CallActivity<'a>, outcome: CallOutcome) {
        let failed = outcome == CallOutcome::Failed;
        let interrupted = outcome == CallOutcome::Interrupted;
        self.facts.interrupted += usize::from(interrupted);
        if let CallActivity::Command(text) = &activity {
            self.facts.commands += 1;
            if !interrupted && text.as_deref().is_some_and(is_test_command) {
                // The run that failed last is reported by name, not by count.
                self.facts.failed += usize::from(std::mem::replace(&mut self.facts.tests_failed, failed));
                return;
            }
        }
        self.facts.failed += usize::from(failed);
        if failed || interrupted {
            return;
        }
        match activity {
            CallActivity::Command(_) | CallActivity::RecordedEdit => {}
            CallActivity::Edit(edit) => {
                self.changed_lines(edit.lines);
                let _known = self.unrecorded.insert(edit.key, edit.name);
            }
            CallActivity::Read(file) => {
                let _new = self.read.insert(file);
            }
            CallActivity::Search => self.facts.searches += 1,
            CallActivity::TaskUpdate => self.facts.task_updates += 1,
            CallActivity::Other => self.facts.other_tools += 1,
        }
    }

    /// Add a call that still works.
    pub fn running(&mut self, activity: CallActivity<'a>) {
        let live = &mut self.facts.live;
        match activity {
            CallActivity::Command(_) => live.commands += 1,
            CallActivity::Edit(edit) => {
                let _known = self.editing.insert(edit.key, edit.name);
            }
            CallActivity::Read(file) => {
                let _new = self.reading.insert(file);
            }
            CallActivity::Search => live.searches += 1,
            CallActivity::RecordedEdit | CallActivity::TaskUpdate | CallActivity::Other => live.other_tools += 1,
        }
    }

    /// Add a command that outlived its call and still runs.
    pub fn running_in_background(&mut self) {
        self.facts.live.background_commands += 1;
    }

    /// Add a call that waits for the user.
    pub fn awaiting_approval(&mut self) {
        self.facts.live.awaiting_approval += 1;
    }

    pub fn compacted(&mut self) {
        self.facts.compactions += 1;
    }

    /// Add one file of a recorded change.
    pub fn changed_file(&mut self, path: impl Into<Cow<'a, str>>, fate: FileFate) {
        let _fate = self
            .changed
            .entry(path.into())
            .and_modify(|known| {
                *known = match (*known, fate) {
                    (_, FileFate::Deleted) => FileFate::Deleted,
                    // Edits after the creation still leave a new file.
                    (FileFate::Created, _) => FileFate::Created,
                    _ => FileFate::Updated,
                };
            })
            .or_insert(fate);
    }

    /// Add the lines of one change. `None` makes the totals unknown.
    pub fn changed_lines(&mut self, lines: Option<(u64, u64)>) {
        match lines {
            Some((added, deleted)) => {
                self.lines = (self.lines.0.saturating_add(added), self.lines.1.saturating_add(deleted));
            }
            None => self.unknown_lines = true,
        }
    }

    /// Added and deleted lines over every edit. `None` when nothing changed or
    /// one edit has no counts.
    #[must_use]
    pub fn change_totals(&self) -> Option<(u64, u64)> {
        let touched = !self.changed.is_empty() || !self.unrecorded.is_empty();
        (touched && !self.unknown_lines).then_some(self.lines)
    }

    #[must_use]
    pub fn facts(&self) -> ActivityFacts {
        let mut facts = self.facts.clone();
        // An edit of a changed file without a change adds nothing to it.
        let mut edited: Vec<Option<String>> = self
            .unrecorded
            .iter()
            .filter(|(path, _)| !self.changed.contains_key(*path))
            .map(|(_, name)| name.clone())
            .collect();
        for (path, fate) in &self.changed {
            match fate {
                FileFate::Created => facts.created += 1,
                FileFate::Deleted => facts.deleted += 1,
                FileFate::Updated => edited.push(Some(file_name(path))),
            }
        }
        facts.edited = tally(edited.into_iter());
        facts.read = tally(self.read.iter().map(|path| Some(file_name(path))));
        facts.live.editing = tally(self.editing.values().cloned());
        facts.live.reading = tally(self.reading.iter().map(|path| Some(file_name(path))));
        facts
    }
}

fn tally(names: impl ExactSizeIterator<Item = Option<String>>) -> FileTally {
    let count = names.len();
    FileTally {
        count,
        sole_name: names.last().flatten().filter(|_| count == 1),
    }
}

fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sentence(collector: &ActivityCollector<'_>) -> String {
        collector.facts().sentence().unwrap_or_default()
    }

    fn edit(key: &'static str, lines: Option<(u64, u64)>) -> CallActivity<'static> {
        CallActivity::Edit(NamedEdit { key: key.into(), name: Some(file_name(key)), lines })
    }

    #[test]
    fn repeated_calls_on_one_file_count_it_once() {
        let mut calls = ActivityCollector::default();
        for file in ["src/a.rs", "src/a.rs", "tests/a.rs"] {
            calls.finished(CallActivity::Read(file.into()), CallOutcome::Succeeded);
        }
        calls.finished(CallActivity::Search, CallOutcome::Succeeded);
        calls.finished(CallActivity::Command(Some("ls".into())), CallOutcome::Succeeded);
        assert_eq!(sentence(&calls), "Ran a command, read 2 files, searched once");
        assert_eq!(calls.change_totals(), None);
    }

    #[test]
    fn a_created_file_stays_created_through_later_edits() {
        let mut calls = ActivityCollector::default();
        calls.changed_file("src/a.rs", FileFate::Created);
        calls.changed_lines(Some((10, 0)));
        calls.finished(CallActivity::RecordedEdit, CallOutcome::Succeeded);
        calls.finished(edit("src/a.rs", Some((2, 1))), CallOutcome::Succeeded);
        assert_eq!(sentence(&calls), "Created a file");
        assert_eq!(calls.change_totals(), Some((12, 1)));
        calls.finished(edit("src/b.rs", None), CallOutcome::Succeeded);
        assert_eq!(sentence(&calls), "Edited b.rs, created a file");
        assert_eq!(calls.change_totals(), None, "one unknown count hides the totals");
    }

    #[test]
    fn a_failed_test_run_is_named_until_tests_pass() {
        let mut calls = ActivityCollector::default();
        let test = || CallActivity::Command(Some("cargo test".into()));
        calls.finished(test(), CallOutcome::Failed);
        assert!(calls.facts().tests_failed);
        assert_eq!(calls.facts().failed, 0);
        calls.finished(CallActivity::Read("a.rs".into()), CallOutcome::Failed);
        calls.finished(test(), CallOutcome::Succeeded);
        assert!(!calls.facts().tests_failed);
        assert_eq!(sentence(&calls), "Ran 2 commands, 2 failed");
    }

    #[test]
    fn a_background_command_is_told_apart_from_the_one_in_front() {
        let mut calls = ActivityCollector::default();
        calls.running_in_background();
        assert_eq!(sentence(&calls), "Running a command in background");
        calls.running(CallActivity::Command(None));
        assert_eq!(sentence(&calls), "Running a command, 1 in background");
        assert!(calls.facts().live.is_working());
    }
}
