//! Bounded HTML-to-readable-text extraction for `web_fetch` previews.
//!
//! Fetched HTML pages used to preview as raw markup (scripts, styles, and
//! navigation chrome included), spending model context on non-content. This
//! module extracts the readable text instead: non-readable containers and
//! comments are stripped, remaining tags are removed, entities are decoded,
//! and whitespace is collapsed. The raw body is untouched — it still lands
//! in `temp_file` for full reads.
//!
//! Extraction uses the existing HTML tokenizer rather than regular expressions.
//! It needs source-order text, not a DOM, so tokenization is sufficient and
//! avoids adding another parser dependency.

use astral_html::Token;
use std::borrow::Cow;
use vtcode_commons::formatting::collapse_whitespace;

/// Whether `content` looks like an HTML document: first non-whitespace
/// (BOM-tolerant) byte is `<` and a tag close exists. Full pages from
/// `web_fetch` start with `<!doctype` or `<html>`; JSON, Markdown, and
/// plain text take the raw preview path instead.
pub(super) fn looks_like_html(content: &str) -> bool {
    let trimmed = content.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '\u{FEFF}');
    trimmed.as_bytes().first() == Some(&b'<') && trimmed.contains('>')
}

/// Extract readable text from an HTML document: the `<title>` first (when
/// present), then the body with scripts, styles, comments, and head
/// metadata removed. Returns empty when nothing readable remains.
pub(super) fn extract_text_preview(html: &str) -> String {
    let mut title = String::new();
    let mut body = String::new();
    let mut excluded_tag: Option<Cow<'_, str>> = None;
    let mut excluded_depth = 0usize;
    let mut head_depth = 0usize;
    let mut title_open = false;
    let mut title_seen = false;

    for token in astral_html::Reader::new(html) {
        match token {
            Token::StartTag(tag) => {
                let name = tag.name.as_ref();
                if let Some(open_tag) = excluded_tag.as_deref() {
                    if name == open_tag {
                        excluded_depth += 1;
                    }
                    continue;
                }

                if is_unreadable_tag(name) {
                    // HTML ignores self-closing syntax on non-void elements.
                    // Only foreign SVG content honors `<svg />` as closed.
                    if !(name == "svg" && tag.self_closing) {
                        if head_depth == 0 {
                            body.push(' ');
                        }
                        excluded_tag = Some(tag.name.clone());
                        excluded_depth = 1;
                    }
                    continue;
                }

                if name == "head" {
                    head_depth += 1;
                    continue;
                }
                if name == "body" && head_depth > 0 {
                    head_depth = 0;
                }
                if name == "title" && !title_seen {
                    title_open = true;
                    continue;
                }

                if head_depth == 0 && !title_open {
                    body.push(' ');
                }
            }
            Token::EndTag(tag) => {
                let name = tag.name.as_ref();
                if let Some(open_tag) = excluded_tag.as_deref() {
                    if name == open_tag {
                        excluded_depth -= 1;
                        if excluded_depth == 0 {
                            excluded_tag = None;
                            if head_depth == 0 {
                                body.push(' ');
                            }
                        }
                    }
                    continue;
                }

                if name == "head" {
                    head_depth = head_depth.saturating_sub(1);
                    continue;
                }
                if name == "title" && title_open {
                    title_open = false;
                    title_seen = true;
                    continue;
                }

                if head_depth == 0 && !title_open {
                    body.push(' ');
                }
            }
            Token::Text(text) => {
                if excluded_tag.is_some() {
                    continue;
                }
                if title_open {
                    title.push_str(&text);
                } else if head_depth == 0 {
                    body.push_str(&text);
                }
            }
            Token::Comment(_) => {
                if excluded_tag.is_none() && head_depth == 0 && !title_open {
                    body.push(' ');
                }
            }
            Token::Doctype(_) | Token::ProcessingInstruction { .. } => {}
        }
    }

    let title = collapse_whitespace(&title);
    let body = collapse_whitespace(&body);
    match (title.is_empty(), body.is_empty()) {
        (true, _) => body,
        (_, true) => title,
        (false, false) => format!("{title}\n\n{body}"),
    }
}

fn is_unreadable_tag(name: &str) -> bool {
    matches!(name, "script" | "style" | "noscript" | "template" | "svg")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_unreadable_blocks_and_comments_but_keeps_title_and_body() {
        let html = "<!doctype html><html><head><title>Example &amp; Co</title>\
            <style>.x{color:red}</style><script>alert(1)</script></head>\
            <body><!-- nav --><nav><a href=\"/\">Home</a></nav>\
            <main><h1>Hello &#65;</h1><p>World</p></main>\
            <svg><circle cx=\"1\"/></svg></body></html>";
        let text = extract_text_preview(html);
        assert!(text.starts_with("Example & Co"), "title first; got: {text}");
        assert!(text.contains("Hello A"), "entity decoded; got: {text}");
        assert!(text.contains("World"), "body kept; got: {text}");
        assert!(!text.contains("alert"), "script stripped; got: {text}");
        assert!(!text.contains("color:red"), "style stripped; got: {text}");
        assert!(!text.contains("nav"), "comment stripped; got: {text}");
        assert!(!text.contains('<'), "no tags remain; got: {text}");
    }

    #[test]
    fn style_after_content_does_not_eat_body() {
        let html = "<div><p>Keep me</p></div><style>.late{display:none}</style><p>And me</p>";
        assert_eq!(extract_text_preview(html), "Keep me And me");
    }

    #[test]
    fn quoted_attribute_angle_bracket_does_not_leak_into_text() {
        let html = "<p title=\"1 > 0\">Keep</p>";
        assert_eq!(extract_text_preview(html), "Keep");
    }

    #[test]
    fn self_closing_script_syntax_still_suppresses_raw_text() {
        let html = "<p>Before</p><script/>hidden</script><p>After</p>";
        assert_eq!(extract_text_preview(html), "Before After");
    }

    #[test]
    fn self_closing_svg_does_not_suppress_following_content() {
        assert_eq!(extract_text_preview("<p>Before</p><svg/><p>After</p>"), "Before After");
    }

    #[test]
    fn uppercase_unreadable_tags_are_suppressed() {
        assert_eq!(extract_text_preview("<SCRIPT>hidden</SCRIPT><P>Visible</P>"), "Visible");
    }

    #[test]
    fn unclosed_unreadable_block_suppresses_remaining_content() {
        let html = "<p>Before</p><template><p>Hidden</p>";
        assert_eq!(extract_text_preview(html), "Before");
    }

    #[test]
    fn nested_unreadable_blocks_resume_only_after_outer_close() {
        let html = "<p>Before</p><template><template>Hidden</template>Still hidden</template><p>After</p>";
        assert_eq!(extract_text_preview(html), "Before After");
    }

    #[test]
    fn entities_decode_once() {
        assert_eq!(extract_text_preview("<p>&amp;lt; &lt; &#65;</p>"), "&lt; < A");
    }

    #[test]
    fn tokenizer_decodes_numeric_and_named_entities() {
        assert_eq!(extract_text_preview("<p>&#65;&#x42;&#X43; &rsquo;&ldquo;&mdash;</p>"), "ABC ’“—");
    }

    #[test]
    fn body_tag_implicitly_closes_unclosed_head() {
        let html = "<html><head><title>Title</title><body><p>Body</p></html>";
        assert_eq!(extract_text_preview(html), "Title\n\nBody");
    }

    #[test]
    fn title_only_page_returns_title() {
        let html = "<html><head><title>Lonely</title></head><body><script>var x = 1;</script></body></html>";
        assert_eq!(extract_text_preview(html), "Lonely");
    }

    #[test]
    fn looks_like_html_gates_on_leading_angle_bracket() {
        assert!(looks_like_html("<!doctype html><html></html>"));
        assert!(looks_like_html("  \n\t<html><body>hi</body></html>"));
        assert!(looks_like_html("\u{FEFF}<html></html>"));
        assert!(looks_like_html("\u{FEFF} \n<html></html>"));
        assert!(!looks_like_html("{\"key\": \"value > 1\"}"));
        assert!(!looks_like_html("# Markdown docs"));
        assert!(!looks_like_html(""));
        assert!(!looks_like_html("   "));
    }
}
