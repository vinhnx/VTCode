/// Output-size suffix of a `• Ran …` row, live and completed.
#[must_use]
pub fn line_count_suffix(lines: usize) -> String {
    let noun = if lines == 1 { "line" } else { "lines" };
    format!(" · +{lines} {noun}")
}

/// The row text without its [`line_count_suffix`], so a live header can still
/// be matched by its command.
#[must_use]
pub fn strip_line_count_suffix(row: &str) -> &str {
    row.trim_end()
        .strip_suffix(" lines")
        .or_else(|| row.trim_end().strip_suffix(" line"))
        .and_then(|rest| rest.rsplit_once(" · +"))
        .filter(|(_, count)| !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit()))
        .map_or(row, |(command, _)| command)
}

/// Status of a command that keeps running after its call returned.
pub const IN_BACKGROUND: &str = "in background";

/// The row text without a final ` · ` and [`IN_BACKGROUND`].
#[must_use]
pub fn strip_background_suffix(row: &str) -> &str {
    row.trim_end()
        .strip_suffix(IN_BACKGROUND)
        .and_then(|rest| rest.strip_suffix(" · "))
        .unwrap_or(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_count_suffix_strips_only_itself() {
        let row = format!("• Ran cargo check{}", line_count_suffix(12));
        assert_eq!(row, "• Ran cargo check · +12 lines");
        assert_eq!(strip_line_count_suffix(&row), "• Ran cargo check");
        assert_eq!(line_count_suffix(1), " · +1 line");
        assert_eq!(strip_line_count_suffix("• Ran cargo check · +1 line"), "• Ran cargo check");
        for other in ["• Ran cargo check", "• Ran echo · +x lines", "• Ran echo '3 lines'"] {
            assert_eq!(strip_line_count_suffix(other), other);
        }
    }

    #[test]
    fn background_suffix_strips_only_itself() {
        assert_eq!(
            strip_background_suffix("• Ran npm run dev · +3 lines · in background"),
            "• Ran npm run dev · +3 lines"
        );
        for other in ["• Ran npm run dev", "• Ran echo in background"] {
            assert_eq!(strip_background_suffix(other), other);
        }
    }
}
