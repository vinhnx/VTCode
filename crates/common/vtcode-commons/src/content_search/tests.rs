use super::glob::glob_matches_path;
use super::{
    CaseSensitivity, FILES_READ, LineMatch, MatchMode, Scanner, SearchRequest, binds_to_whole_text, scan_file, search,
};

use regex::Regex;
use std::fs;
use std::path::Path;
use std::sync::atomic::Ordering;

use tempfile::tempdir;

fn fixture() -> tempfile::TempDir {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("a.rs"), "fn main() {}\nlet needle = 1;\n").expect("write a.rs");
    fs::write(dir.path().join("b.txt"), "needle in a text file\n").expect("write b.txt");
    dir
}

#[test]
fn literal_mode_matches_metacharacters_verbatim() {
    let dir = fixture();
    let request = SearchRequest::literal("needle =", dir.path().to_path_buf());
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 1, "only the literal occurrence matches");
    assert_eq!(matches[0].path.file_name().and_then(|name| name.to_str()), Some("a.rs"));
    assert_eq!(matches[0].line, 2);
    assert_eq!(matches[0].matched_text, "needle =");
}

#[test]
fn regex_mode_treats_pattern_as_a_regular_expression() {
    let dir = fixture();
    let request = SearchRequest::regex(r"needle\s+in", dir.path().to_path_buf());
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].path.file_name().and_then(|name| name.to_str()), Some("b.txt"));
}

#[test]
fn smart_case_relaxes_lowercase_patterns_only() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("case.txt"), "Needle needle\n").expect("write");

    let lower = SearchRequest::literal("needle", dir.path().to_path_buf()).with_case(CaseSensitivity::Smart);
    assert_eq!(search(&lower).expect("search runs").len(), 2, "lower-case pattern matches both cases");

    let upper = SearchRequest::literal("Needle", dir.path().to_path_buf()).with_case(CaseSensitivity::Smart);
    assert_eq!(search(&upper).expect("search runs").len(), 1, "upper-case pattern stays case-sensitive");
}

#[test]
fn explicit_case_sensitivity_overrides_smart_case() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("case.txt"), "Needle needle\n").expect("write");

    let request = SearchRequest::literal("Needle", dir.path().to_path_buf()).with_case(CaseSensitivity::Insensitive);
    assert_eq!(search(&request).expect("search runs").len(), 2);
}

#[test]
fn language_globs_match_case_insensitively_in_both_directions() {
    // Both sides of the comparison are lower-cased, so the case of the
    // glob and the case of the file name must not decide the outcome.
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("main.rs"), "needle\n").expect("write lower-case file");
    fs::write(dir.path().join("OTHER.RS"), "needle\n").expect("write upper-case file");

    let upper_glob = SearchRequest::literal("needle", dir.path().to_path_buf()).with_language_glob("*.RS");
    assert_eq!(search(&upper_glob).expect("search runs").len(), 2, "an upper-case glob matches both files");

    let lower_glob = SearchRequest::literal("needle", dir.path().to_path_buf()).with_language_glob("*.rs");
    assert_eq!(search(&lower_glob).expect("search runs").len(), 2, "a lower-case glob matches both files");
}

#[test]
fn include_globs_restrict_the_scanned_files() {
    let dir = fixture();
    let request = SearchRequest::literal("needle", dir.path().to_path_buf()).with_include_glob("*.rs");
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].path.file_name().and_then(|name| name.to_str()), Some("a.rs"));
}

#[test]
fn max_results_stops_the_search_early() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("many.txt"), "needle\nneedle\nneedle\n").expect("write");

    let request = SearchRequest::literal("needle", dir.path().to_path_buf()).with_max_results(2);
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 2);
}

#[test]
fn capped_results_are_the_sorted_prefix_across_workers() {
    // Enough files to take the parallel path on multi-core machines; the
    // serial path (single-core) must produce the identical prefix, so this
    // pins the semantics, not the execution strategy.
    let dir = tempdir().expect("tempdir");
    for index in 0..600 {
        fs::write(dir.path().join(format!("f{index:03}.txt")), "needle\nneedle\n").expect("write fixture file");
    }

    let request = SearchRequest::literal("needle", dir.path().to_path_buf()).with_max_results(7);
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 7);
    let names: Vec<String> = matches
        .iter()
        .map(|found| found.path.file_name().expect("file name").to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        [
            "f000.txt", "f000.txt", "f001.txt", "f001.txt", "f002.txt", "f002.txt", "f003.txt"
        ],
        "the cap keeps the path-ordered prefix: {names:?}"
    );
}

#[test]
fn files_with_matches_cap_keeps_path_prefix_across_workers() {
    // Parallel-scale twin of `files_with_matches_honours_the_result_cap`:
    // the small fixture there stays on the serial path, so this one
    // exercises the parallel cap with one record per file.
    let dir = tempdir().expect("tempdir");
    for index in 0..600 {
        fs::write(dir.path().join(format!("f{index:03}.txt")), "needle\nneedle\n").expect("write fixture file");
    }

    let mut request = SearchRequest::literal("needle", dir.path().to_path_buf()).with_max_results(3);
    request.files_with_matches = true;
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 3, "one record per file, bounded by the cap");
    let names: Vec<String> = matches
        .iter()
        .map(|found| found.path.file_name().expect("file name").to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        ["f000.txt", "f001.txt", "f002.txt"],
        "the cap keeps the first files in path order: {names:?}"
    );
}

#[test]
fn parallel_scan_returns_the_serial_prefix_for_every_cap() {
    // 300 files pass the parallel threshold on multi-core machines, and the
    // match counts differ per file, so the remaining-results cap binds
    // inside a file for several of the combinations below.
    let dir = tempdir().expect("tempdir");
    let counts: Vec<usize> = (0..300).map(|index| index % 4 + 1).collect();
    for (index, count) in counts.iter().enumerate() {
        let content = "needle\n".repeat(*count);
        fs::write(dir.path().join(format!("f{index:03}.txt")), content).expect("write fixture file");
    }

    for files_with_matches in [false, true] {
        for max_per_file in [1, 2, 3, usize::MAX] {
            for max_results in [1, 2, 3, 5, 7, 100, usize::MAX] {
                // The contract, derived without the scan: files in path
                // order, each limited by the tighter of the per-file cap and
                // the results still missing.
                let mut expected = Vec::new();
                let mut taken = 0;
                for (index, &count) in counts.iter().enumerate() {
                    let remaining = max_results.saturating_sub(taken);
                    if remaining == 0 {
                        break;
                    }
                    let cap = if files_with_matches {
                        1
                    } else {
                        max_per_file.min(remaining)
                    };
                    let kept = count.min(cap);
                    expected.extend((1..=kept).map(|line| (index, line)));
                    taken += kept;
                }

                let mut request = SearchRequest::literal("needle", dir.path().to_path_buf())
                    .with_max_per_file(max_per_file)
                    .with_max_results(max_results);
                request.files_with_matches = files_with_matches;
                let matches = search(&request).expect("search runs");
                let found: Vec<(usize, usize)> = matches
                    .iter()
                    .map(|found| {
                        let name = found
                            .path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .expect("fixture file name");
                        let number = name.trim_start_matches('f').trim_end_matches(".txt");
                        (number.parse().expect("file number"), found.line)
                    })
                    .collect();
                assert_eq!(
                    found, expected,
                    "max_results {max_results}, max_per_file {max_per_file}, files only {files_with_matches}"
                );
            }
        }
    }
}

#[test]
fn a_capped_search_stops_reading_once_the_cap_is_reached() {
    // Well past the parallel threshold, and every file matches, so a scan
    // that has its results after a few files must not read the other 596.
    let dir = tempdir().expect("tempdir");
    for index in 0..600 {
        fs::write(dir.path().join(format!("f{index:03}.txt")), "needle\n").expect("write fixture file");
    }
    let request = SearchRequest::literal("needle", dir.path().to_path_buf()).with_max_results(4);

    let before = FILES_READ.load(Ordering::Relaxed);
    let matches = search(&request).expect("search runs");
    let read = FILES_READ.load(Ordering::Relaxed) - before;

    assert_eq!(matches.len(), 4);
    let workers = crate::walk::default_parallel_threads();
    if workers > 1 {
        // A worker checks the count before taking each file, so the overshoot
        // is the files in flight plus at most one more per worker.
        assert!(read <= 4 + 3 * workers, "{workers} workers read {read} files for a cap of 4");
    } else {
        assert_eq!(read, 4, "the serial scan stops at the cap");
    }
}

#[test]
fn max_per_file_caps_matches_within_one_file() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("many.txt"), "needle\nneedle\nneedle\n").expect("write");

    let request = SearchRequest::literal("needle", dir.path().to_path_buf()).with_max_per_file(1);
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 1);
}

#[test]
fn files_with_matches_reports_each_file_once() {
    let dir = fixture();
    let mut request = SearchRequest::literal("needle", dir.path().to_path_buf());
    request.files_with_matches = true;
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 2, "one entry per matching file");
}

#[test]
fn files_with_matches_honours_the_result_cap() {
    let dir = tempdir().expect("tempdir");
    for index in 0..4 {
        fs::write(dir.path().join(format!("file{index}.txt")), "needle\n").expect("write");
    }

    let request = SearchRequest::literal("needle", dir.path().to_path_buf())
        .with_max_results(2)
        .with_files_with_matches();
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 2, "the cap bounds the number of reported files");
}

#[test]
fn files_with_matches_reports_a_real_position_rather_than_a_placeholder() {
    let dir = tempdir().expect("tempdir");
    // The hit is on the second line, so a fabricated `line: 1` record would
    // disagree with the file the caller would open.
    fs::write(dir.path().join("a.txt"), "first\nsecond needle\n").expect("write");

    let mut request = SearchRequest::literal("needle", dir.path().to_path_buf());
    request.files_with_matches = true;
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 1);
    let hit = &matches[0];
    assert_eq!(hit.line, 2, "the record points at the line that matched");
    assert_eq!(hit.column, 8, "and at the byte column of the match");
    assert_eq!(hit.line_text, "second needle");
    assert_eq!(hit.matched_text, "needle");
    assert_eq!(
        "first\nsecond needle\n".get(hit.byte_start..hit.byte_end),
        Some("needle"),
        "the offsets still index into the file"
    );
}

#[test]
fn files_with_matches_reports_each_file_once_when_a_file_has_several_hits() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("many.txt"), "needle\nneedle\nneedle\n").expect("write");
    fs::write(dir.path().join("one.txt"), "needle\n").expect("write");

    let mut request = SearchRequest::literal("needle", dir.path().to_path_buf());
    request.files_with_matches = true;
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 2, "one entry per matching file, not per hit");
}

#[test]
fn word_bounded_marks_exact_identifier_occurrences() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("words.txt"), "Widget WidgetExtra\n").expect("write");

    let request = SearchRequest::literal("Widget", dir.path().to_path_buf());
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 2);
    assert!(matches[0].word_bounded, "the standalone occurrence is word-bounded");
    assert!(!matches[1].word_bounded, "the occurrence inside a longer word is not");
}

#[test]
fn byte_offsets_are_relative_to_the_file() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("offsets.txt"), "first\nsecond needle\n").expect("write");

    let request = SearchRequest::literal("needle", dir.path().to_path_buf());
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].line, 2);
    assert_eq!(
        "first\nsecond needle\n"
            .get(matches[0].byte_start..matches[0].byte_end)
            .expect("the offsets index into the file"),
        "needle",
        "the offsets must index into the file, not the line"
    );
}

#[test]
fn column_is_counted_in_bytes() {
    let dir = tempdir().expect("tempdir");
    // "éé needle": the two `é` take four bytes and the space one more, so
    // the match starts at byte offset 5 and ripgrep reports column 6.
    fs::write(dir.path().join("unicode.txt"), "éé needle\n").expect("write");

    let request = SearchRequest::literal("needle", dir.path().to_path_buf());
    let matches = search(&request).expect("search runs");

    assert_eq!(matches[0].column, 6, "column counts bytes, not characters");
    assert_eq!(
        matches[0].line_text.as_bytes().get(matches[0].column - 1..),
        Some(b"needle".as_slice()),
        "the column must index into the line text"
    );
}

#[test]
fn multibyte_column_matches_ripgrep() {
    let dir = tempdir().expect("tempdir");
    // "中文needle": the two CJK characters take six bytes, so the match
    // starts at byte offset 6 and ripgrep reports column 7.
    fs::write(dir.path().join("cjk.txt"), "中文needle\n").expect("write");

    let request = SearchRequest::literal("needle", dir.path().to_path_buf());
    let matches = search(&request).expect("search runs");

    assert_eq!(matches[0].column, 7, "column counts bytes, matching `rg --column`");
}

#[test]
fn line_start_marks_the_start_of_the_matching_line() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("offsets.txt"), "first\nsecond needle\n").expect("write");

    let request = SearchRequest::literal("needle", dir.path().to_path_buf());
    let matches = search(&request).expect("search runs");

    assert_eq!(matches[0].line_start, 6, "the second line starts after \"first\\n\"");
    assert_eq!(
        matches[0].byte_start - matches[0].line_start,
        matches[0].column - 1,
        "the file offset and the line offset must agree"
    );
}

#[test]
fn invalid_regex_is_reported_as_an_error() {
    let dir = fixture();
    let request = SearchRequest::regex("(unclosed", dir.path().to_path_buf());

    assert!(search(&request).is_err(), "an invalid regex must not silently match nothing");
}

#[test]
fn glob_matching_handles_wildcards_and_prefixes() {
    assert!(glob_matches_path(Path::new("main.rs"), "*.rs"));
    assert!(!glob_matches_path(Path::new("main.txt"), "*.rs"));
    assert!(glob_matches_path(Path::new("main.rs"), "**/*.rs"));
    assert!(glob_matches_path(Path::new("main.rs"), "main.rs"));
    assert!(glob_matches_path(Path::new("a/b/main.rs"), "**/*.rs"));
    assert!(!glob_matches_path(Path::new("a/b/main.txt"), "**/*.rs"));
    assert!(glob_matches_path(Path::new("target/x/y.rs"), "**/target/**"));
}

#[test]
fn exclude_globs_remove_matching_files() {
    let dir = fixture();
    let request = SearchRequest::literal("needle", dir.path().to_path_buf()).with_exclude_glob("*.txt");
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 1, "the excluded text file must not be scanned");
    assert_eq!(matches[0].path.file_name().and_then(|name| name.to_str()), Some("a.rs"));
}

#[test]
fn exclude_globs_match_directory_patterns_at_any_depth() {
    let dir = tempdir().expect("tempdir");
    fs::create_dir_all(dir.path().join("target/nested")).expect("nested directory");
    fs::write(dir.path().join("target/nested/build.rs"), "needle\n").expect("write nested");
    fs::write(dir.path().join("kept.rs"), "needle\n").expect("write kept");

    let request = SearchRequest::literal("needle", dir.path().to_path_buf()).with_exclude_glob("**/target/**");
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 1, "the excluded directory must not be scanned");
    assert_eq!(matches[0].path.file_name().and_then(|name| name.to_str()), Some("kept.rs"));
}

#[test]
fn gitignored_files_are_skipped_by_default() {
    let dir = tempdir().expect("tempdir");
    // The `ignore` crate only applies git rules inside a git repository,
    // so the fixture needs the same `.git` marker the workspace fixtures use.
    fs::create_dir(dir.path().join(".git")).expect("git marker");
    fs::write(dir.path().join(".gitignore"), "skipped.rs\n").expect("write ignore file");
    fs::write(dir.path().join("skipped.rs"), "needle\n").expect("write skipped");
    fs::write(dir.path().join("kept.rs"), "needle\n").expect("write kept");

    let request = SearchRequest::literal("needle", dir.path().to_path_buf());
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 1, "the ignored file must not be scanned");
    assert_eq!(matches[0].path.file_name().and_then(|name| name.to_str()), Some("kept.rs"));
}

#[test]
fn ignore_files_can_be_disabled() {
    let dir = tempdir().expect("tempdir");
    fs::create_dir(dir.path().join(".git")).expect("git marker");
    fs::write(dir.path().join(".gitignore"), "skipped.rs\n").expect("write ignore file");
    fs::write(dir.path().join("skipped.rs"), "needle\n").expect("write skipped");

    let request = SearchRequest::literal("needle", dir.path().to_path_buf()).without_ignore_files();
    let matches = search(&request).expect("search runs");

    assert_eq!(matches.len(), 1, "disabling ignore files scans the ignored file");
}

#[test]
fn max_file_size_skips_large_files() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("big.txt"), "needle\n".repeat(100)).expect("write big");

    let request = SearchRequest::literal("needle", dir.path().to_path_buf()).with_max_file_size(16);
    let matches = search(&request).expect("search runs");

    assert!(matches.is_empty(), "a file over the size limit must not be scanned");
}

#[test]
fn request_defaults_to_literal_mode() {
    let request = SearchRequest::literal("x", "/tmp");
    assert_eq!(request.mode, MatchMode::Literal);
}

/// Line-by-line matching written out plainly: the specification that the
/// whole-file narrowing in `scan_file` has to reproduce exactly.
fn reference_scan(path: &Path, content: &str, matcher: &Regex, max_per_file: usize) -> Vec<LineMatch> {
    let identifier = |character: char| character.is_alphanumeric() || character == '_';
    let mut matches = Vec::new();
    let mut line_start = 0;
    for (index, raw) in content.split_inclusive('\n').enumerate() {
        let line = raw.trim_end_matches(['\n', '\r']);
        for found in matcher.find_iter(line) {
            let before = line.get(..found.start()).and_then(|text| text.chars().next_back());
            let after = line.get(found.end()..).and_then(|text| text.chars().next());
            matches.push(LineMatch {
                path: path.to_path_buf(),
                line: index + 1,
                column: found.start() + 1,
                line_start,
                byte_start: line_start + found.start(),
                byte_end: line_start + found.end(),
                line_text: line.to_string(),
                matched_text: found.as_str().to_string(),
                // Bounded when neither neighbour is an identifier character.
                word_bounded: !before.is_some_and(identifier) && !after.is_some_and(identifier),
            });
            if matches.len() >= max_per_file {
                return matches;
            }
        }
        line_start += raw.len();
    }
    matches
}

/// Every string of up to `max_len` characters over `alphabet`, each once.
fn strings_over(alphabet: &[char], max_len: usize) -> Vec<String> {
    let mut strings = vec![String::new()];
    let mut level = vec![String::new()];
    for _ in 0..max_len {
        let mut longer = Vec::new();
        for text in &level {
            longer.extend(alphabet.iter().map(|character| format!("{text}{character}")));
        }
        strings.extend(longer.iter().cloned());
        level = longer;
    }
    strings
}

#[test]
fn scan_file_reports_exactly_what_line_by_line_matching_reports() {
    assert_eq!(strings_over(&['a', 'b'], 2).len(), 7, "the empty string plus every shorter string");
    let patterns = [
        "a\\s+b",
        "a[\\s\\S]*?b",
        "[^x]+",
        "\\w+ \\w+",
        "^a$",
        "^$",
        "^",
        "$",
        "a$",
        "^b",
        "x*",
        "\\b",
        "\\B",
        ".",
        "a|ab",
        "ab?",
        "o\\b",
        "o.",
        "\\Aa",
        "a\\z",
        "(?-m:^)b",
        "(?m:^)b",
        "\\r",
        "\\n",
        "o\\r?$",
        "(?i)A",
        "é",
        ".é",
        "\\W",
        "\\D+",
        "[^\\n]+",
        "a.*b",
        "a.*?b",
        "(?:)?",
        "b*",
        "\\ba\\b",
        "(?-m:a$)",
        "\\A",
        "\\z",
        "a{2,}",
        "$|^",
        ".*",
        "\\s*$",
        "\\S",
        "a\\s*$",
        "\\s",
        "^*",
        "b|^a",
        "o$",
        "[^ ]",
        "a[^b]c",
        "a $",
    ];
    // The terminators matter most: a lone `\r`, `\r\n`, doubled newlines, and
    // a missing final newline each place a line boundary somewhere else.
    let mut contents = strings_over(&['a', '\n', '\r', ' '], 4);
    contents.extend(
        [
            "a\nab b",
            "foo\r\nbar\r\n",
            "foo\r\nbar",
            "abc\n\n\ndef\n",
            "\n\n\r\n",
            "\ra\n\n",
            "x\r",
            "foo",
            "foo\n",
            "a  \n",
            "a \r\n",
            "a b\r\nc\r\n",
            "\r\n\r\n",
            "abc\r\r\n",
            " \n",
            "\na\n",
            "o\nab",
            "é\né a\n",
        ]
        .into_iter()
        .map(String::from),
    );

    let path = Path::new("probe.rs");
    for pattern in patterns {
        let scanner = Scanner::compile(pattern).expect("scanner compiles");
        let reference = Regex::new(pattern).expect("reference pattern compiles");
        for content in &contents {
            for max_per_file in [0, 1, 2, usize::MAX] {
                let expected = reference_scan(path, content, &reference, max_per_file);
                let actual = scan_file(path, content, &scanner, max_per_file);
                assert_eq!(expected, actual, "pattern {pattern:?} on {content:?} with max_per_file {max_per_file}");
            }
        }
    }
}

#[test]
fn anchors_bound_to_the_whole_file_keep_the_plain_line_scan() {
    for pattern in [
        r"\Aa",
        r"a\z",
        r"(?-m:^)b",
        r"(?-im:x)",
        r"(?i-m:a$)",
        r"(?x) a  b",
        r"(?ix)a",
        r"foo\\A",
    ] {
        assert!(binds_to_whole_text(pattern), "{pattern} may bind an anchor to the whole file");
        assert!(
            Scanner::compile(pattern).expect("scanner compiles").candidates.is_none(),
            "{pattern} must keep the plain line scan"
        );
    }
    for pattern in ["TODO", r"(?m:^)b", r"(?i)A", "^use ", "a$", r"(?m-i:^)b", r"(?im-x:^)"] {
        assert!(!binds_to_whole_text(pattern), "{pattern} anchors every line");
        assert!(
            Scanner::compile(pattern).expect("scanner compiles").candidates.is_some(),
            "{pattern} should narrow with a whole-file search"
        );
    }
}

#[test]
fn anchors_match_around_crlf_line_ends() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("crlf.txt"), "foo\r\nbar\r\nbaz").expect("write crlf.txt");

    // `\A` and `\z` keep matching on every line, as they always have here.
    for (pattern, line) in [
        (r"^foo", 1),
        (r"bar$", 2),
        (r"^bar", 2),
        ("baz$", 3),
        (r"\Abar", 2),
        (r"bar\z", 2),
    ] {
        let request = SearchRequest::regex(pattern, dir.path().to_path_buf());
        let matches = search(&request).expect("search runs");

        assert_eq!(matches.len(), 1, "{pattern} should match once");
        assert_eq!((matches[0].line, matches[0].column), (line, 1), "{pattern}");
    }
}
