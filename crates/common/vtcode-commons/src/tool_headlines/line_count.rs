/// Output-size suffix of a `• Ran …` row, live and completed.
#[must_use]
pub fn line_count_suffix(lines: usize) -> String {
    format!(" · +{lines} lines")
}

/// The row text without its [`line_count_suffix`], so a live header can still
/// be matched by its command.
#[must_use]
pub fn strip_line_count_suffix(row: &str) -> &str {
    row.trim_end()
        .strip_suffix(" lines")
        .and_then(|rest| rest.rsplit_once(" · +"))
        .filter(|(_, count)| !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit()))
        .map_or(row, |(command, _)| command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_count_suffix_strips_only_itself() {
        let row = format!("• Ran cargo check{}", line_count_suffix(12));
        assert_eq!(row, "• Ran cargo check · +12 lines");
        assert_eq!(strip_line_count_suffix(&row), "• Ran cargo check");
        for other in ["• Ran cargo check", "• Ran echo · +x lines", "• Ran echo '3 lines'"] {
            assert_eq!(strip_line_count_suffix(other), other);
        }
    }
}
