//! Patches that the terminal and desktop diff views must read the same way.
//!
//! The desktop tests parse the same files through their own viewer model and
//! compare against the same `.expected` text, so a drift in line numbers,
//! counts, or file order fails on the side that moved.

use vtcode_diff::{
    DiffDisplayKind, DiffDisplayLine, DiffDocument, display_lines_from_unified_diff, split_unified_files,
};

const GIT_HEADER: &str = "diff --git ";

/// Files, changed-line counts, and numbered source lines in patch order. An
/// unchanged line is listed once, at its new number.
fn summarize(patch: &str) -> String {
    let lines = display_lines_from_unified_diff(patch);
    let mut out = String::new();
    let starts_file =
        |line: &DiffDisplayLine| line.kind == DiffDisplayKind::Metadata && line.text.starts_with(GIT_HEADER);
    for file in lines.chunk_by(|_, next| !starts_file(next)) {
        let header = file.first().map_or("", |line| line.text.as_str());
        let path = header.rsplit_once(" b/").map_or(header, |(_, path)| path);
        let count = |kind| file.iter().filter(|line| line.kind == kind).count();
        let (added, removed) = (count(DiffDisplayKind::Addition), count(DiffDisplayKind::Deletion));
        out.push_str(&format!("file {path} +{added} -{removed}\n"));
        for line in file {
            let (side, number) = match line.kind {
                DiffDisplayKind::Deletion => ("old", line.old_line),
                DiffDisplayKind::Addition | DiffDisplayKind::Context => ("new", line.new_line),
                DiffDisplayKind::Metadata | DiffDisplayKind::HunkHeader => continue,
            };
            let number = number.map_or_else(|| "unnumbered".to_owned(), |number| number.to_string());
            out.push_str(&format!("{side} {number} {}\n", line.text));
        }
    }
    out
}

const MULTI_FILE: (&str, &str) =
    (include_str!("fixtures/multi_file.patch"), include_str!("fixtures/multi_file.expected"));
const RENAME_AND_MODE: (&str, &str) =
    (include_str!("fixtures/rename_and_mode.patch"), include_str!("fixtures/rename_and_mode.expected"));
const MISSING_FINAL_NEWLINE: (&str, &str) = (
    include_str!("fixtures/missing_final_newline.patch"),
    include_str!("fixtures/missing_final_newline.expected"),
);
const BINARY: (&str, &str) = (include_str!("fixtures/binary.patch"), include_str!("fixtures/binary.expected"));
const TRUNCATED: (&str, &str) = (include_str!("fixtures/truncated.patch"), include_str!("fixtures/truncated.expected"));
const MALFORMED: &str = include_str!("fixtures/malformed.patch");

#[test]
fn shared_patches_keep_numbers_counts_and_file_order() {
    for (patch, expected) in [MULTI_FILE, RENAME_AND_MODE, MISSING_FINAL_NEWLINE, BINARY, TRUNCATED] {
        assert_eq!(summarize(patch), expected);
    }
}

#[test]
fn crlf_transport_does_not_change_the_reading() {
    for (patch, expected) in [MULTI_FILE, RENAME_AND_MODE, MISSING_FINAL_NEWLINE] {
        assert_eq!(summarize(&patch.replace('\n', "\r\n")), expected);
    }
}

#[test]
fn lines_past_the_declared_counts_are_never_shown_as_changes() {
    let lines = display_lines_from_unified_diff(MALFORMED);
    let last = lines.last().expect("malformed patch still renders");
    assert_eq!((last.kind, last.text.as_str()), (DiffDisplayKind::Metadata, "+beyond the declared count"));
    assert!(DiffDocument::from_unified(MALFORMED).is_err());
}

#[test]
fn undo_rejects_patches_that_viewers_tolerate() {
    let (complete, _) = MULTI_FILE;
    assert_eq!(split_unified_files(complete).expect("complete patch").len(), 3);
    for lossy in [MISSING_FINAL_NEWLINE.0, BINARY.0, TRUNCATED.0, MALFORMED] {
        assert!(split_unified_files(lossy).is_err(), "must not be reversible: {lossy}");
    }
}
