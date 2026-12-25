//! One plain sentence for a run of tool activity ("Edited 2 files, ran a command").
//!
//! Surfaces feed their calls to an [`ActivityCollector`] and render the sentence
//! of its [`ActivityFacts`]; counting and wording live here so the terminal and
//! the desktop app cannot drift. Work in progress leads, in the present tense, so the verb beside a
//! spinner is always the one that is happening. The other clauses keep one
//! fixed order. Text only: the caller owns color, counts and layout.

mod category;
mod collector;

pub use category::ToolCategory;
pub use collector::{ActivityCollector, CallActivity, CallOutcome, FileFate, NamedEdit};

use crate::tool_headlines::IN_BACKGROUND;

/// Verb of a command that returned, and of one that still runs.
pub const RAN: &str = "Ran";
pub const RUNNING: &str = "Running";

/// Shown beside the sentence when [`ActivityFacts::tests_failed`] is set.
pub const TESTS_FAILED: &str = "Tests failed";

/// Distinct files behind one verb.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileTally {
    pub count: usize,
    /// Display name of the file when it is the only one.
    pub sole_name: Option<String>,
}

impl FileTally {
    fn describe(&self) -> String {
        self.sole_name.clone().unwrap_or_else(|| counted(self.count, "file"))
    }
}

/// Calls that have not finished.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveActivity {
    pub editing: FileTally,
    pub commands: usize,
    /// Commands that outlived their call.
    pub background_commands: usize,
    pub reading: FileTally,
    pub searches: usize,
    pub other_tools: usize,
    pub awaiting_approval: usize,
}

/// What a run of tool calls did. A call that failed counts as failed only,
/// except a command, which ran either way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActivityFacts {
    pub live: LiveActivity,
    pub edited: FileTally,
    pub created: usize,
    pub deleted: usize,
    pub commands: usize,
    pub read: FileTally,
    pub searches: usize,
    pub task_updates: usize,
    pub other_tools: usize,
    pub compactions: usize,
    pub interrupted: usize,
    /// Failures other than the test run that `tests_failed` reports.
    pub failed: usize,
    /// The newest test command failed.
    pub tests_failed: bool,
}

impl ActivityFacts {
    /// The summary sentence, or `None` when there is nothing to report.
    #[must_use]
    pub fn sentence(&self) -> Option<String> {
        let mut clauses = self.live.clauses();
        let mut push = |count: usize, clause: &dyn Fn() -> String| {
            if count > 0 {
                clauses.push(clause());
            }
        };
        push(self.edited.count, &|| format!("edited {}", self.edited.describe()));
        push(self.created, &|| format!("created {}", counted(self.created, "file")));
        push(self.deleted, &|| format!("deleted {}", counted(self.deleted, "file")));
        push(self.commands, &|| format!("ran {}", counted(self.commands, "command")));
        push(self.read.count, &|| format!("read {}", counted(self.read.count, "file")));
        push(self.searches, &|| match self.searches {
            1 => "searched once".to_owned(),
            count => format!("searched {count} times"),
        });
        push(self.task_updates, &|| "updated tasks".to_owned());
        push(self.other_tools, &|| format!("used {}", counted(self.other_tools, "tool")));
        push(self.compactions, &|| "compacted the session".to_owned());
        // An outcome alone has no earlier clause to say what it counts.
        let outcome_only = clauses.is_empty() && (self.interrupted == 0 || self.failed == 0);
        for (count, outcome) in [(self.interrupted, "interrupted"), (self.failed, "failed")] {
            if count > 0 {
                clauses.push(if outcome_only {
                    format!("{count} {} {outcome}", if count == 1 { "action" } else { "actions" })
                } else {
                    format!("{count} {outcome}")
                });
            }
        }
        // Reading was the whole job, so the file itself is the news.
        if let ([_], Some(name)) = (clauses.as_slice(), self.read.sole_name.as_deref())
            && self.read.count == 1
        {
            return Some(format!("Read {name}"));
        }
        let sentence = clauses.join(", ");
        let first = sentence.chars().next()?;
        Some(first.to_uppercase().chain(sentence.chars().skip(1)).collect())
    }
}

impl LiveActivity {
    /// Whether any call is working now. One that waits for the user is not.
    #[must_use]
    pub fn is_working(&self) -> bool {
        self.editing.count > 0
            || self.commands > 0
            || self.background_commands > 0
            || self.reading.count > 0
            || self.searches > 0
            || self.other_tools > 0
    }

    fn clauses(&self) -> Vec<String> {
        let mut clauses = Vec::new();
        if self.editing.count > 0 {
            clauses.push(format!("editing {}", self.editing.describe()));
        }
        if self.commands > 0 {
            clauses.push(format!("running {}", counted(self.commands, "command")));
        }
        match (self.background_commands, self.commands) {
            (0, _) => {}
            (count, 0) => clauses.push(format!("running {} {IN_BACKGROUND}", counted(count, "command"))),
            (count, _) => clauses.push(format!("{count} {IN_BACKGROUND}")),
        }
        if self.reading.count > 0 {
            clauses.push(format!("reading {}", self.reading.describe()));
        }
        if self.searches > 0 {
            clauses.push("searching".to_owned());
        }
        if self.other_tools > 0 {
            clauses.push(format!("using {}", counted(self.other_tools, "tool")));
        }
        match self.awaiting_approval {
            0 => {}
            1 => clauses.push("waiting for approval".to_owned()),
            count => clauses.push(format!("{count} waiting for approval")),
        }
        clauses
    }
}

/// `a file`, `4 files`.
pub(crate) fn counted(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("a {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// Present tense of the verb that leads a tool title, for a call that still
/// runs ("Ran cargo test" while it is "Running cargo test"). `None` for a word
/// that is not one of the title verbs.
#[must_use]
pub fn live_verb(verb: &str) -> Option<&'static str> {
    Some(match verb {
        RAN | "Run" => RUNNING,
        "Edited" | "Edit" => "Editing",
        "Created" | "Create" => "Creating",
        "Wrote" | "Write" => "Writing",
        "Deleted" | "Delete" => "Deleting",
        "Read" => "Reading",
        "List" => "Listing",
        "Find" => "Finding",
        "Search" => "Searching",
        "Fetch" => "Fetching",
        "Updated" | "Update" => "Updating",
        "Use" => "Using",
        "Wait" => "Waiting",
        _ => return None,
    })
}

/// Base form of a past-tense title verb, for a call that has not happened
/// ("Edit main.rs" when the edit failed).
#[must_use]
pub fn attempted_verb(verb: &str) -> Option<&'static str> {
    Some(match verb {
        RAN => "Run",
        "Edited" => "Edit",
        "Created" => "Create",
        "Wrote" => "Write",
        "Deleted" => "Delete",
        "Updated" => "Update",
        _ => return None,
    })
}

/// Whether the exit status of `command` reports a test run. Every step must be
/// a test, because a chain has one exit code and cannot say which step failed.
/// A pipeline exits with the status of its last program, so `cargo test | tail`
/// says nothing about the tests unless `pipefail` is set.
#[must_use]
pub fn is_test_command(command: &str) -> bool {
    let mut steps = shell_steps(command);
    let pipefail = steps.first().is_some_and(Step::sets_pipefail);
    steps.retain(Step::is_main);
    !steps.is_empty()
        && steps.iter().all(|step| {
            (pipefail || step.pipeline.len() == 1) && step.pipeline.first().is_some_and(|words| runs_tests(words))
        })
}

/// Whether `command` is one content search, whose exit code 1 means that
/// nothing matched.
#[must_use]
pub fn is_search_command(command: &str) -> bool {
    let mut steps = shell_steps(command);
    steps.retain(Step::is_main);
    let [step] = steps.as_slice() else { return false };
    let [words] = step.pipeline.as_slice() else {
        return false;
    };
    let mut words = program_words(words);
    match words.next() {
        Some("rg" | "grep" | "egrep" | "fgrep") => true,
        Some("git") => words.next() == Some("grep"),
        _ => false,
    }
}

/// One step of a command chain: the words of each program in its pipeline.
#[derive(Default)]
struct Step {
    pipeline: Vec<Vec<String>>,
}

impl Step {
    fn sets_pipefail(&self) -> bool {
        self.pipeline
            .iter()
            .any(|words| program_words(words).next() == Some("set") && words.iter().any(|word| word == "pipefail"))
    }

    /// Whether the step does more than prepare the shell.
    fn is_main(&self) -> bool {
        let mut programs = self.pipeline.iter().filter_map(|words| program_words(words).next()).peekable();
        programs.peek().is_some() && !programs.all(|program| matches!(program, "cd" | "export" | "set" | "source"))
    }
}

/// Steps of a shell command. Reads quotes and separators, which is all that
/// classification needs.
fn shell_steps(command: &str) -> Vec<Step> {
    let mut steps = vec![Step { pipeline: vec![Vec::new()] }];
    let mut word = String::new();
    let mut quote = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(open), _) if c == open => quote = None,
            (Some('"') | None, '\\') => word.extend(chars.next()),
            (Some(_), _) => word.push(c),
            (None, '\'' | '"') => quote = Some(c),
            (None, '&') if word.ends_with('>') || chars.peek() == Some(&'>') => word.push(c),
            (None, _) if c.is_whitespace() || matches!(c, ';' | '&' | '|') => {
                if let Some(words) = steps.last_mut().and_then(|step| step.pipeline.last_mut())
                    && !word.is_empty()
                {
                    words.push(std::mem::take(&mut word));
                }
                if c == '|' && chars.peek() != Some(&'|') {
                    if let Some(step) = steps.last_mut() {
                        step.pipeline.push(Vec::new());
                    }
                } else if matches!(c, ';' | '&' | '|' | '\n') {
                    let _second = chars.next_if_eq(&c);
                    steps.push(Step { pipeline: vec![Vec::new()] });
                }
            }
            (None, _) => word.push(c),
        }
    }
    if let Some(words) = steps.last_mut().and_then(|step| step.pipeline.last_mut())
        && !word.is_empty()
    {
        words.push(word);
    }
    steps
}

/// Words from the program on, without leading `NAME=value` assignments and
/// with the program reduced to its file name.
fn program_words(words: &[String]) -> impl Iterator<Item = &str> {
    words
        .iter()
        .map(String::as_str)
        .skip_while(|word| {
            word.split_once('=').is_some_and(|(name, _)| {
                !name.is_empty() && name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
            })
        })
        .enumerate()
        .map(|(index, word)| {
            if index == 0 {
                word.rsplit('/').next().unwrap_or(word)
            } else {
                word
            }
        })
}

fn runs_tests(words: &[String]) -> bool {
    let mut words = program_words(words).peekable();
    if words.next_if_eq(&"uv").is_some() && words.next() != Some("run") {
        return false;
    }
    let Some(program) = words.next() else { return false };
    let mut arguments = words.filter(|word| !word.starts_with(['-', '+']));
    match program {
        "pytest" => true,
        "go" => arguments.next() == Some("test"),
        "cargo" => match arguments.next() {
            Some("test" | "t") => true,
            Some("nextest") => matches!(arguments.next(), Some("run" | "r")),
            _ => false,
        },
        // `python -m pytest`: the module name follows the flag.
        "python" | "python3" => arguments.next() == Some("pytest"),
        "npm" | "pnpm" | "yarn" | "bun" => match arguments.next() {
            Some("test") => true,
            Some("run") => arguments.next() == Some("test"),
            _ => false,
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(count: usize) -> FileTally {
        FileTally { count, sole_name: None }
    }

    fn named(name: &str) -> FileTally {
        FileTally { count: 1, sole_name: Some(name.into()) }
    }

    fn sentence(facts: ActivityFacts) -> String {
        facts.sentence().unwrap_or_default()
    }

    #[test]
    fn sentences_read_like_prose() {
        let edits = ActivityFacts {
            edited: files(12),
            commands: 10,
            failed: 1,
            ..Default::default()
        };
        assert_eq!(sentence(edits), "Edited 12 files, ran 10 commands, 1 failed");
        let named_edit = ActivityFacts {
            edited: named("onboarding.rs"),
            commands: 1,
            read: named("lib.rs"),
            ..Default::default()
        };
        assert_eq!(sentence(named_edit), "Edited onboarding.rs, ran a command, read a file");
        let live = ActivityFacts {
            edited: files(2),
            live: LiveActivity { commands: 1, ..Default::default() },
            ..Default::default()
        };
        assert_eq!(sentence(live), "Running a command, edited 2 files");
        let compacted = ActivityFacts {
            edited: files(12),
            commands: 10,
            compactions: 1,
            ..Default::default()
        };
        assert_eq!(sentence(compacted), "Edited 12 files, ran 10 commands, compacted the session");
    }

    #[test]
    fn every_clause_keeps_its_place() {
        let all = ActivityFacts {
            live: LiveActivity {
                editing: named("lib.rs"),
                commands: 2,
                background_commands: 0,
                reading: files(3),
                searches: 2,
                other_tools: 1,
                awaiting_approval: 1,
            },
            edited: files(2),
            created: 1,
            deleted: 3,
            commands: 1,
            read: files(4),
            searches: 1,
            task_updates: 5,
            other_tools: 2,
            compactions: 1,
            interrupted: 1,
            failed: 2,
            tests_failed: true,
        };
        assert_eq!(
            sentence(all),
            "Editing lib.rs, running 2 commands, reading 3 files, searching, using a tool, waiting for approval, \
             edited 2 files, created a file, deleted 3 files, ran a command, read 4 files, searched once, \
             updated tasks, used 2 tools, compacted the session, 1 interrupted, 2 failed"
        );
    }

    #[test]
    fn a_sole_read_file_is_named_only_when_reading_is_all_that_happened() {
        let only = ActivityFacts { read: named("lib.rs"), ..Default::default() };
        assert_eq!(sentence(only), "Read lib.rs");
        let with_search = ActivityFacts {
            read: named("lib.rs"),
            searches: 3,
            ..Default::default()
        };
        assert_eq!(sentence(with_search), "Read a file, searched 3 times");
    }

    #[test]
    fn a_lone_outcome_still_names_its_subject() {
        assert_eq!(sentence(ActivityFacts { failed: 1, ..Default::default() }), "1 action failed");
        assert_eq!(sentence(ActivityFacts { failed: 2, ..Default::default() }), "2 actions failed");
        assert_eq!(sentence(ActivityFacts { interrupted: 1, ..Default::default() }), "1 action interrupted");
        let waiting = LiveActivity { awaiting_approval: 2, ..Default::default() };
        assert!(!waiting.is_working());
        assert!(LiveActivity { commands: 1, ..waiting.clone() }.is_working());
        assert_eq!(sentence(ActivityFacts { live: waiting, ..Default::default() }), "2 waiting for approval");
        assert_eq!(ActivityFacts::default().sentence(), None);
    }

    #[test]
    fn live_titles_use_the_present_tense() {
        assert_eq!(live_verb("Ran"), Some("Running"));
        assert_eq!(live_verb("Edited"), Some("Editing"));
        assert_eq!(live_verb("Read"), Some("Reading"));
        assert_eq!(live_verb("MCP"), None);
        assert_eq!(attempted_verb("Edited"), Some("Edit"));
        assert_eq!(attempted_verb("Read"), None);
    }

    #[test]
    fn test_commands_are_recognized_by_program() {
        for command in [
            "cargo test",
            "cargo +nightly test -p a",
            "cargo --locked test",
            "cargo nextest run --locked -E 'test(a) && test(b)'",
            "RUST_LOG=debug cargo test",
            "cd crates/a && cargo test",
            "cargo test -p a && cargo test -p b",
            "cargo test 2>&1",
            "set -o pipefail && cargo test 2>&1 | tail -40",
            "set -euo pipefail; cargo test | tee log",
            "go test ./...",
            "pytest -q",
            "python3 -m pytest",
            "uv run pytest",
            "/usr/bin/pytest",
            "npm test",
            "npm run test",
            "pnpm test",
            "yarn test",
            "bun test",
        ] {
            assert!(is_test_command(command), "{command}");
        }
        for command in [
            "cargo test 2>&1 | tail -40",
            "set -e; cargo test | tail -40",
            "",
            "cargo build",
            "cargo run -- test",
            "cargo nextest list",
            "echo cargo test",
            "git commit -m 'x; cargo test'",
            // One exit code cannot say which part failed.
            "cargo fmt && cargo test",
            "cargo test; echo done",
            "cat log | cargo test",
            "npm install",
            "npm run test-data",
            "go build test",
            "python3 pytest_helper.py",
            "cd crates/a",
        ] {
            assert!(!is_test_command(command), "{command}");
        }
    }

    #[test]
    fn only_a_single_search_owns_its_exit_code() {
        for command in [
            "rg TODO src",
            "grep -rn 'a && b' .",
            "git grep foo",
            "cd src && rg foo",
            "/usr/bin/grep x y",
        ] {
            assert!(is_search_command(command), "{command}");
        }
        for command in ["", "rg foo && make", "rg foo | wc -l", "echo rg", "git log", "cd src"] {
            assert!(!is_search_command(command), "{command}");
        }
    }
}
