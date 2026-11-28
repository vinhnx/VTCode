//! Locate the closing prose of an assistant reply for continuation decisions.

/// The last prose paragraph of a reply, where a model states what it does next.
///
/// Fenced code and list-only paragraphs are skipped, so "next i'll update
/// these files:" followed by a list or command block still counts, while
/// intent phrases quoted earlier in a long answer do not. `lines()` also
/// splits CRLF text. A reply with no prose paragraph falls back to its last
/// paragraph.
pub(super) fn closing_prose(text: &str) -> String {
    let mut paragraphs: Vec<Vec<&str>> = vec![Vec::new()];
    let mut in_fence = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with("```") || line.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if line.is_empty() {
            paragraphs.push(Vec::new());
        } else if let Some(paragraph) = paragraphs.last_mut() {
            paragraph.push(line);
        }
    }
    let mut non_empty = paragraphs.iter().rev().filter(|paragraph| !paragraph.is_empty());
    let last = non_empty.clone().next();
    non_empty
        .find(|paragraph| !paragraph.iter().all(|line| is_list_item(line)))
        .or(last)
        .map(|paragraph| paragraph.join("\n"))
        .unwrap_or_default()
}

/// Markdown bullet (`- `, `* `, `+ `) or ordered item (`1. `, `2) `). Bold
/// prose such as `**next:** ...` is not a list item.
fn is_list_item(line: &str) -> bool {
    let bullet = line.strip_prefix(['-', '*', '+']).is_some_and(|rest| rest.starts_with(' '));
    let ordered = line.split_once(['.', ')']).is_some_and(|(number, rest)| {
        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()) && rest.starts_with(' ')
    });
    bullet || ordered
}

#[cfg(test)]
mod tests {
    use super::closing_prose;

    #[test]
    fn returns_last_paragraph_and_ignores_earlier_ones() {
        assert_eq!(closing_prose("state the next step.\n\nno checks run.\n"), "no checks run.");
        assert_eq!(closing_prose("single paragraph only"), "single paragraph only");
        assert_eq!(closing_prose(""), "");
    }

    #[test]
    fn skips_trailing_lists_and_code_fences_but_not_bold_prose() {
        let list = "body.\n\nnext i'll update these files:\n\n- a.rs\n1. b.rs\n2) c.rs\n";
        assert_eq!(closing_prose(list), "next i'll update these files:");
        let fenced = "body.\n\ni'll run the tests next:\n\n```\ncargo test\n\ncargo check\n```\n";
        assert_eq!(closing_prose(fenced), "i'll run the tests next:");
        assert_eq!(closing_prose("body.\n\n**next:** i'll verify.\n"), "**next:** i'll verify.");
    }

    #[test]
    fn splits_crlf_paragraphs_and_falls_back_to_a_list_only_reply() {
        assert_eq!(closing_prose("quoted next step.\r\n\r\ndone.\r\n"), "done.");
        assert_eq!(closing_prose("- only\n- items\n"), "- only\n- items");
    }
}
