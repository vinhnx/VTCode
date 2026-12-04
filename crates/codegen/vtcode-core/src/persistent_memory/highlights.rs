//! Highlight selection from memory notes and fact logs.

/// Normalize one candidate highlight line: skip blanks and `#` headers, strip
/// one bullet marker. Shared by head- and tail-selection so the two cannot
/// drift.
fn normalize_highlight_line(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let normalized = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
        .unwrap_or(trimmed);
    (!normalized.is_empty()).then_some(normalized)
}

pub fn extract_memory_highlights(contents: &str, limit: usize) -> Vec<String> {
    if limit == 0 {
        return Vec::new();
    }
    let mut highlights = Vec::with_capacity(limit);
    for line in contents.lines().filter_map(normalize_highlight_line) {
        if highlights.iter().any(|e| e == line) {
            continue;
        }
        highlights.push(line.to_string());
        if highlights.len() >= limit {
            break;
        }
    }
    highlights
}

/// Tail-first variant of [`extract_memory_highlights`] for newest-last fact
/// logs (e.g. `memory_summary.md`): keeps the most recent `limit` bullets in
/// chronological order, with duplicates resolved in favor of the last
/// occurrence. Prose notes keep the head-first variant (the lede wins).
pub fn extract_latest_memory_highlights(contents: &str, limit: usize) -> Vec<String> {
    if limit == 0 {
        return Vec::new();
    }
    let mut reversed = Vec::with_capacity(limit);
    for line in contents.lines().rev().filter_map(normalize_highlight_line) {
        if reversed.iter().any(|e| e == line) {
            continue;
        }
        reversed.push(line.to_string());
        if reversed.len() >= limit {
            break;
        }
    }
    reversed.reverse();
    reversed
}
