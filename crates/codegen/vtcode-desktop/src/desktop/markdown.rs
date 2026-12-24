use std::{cell::RefCell, collections::VecDeque, sync::Arc, time::Duration};

use gpui_kit::Styled;
use gpui_kit::base::{Easing, TextView, TextViewMotion, TextViewStyle};
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, ClipboardItem, ImageCacheError, ImageSource, SharedString, TestSupportExt, div, relative};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PreparedMarkdown {
    pub markdown: SharedString,
    pub accessible_text: SharedString,
    /// Whether the source contains a Markdown list. Kit lays list-item text out
    /// in a `flex_1` (basis-zero) column, so a list reports marker-only
    /// intrinsic width and a shrink-to-fit bubble collapses around it. Callers
    /// give list content a definite bubble width instead.
    pub has_list: bool,
}

/// Transcript body leading. 1.6 matches Kit's own fenced-code default
/// (`gpui-base` code blocks use 1.6) while staying above the WCAG 1.4.8
/// 1.5 floor for body copy.
const TRANSCRIPT_LINE_HEIGHT: f32 = 1.6;
const _: () = assert!(TRANSCRIPT_LINE_HEIGHT >= 1.5, "WCAG 1.4.8 needs at least 1.5x body leading");

/// Source edit: replace `source[start..end]` with `replacement`.
/// Insertions use `start == end`.
struct SourceEdit {
    start: usize,
    end: usize,
    replacement: String,
}

/// Apply collected edits in one forward pass. `None` when a range falls
/// outside the source or overlaps another range (never for parser ranges);
/// callers fail closed to [`invalid_markdown`].
///
/// Parser offsets refer to the immutable source, so walking them in ascending
/// order keeps the next offset valid. The previous back-to-front `format!`
/// loop re-copied the whole buffer once per edit — quadratic for a body with
/// many raw-HTML spans. A single pass is O(source + edits) and matches the
/// content-keyed cache's goal of keeping render-time work cheap.
fn apply_source_edits(source: &str, edits: &mut [SourceEdit]) -> Option<String> {
    edits.sort_by_key(|edit| edit.start);
    let mut out = String::with_capacity(source.len());
    let mut cursor = 0;
    for edit in edits {
        if edit.start < cursor || edit.end < edit.start || edit.end > source.len() {
            return None;
        }
        out.push_str(source.get(cursor..edit.start)?);
        out.push_str(&edit.replacement);
        cursor = edit.end;
    }
    out.push_str(source.get(cursor..)?);
    Some(out)
}

/// Preserve Markdown structure and derive readable text while dropping raw
/// HTML. Code fences of every language pass through untouched.
pub(super) fn prepare_markdown(source: &SharedString) -> PreparedMarkdown {
    let mut accessible_text = String::new();
    let mut has_list = false;
    let mut edits: Vec<SourceEdit> = Vec::new();
    for (event, range) in Parser::new(source).into_offset_iter() {
        append_accessible_text(&mut accessible_text, &event);
        if matches!(event, Event::Start(Tag::List(_))) {
            has_list = true;
        }
        if matches!(event, Event::Html(_) | Event::InlineHtml(_)) {
            edits.push(SourceEdit {
                start: range.start,
                end: range.end,
                replacement: String::new(),
            });
        }
    }
    let markdown = if edits.is_empty() {
        source.clone()
    } else {
        let Some(rewritten) = apply_source_edits(source, &mut edits) else {
            return invalid_markdown();
        };
        rewritten.into()
    };
    PreparedMarkdown {
        markdown,
        accessible_text: accessible_text.trim().to_string().into(),
        has_list,
    }
}

/// How many distinct Markdown sources retain their prepared projection between
/// frames. Bounded so a long session streaming many distinct bodies cannot grow
/// the cache without limit; most views revisit only a handful of sources.
const PREPARED_MARKDOWN_CACHE_CAPACITY: usize = 16;

thread_local! {
    /// Content-keyed cache of parsed Markdown projections (most-recent first).
    ///
    /// The immutable source text *is* the key, so there is nothing to
    /// invalidate: a changed source is simply a different key. Render paths ask
    /// for a source each frame and pay the parse only on a miss, which keeps the
    /// per-frame formatter cheap without any sync state. Transcript rows already
    /// prepare once at store time ([`super::transcript::TranscriptItem`]); this
    /// cache serves the render-time paths (interaction details and plan
    /// viewers) that only have a borrowed source.
    static PREPARED_MARKDOWN_CACHE: RefCell<VecDeque<(SharedString, PreparedMarkdown)>> =
        const { RefCell::new(VecDeque::new()) };
}

/// Prepare a Markdown source, reusing a previously prepared projection for the
/// same content. Call this from render paths instead of [`prepare_markdown`] so
/// repeated frames over an unchanged source skip the parse.
pub(super) fn prepared_markdown(source: &SharedString) -> PreparedMarkdown {
    PREPARED_MARKDOWN_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(index) = cache.iter().position(|(key, _)| key == source)
            && let Some((_, prepared)) = cache.remove(index)
        {
            let result = prepared.clone();
            cache.push_front((source.clone(), prepared));
            return result;
        }
        let prepared = prepare_markdown(source);
        if cache.len() == PREPARED_MARKDOWN_CACHE_CAPACITY {
            let _ = cache.pop_back();
        }
        cache.push_front((source.clone(), prepared.clone()));
        prepared
    })
}

#[cfg(test)]
pub(super) fn clear_prepared_markdown_cache() {
    PREPARED_MARKDOWN_CACHE.with(|cache| cache.borrow_mut().clear());
}

#[cfg(test)]
pub(super) fn prepared_markdown_cache_len() -> usize {
    PREPARED_MARKDOWN_CACHE.with(|cache| cache.borrow().len())
}

fn invalid_markdown() -> PreparedMarkdown {
    let message = SharedString::from(rust_i18n::t!("app.markdown.render_error").to_string());
    PreparedMarkdown {
        markdown: message.clone(),
        accessible_text: message,
        has_list: false,
    }
}

fn append_accessible_text(output: &mut String, event: &Event<'_>) {
    match event {
        Event::Text(text) | Event::Code(text) | Event::InlineMath(text) | Event::DisplayMath(text) => {
            output.push_str(text);
        }
        Event::SoftBreak | Event::HardBreak => append_separator(output, ' '),
        Event::TaskListMarker(checked) => {
            append_separator(output, ' ');
            output.push_str(if *checked { "checked " } else { "unchecked " });
        }
        Event::Start(tag) if is_block_start(tag) => append_block_separator(output),
        Event::End(tag) if is_block_end(*tag) => append_block_separator(output),
        Event::End(TagEnd::TableCell) => append_separator(output, ' '),
        Event::Rule => append_block_separator(output),
        Event::FootnoteReference(reference) => {
            append_separator(output, ' ');
            output.push_str(reference);
        }
        _ => {}
    }
}

fn is_block_start(tag: &Tag<'_>) -> bool {
    matches!(
        tag,
        Tag::Paragraph
            | Tag::Heading { .. }
            | Tag::BlockQuote(_)
            | Tag::CodeBlock(_)
            | Tag::HtmlBlock
            | Tag::List(_)
            | Tag::Item
            | Tag::FootnoteDefinition(_)
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::Table(_)
            | Tag::TableHead
            | Tag::TableRow
    )
}

fn is_block_end(tag: TagEnd) -> bool {
    matches!(
        tag,
        TagEnd::Paragraph
            | TagEnd::Heading(_)
            | TagEnd::BlockQuote(_)
            | TagEnd::CodeBlock
            | TagEnd::HtmlBlock
            | TagEnd::List(_)
            | TagEnd::Item
            | TagEnd::FootnoteDefinition
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::Table
            | TagEnd::TableHead
            | TagEnd::TableRow
    )
}

fn append_block_separator(output: &mut String) {
    while output.ends_with(' ') {
        let _ = output.pop();
    }
    if !output.is_empty() && !output.ends_with('\n') {
        output.push('\n');
    }
}

fn append_separator(output: &mut String, separator: char) {
    if !output.is_empty() && !output.chars().last().is_some_and(char::is_whitespace) {
        output.push(separator);
    }
}

/// Maximum height of one fenced code block inside the shared transcript
/// surfaces. Agent output can emit a whole file in a single fence; without a
/// cap that block becomes an unbounded row inside the virtualized transcript,
/// inflating measured list geometry and burying the rest of the conversation.
/// Kit's scroll mode gives the block its own scrollbar and consumes wheel input
/// until its edge, so the enclosing list only scrolls once the code has reached
/// the end. Surfaces whose enclosing region already owns vertical scrolling use
/// [`interaction_markdown_style`]'s unbounded blocks instead.
const CODE_BLOCK_MAX_HEIGHT_REMS: f32 = 24.0;

/// Code-block box styling shared by every Markdown/HTML surface. A `Some`
/// height caps the block (the caller decides whether Kit's vertical scroll
/// mode applies); `None` leaves the block at its natural height for hosts whose
/// enclosing region already owns vertical scrolling.
///
/// Code-viewer treatment: a distinct inset surface with a defined edge,
/// comfortable reading rhythm, and a tabular mono face so columns of output
/// stay aligned. The radius/border/shadow match the transcript card language;
/// the background is one step below the panel fill so fences read as embedded
/// viewers rather than bare text.
fn code_block_style_with_limit(cx: &gpui_kit::App, max_height_rems: Option<f32>) -> gpui_kit::StyleRefinement {
    let colors = cx.theme().colors;
    let code_background = code_background_color(cx);
    let mut style = div()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(cx.theme().mono_font_size)
        .line_height(relative(1.6))
        .bg(code_background)
        .border_1()
        .border_color(colors.border)
        .rounded(cx.theme().radius_lg)
        .shadow_xs()
        .when_some(max_height_rems, |this, height| this.max_h(gpui_kit::rems(height)))
        // Reserve room for the faded icon-only copy action in the top-right
        // corner. Uniform padding grows the measured block height and breaks
        // the crowded-approval regression test; right-only padding keeps the
        // first wrapped line clear without changing vertical rhythm.
        .pr_8()
        .style()
        .clone();
    // Long shell lines (e.g. approval `awk` commands) clip at the block edge
    // instead of painting under the top-right copy action.
    style.overflow.x = Some(gpui_kit::Overflow::Scroll);
    style
}

/// The single source of truth for code-block box styling across every
/// transcript Markdown/HTML surface. Callers needing extra refinements (e.g.
/// wrapping a long shell command) must refine on top of this; replacing the
/// `code_block` style wholesale silently drops the height cap and scroll mode.
/// A host that owns its own vertical scroller (the interaction body) uses
/// [`interaction_markdown_style`] instead.
pub(super) fn code_block_style(cx: &gpui_kit::App) -> gpui_kit::StyleRefinement {
    let mut style = code_block_style_with_limit(cx, Some(CODE_BLOCK_MAX_HEIGHT_REMS));
    // Kit opts a code block into its own scroll region when `overflow.y` is
    // Scroll: the block gains a scrollbar and consumes the wheel until its
    // edge, so it cannot inflate a row inside the virtualized transcript.
    style.overflow.y = Some(gpui_kit::Overflow::Scroll);
    style
}

/// Faded icon-only action for every code surface, such as copy. A text label
/// would paint over the first wrapped line, so the icon idles at 0.1 opacity
/// and restores full opacity on hover or keyboard focus.
///
/// Two reveal modes share this helper:
/// - row surfaces (tool-command card) pass `revealed=true` once the row is
///   hovered/focused;
/// - markdown fences pass `revealed=false` and rely on their own hover or
///   keyboard focus. Kit scopes each block's action ids per code block
///   (`block_element_id`), so sibling fences stay independent without a
///   per-block hover group here.
pub(super) fn code_action_button(
    id: impl Into<gpui_kit::ElementId>,
    icon: impl Into<gpui_kit::component::Icon>,
    label: String,
    revealed: bool,
    action: impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + Send + Sync + 'static,
) -> impl IntoElement {
    use gpui_kit::Styled;
    use gpui_kit::component::Sizable;

    // `desktop_ghost_button` already sets its own hover style, so the fade
    // lives on a plain wrapper div: idle 0.1, full opacity when the button
    // itself is hovered or keyboard-focused. This keeps one hover-style
    // owner per element (GPUI panics on a second `.hover(...)`).
    div()
        .when(!revealed, |wrapper| {
            wrapper
                .opacity(0.1)
                .hover(|style| style.opacity(1.0))
                // Keyboard focus lands on the button inside the wrapper, so
                // watch the subtree (`in_focus`) rather than the wrapper
                // itself. `focus_visible` never fires here: the wrapper is
                // not focusable and owns no focus handle.
                .in_focus(|style| style.opacity(1.0))
        })
        .child(
            super::view::desktop_ghost_button(id)
                .icon(icon)
                .accessibility_label(label.clone())
                .tooltip(label)
                .xsmall()
                .on_click(move |_, window, cx| action(window, cx)),
        )
}

fn markdown_style_with_code_block(cx: &gpui_kit::App, code_block: gpui_kit::StyleRefinement) -> TextViewStyle {
    let colors = cx.theme().colors;
    let mut table_head = div()
        .bg(colors.table_head)
        .text_color(super::themes::filled_button_foreground(colors.table_head));
    // Inset viewer surface: one step below the panel fill so fences read as
    // embedded viewers, with the panel border to hold the edge in both
    // light and dark themes. Inline code keeps the brighter accent pill so
    // spans stay distinct from full blocks.
    let code_background = code_background_color(cx);
    // Borrow the base theme global instead of `Theme::global`, which clones
    // the whole token set on every call.
    let default_theme;
    let base_theme = match cx.try_global::<gpui_kit::base::Theme>() {
        Some(theme) => theme,
        None => {
            default_theme = gpui_kit::base::Theme::default();
            &default_theme
        }
    };
    TextViewStyle::from_theme(base_theme)
        .with_code_block(code_block)
        .with_code_background(code_background)
        .with_link(colors.link)
        .with_muted_foreground(super::themes::muted_text(&colors))
        .with_paragraph_gap(gpui_kit::rems(1.))
        .with_inline_code(gpui_kit::HighlightStyle {
            color: Some(colors.foreground),
            background_color: Some(colors.accent),
            ..Default::default()
        })
        .with_table_head(table_head.style().clone())
}

/// Every theme input the markdown style builders read, as one comparable
/// key: the base-theme tokens `TextViewStyle::from_theme` consumes, the
/// component colors the builders apply on top, and the mono/radius metrics
/// the code-block style reads. `muted_text` is itself cached by its
/// `(popover, foreground)` pair, both of which appear here.
#[derive(PartialEq)]
struct MarkdownStyleKey {
    capped: bool,
    dark: bool,
    base_foreground: gpui_kit::Hsla,
    base_muted_foreground: gpui_kit::Hsla,
    base_primary: gpui_kit::Hsla,
    base_selection: gpui_kit::Hsla,
    base_accent: gpui_kit::Hsla,
    base_border: gpui_kit::Hsla,
    foreground: gpui_kit::Hsla,
    accent: gpui_kit::Hsla,
    border: gpui_kit::Hsla,
    link: gpui_kit::Hsla,
    secondary: gpui_kit::Hsla,
    table_head: gpui_kit::Hsla,
    popover: gpui_kit::Hsla,
    mono_font_family: String,
    mono_font_size: gpui_kit::Pixels,
    radius_lg: gpui_kit::Pixels,
}

fn markdown_style_key(cx: &gpui_kit::App, capped: bool) -> MarkdownStyleKey {
    let theme = cx.theme();
    let colors = &theme.colors;
    let default_theme;
    let base = match cx.try_global::<gpui_kit::base::Theme>() {
        Some(theme) => theme,
        None => {
            default_theme = gpui_kit::base::Theme::default();
            &default_theme
        }
    };
    let base_colors = &base.tokens.colors;
    MarkdownStyleKey {
        capped,
        dark: base.appearance == gpui_kit::base::ThemeAppearance::Dark,
        base_foreground: base_colors.foreground,
        base_muted_foreground: base_colors.muted_foreground,
        base_primary: base_colors.primary,
        base_selection: base_colors.selection,
        base_accent: base_colors.accent,
        base_border: base_colors.border,
        foreground: colors.foreground,
        accent: colors.accent,
        border: colors.border,
        link: colors.link,
        secondary: colors.secondary,
        table_head: colors.table_head,
        popover: colors.popover,
        mono_font_family: theme.mono_font_family.to_string(),
        mono_font_size: theme.mono_font_size,
        radius_lg: theme.radius_lg,
    }
}

thread_local! {
    /// Built markdown styles by theme key, on the UI thread (the only
    /// caller). Holds both capped variants; a theme edit changes the key
    /// and rebuilds exactly once. Bounded like the `muted_text` cache: a
    /// clear costs one rebuild, never correctness.
    static MARKDOWN_STYLE_CACHE: RefCell<Vec<(MarkdownStyleKey, TextViewStyle)>> =
        const { RefCell::new(Vec::new()) };
}

fn cached_markdown_style(cx: &gpui_kit::App, capped: bool, build: impl FnOnce() -> TextViewStyle) -> TextViewStyle {
    let key = markdown_style_key(cx, capped);
    let hit = MARKDOWN_STYLE_CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|(cached_key, _)| *cached_key == key)
            .map(|(_, style)| style.clone())
    });
    if let Some(style) = hit {
        return style;
    }
    let style = build();
    MARKDOWN_STYLE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= 4 {
            cache.clear();
        }
        cache.push((key, style.clone()));
    });
    style
}

pub(super) fn markdown_style(cx: &gpui_kit::App) -> TextViewStyle {
    cached_markdown_style(cx, true, || markdown_style_with_code_block(cx, code_block_style(cx)))
}

/// Markdown style for interaction details, where the capped interaction body
/// is the single vertical scroll region. Fenced code blocks keep the shared
/// viewer look but grow to their natural height: a nested 24rem cap can exceed
/// the body cap, so the body mask sliced the command mid-line and hid its
/// bottom border, and wheel input stayed trapped in a second scroll region
/// offset from the body's scrollbar.
pub(super) fn interaction_markdown_style(cx: &gpui_kit::App) -> TextViewStyle {
    cached_markdown_style(cx, false, || markdown_style_with_code_block(cx, code_block_style_with_limit(cx, None)))
}

pub(super) fn render_markdown(id: String, source: SharedString, streaming: bool, cx: &gpui_kit::App) -> TextView {
    render_markdown_with_style(id, source, streaming, markdown_style(cx))
}

/// Transcript Markdown with a caller-supplied style, so the per-frame row
/// loop hoists one style build instead of rebuilding it per visible row.
pub(super) fn render_markdown_with_style(
    id: String,
    source: SharedString,
    streaming: bool,
    style: TextViewStyle,
) -> TextView {
    let text_view = harden_transcript_text_view(TextView::markdown(id, source).style(style));

    if streaming {
        text_view.motion(streaming_motion())
    } else {
        text_view
    }
}

/// Read-only code preview for one non-markdown text file: the bounded text
/// renders as a single fenced code block through the shared Markdown
/// pipeline, so Kit's syntax highlighter paints it with the app theme while
/// the transcript hardening keeps links inert. The fence is longer than any
/// backtick run in the source, so even nested fences remain in one block.
pub(super) fn render_code_preview(id: String, rel_path: &str, text: SharedString, cx: &gpui_kit::App) -> TextView {
    render_code_preview_with_style(id, rel_path, text, markdown_style(cx))
}

/// Code preview with a caller-owned style, matching the Markdown path's
/// hoisted-style contract so callers do not build and discard a default style.
pub(super) fn render_code_preview_with_style(
    id: String,
    rel_path: &str,
    text: SharedString,
    style: TextViewStyle,
) -> TextView {
    render_markdown_with_style(id, code_preview_markdown(rel_path, &text).into(), false, style)
}

fn code_preview_markdown(rel_path: &str, text: &str) -> String {
    let longest_run = text.split(|character| character != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest_run.saturating_add(1).max(8));
    match code_fence_language(rel_path) {
        Some(language) => format!("{fence}{language}\n{text}\n{fence}"),
        None => format!("{fence}\n{text}\n{fence}"),
    }
}

/// Fence language token for a file extension. Kit's highlighter resolves
/// these tokens to grammars; unmapped extensions render unhighlighted
/// rather than guessing from the path shape.
fn code_fence_language(rel_path: &str) -> Option<&'static str> {
    let extension = rel_path.rsplit_once('.')?.1.to_ascii_lowercase();
    let extension: &str = &extension;
    Some(match extension {
        "rs" => "rust",
        "ts" | "tsx" | "mts" | "cts" => "typescript",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "py" | "pyi" => "python",
        "go" => "go",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" => "cpp",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "rb" => "ruby",
        "php" => "php",
        "sh" | "bash" | "zsh" => "bash",
        "ps1" => "powershell",
        "lua" => "lua",
        "dart" => "dart",
        "zig" => "zig",
        "sql" => "sql",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "html" | "htm" => "html",
        "xml" => "xml",
        "css" | "scss" | "less" => "css",
        _ => return None,
    })
}

/// Fixed height of the inset markdown viewer. Kit's scrollable TextView
/// virtualizes through `gpui::list` and requires a fixed-height parent;
/// 16rem shows roughly ten lines while the surrounding scroller yields
/// the space.
const MARKDOWN_VIEW_PANEL_HEIGHT_REMS: f32 = 16.0;

/// Whether an interaction carries plan markdown worth showing. `None` and
/// blank share one hiding rule so the interaction toggle and plan expander
/// cannot disagree.
pub(super) fn has_viewable_plan_markdown(plan_markdown: Option<&str>) -> bool {
    plan_markdown.is_some_and(|markdown| !markdown.trim().is_empty())
}

/// Geometry for [`render_markdown_view`]: inset panels own a fixed
/// scrollport, while pane-filling hosts supply a definite height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MarkdownViewHeight {
    /// Fixed-height inset box.
    Panel,
}

/// Framed scrollable markdown viewer: the shared hardened Kit TextView.
/// Used by the plan-proposal expander. Parsing goes through
/// [`prepared_markdown`], so repeated frames over an unchanged source reuse
/// the projection instead of re-parsing it.
pub(super) fn render_markdown_view(
    id: String,
    source: SharedString,
    height: MarkdownViewHeight,
    cx: &gpui_kit::App,
) -> AnyElement {
    let colors = cx.theme().colors;
    let prepared = prepared_markdown(&source);
    let frame = div()
        .id(id.clone())
        .test_support()
        .role(gpui_kit::Role::Label)
        .aria_label(prepared.accessible_text.clone())
        .w_full()
        .min_w_0();
    let frame = match height {
        MarkdownViewHeight::Panel => frame
            .h(gpui_kit::rems(MARKDOWN_VIEW_PANEL_HEIGHT_REMS))
            .rounded_md()
            .border_1()
            .border_color(super::themes::soft_edge_color(&colors))
            .bg(colors.background)
            .overflow_hidden()
            .p_3(),
    };
    frame
        .child(
            render_markdown_with_style(format!("{id}-md"), prepared.markdown, false, markdown_style(cx))
                .scrollable(true),
        )
        .into_any_element()
}

/// Tool-output body: literal text only.
///
/// Captured output is projected to its human form at store time (see
/// `output_sections::human_output_text`), so renderers never see the
/// `Structured output:` metadata envelope — there is no JSON branch to keep
/// in sync here. Call sites reuse this same tail for accessibility labels
/// and copies.
pub(super) fn render_output_text(tail: &SharedString) -> AnyElement {
    div().child(tail.clone()).into_any_element()
}

/// Window-selectable output for the output viewer body.
///
/// `SelectableText` registers one stable participant per render and projects
/// the laid-out text back to UTF-8 byte ranges, so a drag selects and copies
/// exactly the captured output on screen. The compact transcript excerpt
/// keeps the plain renderer: its row already owns the click-to-expand gesture
/// and a full-output copy button.
pub(super) fn render_selectable_output_text(id: impl Into<gpui_kit::ElementId>, tail: &SharedString) -> AnyElement {
    gpui_kit::base::SelectableText::new(id, tail.clone()).into_any_element()
}

fn harden_transcript_text_view(text_view: TextView) -> TextView {
    text_view
        // Conversation prose is selectable, but the surrounding transcript row
        // also responds to clicks. An I-beam on hover would read as an editing
        // field and a pointing hand would promise navigation over every word:
        // keep the arrow over text, links, and in-progress drags keep their own
        // cursors (pinned Kit `TextView` contract, CC BY 4.0).
        .cursor_default()
        // Shared by the Markdown and HTML transcript paths so conversation
        // text and app previews keep the same vertical rhythm.
        .line_height(relative(TRANSCRIPT_LINE_HEIGHT))
        .scrollable(false)
        // A richer renderer must not fetch URLs or local files from agent output:
        // every image stays blocked.
        .image_source(|_| blocked_image_source())
        // Links that fail the gate never paint as links at all (no link
        // color or underline, not clickable) instead of rendering as links
        // that refuse to open. The click handler below stays as the opener
        // for the surviving web links.
        .link(|link, _| transcript_link_target(link))
        .on_link_click(|url, event, _, cx| {
            if !event.is_right_click()
                && let Some(url) = external_web_url(url)
            {
                cx.open_url(url.as_str());
            }
        })
        .code_block_actions(|block, _, cx| {
            let code = block.code();
            // All markdown fences share one copy treatment: the faded
            // icon-only control (0.1 idle, full on hover/focus) with the
            // fence language as its header label. Kit scopes each block's
            // action ids per code block, so sibling fences stay independent
            // without a per-block hover group here.
            fenced_copy_action("copy-code", block.lang(), code.to_string(), cx).into_any_element()
        })
}

/// Fenced-code header row: the language tag (when the fence names one)
/// pinned left of the faded copy icon, sharing the block's top-right action
/// corner. Kit suppresses its own language label whenever custom actions
/// exist, so fences would otherwise lose the `rust`/`bash` cue entirely.
/// The tag shows the canonical language name (Kit's `language_name` alias
/// map: `rs` renders as `rust`, `sh` as `bash`), matching what the
/// highlighter actually resolves rather than the raw fence token.
fn fenced_copy_action(
    id: impl Into<gpui_kit::ElementId>,
    lang: Option<SharedString>,
    code: String,
    cx: &gpui_kit::App,
) -> impl IntoElement {
    use gpui_kit::Styled;

    let copy = move |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
        cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
        super::notifications::copied_to_clipboard(window, cx);
    };
    let theme = cx.theme();
    let lang = lang.filter(|lang| !lang.is_empty()).map(|lang| canonical_fence_language(&lang));
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        // Match Kit's pinned action corner: the actions wrapper already
        // paints the block background behind this row, so the label and
        // icon read as one header pill instead of floating text. The fill
        // comes from `code_background_color` (currently `secondary`); keep
        // the pill on the same fill so the header reads as part of the
        // viewer, not a floating chip.
        .bg(code_background_color(cx))
        .rounded(theme.radius_lg)
        .when_some(lang, |row, lang| {
            row.child(
                div()
                    .font_family(theme.font_family.clone())
                    .text_xs()
                    .text_color(super::themes::muted_text(&theme.colors))
                    .child(lang),
            )
        })
        .child(code_action_button(
            id,
            gpui_kit::component::IconName::Copy,
            rust_i18n::t!("app.markdown.copy_code").to_string(),
            false,
            copy,
        ))
}

/// Canonical display name for a fence language token. Delegates to Kit's
/// `language_name` alias map, so the header tag agrees with the grammar the
/// highlighter resolves (`rs` renders as `rust`, `sh` as `bash`) by
/// construction — there is no mirrored table here to drift. Unknown tokens
/// pass through lowercased, matching Kit's `to_lowercase` fallback; empty
/// input yields no tag.
///
/// `code_fence_language` (extension -> token, for file paths) feeds this
/// function (token -> display name, for fence headers): `main.rs` resolves
/// to `rust` via the extension table, then renders as `rust` via Kit's
/// alias table. Alias tokens never hit the extension table.
fn canonical_fence_language(token: &str) -> SharedString {
    gpui_kit::component::highlighter::language_name(token)
}

/// Single source for the code-viewer fill: the inset surface every fence,
/// preview, and header pill paints. `code_block_style` and the fenced
/// header read this so a future fill change cannot strand the pill on the
/// old color.
fn code_background_color(cx: &gpui_kit::App) -> gpui_kit::Hsla {
    cx.theme().colors.secondary
}

/// Fade-in length for streamed transcript chunks. Matches Kit's own
/// streaming preset (280ms) and stays under the 300ms UI-animation
/// ceiling; chunks fade as one (zero stagger) for calm streaming text.
const STREAMING_FADE_MS: u64 = 280;
const _: () = assert!(STREAMING_FADE_MS <= 300, "stream fade must stay under the 300ms UI-animation ceiling");

fn streaming_motion() -> TextViewMotion {
    TextViewMotion::default()
        .with_stream_fade(Duration::from_millis(STREAMING_FADE_MS))
        .with_stream_fade_easing(Easing::EaseOut)
}

fn blocked_image_source() -> ImageSource {
    ImageSource::Custom(Arc::new(|_, _| {
        Some(Err(ImageCacheError::Asset(rust_i18n::t!("app.markdown.images_blocked").to_string().into())))
    }))
}

/// Fail-closed gate for opening a remote URL in the browser: http(s) with a
/// host and no embedded credentials or control characters. Shared by
/// transcript links and the update changelog viewer.
pub(super) fn external_web_url(raw_url: &str) -> Option<url::Url> {
    if raw_url.chars().any(char::is_control) {
        return None;
    }

    let url = url::Url::parse(raw_url).ok()?;
    let is_web_scheme = matches!(url.scheme(), "http" | "https");
    let has_host = url.host().is_some();
    let has_no_embedded_credentials = url.username().is_empty() && url.password().is_none();

    (is_web_scheme && has_host && has_no_embedded_credentials).then_some(url)
}

/// Draw-time link filter for [`harden_transcript_text_view`]: keep links
/// that pass [`external_web_url`], drop the rest to plain text. Runs per
/// draw per link, so it stays a pure URL check with no I/O.
fn transcript_link_target(link: &gpui_kit::base::text::Link) -> Option<gpui_kit::base::text::Link> {
    external_web_url(&link.url).map(|_| link.clone())
}

#[cfg(test)]
mod tests;
