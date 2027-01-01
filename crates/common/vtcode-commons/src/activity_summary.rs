//! One plain sentence for a run of tool activity ("Ran a command, read 2 files").
//!
//! The clauses keep one fixed order. Text only: the caller owns color, counts
//! and layout.

use std::collections::BTreeSet;

/// Verb of a command that returned, and of one that still runs.
pub const RAN: &str = "Ran";
pub const RUNNING: &str = "Running";

/// Shown beside the sentence when the newest test command failed.
pub const TESTS_FAILED: &str = "Tests failed";

/// What one successful call did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallActivity {
    Command,
    /// A read of the file with this path.
    Read(String),
    Search,
}

/// What a run of successful tool calls did. Repeated reads of one file count
/// once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActivityFacts {
    pub commands: usize,
    pub read: BTreeSet<String>,
    pub searches: usize,
}

impl ActivityFacts {
    pub fn add(&mut self, call: CallActivity) {
        match call {
            CallActivity::Command => self.commands += 1,
            CallActivity::Read(path) => {
                let _new = self.read.insert(path);
            }
            CallActivity::Search => self.searches += 1,
        }
    }

    /// The summary sentence, or `None` when there is nothing to report.
    #[must_use]
    pub(crate) fn sentence(&self) -> Option<String> {
        // Reading was the whole job, so the file itself is the news.
        if let (0, 0, 1, Some(path)) = (self.commands, self.searches, self.read.len(), self.read.first()) {
            return Some(format!("Read {}", path.rsplit(['/', '\\']).next().unwrap_or(path)));
        }
        let clauses = [
            (self.commands, format!("ran {}", counted(self.commands, "command"))),
            (self.read.len(), format!("read {}", counted(self.read.len(), "file"))),
            (
                self.searches,
                match self.searches {
                    1 => "searched once".to_owned(),
                    count => format!("searched {count} times"),
                },
            ),
        ];
        let sentence = clauses
            .into_iter()
            .filter_map(|(count, clause)| (count > 0).then_some(clause))
            .collect::<Vec<_>>()
            .join(", ");
        let first = sentence.chars().next()?;
        Some(first.to_uppercase().chain(sentence.chars().skip(1)).collect())
    }
}

/// `a file`, `4 files`.
fn counted(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("a {noun}")
    } else {
        format!("{count} {noun}s")
    }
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

    fn sentence(calls: &[CallActivity]) -> Option<String> {
        let mut facts = ActivityFacts::default();
        for call in calls {
            facts.add(call.clone());
        }
        facts.sentence()
    }

    #[test]
    fn repeated_reads_of_one_file_count_once() {
        let read = |path: &str| CallActivity::Read(path.into());
        let calls = [
            CallActivity::Search,
            read("src/a.rs"),
            read("src/a.rs"),
            read("tests/a.rs"),
            CallActivity::Command,
        ];
        assert_eq!(sentence(&calls).as_deref(), Some("Ran a command, read 2 files, searched once"));
    }

    #[test]
    fn a_sole_read_file_is_named_only_when_reading_is_all_that_happened() {
        let read = CallActivity::Read("src/lib.rs".into());
        assert_eq!(sentence(&[read.clone(), read.clone()]).as_deref(), Some("Read lib.rs"));
        let searched = [read, CallActivity::Search, CallActivity::Search];
        assert_eq!(sentence(&searched).as_deref(), Some("Read a file, searched 2 times"));
        assert_eq!(sentence(&[]), None);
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
}
