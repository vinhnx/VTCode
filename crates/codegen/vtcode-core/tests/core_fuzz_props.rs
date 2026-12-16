#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use proptest::prelude::*;
use vtcode_core::command_safety::dangerous_commands::command_might_be_dangerous;
use vtcode_core::command_safety::shell_parser::parse_shell_commands;
use vtcode_core::exec_policy::{Decision, Policy, PrefixRule, RuleMatch};
use vtcode_core::tools::validation::paths::{validate_non_root_listing_path, validate_path_safety};

fn to_strings(args: Vec<String>) -> Vec<String> {
    args
}

proptest! {
    /// Fuzz: `command_might_be_dangerous` must never panic on any input
    #[test]
    fn fuzz_dangerous_commands_never_panics(
        cmd0 in ".{0,64}",
        cmd1 in ".{0,64}",
        cmd2 in ".{0,64}",
        cmd3 in ".{0,64}",
        cmd4 in ".{0,64}",
    ) {
        let command = to_strings(vec![cmd0, cmd1, cmd2, cmd3, cmd4]);
        // Must not panic regardless of input
        let _dangerous = command_might_be_dangerous(&command);
    }
}

proptest! {
    /// Fuzz: `command_might_be_dangerous` with variable-length commands
    #[test]
    fn fuzz_dangerous_commands_variable_length(
        args in prop::collection::vec("\\PC{0,32}", 0..10),
    ) {
        let command = to_strings(args);
        let _dangerous = command_might_be_dangerous(&command);
    }
}

proptest! {
    /// Fuzz: `parse_shell_commands` must never panic on any input
    #[test]
    fn fuzz_shell_parser_never_panics(
        script in "\\PC{0,512}",
    ) {
        let _parsed_commands = parse_shell_commands(&script);
    }
}

proptest! {
    /// Fuzz: `PrefixRule::matches` must never panic
    #[test]
    fn fuzz_prefix_rule_matches_never_panics(
        pattern_len in 0usize..5,
        pattern_words in prop::collection::vec("\\PC{0,16}", 0..5),
        command_words in prop::collection::vec("\\PC{0,16}", 0..8),
    ) {
        let pattern: Vec<String> = pattern_words.into_iter().take(pattern_len).collect();
        let rule = PrefixRule::new(pattern, Decision::Allow);
        let _matches = rule.matches(&command_words.to_vec());
    }
}

fn token_strategy() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("git".to_string()),
        Just("push".to_string()),
        Just("status".to_string()),
        Just(String::new()),
    ]
}

fn decision_strategy() -> impl Strategy<Value = Decision> {
    prop_oneof![Just(Decision::Allow), Just(Decision::Prompt), Just(Decision::Forbidden)]
}

proptest! {
    /// Oracle: `Policy::check` returns the first matching rule's decision
    /// (insertion order, first match wins), else heuristics `Prompt`.
    /// The expected value is derived directly from the documented contract
    /// over the generated patterns, independent of `PrefixRule::matches`.
    /// Distinct tokens keep the check order-sensitive: a transposed pattern
    /// or command must not match, unlike the old identical-`"test"` fixtures.
    #[test]
    fn prop_policy_check_first_match_wins(
        rules in prop::collection::vec(
            (prop::collection::vec(token_strategy(), 1..=3), decision_strategy()),
            0..6,
        ),
        command in prop::collection::vec(token_strategy(), 0..6),
    ) {
        let mut policy = Policy::empty();
        for (pattern, decision) in &rules {
            policy.add_prefix_rule(pattern, *decision).expect("non-empty pattern inserts");
        }
        let expected = rules
            .iter()
            .find(|(pattern, _)| command.get(..pattern.len()) == Some(pattern.as_slice()))
            .map_or((Decision::Prompt, false), |(_, decision)| (*decision, true));
        let actual = policy.check(&command);
        prop_assert_eq!(actual.decision(), expected.0);
        prop_assert_eq!(matches!(actual, RuleMatch::PrefixRuleMatch { .. }), expected.1);

        // Zero-token patterns are rejected without changing the policy.
        prop_assert!(policy.add_prefix_rule(&[], Decision::Allow).is_err());
        prop_assert_eq!(policy.check(&command), actual);
    }
}

proptest! {
    /// Fuzz: `validate_path_safety` must never panic on any input
    #[test]
    fn fuzz_path_validation_never_panics(
        path in "\\PC{0,256}",
    ) {
        let _validation = validate_path_safety(&path);
    }
}

proptest! {
    /// Fuzz: `validate_non_root_listing_path` must never panic
    #[test]
    fn fuzz_non_root_listing_path_never_panics(
        path in "\\PC{0,128}",
    ) {
        if !path.is_empty() {
            let _validation = validate_non_root_listing_path(Some(&path));
        }
        let _validation = validate_non_root_listing_path(None);
    }
}

proptest! {
    /// Fuzz: `Policy::check_multiple` must never panic with arbitrary rule sets
    #[test]
    fn fuzz_policy_check_multiple_never_panics(
        pattern_count in 0usize..8,
        command_count in 0usize..6,
        command_word_count in 0usize..5,
    ) {
        let mut policy = Policy::empty();
        for _ in 0..pattern_count {
            let pat_len = 1 + (pattern_count % 3);
            let pat: Vec<String> = (0..pat_len).map(|i| format!("cmd{i}")).collect();
            let dec = match pattern_count % 3 {
                0 => Decision::Allow,
                1 => Decision::Prompt,
                _ => Decision::Forbidden,
            };
            let _rule_result = policy.add_prefix_rule(&pat, dec);
        }

        let cmds: Vec<Vec<String>> = (0..command_count)
            .map(|i| {
                (0..command_word_count).map(|j| format!("arg{}", j + i * 10)).collect()
            })
            .collect();

        let _decisions = policy.check_multiple(cmds.iter(), &|_| Decision::Prompt);
    }
}

proptest! {
    /// Invariant: `PrefixRule::matches` is prefix-only (not substring or suffix)
    #[test]
    fn fuzz_prefix_rule_invariant(command_words in prop::collection::vec("\\PC{1,8}", 1..6)) {
        let empty_rule = PrefixRule::new(vec![], Decision::Allow);
        prop_assert!(!empty_rule.matches(&command_words));

        let rule = PrefixRule::new(
            command_words.iter().take(1).cloned().collect(),
            Decision::Allow,
        );
        prop_assert!(rule.matches(&command_words));
    }
}

proptest! {
    /// Invariant: longer pattern than command never matches
    #[test]
    fn fuzz_prefix_rule_longer_pattern_never_matches(
        pattern in prop::collection::vec("\\PC{1,8}", 2..5),
        cmd_word in "\\PC{1,8}",
    ) {
        let rule = PrefixRule::new(pattern.clone(), Decision::Allow);
        let short_cmd: Vec<String> = vec![cmd_word];
        prop_assert!(!rule.matches(&short_cmd));
    }
}

proptest! {
    /// Asymmetric: `PrefixRule` matching is order-sensitive, not palindromic.
    /// Pattern [a, b] matches [a, b, c] but transposed [b, a, c] and
    /// identical [a, a, a] must not match when a != b.
    #[test]
    fn prop_prefix_rule_order_sensitive_asymmetric(
        first in "[a-z]{1,4}",
        second in "[a-z]{1,4}",
        tail in "[a-z]{1,4}",
    ) {
        prop_assume!(first != second);
        let rule = PrefixRule::new(
            vec![first.clone(), second.clone()],
            Decision::Allow,
        );
        let ordered = vec![first.clone(), second.clone(), tail.clone()];
        let transposed = vec![second.clone(), first.clone(), tail.clone()];
        let identical = vec![first.clone(), first.clone(), first.clone()];
        prop_assert!(rule.matches(&ordered));
        prop_assert!(!rule.matches(&transposed));
        prop_assert!(!rule.matches(&identical));
    }
}

proptest! {
    /// Asymmetric/boundary: shell sequencing preserves order across both sides.
    /// `echo {left} && echo {right}` must parse in order; the transposed
    /// script must parse reversed, never equal when left != right.
    #[test]
    fn prop_shell_sequence_order_asymmetric(
        left in "[a-z]{1,6}",
        right in "[a-z]{1,6}",
    ) {
        prop_assume!(left != right);
        let script = format!("echo {left} && echo {right}");
        let swapped = format!("echo {right} && echo {left}");
        let parsed = parse_shell_commands(&script).expect("structured script parses");
        let parsed_swapped = parse_shell_commands(&swapped).expect("swapped script parses");
        prop_assert_eq!(parsed.len(), 2);
        prop_assert_eq!(parsed[0].last().map(String::as_str), Some(left.as_str()));
        prop_assert_eq!(parsed[1].last().map(String::as_str), Some(right.as_str()));
        prop_assert_ne!(parsed, parsed_swapped);
    }
}

proptest! {
    /// Oracle: `echo m0 && echo m1 && ...` parses to exactly
    /// `[["echo","m0"],["echo","m1"],...]` in order, and reversing the
    /// script reverses the parse. Markers are distinct by construction,
    /// so any reordering or token loss changes the expected value.
    #[test]
    fn prop_shell_sequence_preserves_order_and_tokens(count in 1usize..=6) {
        let markers: Vec<String> = (0..count).map(|i| format!("tok{i}")).collect();
        let join_script = |markers: &[String]| {
            markers.iter().map(|m| format!("echo {m}")).collect::<Vec<_>>().join(" && ")
        };
        let expected: Vec<Vec<String>> =
            markers.iter().map(|m| vec!["echo".to_string(), m.clone()]).collect();

        let parsed = parse_shell_commands(&join_script(&markers)).expect("structured script parses");
        prop_assert_eq!(parsed.clone(), expected.clone());

        let mut reversed_markers = markers.clone();
        reversed_markers.reverse();
        let parsed_reversed =
            parse_shell_commands(&join_script(&reversed_markers)).expect("reversed script parses");
        let mut expected_reversed = expected.clone();
        expected_reversed.reverse();
        prop_assert_eq!(parsed_reversed.clone(), expected_reversed);
        if count > 1 {
            prop_assert_ne!(parsed, parsed_reversed);
        }
    }
}

proptest! {
    /// Oracle: `validate_non_root_listing_path` rejects absent/empty/root
    /// paths and allows `.`, `./`, and any path with a non-empty remainder
    /// after stripping leading `./` and `/`. Segments are concatenated so
    /// repeated-prefix boundaries (`././`, `///`, `/.`) are exercised.
    #[test]
    fn prop_non_root_listing_path_matches_contract(
        segments in prop::collection::vec(prop_oneof![
            Just("".to_string()),
            Just(".".to_string()),
            Just("/".to_string()),
            Just("./".to_string()),
            Just("src".to_string()),
            Just("..".to_string()),
        ], 0..5),
        present in proptest::bool::ANY,
    ) {
        let raw = segments.concat();
        let path = present.then_some(raw.as_str());
        let effective = path.unwrap_or_default();
        let normalized = effective.trim_start_matches("./").trim_start_matches('/');
        let expected_ok = !(normalized.is_empty() && effective != "." && effective != "./");
        prop_assert_eq!(validate_non_root_listing_path(path).is_ok(), expected_ok);
    }
}

proptest! {
    /// Oracle: `validate_path_safety` rejects paths containing `..`, shell
    /// metacharacters, or a component-boundary match against a Unix critical
    /// prefix (`/etc`, `/var`, ...), with `/var/tmp` and `/var/folders`
    /// excepted. Segment tokens hit both boundary sides: `varnish` must
    /// pass where `var` blocks, and a bare `..` substring blocks even inside
    /// a filename (unlike the component-wise relative-path check).
    #[test]
    fn prop_path_safety_matches_contract(
        rooted in proptest::bool::ANY,
        segments in prop::collection::vec(prop_oneof![
            Just("var".to_string()),
            Just("varnish".to_string()),
            Just("etc".to_string()),
            Just("usr".to_string()),
            Just("tmp".to_string()),
            Just("folders".to_string()),
            Just("db".to_string()),
            Just("file.txt".to_string()),
            Just("..".to_string()),
            Just("a..b".to_string()),
            Just("x;y".to_string()),
        ], 1..=4),
    ) {
        let path = format!("{}{}", if rooted { "/" } else { "" }, segments.join("/"));
        let critical = path.starts_with('/')
            && ["/etc", "/usr", "/bin", "/sbin", "/var", "/boot", "/root", "/dev"]
                .iter()
                .any(|prefix| {
                    let var_exception = *prefix == "/var"
                        && (path == "/var/folders"
                            || path.starts_with("/var/folders/")
                            || path == "/var/tmp"
                            || path.starts_with("/var/tmp/"));
                    !var_exception
                        && (path == *prefix
                            || path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/')))
                });
        let expected_ok = !path.contains("..")
            && !path.bytes().any(|b| b"$`|;&\n\r><\0".contains(&b))
            && !critical;
        prop_assert_eq!(validate_path_safety(&path).is_ok(), expected_ok);
    }
}

/// Invariant: `command_might_be_dangerous` with empty command is always safe
#[test]
fn fuzz_empty_command_is_safe() {
    let empty: Vec<String> = vec![];
    assert!(!command_might_be_dangerous(&empty));
}

/// Known invariants for dangerous commands. Only the destructive modes of
/// the guarded git subcommands are preflight-blocked; recoverable forms
/// (`git reset --soft`, `git rm --cached`, `git branch -d`) pass preflight
/// and proceed through normal policy routing.
#[test]
fn fuzz_known_dangerous_commands() {
    let dangerous_cases = vec![
        vec!["git", "reset", "--hard"],
        vec!["git", "reset", "--merge"],
        vec!["git", "reset", "--keep"],
        vec!["git", "rm"],
        vec!["git", "rm", "file.txt"],
        // `--cached` after `--` is a PATH, not the index-only flag.
        vec!["git", "rm", "--", "--cached", "file.txt"],
        vec!["git", "rm", "--ignore-unmatch", "--", "--cached", "file.txt"],
        // Push refspecs after `--` still delete/force remote refs.
        vec!["git", "push", "origin", "--", ":refs/heads/main"],
        vec!["git", "branch", "-D", "feature"],
        vec!["git", "push", "--force"],
        vec!["git", "push", "-f"],
        vec!["git", "clean", "-fdx"],
        vec!["rm", "-f", "file"],
        vec!["rm", "-rf", "/"],
        vec!["mkfs", "/dev/sda"],
        vec!["mkfs.ext4", "/dev/sda1"],
        vec!["dd", "if=/dev/zero", "of=/dev/sda"],
        vec!["shutdown"],
        vec!["sudo", "rm", "-rf", "/"],
    ];
    for cmd in dangerous_cases {
        let command: Vec<String> = cmd.iter().map(|s| s.to_string()).collect();
        assert!(command_might_be_dangerous(&command), "expected dangerous: {cmd:?}");
    }
}

#[test]
fn fuzz_known_safe_commands() {
    let safe_cases = vec![
        vec!["git", "status"],
        vec!["git", "log"],
        vec!["git", "diff"],
        vec!["git", "push", "origin", "main"],
        vec!["git", "checkout", "reset"],
        vec!["git", "reset"],
        vec!["git", "reset", "--soft", "HEAD~1"],
        vec!["git", "rm", "--cached", "file.txt"],
        // Post-`--` tokens are paths/refs for the option-only subcommands.
        vec!["git", "reset", "--", "--hard"],
        vec!["git", "branch", "-d", "feature"],
        vec!["ls", "-la"],
        vec!["echo", "hello"],
        vec!["rm", "file.txt"],
        vec!["cat", "README.md"],
    ];
    for cmd in safe_cases {
        let command: Vec<String> = cmd.iter().map(|s| s.to_string()).collect();
        assert!(!command_might_be_dangerous(&command), "expected safe: {cmd:?}");
    }
}

proptest! {
    /// Independently compare matching semantics, including zero-token and empty-string inputs.
    #[test]
    fn prop_prefix_matching_equivalence(
        pattern in prop::collection::vec(prop_oneof![Just(String::new()), Just("git".into()), Just("push".into())], 0..5),
        command in prop::collection::vec(prop_oneof![Just(String::new()), Just("git".into()), Just("push".into())], 0..7),
    ) {
        let expected = !pattern.is_empty() && command.get(..pattern.len()) == Some(pattern.as_slice());
        prop_assert_eq!(PrefixRule::new(pattern, Decision::Allow).matches(&command), expected);
    }
}
