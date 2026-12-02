use super::*;

fn summary_fixture() -> String {
    [
        "# VT Code Memory Summary",
        "- oldest fact alpha",
        "- older fact beta",
        "- middle fact gamma",
        "- newer fact delta",
        "- newest fact epsilon",
    ]
    .join("\n")
}

#[test]
fn excerpt_line_limit_keeps_header_plus_newest_lines() {
    let (excerpt, truncated, bytes_read, lines_read) = truncate_memory_excerpt(&summary_fixture(), 3, usize::MAX);
    assert!(truncated);
    assert_eq!(lines_read, 3);
    assert_eq!(bytes_read, excerpt.len());
    assert_eq!(excerpt, "# VT Code Memory Summary\n- newer fact delta\n- newest fact epsilon");
    assert!(!excerpt.contains("alpha"));
    assert!(!excerpt.contains("beta"));
    assert!(!excerpt.contains("gamma"));
}

#[test]
fn excerpt_exact_line_fit_keeps_everything_untruncated() {
    let fixture = summary_fixture();
    let total_lines = fixture.lines().count();
    let (excerpt, truncated, _, lines_read) = truncate_memory_excerpt(&fixture, total_lines, usize::MAX);
    assert!(!truncated);
    assert_eq!(lines_read, total_lines);
    assert_eq!(excerpt, fixture);
}

#[test]
fn excerpt_byte_limit_prefers_tail_within_budget() {
    // Header (24 bytes) + separator + last bullet (21 bytes) = 46 bytes.
    // The second-to-last bullet would need 22 more bytes (separator + line).
    let (excerpt, truncated, bytes_read, _) = truncate_memory_excerpt(&summary_fixture(), usize::MAX, 46);
    assert!(truncated);
    assert!(excerpt.len() <= 46);
    assert_eq!(bytes_read, excerpt.len());
    assert_eq!(excerpt, "# VT Code Memory Summary\n- newest fact epsilon");
}

#[test]
fn excerpt_drops_header_when_it_exceeds_byte_budget() {
    let (excerpt, truncated, _, _) = truncate_memory_excerpt(&summary_fixture(), usize::MAX, 10);
    assert!(truncated);
    assert!(excerpt.len() <= 10);
    assert!(!excerpt.contains('#'));
}

#[test]
fn excerpt_without_header_selects_pure_tail() {
    let contents = "one\ntwo\nthree\nfour";
    let (excerpt, truncated, _, lines_read) = truncate_memory_excerpt(contents, 2, usize::MAX);
    assert!(truncated);
    assert_eq!(lines_read, 2);
    assert_eq!(excerpt, "three\nfour");
}

#[test]
fn excerpt_byte_budget_counts_separators_without_header() {
    // No `#` header: "aaaaa\nbbbbb" is 11 bytes, so a 10-byte budget keeps
    // only the tail line while 11 bytes keep both.
    let (excerpt, truncated, _, _) = truncate_memory_excerpt("aaaaa\nbbbbb", usize::MAX, 10);
    assert!(truncated);
    assert_eq!(excerpt, "bbbbb");
    let (excerpt, truncated, _, _) = truncate_memory_excerpt("aaaaa\nbbbbb", usize::MAX, 11);
    assert!(!truncated);
    assert_eq!(excerpt, "aaaaa\nbbbbb");
}

#[test]
fn excerpt_degenerate_limits_return_empty() {
    let fixture = summary_fixture();
    for (line_limit, byte_limit) in [(0, usize::MAX), (usize::MAX, 0), (0, 0)] {
        let (excerpt, truncated, bytes_read, lines_read) = truncate_memory_excerpt(&fixture, line_limit, byte_limit);
        assert_eq!(excerpt, "");
        assert!(truncated);
        assert_eq!(bytes_read, 0);
        assert_eq!(lines_read, 0);
    }
    let (excerpt, truncated, _, _) = truncate_memory_excerpt("", 200, 25 * 1024);
    assert_eq!(excerpt, "");
    assert!(!truncated);
}

#[test]
fn excerpt_trailing_newline_alone_is_not_truncation() {
    let (excerpt, truncated, _, lines_read) = truncate_memory_excerpt("# H\n- only\n", 200, 25 * 1024);
    assert!(!truncated);
    assert_eq!(lines_read, 2);
    assert_eq!(excerpt, "# H\n- only");
}

#[test]
fn token_trim_under_budget_returns_input_unchanged() {
    let fixture = summary_fixture();
    let budget = crate::llm::utils::estimate_token_count(&fixture);
    assert_eq!(trim_excerpt_tail_to_token_budget(&fixture, budget), fixture);
}

#[test]
fn token_trim_over_budget_keeps_newest_whole_lines() {
    use crate::llm::utils::estimate_token_count;
    let fixture = summary_fixture();
    let lines: Vec<&str> = fixture.lines().collect();
    // Budget fits exactly the header plus the final bullet plus their join
    // separator: the contract is whole emitted text, newlines included.
    let budget =
        estimate_token_count(lines[0]) + estimate_token_count("\n") + estimate_token_count(lines[lines.len() - 1]);
    let trimmed = trim_excerpt_tail_to_token_budget(&fixture, budget);
    assert!(trimmed.contains("# VT Code Memory Summary"));
    assert!(trimmed.contains("newest fact epsilon"));
    assert!(!trimmed.contains("oldest fact alpha"));
    // Whole lines only: every emitted line is a complete original line.
    for line in trimmed.lines() {
        assert!(lines.contains(&line), "partial line emitted: {line:?}");
    }
    assert!(estimate_token_count(&trimmed) <= budget + estimate_token_count(lines[0]));
}

#[test]
fn token_trim_blank_heavy_excerpt_stays_within_budget() {
    use crate::llm::utils::estimate_token_count;
    // Blank lines estimate zero per line but their separators still cost
    // tokens; the trim must verify the emitted text, not just per-line sums.
    let mut fixture = String::from("# H");
    for _ in 0..200 {
        fixture.push('\n');
    }
    fixture.push_str("- tail fact omega");
    let budget = estimate_token_count("# H") + estimate_token_count("- tail fact omega") + 5;
    assert!(estimate_token_count(&fixture) > budget);
    let trimmed = trim_excerpt_tail_to_token_budget(&fixture, budget);
    assert!(estimate_token_count(&trimmed) <= budget);
    assert!(trimmed.contains("# H"));
    assert!(trimmed.contains("tail fact omega"));
    assert!(trimmed.lines().count() < fixture.lines().count());
}

#[test]
fn token_trim_degenerate_header_over_budget_stays_bounded() {
    use crate::llm::utils::estimate_token_count;
    let header = "# A very long header line that exceeds a one token budget";
    let trimmed = trim_excerpt_tail_to_token_budget(header, 1);
    assert!(estimate_token_count(&trimmed) <= 1);
    assert!(header.starts_with(&trimmed));
}

#[test]
fn latest_highlights_keep_newest_in_chronological_order() {
    let highlights = extract_latest_memory_highlights(&summary_fixture(), 3);
    assert_eq!(highlights, vec!["middle fact gamma", "newer fact delta", "newest fact epsilon"]);
}

#[test]
fn latest_highlights_dedup_prefers_last_occurrence() {
    let contents = "# Log\n- alpha\n- beta\n- alpha\n- gamma";
    let highlights = extract_latest_memory_highlights(contents, 3);
    assert_eq!(highlights, vec!["beta", "alpha", "gamma"]);
}

#[test]
fn latest_highlights_skip_headers_blanks_and_strip_markers() {
    let contents = "# Title\n\n- dash\n* star\n+ plus\nplain\n   \n# Another header";
    let highlights = extract_latest_memory_highlights(contents, 10);
    assert_eq!(highlights, vec!["dash", "star", "plus", "plain"]);
}

#[test]
fn highlight_limits_of_zero_return_empty() {
    assert!(extract_latest_memory_highlights(&summary_fixture(), 0).is_empty());
    assert!(extract_memory_highlights(&summary_fixture(), 0).is_empty());
}

#[test]
fn head_highlights_keep_lede_order_for_prose_notes() {
    // The head-first variant is intentionally unchanged: prose notes surface
    // their lede, and duplicates resolve to the first occurrence.
    let contents = "# Notes\n- lede point\n- second point\n- lede point\n- tail point";
    assert_eq!(extract_memory_highlights(contents, 2), vec!["lede point", "second point"]);
    assert_eq!(extract_memory_highlights(contents, 10), vec!["lede point", "second point", "tail point"]);
}

#[tokio::test]
async fn startup_excerpt_prefers_newest_facts_under_line_pressure() {
    let workspace = tempdir().expect("workspace");
    let mut config = enabled_memory_config_for(workspace.path());
    config.startup_line_limit = 3;
    let memory_dir = resolve_persistent_memory_dir(&config, workspace.path())
        .expect("memory dir")
        .expect("resolved dir");
    let files = PersistentMemoryFiles::new(memory_dir, false);
    let mut created_files = Vec::new();
    ensure_memory_layout(&files, &mut created_files).await.expect("layout");
    tokio::fs::write(&files.summary_file, summary_fixture()).await.expect("summary");

    let excerpt = read_persistent_memory_excerpt(&config, workspace.path())
        .await
        .expect("excerpt")
        .expect("present");
    assert!(excerpt.truncated);
    assert!(excerpt.contents.contains("newest fact epsilon"));
    assert!(excerpt.contents.contains("newer fact delta"));
    assert!(!excerpt.contents.contains("oldest fact alpha"));
}

#[tokio::test]
async fn startup_excerpt_prefers_newest_whole_bullets_under_token_pressure() {
    use crate::llm::utils::estimate_token_count;
    let workspace = tempdir().expect("workspace");
    let mut config = enabled_memory_config_for(workspace.path());
    let fixture = summary_fixture();
    let lines: Vec<&str> = fixture.lines().collect();
    config.startup_token_budget =
        estimate_token_count(lines[0]) + estimate_token_count("\n") + estimate_token_count(lines[lines.len() - 1]);
    let memory_dir = resolve_persistent_memory_dir(&config, workspace.path())
        .expect("memory dir")
        .expect("resolved dir");
    let files = PersistentMemoryFiles::new(memory_dir, false);
    let mut created_files = Vec::new();
    ensure_memory_layout(&files, &mut created_files).await.expect("layout");
    tokio::fs::write(&files.summary_file, &fixture).await.expect("summary");

    let excerpt = read_persistent_memory_excerpt(&config, workspace.path())
        .await
        .expect("excerpt")
        .expect("present");
    assert!(excerpt.truncated);
    assert!(excerpt.contents.contains("newest fact epsilon"));
    assert!(!excerpt.contents.contains("oldest fact alpha"));
    for line in excerpt.contents.lines() {
        assert!(lines.contains(&line), "partial line emitted: {line:?}");
    }
}
