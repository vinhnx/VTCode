//! The patches `vtcode-diff` tests for the terminal, read by the desktop review.

use crate::desktop::view::review_file_load::parse_review;
use gpui_kit::component::diff::DiffSide;
use std::fmt::Write as _;

macro_rules! shared {
    ($name:literal) => {
        include_str!(concat!("../../../../../../common/vtcode-diff/tests/fixtures/", $name))
    };
}

const MULTI_FILE: (&str, &str) = (shared!("multi_file.patch"), shared!("multi_file.expected"));
const RENAME_AND_MODE: (&str, &str) = (shared!("rename_and_mode.patch"), shared!("rename_and_mode.expected"));
const MISSING_FINAL_NEWLINE: (&str, &str) =
    (shared!("missing_final_newline.patch"), shared!("missing_final_newline.expected"));
const BINARY: (&str, &str) = (shared!("binary.patch"), shared!("binary.expected"));
const TRUNCATED: (&str, &str) = (shared!("truncated.patch"), shared!("truncated.expected"));

fn summarize(patch: &str, truncated: bool) -> String {
    let mut out = String::new();
    for file in parse_review(patch, truncated).expect("patch has files to show") {
        writeln!(out, "file {} +{} -{}", file.path(), file.additions(), file.deletions()).expect("write to string");
        for (position, text) in file.source_lines() {
            let side = match position.side() {
                DiffSide::Original => "old",
                DiffSide::Modified => "new",
            };
            writeln!(out, "{side} {} {text}", position.line()).expect("write to string");
        }
    }
    out
}

#[test]
fn review_reads_shared_patches_like_the_terminal() {
    for (patch, expected) in [MULTI_FILE, RENAME_AND_MODE, MISSING_FINAL_NEWLINE, BINARY] {
        assert_eq!(summarize(patch, false), expected);
    }
    for (patch, expected) in [MULTI_FILE, RENAME_AND_MODE, MISSING_FINAL_NEWLINE] {
        assert_eq!(summarize(&patch.replace('\n', "\r\n"), false), expected);
    }
}

#[test]
fn review_accepts_a_cut_patch_only_when_told_it_was_cut() {
    let (patch, expected) = TRUNCATED;
    assert!(parse_review(patch, false).is_none());
    assert_eq!(summarize(patch, true), expected);
}

#[test]
fn review_rejects_lines_past_the_declared_counts() {
    let malformed = shared!("malformed.patch");
    assert!(parse_review(malformed, false).is_none());
    assert!(parse_review(malformed, true).is_none());
}

/// Git writes a file that became a symlink as a deletion and a creation of the
/// same path.
#[test]
fn a_type_change_reads_as_one_file() {
    let patch = "diff --git a/link b/link\ndeleted file mode 100644\nindex 1111111..0000000\n--- a/link\n+++ /dev/null\n\
        @@ -1,2 +0,0 @@\n-one\n-two\n\
        diff --git a/link b/link\nnew file mode 120000\nindex 0000000..2222222\n--- /dev/null\n+++ b/link\n\
        @@ -0,0 +1 @@\n+target\n\\ No newline at end of file\n";
    let files = parse_review(patch, false).unwrap();
    let shown: Vec<_> = files
        .iter()
        .map(|file| (file.path().to_string(), file.additions(), file.deletions()))
        .collect();
    assert_eq!(shown, [("link".to_owned(), 1, 2)]);
}
