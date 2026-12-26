//! Native content search over a workspace tree.
//!
//! This replaces the external `ripgrep` binary that VT Code used to download
//! and spawn. The engine walks the tree with the `ignore` crate (so
//! `.gitignore`, `.ignore`, `.git/exclude`, and `.vtcodegitignore` keep
//! applying), then scans each file's bytes with the `regex` crate.
//!
//! Two matching modes exist, mirroring ripgrep's:
//!
//! - **Literal**: the pattern is escaped and matched verbatim, so regex
//!   metacharacters in the pattern carry no meaning.
//! - **Regex**: the pattern is compiled as a regular expression.
//!
//! Matching is line-oriented: a match is reported with the line that contains
//! it, the byte column of the match within that line, and the file-absolute
//! byte offsets of the match and of the line it sits on. That keeps the
//! result shape identical to ripgrep's `--json` stream, which the tool layer
//! still consumes.
//!
//! Each file is matched line by line. A whole-file search runs first and
//! narrows that matching to the lines it touched, so a hit-poor file costs one
//! vectorised pass instead of one regex start per line (see `scan_file`).

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::result::Result;
use std::sync::atomic::{AtomicUsize, Ordering};

use memchr::{memchr, memchr_iter, memrchr};
use regex::{Regex, RegexBuilder};

mod glob;

use glob::{lowercase_globs, path_matches_exclude_globs, path_matches_include_globs, path_matches_language_globs};

/// How the search pattern should be interpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchMode {
    /// The pattern is escaped and matched verbatim.
    Literal,
    /// The pattern is compiled as a regular expression.
    Regex,
}

/// Whether matching is case-sensitive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseSensitivity {
    /// Match exactly as written.
    Sensitive,
    /// Match regardless of case.
    Insensitive,
    /// Case-insensitive when the pattern is all lower-case, case-sensitive once
    /// it contains an upper-case character.
    Smart,
}

/// A single matching line within a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineMatch {
    /// Path of the file the match was found in.
    pub path: PathBuf,
    /// One-based line number of the match.
    pub line: usize,
    /// One-based byte column of the match start, counted from the start of
    /// the line, matching `rg --column`.
    pub column: usize,
    /// Byte offset of the start of the matching line within the file.
    ///
    /// This is the anchor for the line-relative match offsets, exactly like
    /// ripgrep's `absolute_offset`.
    pub line_start: usize,
    /// Byte offset of the match start within the file.
    pub byte_start: usize,
    /// Byte offset of the match end within the file.
    pub byte_end: usize,
    /// The text of the matching line, without its trailing newline.
    pub line_text: String,
    /// The matched substring itself.
    pub matched_text: String,
    /// Whether the match is a whole word.
    ///
    /// A match is word-bounded when the characters immediately before and
    /// after it are not identifier characters, so `Widget` inside
    /// `WidgetExtra` is not word-bounded.
    pub word_bounded: bool,
}

/// Configuration for a content search.
#[derive(Debug, Clone)]
pub struct SearchRequest {
    /// The pattern to match.
    pub pattern: String,
    /// Root directory (or file) to search.
    pub root: PathBuf,
    /// How to interpret [`SearchRequest::pattern`].
    pub mode: MatchMode,
    /// Whether matching is case-sensitive.
    pub case: CaseSensitivity,
    /// Only report files whose path matches one of these globs.
    ///
    /// Matched case-sensitively, mirroring ripgrep's `--glob`.
    pub include_globs: Vec<String>,
    /// Only report files whose path matches one of these globs.
    ///
    /// Matched case-insensitively, mirroring ripgrep's `--iglob`, which is
    /// what the language filters use so `*.RS` still matches a Rust file.
    pub language_globs: Vec<String>,
    /// Never report files whose path matches one of these globs.
    pub exclude_globs: Vec<String>,
    /// Maximum number of matches to report.
    pub max_results: usize,
    /// Maximum number of matches to report per file.
    pub max_per_file: usize,
    /// Skip files larger than this many bytes.
    pub max_file_size: Option<u64>,
    /// Include files inside hidden directories.
    pub include_hidden: bool,
    /// Honour `.gitignore`, `.ignore`, and `.git/exclude` while walking.
    pub respect_ignore_files: bool,
    /// Report files that contain a match instead of the matching lines.
    pub files_with_matches: bool,
}

impl SearchRequest {
    /// Creates a literal, case-sensitive search request.
    #[must_use]
    pub fn literal(pattern: impl Into<String>, root: impl Into<PathBuf>) -> Self {
        Self {
            pattern: pattern.into(),
            root: root.into(),
            mode: MatchMode::Literal,
            case: CaseSensitivity::Smart,
            include_globs: Vec::new(),
            language_globs: Vec::new(),
            exclude_globs: Vec::new(),
            max_results: 100,
            max_per_file: usize::MAX,
            max_file_size: None,
            include_hidden: false,
            respect_ignore_files: true,
            files_with_matches: false,
        }
    }

    /// Creates a regex, case-sensitive search request.
    #[must_use]
    pub fn regex(pattern: impl Into<String>, root: impl Into<PathBuf>) -> Self {
        Self {
            mode: MatchMode::Regex,
            ..Self::literal(pattern, root)
        }
    }

    /// Sets the case-sensitivity of the search.
    #[must_use]
    pub fn with_case(mut self, case: CaseSensitivity) -> Self {
        self.case = case;
        self
    }

    /// Sets the maximum number of matches reported overall.
    #[must_use]
    pub fn with_max_results(mut self, max_results: usize) -> Self {
        self.max_results = max_results;
        self
    }

    /// Sets the maximum number of matches reported per file.
    #[must_use]
    pub fn with_max_per_file(mut self, max_per_file: usize) -> Self {
        self.max_per_file = max_per_file;
        self
    }

    /// Adds a glob that candidate file paths must match.
    ///
    /// The glob is matched case-sensitively, like ripgrep's `--glob`.
    #[must_use]
    pub fn with_include_glob(mut self, glob: impl Into<String>) -> Self {
        self.include_globs.push(glob.into());
        self
    }

    /// Adds a glob that candidate file paths must match, case-insensitively.
    ///
    /// This mirrors ripgrep's `--iglob`, which the language filters use so a
    /// `*.RS` file still counts as Rust.
    #[must_use]
    pub fn with_language_glob(mut self, glob: impl Into<String>) -> Self {
        self.language_globs.push(glob.into());
        self
    }

    /// Includes hidden files and directories in the walk.
    #[must_use]
    pub fn with_hidden(mut self) -> Self {
        self.include_hidden = true;
        self
    }

    /// Sets the maximum size of a file that may be scanned.
    #[must_use]
    pub fn with_max_file_size(mut self, max_file_size: u64) -> Self {
        self.max_file_size = Some(max_file_size);
        self
    }

    /// Reports only the files that contain a match, not the matching lines.
    #[must_use]
    pub fn with_files_with_matches(mut self) -> Self {
        self.files_with_matches = true;
        self
    }

    /// Excludes files whose path matches `glob`.
    ///
    /// Exclusions are applied after inclusions, so an excluded file never
    /// reaches the scanner even when it also matches an include glob.
    #[must_use]
    pub fn with_exclude_glob(mut self, glob: impl Into<String>) -> Self {
        self.exclude_globs.push(glob.into());
        self
    }

    /// Disables ignore-file handling, so every file in the tree is scanned.
    #[must_use]
    pub fn without_ignore_files(mut self) -> Self {
        self.respect_ignore_files = false;
        self
    }

    /// Compiles the request's pattern into a matcher.
    ///
    /// Returns `Err` when the pattern is not a valid regular expression. A
    /// literal pattern always compiles.
    pub fn compile(&self) -> Result<Regex, regex::Error> {
        Regex::new(&self.effective_pattern())
    }

    /// The pattern as the matcher sees it: escaped for literal mode and
    /// prefixed with `(?i)` when the match is case-insensitive.
    fn effective_pattern(&self) -> Cow<'_, str> {
        let mut pattern: Cow<'_, str> = match self.mode {
            MatchMode::Literal => Cow::Owned(regex::escape(&self.pattern)),
            MatchMode::Regex => Cow::Borrowed(&self.pattern),
        };
        // Smart case only relaxes the match when the pattern carries no
        // upper-case character, so an explicit `Foo` still matches `Foo`.
        let insensitive = match self.case {
            CaseSensitivity::Sensitive => false,
            CaseSensitivity::Insensitive => true,
            CaseSensitivity::Smart => !self.pattern.chars().any(char::is_uppercase),
        };
        if insensitive {
            pattern = Cow::Owned(format!("(?i){pattern}"));
        }
        pattern
    }
}

/// Errors that can occur while running a content search.
#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    /// The pattern was not a valid regular expression.
    #[error("invalid search pattern: {0}")]
    InvalidPattern(#[from] regex::Error),
}

/// Runs `request` against the tree and returns the matching lines.
///
/// The scan stops once `request.max_results` matches have been collected, so a
/// broad pattern over a large tree is not matched against every file.
pub fn search(request: &SearchRequest) -> Result<Vec<LineMatch>, SearchError> {
    let scanner = Scanner::compile(&request.effective_pattern())?;

    // The candidate files are sorted before scanning so that a capped result
    // set is a stable, path-ordered prefix rather than whichever files the
    // directory walk happened to reach first.
    let mut candidates = candidate_files(request);
    candidates.sort();

    // Small searches stay serial: thread startup would cost more than the
    // scan it parallelizes.
    let workers = crate::walk::default_parallel_threads();
    let mut matches = if workers <= 1 || candidates.len() < PARALLEL_MIN_CANDIDATES {
        scan_serial(&candidates, &scanner, request)
    } else {
        scan_parallel(&candidates, &scanner, request, workers)
    };

    // Sorting by path makes a capped result set a stable prefix rather than
    // whatever order the directory walk happened to produce. The parallel
    // scan may overshoot `max_results` by the files its workers were still
    // holding, so truncate after sorting to keep exactly that prefix.
    matches.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.line.cmp(&right.line))
            .then_with(|| left.column.cmp(&right.column))
    });
    matches.truncate(request.max_results);
    Ok(matches)
}

/// Candidate count below which a search scans serially on the caller thread.
const PARALLEL_MIN_CANDIDATES: usize = 256;

/// Per-file match cap with `remaining` results left in the total budget.
///
/// Path-only mode needs one hit per file. Otherwise the tighter of the
/// per-file cap and the remaining budget bounds the file, so one large file
/// cannot push the result set past `max_results`.
fn cap_for(request: &SearchRequest, remaining: usize) -> usize {
    if request.files_with_matches {
        1
    } else {
        request.max_per_file.min(remaining)
    }
}

/// Scans candidates in path order until `max_results` matches are collected.
fn scan_serial(candidates: &[PathBuf], scanner: &Scanner, request: &SearchRequest) -> Vec<LineMatch> {
    let mut matches = Vec::new();
    for path in candidates {
        let remaining = request.max_results.saturating_sub(matches.len());
        if remaining == 0 {
            break;
        }
        matches.extend(scan_one(path, scanner, cap_for(request, remaining), request.files_with_matches));
    }
    matches
}

/// Scans candidates in parallel until `max_results` matches are collected.
///
/// Workers pull file indexes from a shared cursor, so one large file cannot
/// strand the rest of the search on idle threads, and they stop pulling once
/// the completed count reaches `max_results`. Every file gets the per-file cap
/// a serial scan starts with, which is never below the cap that scan would
/// have reached it with, and a claimed file always finishes, so the scanned
/// files are a path-ordered prefix holding a superset of the serial matches.
/// The sort-and-truncate in [`search`] therefore returns exactly the serial
/// prefix.
fn scan_parallel(candidates: &[PathBuf], scanner: &Scanner, request: &SearchRequest, workers: usize) -> Vec<LineMatch> {
    let per_file_cap = cap_for(request, request.max_results);
    let cursor = AtomicUsize::new(0);
    let collected = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let (cursor, collected) = (&cursor, &collected);
            handles.push(scope.spawn(move || {
                let mut local = Vec::new();
                while collected.load(Ordering::Relaxed) < request.max_results {
                    let index = cursor.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = candidates.get(index) else {
                        break;
                    };
                    let found = scan_one(path, scanner, per_file_cap, request.files_with_matches);
                    let _ = collected.fetch_add(found.len(), Ordering::Relaxed);
                    local.extend(found);
                }
                local
            }));
        }
        // A panicking worker must fail the search, not silently drop the
        // files it scanned: resume the unwind on this thread.
        handles
            .into_iter()
            .flat_map(|handle| match handle.join() {
                Ok(local) => local,
                Err(payload) => std::panic::resume_unwind(payload),
            })
            .collect::<Vec<_>>()
    })
}

/// Files read by [`scan_one`] in tests, for assertions on how far a scan got.
#[cfg(test)]
static FILES_READ: AtomicUsize = AtomicUsize::new(0);

/// Reads and scans one candidate file, applying the caller's per-file cap.
///
/// In path-only mode one hit per file is enough, so only the first match is
/// kept; that record is the file's first real match, so every field stays
/// truthful instead of pointing at a fabricated offset.
fn scan_one(path: &Path, scanner: &Scanner, per_file_cap: usize, files_with_matches: bool) -> Vec<LineMatch> {
    #[cfg(test)]
    let _ = FILES_READ.fetch_add(1, Ordering::Relaxed);
    let Ok(content) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let file_matches = scan_file(path, &content, scanner, per_file_cap);
    if files_with_matches {
        file_matches.into_iter().next().into_iter().collect()
    } else {
        file_matches
    }
}

/// Walks the request's root and yields the files eligible for scanning.
fn candidate_files(request: &SearchRequest) -> Vec<PathBuf> {
    // A search root that is a single file is scanned directly: the walker
    // only yields directories, so a file root would otherwise produce nothing.
    if request.root.is_file() {
        return vec![request.root.clone()];
    }
    let mut builder = crate::walk::build_default_walker(&request.root);
    let _ = builder.hidden(!request.include_hidden);
    let _ = builder.filter_entry(|entry| !crate::walk::is_excluded_dir(entry));
    if !request.respect_ignore_files {
        let _ = builder.git_ignore(false);
        let _ = builder.git_global(false);
        let _ = builder.git_exclude(false);
        let _ = builder.ignore(false);
        let _ = builder.parents(false);
    }

    // The language globs are compared case-insensitively, so they are
    // lower-cased once here instead of once per candidate file.
    let language_globs = lowercase_globs(&request.language_globs);

    // The walk runs on the `ignore` thread pool so candidate discovery does
    // not serialize the search ahead of the parallel scan. Collection order
    // is nondeterministic; `search` sorts candidates before scanning.
    let _ = builder.threads(crate::walk::default_parallel_threads());
    let candidates = std::sync::Mutex::new(Vec::new());
    builder.build_parallel().run(|| {
        let candidates = &candidates;
        let language_globs = &language_globs;
        Box::new(move |entry| {
            let Ok(entry) = entry else {
                return ignore::WalkState::Continue;
            };
            if entry.file_type().is_some_and(|kind| kind.is_file()) {
                let path = entry.into_path();
                if candidate_accepted(&path, request, language_globs) {
                    candidates.lock().unwrap_or_else(|err| err.into_inner()).push(path);
                }
            }
            ignore::WalkState::Continue
        })
    });
    candidates.into_inner().unwrap_or_else(|err| err.into_inner())
}

/// Whether a walked file passes the request's glob and size filters.
fn candidate_accepted(path: &Path, request: &SearchRequest, language_globs: &[String]) -> bool {
    // The relative path is empty when the search root is the file itself, so
    // the file name is used instead: a glob must still be able to select the
    // file that was searched directly.
    let relative = path.trim_prefix(&request.root);
    let relative = if relative.as_os_str().is_empty() {
        path
    } else {
        relative
    };
    path_matches_include_globs(relative, &request.include_globs)
        && path_matches_language_globs(relative, language_globs)
        && !path_matches_exclude_globs(relative, &request.exclude_globs)
        && request
            .max_file_size
            .is_none_or(|limit| std::fs::metadata(path).map(|meta| meta.len() <= limit).unwrap_or(false))
}

/// Whether a character can appear inside an identifier.
fn is_identifier_char(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// A compiled pattern matched line by line, plus the whole-file search that
/// narrows those lines to candidates.
struct Scanner {
    /// Matches one line at a time and decides every reported match.
    line: Regex,
    /// Multi-line search over the whole file. A line can hold a match only
    /// where this search found something overlapping it.
    ///
    /// `None` when the pattern's anchors bind to the whole file instead of
    /// each line, or when the multi-line build fails; both keep the plain
    /// per-line scan.
    candidates: Option<Regex>,
}

impl Scanner {
    fn compile(pattern: &str) -> Result<Self, regex::Error> {
        let line = Regex::new(pattern)?;
        let candidates = if binds_to_whole_text(pattern) {
            None
        } else {
            // The multi-line build accepts exactly the patterns the line build
            // did, so a failure here is only ever a reason to fall back.
            RegexBuilder::new(pattern).multi_line(true).crlf(true).build().ok()
        };
        Ok(Self { line, candidates })
    }
}

/// Whether `\A`, `\z`, or a switched-off `m` flag would bind an anchor to the
/// whole file where per-line matching finds it on every line.
///
/// Verbose mode counts too: it allows spaces inside a flag group, which this
/// scan does not parse. Erring towards `true` only gives up the narrowing.
fn binds_to_whole_text(pattern: &str) -> bool {
    if pattern.contains("\\A") || pattern.contains("\\z") {
        return true;
    }
    let bytes = pattern.as_bytes();
    bytes.windows(2).enumerate().any(|(start, window)| {
        if window != b"(?" {
            return false;
        }
        // Flags run from `(?` to the group's `:` or `)`; a `-` turns the
        // letters after it off.
        let mut enabled = true;
        bytes
            .get(start + 2..)
            .unwrap_or_default()
            .iter()
            .take_while(|byte| byte.is_ascii_alphabetic() || **byte == b'-')
            .any(|byte| {
                if *byte == b'-' {
                    enabled = false;
                } else if (!enabled && *byte == b'm') || (enabled && *byte == b'x') {
                    return true;
                }
                false
            })
    })
}

/// Matched lines after which a candidate run this dense finishes the file line
/// by line instead.
const DENSE_MATCHED_LINES: usize = 256;

/// Scans one file's content, returning its matching lines.
///
/// Matching stays line by line and decides every reported match. The whole
/// file search only narrows the work: a line can hold a match only where that
/// search found something overlapping it, so the lines it skips are never
/// matched. One search per file lets the regex engine's vectorised literal
/// prefilter run across the whole buffer, where a search per line pays the
/// engine's start cost on every line.
fn scan_file(path: &Path, content: &str, scanner: &Scanner, max_per_file: usize) -> Vec<LineMatch> {
    let mut matches = Vec::new();
    let Some(candidates) = scanner.candidates.as_ref() else {
        scan_lines(&mut matches, path, content, scanner, 1, 0, max_per_file);
        return matches;
    };

    let bytes = content.as_bytes();
    // The first line not yet matched line by line: its number and its start.
    let (mut line_number, mut cursor) = (1, 0);
    // Lines stepped over and lines matched so far, which decide the bail-out.
    let (mut passed, mut matched) = (0, 0);
    let mut dense = false;
    for found in candidates.find_iter(content) {
        if matched >= DENSE_MATCHED_LINES && matched * 2 >= passed {
            dense = true;
            break;
        }
        let start = found.start();
        // Step over the lines before the one holding the match. A match that
        // begins on a handled line still reaches the loop below, because it
        // may end on the start of the next one.
        if start >= cursor {
            let before = bytes.get(cursor..start).unwrap_or_default();
            let skipped = memchr_iter(b'\n', before).count();
            if skipped > 0 {
                cursor += memrchr(b'\n', before).map_or(0, |at| at + 1);
                line_number += skipped;
                passed += skipped;
            }
        }
        // The iterator drops an empty match that sits at the end of the
        // previous one. A match ending on a line start therefore hides the
        // empty match that begins the next line, so that line is a candidate
        // too.
        let ends_on_line_start = found.end() > found.start() && bytes.get(found.end() - 1) == Some(&b'\n');
        let last = if ends_on_line_start {
            found.end()
        } else {
            found.end().max(found.start() + 1) - 1
        };
        // `cursor < len` keeps every step a real line: a position after the
        // final line terminator (an empty match at the end of the file)
        // begins none.
        while cursor < bytes.len() && cursor <= last {
            let rest = bytes.get(cursor..).unwrap_or_default();
            let end = memchr(b'\n', rest).map_or(bytes.len(), |at| cursor + at + 1);
            matched += 1;
            passed += 1;
            let Some(raw) = content.get(cursor..end) else {
                break;
            };
            if !push_line_matches(&mut matches, path, &scanner.line, raw, line_number, cursor, max_per_file) {
                return matches;
            }
            cursor = end;
            line_number += 1;
        }
    }
    // A pattern that hits most of the lines gains nothing from candidates:
    // finish the file line by line.
    if dense {
        scan_lines(&mut matches, path, content, scanner, line_number, cursor, max_per_file);
    }
    matches
}

/// Matches every line from the one starting at `cursor` on, line by line.
/// `first_line` is that line's number.
fn scan_lines(
    matches: &mut Vec<LineMatch>,
    path: &Path,
    content: &str,
    scanner: &Scanner,
    first_line: usize,
    cursor: usize,
    max_per_file: usize,
) {
    let mut line_start = cursor;
    for (offset, raw) in content.get(cursor..).unwrap_or_default().split_inclusive('\n').enumerate() {
        if !push_line_matches(matches, path, &scanner.line, raw, first_line + offset, line_start, max_per_file) {
            return;
        }
        line_start += raw.len();
    }
}

/// Matches one line and records its matches, returning `false` once the
/// file's cap is reached.
fn push_line_matches(
    matches: &mut Vec<LineMatch>,
    path: &Path,
    line: &Regex,
    raw: &str,
    line_number: usize,
    line_start: usize,
    max_per_file: usize,
) -> bool {
    let line_without_newline = raw.trim_end_matches(['\n', '\r']);
    for found in line.find_iter(line_without_newline) {
        // The offsets are reported relative to the file, not the line, so a
        // caller can compare a hit against a declaration range in the same
        // file. The column counts bytes from the start of the line, matching
        // `rg --column`, so the column indexes into the line text.
        let column = found.start() + 1;
        let before = line_without_newline
            .get(..found.start())
            .and_then(|text| text.chars().next_back());
        let after = line_without_newline.get(found.end()..).and_then(|text| text.chars().next());
        let word_bounded = !before.is_some_and(is_identifier_char) && !after.is_some_and(is_identifier_char);
        matches.push(LineMatch {
            path: path.to_path_buf(),
            line: line_number,
            column,
            line_start,
            byte_start: line_start + found.start(),
            byte_end: line_start + found.end(),
            line_text: line_without_newline.to_string(),
            matched_text: found.as_str().to_string(),
            word_bounded,
        });
        if matches.len() >= max_per_file {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests;
