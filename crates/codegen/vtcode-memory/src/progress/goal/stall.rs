//! Remaining-work fingerprint for goal stall detection.
//!
//! A goal turn reports what it did and, last, what is still left. When
//! consecutive automatic turns end on the same remaining work, the loop is no
//! longer moving toward the objective (typically the rest needs a human).
//! The fingerprint is the final paragraph of the turn's response, normalized
//! so incidental differences (counts, durations, markdown emphasis, casing,
//! wrapping) do not hide a repeat. It is stored as text rather than a hash
//! so persisted snapshots compare stably across builds.

/// Upper bound on the stored fingerprint, in characters.
const MAX_FINGERPRINT_CHARS: usize = 512;

/// Normalized fingerprint of the last paragraph of `final_text`, or `None`
/// when that paragraph has no letters to compare.
#[must_use]
pub fn goal_residual_fingerprint(final_text: &str) -> Option<String> {
    // Lines of the last paragraph, newest first: skip trailing blank lines,
    // then stop at the blank line that opens the paragraph.
    let mut last_paragraph: Vec<&str> = final_text
        .lines()
        .rev()
        .skip_while(|line| line.trim().is_empty())
        .take_while(|line| !line.trim().is_empty())
        .collect();
    last_paragraph.reverse();
    let mut fingerprint = String::with_capacity(MAX_FINGERPRINT_CHARS);
    let mut chars = 0;
    let mut pending_space = false;
    for ch in last_paragraph.iter().flat_map(|line| line.chars().chain(std::iter::once('\n'))) {
        if ch.is_alphabetic() {
            if pending_space && !fingerprint.is_empty() {
                fingerprint.push(' ');
                chars += 1;
            }
            pending_space = false;
            for lower in ch.to_lowercase() {
                fingerprint.push(lower);
                chars += 1;
            }
        } else {
            // Digits, punctuation, markdown markers and whitespace all act
            // as separators: they vary between otherwise identical reports.
            pending_space = true;
        }
        if chars >= MAX_FINGERPRINT_CHARS {
            break;
        }
    }
    (!fingerprint.is_empty()).then_some(fingerprint)
}

#[cfg(test)]
mod tests {
    use super::goal_residual_fingerprint;

    #[test]
    fn uses_only_the_last_non_empty_paragraph() {
        let text = "Did A.\n\nChecks: 98 passed.\n\nRemaining: visual pass.\n\n";
        assert_eq!(goal_residual_fingerprint(text).as_deref(), Some("remaining visual pass"));
    }

    #[test]
    fn ignores_counts_markdown_case_and_wrapping() {
        let first = "Changed X.\n\n**Remaining:** visual pass - hover each fence (5 checks), `0.1` idle.";
        let second = "Changed Y and Z.\n\nremaining: Visual pass —\nhover each fence (7 checks), `1.0` idle";
        assert_eq!(goal_residual_fingerprint(first), goal_residual_fingerprint(second));
    }

    #[test]
    fn different_remaining_work_differs() {
        let first = goal_residual_fingerprint("Remaining: visual pass on light theme.");
        let second = goal_residual_fingerprint("Remaining: wire the dark theme toggle.");
        assert_ne!(first, second);
    }

    #[test]
    fn no_letters_yields_none() {
        assert_eq!(goal_residual_fingerprint(""), None);
        assert_eq!(goal_residual_fingerprint("\n\n  \n"), None);
        assert_eq!(goal_residual_fingerprint("ok\n\n98/98 -- 5/5"), None);
    }

    #[test]
    fn caps_length_on_char_boundaries() {
        let text = "é".repeat(2_000);
        let fingerprint = goal_residual_fingerprint(&text).expect("letters present");
        assert_eq!(fingerprint.chars().count(), 512);
    }
}
