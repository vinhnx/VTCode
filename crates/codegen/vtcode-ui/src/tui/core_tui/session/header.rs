use std::sync::Arc;

use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph, Wrap},
};

use crate::tui::config::constants::ui;
use crate::tui::core_tui::blocked_status;
use crate::tui::core_tui::style::convert_style;

use super::super::types::{InlineHeaderContext, InlineHeaderHighlight};
use super::cta::{CtaCommand, line_text};
use super::styling::muted_color;
use super::terminal_capabilities;
use super::utils::line_truncation::truncate_line_with_ellipsis_if_overflow;
use super::{Session, ratatui_color_from_ansi, ratatui_style_from_inline};

mod highlights;

pub(crate) fn ultrafast_badge_style(colors_enabled: bool, safe_colors_only: bool, bold_is_bright: bool) -> Style {
    let mut style = Style::default().remove_modifier(Modifier::DIM | Modifier::REVERSED);
    style = if !colors_enabled {
        style.fg(Color::Reset).bg(Color::Reset).add_modifier(Modifier::REVERSED)
    } else if safe_colors_only {
        style.fg(Color::Black).bg(Color::Yellow)
    } else {
        // Black text on the premium #D99A4E fill exceeds WCAG AAA (7:1).
        style.fg(Color::Rgb(0, 0, 0)).bg(Color::Rgb(0xD9, 0x9A, 0x4E))
    };
    if bold_is_bright {
        style.remove_modifier(Modifier::BOLD)
    } else {
        style.add_modifier(Modifier::BOLD)
    }
}

fn clean_reasoning_text(text: &str) -> String {
    vtcode_commons::formatting::clean_reasoning_text(text)
}

fn capitalize_first_letter(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

fn format_model_summary_label(model: &str) -> String {
    model.split('-').map(capitalize_first_letter).collect::<Vec<_>>().join("-")
}

pub(crate) fn primary_agent_header_label(name: Option<&str>) -> String {
    let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) else {
        return "Build".to_string();
    };
    format_model_summary_label(name)
}

fn compact_context_window_label(context_window_size: usize) -> String {
    if context_window_size >= 1_000_000 {
        format!("{}M", context_window_size / 1_000_000)
    } else if context_window_size >= 1_000 {
        format!("{}K", context_window_size / 1_000)
    } else {
        context_window_size.to_string()
    }
}

fn line_is_empty(spans: &[Span<'static>]) -> bool {
    spans.len() == 1 && spans.first().is_some_and(|span| span.content.is_empty())
}

impl Session {
    pub(crate) fn header_lines(&mut self) -> Arc<Vec<Line<'static>>> {
        if let Some(cached) = &self.header_lines_cache {
            return Arc::clone(cached);
        }

        let lines = if self.appearance.hide_header {
            vec![self.header_block_title_for_width(self.transcript_width)]
        } else {
            vec![self.header_compact_line()]
        };
        let arc = Arc::new(lines);
        self.header_lines_cache = Some(Arc::clone(&arc));
        arc
    }

    /// Cached border-block title (rebuilt only when the header cache drops).
    pub(crate) fn header_block_title_cached(&mut self) -> Line<'static> {
        if let Some(title) = &self.header_block_title_cache {
            return title.clone();
        }
        let title = self.header_block_title();
        self.header_block_title_cache = Some(title.clone());
        title
    }

    pub(crate) fn header_height_from_lines(&mut self, width: u16, lines: &[Line<'static>]) -> u16 {
        if self.appearance.hide_header {
            return 1;
        }

        if width == 0 {
            return self.header_rows.max(ui::INLINE_HEADER_HEIGHT);
        }

        if let Some(&height) = self.header_height_cache.get(&width) {
            return height;
        }

        let paragraph = self.build_header_paragraph(lines);
        let measured = paragraph.line_count(width);
        let resolved = u16::try_from(measured).unwrap_or(u16::MAX);
        // Limit to max 3 lines to accommodate suggestions
        let resolved = resolved.clamp(ui::INLINE_HEADER_HEIGHT, 3);
        self.header_height_cache.insert(width, resolved);
        resolved
    }

    pub(crate) fn build_header_paragraph(&self, lines: &[Line<'static>]) -> Paragraph<'static> {
        let text_style = self.header_primary_style();

        if self.appearance.hide_header {
            return Paragraph::new(lines.to_vec()).style(text_style).wrap(Wrap { trim: true });
        }

        let mut border_style = Style::default();
        if let Some(accent) = self.theme.tool_accent.or(self.theme.primary).or(self.theme.foreground) {
            border_style = border_style.fg(ratatui_color_from_ansi(accent));
        }
        let text_style = self.header_primary_style();
        let block = Block::bordered()
            .title(self.header_block_title())
            .border_set(terminal_capabilities::get_border_set())
            .border_style(border_style)
            .style(self.styles.default_style());

        Paragraph::new(lines.to_vec())
            .style(text_style)
            .wrap(Wrap { trim: true })
            .block(block)
    }

    #[cfg(test)]
    pub(crate) fn header_height_for_width(&mut self, width: u16) -> u16 {
        let lines = self.header_lines();
        self.header_height_from_lines(width, lines.as_slice())
    }

    fn header_block_title(&self) -> Line<'static> {
        self.header_block_title_for_width(0)
    }

    fn header_block_title_for_width(&self, width: u16) -> Line<'static> {
        let fallback = InlineHeaderContext::default();
        let version = if self.header_context.version.trim().is_empty() {
            fallback.version
        } else {
            self.header_context.version.clone()
        };

        let app_name = if self.header_context.app_name.trim().is_empty() {
            ui::HEADER_VERSION_PREFIX
        } else {
            self.header_context.app_name.trim()
        };
        let prompt = format!("{}{}", ui::HEADER_VERSION_PROMPT, app_name);
        let version_text =
            format!(" {}{}{}", ui::HEADER_VERSION_LEFT_DELIMITER, version.trim(), ui::HEADER_VERSION_RIGHT_DELIMITER);

        let prompt_style = self.section_title_style();
        let brand = Span::styled(prompt, prompt_style);
        let version = Span::styled(version_text, self.header_secondary_style());
        if self.appearance.hide_header && width > 0 {
            self.header_compact_title(brand, version, usize::from(width))
        } else {
            Line::from(vec![brand, version])
        }
    }

    /// One header row that gives up its least important parts first: version,
    /// then workspace, then brand. The model may shorten, but the state badges
    /// (full-auto, blocked, background work) stay whole for as long as the row
    /// can hold them, because nothing else on screen repeats them all.
    fn header_compact_title(&self, brand: Span<'static>, version: Span<'static>, width: usize) -> Line<'static> {
        let span_width = |spans: &[Span<'static>]| spans.iter().map(Span::width).sum::<usize>();
        let separator = Span::styled(ui::HEADER_COMPACT_SEPARATOR, self.header_secondary_style());
        let summary = self.header_compact_right_spans();
        let state = self.header_state_badges(&separator);

        let mut right = summary.clone();
        if !right.is_empty() && !state.is_empty() {
            right.push(separator.clone());
        }
        right.extend(state.iter().cloned());

        let workspace = self
            .header_workspace_name()
            .map(|name| Span::styled(format!("  {name}"), self.header_secondary_style()));
        let mut left = vec![brand.clone(), version];
        left.extend(workspace.clone());
        let mut brand_and_workspace = vec![brand.clone()];
        brand_and_workspace.extend(workspace);

        // At least two columns keep the groups apart.
        let gap = if right.is_empty() { 0 } else { 2 };
        for mut left in [left, brand_and_workspace, vec![brand]] {
            let used = span_width(&left) + span_width(&right);
            if used + gap <= width {
                if !right.is_empty() {
                    left.push(Span::raw(" ".repeat(width - used)));
                    left.extend(right);
                }
                return Line::from(left);
            }
        }

        if span_width(&right) <= width {
            return Line::from(right);
        }
        let state_width = span_width(&state) + separator.width();
        if state.is_empty() || summary.is_empty() || state_width >= width {
            let only = if state.is_empty() { summary } else { state };
            return truncate_line_with_ellipsis_if_overflow(Line::from(only), width);
        }
        let mut line = truncate_line_with_ellipsis_if_overflow(Line::from(summary), width - state_width);
        line.spans.push(separator);
        line.spans.extend(state);
        line
    }

    /// Folder name of the workspace, the shortest label that tells two
    /// terminals apart.
    fn header_workspace_name(&self) -> Option<String> {
        let name = self.workspace_root.as_ref()?.file_name()?.to_string_lossy();
        let name = name.chars().filter(|character| !character.is_control()).collect::<String>();
        (!name.trim().is_empty()).then_some(name)
    }

    fn header_compact_right_spans(&self) -> Vec<Span<'static>> {
        let mut spans = Vec::new();
        // The bottom input status line is the canonical mode home; the
        // header copy is opt-in (`ui.show_header_agent_mode`).
        let agent_label = if self.appearance.show_header_agent_mode {
            primary_agent_header_label(self.header_context.primary_agent.as_deref())
        } else {
            String::new()
        };
        let model_summary_spans = self.header_compact_model_summary_spans();
        if !agent_label.trim().is_empty() {
            let fallback = self.theme.primary.map(ratatui_color_from_ansi).unwrap_or(Color::LightMagenta);
            let agent_style =
                super::super::style::agent_color_style(self.header_context.primary_agent_color.as_deref(), fallback);
            spans.push(Span::styled(agent_label, agent_style));
        }

        if !spans.is_empty() && !model_summary_spans.is_empty() {
            spans.push(Span::styled(ui::HEADER_COMPACT_SEPARATOR, self.header_secondary_style()));
        }
        spans.extend(model_summary_spans);

        spans
    }

    fn header_compact_model_summary_spans(&self) -> Vec<Span<'static>> {
        let provider = self.header_provider_short_value();
        let model = self.header_model_short_value();
        let reasoning = self.header_reasoning_short_value();
        let mut spans = Vec::new();
        let mut provider_model_parts = Vec::new();

        match (
            !provider.is_empty() && !provider.eq_ignore_ascii_case(ui::HEADER_UNKNOWN_PLACEHOLDER),
            !model.is_empty() && !model.eq_ignore_ascii_case(ui::HEADER_UNKNOWN_PLACEHOLDER),
        ) {
            (true, true) => provider_model_parts.push(format!(
                "{} {}",
                capitalize_first_letter(&provider),
                format_model_summary_label(&model)
            )),
            (true, false) => provider_model_parts.push(capitalize_first_letter(&provider)),
            (false, true) => provider_model_parts.push(format_model_summary_label(&model)),
            (false, false) => {}
        }

        if let Some(summary) = (!provider_model_parts.is_empty()).then(|| provider_model_parts.join(" ")) {
            let mut model_style = self.styles.default_style();
            if let Some(foreground) = self.theme.foreground {
                model_style = model_style.fg(ratatui_color_from_ansi(foreground));
            }
            spans.push(Span::styled(summary, model_style));
        }

        if !reasoning.is_empty() && !reasoning.eq_ignore_ascii_case(ui::HEADER_UNKNOWN_PLACEHOLDER) {
            if !spans.is_empty() {
                spans.push(Span::styled(ui::HEADER_COMPACT_SEPARATOR, self.header_secondary_style()));
            }
            let value_style = self.header_secondary_style().add_modifier(Modifier::ITALIC);
            spans.push(Span::styled(reasoning, value_style));
        }

        if let Some(tier) = self.header_service_tier_short_value() {
            if !spans.is_empty() {
                spans.push(Span::styled(ui::HEADER_COMPACT_SEPARATOR, self.header_secondary_style()));
            }
            spans.push(self.header_service_tier_span(&tier));
        }

        if self.header_computer_use_short_value().is_some() {
            if !spans.is_empty() {
                spans.push(Span::styled(ui::HEADER_COMPACT_SEPARATOR, self.header_secondary_style()));
            }
            spans.push(self.header_computer_use_span());
        }

        spans
    }

    pub(crate) fn header_title_line(&self) -> Line<'static> {
        // First line: badge-style provider + model + reasoning summary
        let mut spans = Vec::new();

        let provider = self.header_provider_short_value();
        let model = self.header_model_short_value();
        let reasoning = self.header_reasoning_short_value();

        if !provider.is_empty() {
            let capitalized_provider = capitalize_first_letter(&provider);
            let mut style = self.header_primary_style();
            style = style.add_modifier(Modifier::BOLD);
            spans.push(Span::styled(capitalized_provider, style));
        }

        if !model.is_empty() {
            if !spans.is_empty() {
                spans.push(Span::raw(" "));
            }
            let mut style = self.header_primary_style();
            style = style.add_modifier(Modifier::ITALIC);
            spans.push(Span::styled(model, style));
        }

        if !reasoning.is_empty() {
            if !spans.is_empty() {
                spans.push(Span::raw(" "));
            }
            let mut style = self.header_secondary_style();
            style = style.add_modifier(Modifier::ITALIC);

            if let Some(stage) = &self.header_context.reasoning_stage {
                let mut stage_style = style;
                stage_style = stage_style.add_modifier(Modifier::BOLD);
                spans.push(Span::styled(format!("[{stage}]"), stage_style));
                spans.push(Span::raw(" "));
            }

            spans.push(Span::styled(reasoning.to_string(), style));
        }

        if let Some(tier) = self.header_service_tier_short_value() {
            if !spans.is_empty() {
                spans.push(Span::raw(" "));
            }
            spans.push(self.header_service_tier_span(&tier));
        }

        if self.header_computer_use_short_value().is_some() {
            if !spans.is_empty() {
                spans.push(Span::raw(" "));
            }
            spans.push(self.header_computer_use_span());
        }

        if spans.is_empty() {
            spans.push(Span::raw(String::new()));
        }

        Line::from(spans)
    }

    fn header_compact_line(&self) -> Line<'static> {
        let mut spans = self.header_title_line().spans;
        if line_is_empty(&spans) {
            spans.clear();
        }

        let mut meta_spans = self.header_meta_line().spans;
        if line_is_empty(&meta_spans) {
            meta_spans.clear();
        }

        let mut tail_spans = if self.should_show_suggestions() {
            self.header_suggestions_line()
        } else {
            self.header_highlights_line()
        }
        .map(|line| line.spans)
        .unwrap_or_default();

        if line_is_empty(&tail_spans) {
            tail_spans.clear();
        }

        let separator_style = self.header_secondary_style();
        let separator = Span::styled(ui::HEADER_PRIMARY_SEPARATOR.to_owned(), separator_style);

        let mut append_section = |section: &mut Vec<Span<'static>>| {
            if section.is_empty() {
                return;
            }
            if !spans.is_empty() {
                spans.push(separator.clone());
            }
            spans.append(section);
        };

        append_section(&mut meta_spans);
        append_section(&mut tail_spans);

        if spans.is_empty() {
            spans.push(Span::raw(String::new()));
        }

        Line::from(spans)
    }

    fn header_provider_value(&self) -> String {
        let trimmed = self.header_context.provider.trim();
        if trimmed.is_empty() {
            InlineHeaderContext::default().provider
        } else {
            self.header_context.provider.clone()
        }
    }

    fn header_model_value(&self) -> String {
        let trimmed = self.header_context.model.trim();
        if trimmed.is_empty() {
            InlineHeaderContext::default().model
        } else {
            self.header_context.model.clone()
        }
    }

    fn header_reasoning_value(&self) -> Option<String> {
        let raw_reasoning = &self.header_context.reasoning;
        let cleaned = clean_reasoning_text(raw_reasoning);
        let trimmed = cleaned.trim();
        let value = if trimmed.is_empty() {
            InlineHeaderContext::default().reasoning
        } else {
            cleaned
        };
        if value.trim().is_empty() { None } else { Some(value) }
    }

    fn header_provider_short_value(&self) -> String {
        let value = self.header_provider_value();
        Self::strip_prefix(&value, ui::HEADER_PROVIDER_PREFIX).trim().to_owned()
    }

    fn header_model_short_value(&self) -> String {
        let value = self.header_model_value();
        let model = Self::strip_prefix(&value, ui::HEADER_MODEL_PREFIX).trim().to_owned();

        match self.header_context.context_window_size {
            Some(context_window_size) if context_window_size > 0 => {
                format!("{} ({})", model, compact_context_window_label(context_window_size))
            }
            _ => model,
        }
    }

    fn header_reasoning_short_value(&self) -> String {
        let value = self.header_reasoning_value().unwrap_or_default();
        Self::strip_prefix(&value, ui::HEADER_REASONING_PREFIX).trim().to_owned()
    }

    fn header_service_tier_short_value(&self) -> Option<String> {
        let raw = self.header_context.service_tier.as_deref()?;
        let tier = Self::strip_prefix(raw, ui::HEADER_SERVICE_TIER_PREFIX).trim();
        (!tier.is_empty() && !tier.eq_ignore_ascii_case(ui::HEADER_UNKNOWN_PLACEHOLDER)).then(|| tier.to_owned())
    }

    pub(super) fn header_computer_use_short_value(&self) -> Option<String> {
        let raw = self.header_context.computer_use.as_deref()?;
        let state = Self::strip_prefix(raw, ui::HEADER_COMPUTER_USE_PREFIX).trim();
        (!state.is_empty() && !state.eq_ignore_ascii_case(ui::HEADER_UNKNOWN_PLACEHOLDER)).then(|| state.to_owned())
    }

    /// Premium badge for the computer-use master switch. Presence means the
    /// switch is on; the header has exactly one badge idiom, so an enabled
    /// runtime borrows the same gold treatment as the premium speed tiers.
    fn header_computer_use_span(&self) -> Span<'static> {
        Span::styled(
            " COMPUTER USE ",
            ultrafast_badge_style(
                vtcode_commons::color_policy::current_color_output_policy().enabled,
                crate::theme::is_safe_colors_only(),
                crate::theme::is_bold_bright_mode(),
            ),
        )
    }

    fn header_service_tier_span(&self, tier: &str) -> Span<'static> {
        if tier.eq_ignore_ascii_case("ultrafast") || tier.eq_ignore_ascii_case("fast") {
            Span::styled(
                if tier.eq_ignore_ascii_case("fast") {
                    " FAST "
                } else {
                    " ULTRAFAST "
                },
                ultrafast_badge_style(
                    vtcode_commons::color_policy::current_color_output_policy().enabled,
                    crate::theme::is_safe_colors_only(),
                    crate::theme::is_bold_bright_mode(),
                ),
            )
        } else {
            Span::styled(capitalize_first_letter(tier), self.header_secondary_style())
        }
    }

    pub(crate) fn header_meta_line(&self) -> Line<'static> {
        let mut spans = Vec::new();

        let mut first_section = true;
        let separator_style = self.header_secondary_style();

        let push_badge = |spans: &mut Vec<Span<'static>>, text: String, style: Style, first: &mut bool| {
            if !*first {
                spans.push(Span::styled(ui::HEADER_SECONDARY_SEPARATOR.to_owned(), separator_style));
            }
            spans.push(Span::styled(text, style));
            *first = false;
        };

        // The bottom input status line is the canonical mode home; the
        // header copy is opt-in (`ui.show_header_agent_mode`).
        if self.appearance.show_header_agent_mode {
            let agent_badge_color = self
                .theme
                .primary
                .or(self.theme.foreground)
                .map(ratatui_color_from_ansi)
                .unwrap_or(Color::LightMagenta);
            let agent_style = Style::default().fg(agent_badge_color).add_modifier(Modifier::BOLD);
            push_badge(
                &mut spans,
                primary_agent_header_label(self.header_context.primary_agent.as_deref()),
                agent_style,
                &mut first_section,
            );
        }

        // The restricted mode is the normal case, so only the roomy header names
        // it; both headers share the exceptional states below.
        let trust_value = self.header_context.workspace_trust.to_lowercase();
        let full_auto = trust_value.contains("full auto") || trust_value.contains("full_auto");
        if !full_auto && (trust_value.contains("tools policy") || trust_value.contains("tools_policy")) {
            let safe_badge_color = self
                .theme
                .primary
                .or(self.theme.foreground)
                .map(ratatui_color_from_ansi)
                .unwrap_or(Color::LightGreen);
            let badge_style = Style::default().fg(safe_badge_color).add_modifier(Modifier::BOLD);
            push_badge(&mut spans, "Safe".to_string(), badge_style, &mut first_section);
        }

        let separator = Span::styled(ui::HEADER_SECONDARY_SEPARATOR, separator_style);
        let state = self.header_state_badges(&separator);
        if !first_section && !state.is_empty() {
            spans.push(separator);
        }
        spans.extend(state);

        if spans.is_empty() {
            spans.push(Span::raw(String::new()));
        }

        Line::from(spans)
    }

    /// Badges for states that need attention, most durable first. Empty while
    /// nothing is exceptional, so an ordinary session shows no badge at all.
    fn header_state_badges(&self, separator: &Span<'static>) -> Vec<Span<'static>> {
        let mut badges = Vec::new();

        // Show trust level badge
        let trust_value = self.header_context.workspace_trust.to_lowercase();
        if trust_value.contains("full auto") || trust_value.contains("full_auto") {
            let auto_badge_color = self
                .theme
                .tool_accent
                .or(self.theme.primary)
                .or(self.theme.foreground)
                .map(ratatui_color_from_ansi)
                .unwrap_or(Color::LightCyan);
            let badge_style = Style::default().fg(auto_badge_color).add_modifier(Modifier::BOLD);
            badges.push(Span::styled("Full-auto".to_string(), badge_style));
        }

        // Show active subagent badge (first one, matching input block behavior)
        if let Some(badge) = self.header_context.subagent_badges.first() {
            let mut badge_style = ratatui_style_from_inline(&badge.style, self.theme.foreground);
            if badge.full_background {
                badge_style = badge_style.add_modifier(Modifier::BOLD);
            }
            let hidden = self.header_context.subagent_badges.len().saturating_sub(1);
            let label = if hidden == 0 {
                badge.text.clone()
            } else {
                format!("{} +{}", badge.text, hidden)
            };
            badges.push(Span::styled(format!(" {label} "), badge_style));
        }

        // Live background work stays visible while the bottom line is occupied
        // by turn progress. Finished history is shown only in the bottom status.
        if let Some(badge) = self.background_header_badge_text() {
            let style = self.header_primary_style().add_modifier(Modifier::BOLD);
            badges.push(Span::styled(badge, style));
        }

        // Show blocked/recovery badge so a stalled turn is visible in the header,
        // not only in the footer hint. Uses ActivityState plus the blocked
        // status needles shared with the footer hint (see blocked_status): the
        // runloop flags blocked turns through status text, not a dedicated flag.
        let is_blocked_header = matches!(
            self.activity_state,
            vtcode_commons::ui_protocol::ActivityState::Blocked | vtcode_commons::ui_protocol::ActivityState::Recovery
        ) || self
            .input_status_right
            .as_deref()
            .is_some_and(blocked_status::right_status_is_blocked)
            || self
                .input_status_left
                .as_deref()
                .is_some_and(blocked_status::left_status_is_blocked);
        if is_blocked_header {
            // Use the active theme's contrast-validated alert token instead of a
            // hardcoded color so the badge adapts to the selected theme. The
            // token carries bold unless the bold-is-bright accessibility mode
            // suppresses it.
            let blocked_inline = convert_style(crate::theme::active_styles().error);
            let blocked_style = ratatui_style_from_inline(&blocked_inline, self.theme.foreground);
            badges.push(Span::styled("Blocked".to_string(), blocked_style));
        }

        let mut spans = Vec::with_capacity(badges.len() * 2);
        for badge in badges {
            if !spans.is_empty() {
                spans.push(separator.clone());
            }
            spans.push(badge);
        }
        spans
    }

    /// Determine if suggestions should be shown in the header
    fn should_show_suggestions(&self) -> bool {
        // Show suggestions when input is empty or starts with /
        self.input_manager.content().is_empty() || self.input_manager.content().starts_with('/')
    }

    /// Generate header line with slash command and keyboard shortcut suggestions
    pub(crate) fn header_suggestions_line(&self) -> Option<Line<'static>> {
        let dim = self.header_secondary_style();
        let key = self.header_primary_style().add_modifier(Modifier::BOLD);
        let label = self.header_secondary_style();
        let dot = Span::styled(" · ", dim);

        let mut spans = vec![
            Span::styled("/help", key),
            dot.clone(),
            Span::styled("/model", key),
            dot.clone(),
            Span::styled("/effort", key),
            dot.clone(),
            Span::styled("/config", key),
            dot.clone(),
            Span::styled("/clear", key),
            Span::styled("  │  ", dim),
            Span::styled("↑↓", key),
            Span::styled(" nav", label),
            dot.clone(),
            Span::styled("Tab", key),
            Span::styled(" complete", label),
        ];

        if self.has_local_agents() {
            spans.push(Span::styled("  │  ", dim));
            spans.push(Span::styled("Alt+S", key));
            spans.push(Span::styled(" agents", label));
            spans.push(dot.clone());
            spans.push(Span::styled(self.background_shortcut_label().to_owned(), key));
            spans.push(Span::styled(" background", label));
        } else if self.has_active_foreground_pty() {
            spans.push(Span::styled("  │  ", dim));
            spans.push(Span::styled(self.background_shortcut_label().to_owned(), key));
            spans.push(Span::styled(" background", label));
        }

        Some(Line::from(spans))
    }

    /// Make the shortcuts of [`Self::header_suggestions_line`] clickable in a
    /// header line painted at `row`.
    pub(crate) fn register_header_ctas(&mut self, row: Rect, line: &Line<'_>) {
        let has_agents = self.has_local_agents();
        let count_badge = self.background_header_badge_text();
        if !has_agents && count_badge.is_none() && !self.has_active_foreground_pty() {
            return;
        }
        let text = line_text(line);
        if let Some(badge) = count_badge {
            self.cta.register_text(row, &text, &badge, CtaCommand::ToggleLocalAgents);
        }
        if has_agents {
            self.cta
                .register_text(row, &text, "Alt+S agents", CtaCommand::ToggleLocalAgents);
        }
        let background = format!("{} background", self.background_shortcut_label());
        self.cta.register_text(row, &text, &background, CtaCommand::BackgroundOrDrawer);
    }

    pub(crate) fn section_title_style(&self) -> Style {
        let mut style = self.styles.default_style().add_modifier(Modifier::BOLD);
        if let Some(primary) = self.theme.primary.or(self.theme.foreground) {
            style = style.fg(ratatui_color_from_ansi(primary));
        }
        style
    }

    pub(crate) fn header_primary_style(&self) -> Style {
        let mut style = self.styles.default_style();
        if let Some(primary) = self.theme.primary.or(self.theme.foreground) {
            style = style.fg(ratatui_color_from_ansi(primary));
        }
        style
    }

    pub(crate) fn header_secondary_style(&self) -> Style {
        let mut style = self.styles.default_style();
        if let Some(muted) = muted_color(&self.theme) {
            style = style.fg(ratatui_color_from_ansi(muted));
        }
        style
    }

    fn strip_prefix<'a>(value: &'a str, prefix: &str) -> &'a str {
        value.trim_prefix(prefix)
    }
}

#[cfg(test)]
mod badge_tests;
