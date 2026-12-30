use super::action::Action;
use super::cta::CtaCommand;
use super::text_utils::display_width;
use super::*;
use anstyle::{AnsiColor, Color as AnsiColorEnum, Effects};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use tui_shimmer::shimmer_spans_with_style_at_phase;

use super::input::{
    CompactInputPreview, InputRender, InputStatusLine, InputTokenKind, compact_paste_display_text, tokenize_input,
};
use super::styling::muted_color;
use super::utils::line_truncation::truncate_line_with_ellipsis_if_overflow;

/// Resolve a composer token's style from the active theme.
///
/// Token colors come from semantic theme slots (with the theme foreground as a
/// fallback), never fixed ANSI hues, so decorations track light/dark and custom
/// themes. A modifier keeps each kind distinguishable by shape, not color alone.
fn prompt_token_style(kind: InputTokenKind, base: Style, theme: &InlineTheme) -> Style {
    let (color, modifier) = match kind {
        InputTokenKind::Normal => return base,
        InputTokenKind::SlashCommand => (theme.primary.or(theme.foreground), Modifier::BOLD),
        InputTokenKind::AgentReference => {
            (theme.tool_accent.or(theme.secondary).or(theme.foreground), Modifier::UNDERLINED)
        }
        InputTokenKind::FileReference => (theme.secondary.or(theme.foreground), Modifier::UNDERLINED),
        InputTokenKind::InlineCode => (theme.warning.or(theme.foreground), Modifier::BOLD),
    };
    let mut style = base;
    if let Some(color) = color {
        style = style.fg(ratatui_color_from_ansi(color));
    }
    style.add_modifier(modifier)
}

/// Shorten a composer placeholder to `width` by dropping whole hints from the
/// end, then whole words, so no key or command is ever shown half cut.
fn fit_placeholder(text: &str, width: usize) -> &str {
    let mut fitted = text;
    while display_width(fitted) > width {
        let cut = fitted
            .rfind(vtcode_config::constants::ui::META_BULLET_SEPARATOR)
            .or_else(|| fitted.rfind(char::is_whitespace))
            .unwrap_or(0);
        fitted = fitted[..cut].trim_end();
    }
    fitted
}

impl Session {
    /// Build (or reuse) the input paragraph model for the current input state.
    pub(super) fn build_input_render(&mut self, width: u16, height: u16) -> InputRender {
        if width == 0 || height == 0 {
            return InputRender { text: Text::default(), cursor_x: 0, cursor_y: 0 };
        }

        // Hash content (not just length) so same-length edits cannot serve a
        // stale cached paragraph. Cursor and flags cover layout/placeholder.
        let mut hasher = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(self.input_manager.content(), &mut hasher);
        std::hash::Hash::hash(&self.prompt_prefix, &mut hasher);
        let content_hash = std::hash::Hasher::finish(&hasher);
        let cursor = self.input_manager.cursor();
        let compact = self.input_compact_mode;
        let suggested = self.suggested_prompt_state.active;
        let key = (width, height, content_hash, cursor, compact, suggested);

        if let Some((w, h, hash, cur, cmp, sug, cached)) = self.input_render_cache.take() {
            if (w, h, hash, cur, cmp, sug) == key {
                let render = InputRender {
                    text: cached.text.clone(),
                    cursor_x: cached.cursor_x,
                    cursor_y: cached.cursor_y,
                };
                self.input_render_cache = Some((w, h, hash, cur, cmp, sug, cached));
                return render;
            }
            // Stale — drop before rebuild.
        }

        let render = self.build_input_render_uncached(width, height);
        self.input_render_cache = Some((
            width,
            height,
            content_hash,
            cursor,
            compact,
            suggested,
            InputRender {
                text: render.text.clone(),
                cursor_x: render.cursor_x,
                cursor_y: render.cursor_y,
            },
        ));
        render
    }

    /// Grey for text the user has not typed: hints and ghost suggestions.
    fn placeholder_color(&self) -> Option<AnsiColorEnum> {
        muted_color(&self.theme).or(Some(AnsiColor::White.into()))
    }

    #[cfg_attr(feature = "profiling", hotpath::measure)]
    pub(super) fn build_input_render_uncached(&self, width: u16, height: u16) -> InputRender {
        if width == 0 || height == 0 {
            return InputRender { text: Text::default(), cursor_x: 0, cursor_y: 0 };
        }

        let mut prompt_style = self.prompt_style.clone();
        if prompt_style.color.is_none() {
            prompt_style.color = self.theme.primary.or(self.theme.foreground);
        }
        if self.suggested_prompt_state.active {
            prompt_style.color = self
                .theme
                .tool_accent
                .or(self.theme.secondary)
                .or(self.theme.primary)
                .or(self.theme.foreground);
            prompt_style.effects |= Effects::BOLD;
        }
        let prompt_style = ratatui_style_from_inline(&prompt_style, self.theme.foreground);
        let prompt_width = display_width(self.prompt_prefix.as_str()) as u16;
        let prompt_display_width = prompt_width.min(width);
        let accent_style = ratatui_style_from_inline(&self.styles.accent_inline_style(), self.theme.foreground);

        let cursor_at_end = self.input_manager.cursor() == self.input_manager.content().len();
        if self.input_compact_mode
            && cursor_at_end
            && let Some(display) = self.compact_paste_display()
        {
            return self.render_input_content(&display, display.len(), width, height, prompt_style, accent_style);
        }
        if self.input_compact_mode
            && cursor_at_end
            && let Some(preview) = self.input_compact_preview().or_else(|| {
                self.input_compact_placeholder().map(|placeholder| CompactInputPreview {
                    before: String::new(),
                    placeholder,
                    after_lines: Vec::new(),
                })
            })
        {
            let placeholder_style = InlineTextStyle {
                color: self.placeholder_color(),
                bg_color: None,
                effects: Effects::new(),
                ..InlineTextStyle::default()
            };
            let style = ratatui_style_from_inline(&placeholder_style, self.placeholder_color());
            let mut spans = Vec::new();
            spans.push(Span::styled(self.prompt_prefix.clone(), prompt_style));
            if !preview.before.is_empty() {
                let needs_space = !preview.before.ends_with(char::is_whitespace);
                spans.push(Span::styled(preview.before, accent_style));
                if needs_space {
                    spans.push(Span::styled(" ".to_string(), accent_style));
                }
            }
            let first_after = preview.after_lines.first().map(String::as_str).unwrap_or_default();
            let needs_after_space = !first_after.is_empty() && !first_after.starts_with(char::is_whitespace);
            spans.push(Span::styled(preview.placeholder, style));
            if needs_after_space {
                spans.push(Span::styled(" ".to_string(), accent_style));
            }
            if !first_after.is_empty() {
                spans.push(Span::styled(first_after.to_string(), accent_style));
            }
            let indent_prefix = " ".repeat(prompt_display_width as usize);
            let mut lines = vec![Line::from(spans)];
            for line in preview.after_lines.iter().skip(1) {
                let mut spans = vec![Span::styled(indent_prefix.clone(), prompt_style)];
                if !line.is_empty() {
                    spans.push(Span::styled(line.clone(), accent_style));
                }
                lines.push(Line::from(spans));
            }
            let cursor_y = lines.len().saturating_sub(1) as u16;
            let cursor_x = if cursor_y == 0 {
                lines[0]
                    .spans
                    .iter()
                    .skip(1)
                    .map(|span| display_width(span.content.as_ref()) as u16)
                    .fold(prompt_display_width, u16::saturating_add)
            } else {
                let last_line = preview.after_lines.last().map(String::as_str).unwrap_or_default();
                prompt_display_width.saturating_add(display_width(last_line) as u16)
            };
            return InputRender { text: Text::from(lines), cursor_x, cursor_y };
        }

        if self.input_manager.content().is_empty() {
            let mut spans = Vec::new();
            spans.push(Span::styled(self.prompt_prefix.clone(), prompt_style));

            if let Some(suffix) = self.visible_inline_prompt_suggestion_suffix() {
                let ghost_style = ratatui_style_from_inline(
                    &InlineTextStyle {
                        color: self.placeholder_color(),
                        bg_color: None,
                        effects: Effects::ITALIC,
                        ..InlineTextStyle::default()
                    },
                    self.placeholder_color(),
                );
                spans.push(Span::styled(suffix, ghost_style));
            } else if let Some(placeholder) = &self.placeholder {
                let placeholder_style = self.placeholder_style.clone().unwrap_or(InlineTextStyle {
                    color: self.placeholder_color(),
                    bg_color: None,
                    effects: Effects::ITALIC,
                    ..InlineTextStyle::default()
                });
                let style = ratatui_style_from_inline(&placeholder_style, self.placeholder_color());
                let room = usize::from(width.saturating_sub(prompt_display_width));
                spans.push(Span::styled(fit_placeholder(placeholder, room).to_owned(), style));
            }

            return InputRender {
                text: Text::from(vec![Line::from(spans)]),
                cursor_x: prompt_display_width,
                cursor_y: 0,
            };
        }

        self.render_input_content(
            self.input_manager.content(),
            self.input_manager.cursor(),
            width,
            height,
            prompt_style,
            accent_style,
        )
    }

    /// Visual rows the composer wants for the given inner width.
    pub(crate) fn desired_input_lines(&self, inner_width: u16) -> u16 {
        if inner_width == 0 {
            return 1;
        }

        let prompt_width = display_width(self.prompt_prefix.as_str()) as u16;
        let prompt_display_width = prompt_width.min(inner_width);

        if self.input_compact_mode && self.input_manager.cursor() == self.input_manager.content().len() {
            if let Some(display) = self.compact_paste_display() {
                let layout = self.input_layout_for(&display, display.len(), inner_width, prompt_display_width);
                return layout.buffers.len().max(1).min(ui::INLINE_INPUT_MAX_LINES.max(1)) as u16;
            }
            if let Some(preview) = self.input_compact_preview() {
                return preview.line_count().min(ui::INLINE_INPUT_MAX_LINES.max(1)) as u16;
            }
            if self.input_compact_placeholder().is_some() {
                return 1;
            }
        }

        if self.input_manager.content().is_empty() {
            return 1;
        }

        let layout = self.input_layout_for(
            self.input_manager.content(),
            self.input_manager.cursor(),
            inner_width,
            prompt_display_width,
        );
        let line_count = layout.buffers.len().max(1);
        let capped = line_count.min(ui::INLINE_INPUT_MAX_LINES.max(1));
        capped as u16
    }

    /// Composer text to render while a large paste is collapsed.
    ///
    /// Only the tracked paste block is replaced by its one-line marker; typed
    /// text around it stays in the layout so the composer grows and scrolls as
    /// the user types. `None` while the cursor is inside the block (editing
    /// shows the full text) or when no qualifying range is tracked.
    pub(super) fn compact_paste_display(&self) -> Option<String> {
        if !self.input_compact_mode || self.input_manager.cursor() != self.input_manager.content().len() {
            return None;
        }
        compact_paste_display_text(self.input_manager.content(), self.input_manager.compact_paste_range())
    }

    /// Render composer text through the shared layout and wrapping pipeline.
    ///
    /// `content` is either the real draft or the compact display text where a
    /// collapsed paste block has been replaced by its summary marker.
    fn render_input_content(
        &self,
        content: &str,
        cursor: usize,
        width: u16,
        height: u16,
        prompt_style: Style,
        accent_style: Style,
    ) -> InputRender {
        let max_visible_lines = height.max(1).min(ui::INLINE_INPUT_MAX_LINES as u16) as usize;
        let prompt_width = display_width(self.prompt_prefix.as_str()) as u16;
        let prompt_display_width = prompt_width.min(width);
        let layout = self.input_layout_for(content, cursor, width, prompt_display_width);
        let (start, end) = Self::input_window_for_layout(&layout, max_visible_lines);
        let tokens = tokenize_input(content);
        let cursor_y = layout.cursor_line_idx.saturating_sub(start) as u16;

        let vis_count = end.saturating_sub(start);
        let mut lines = Vec::with_capacity(vis_count);
        for buffer in &layout.buffers[start..end] {
            let mut spans = Vec::with_capacity(4);
            spans.push(Span::styled(buffer.prefix.clone(), prompt_style));
            if !buffer.text.is_empty() {
                let buf_chars: Vec<char> = buffer.text.chars().collect();
                let buf_len = buf_chars.len();
                let buf_start = buffer.char_start;
                let buf_end = buf_start + buf_len;

                let mut pos = 0usize;
                for token in &tokens {
                    if token.end <= buf_start || token.start >= buf_end {
                        continue;
                    }
                    let seg_start = token.start.max(buf_start).saturating_sub(buf_start);
                    let seg_end = token.end.min(buf_end).saturating_sub(buf_start);
                    if seg_start > pos {
                        let text: String = buf_chars[pos..seg_start].iter().collect();
                        spans.push(Span::styled(text, accent_style));
                    }
                    let text: String = buf_chars[seg_start..seg_end].iter().collect();
                    let style = prompt_token_style(token.kind, accent_style, &self.theme);
                    spans.push(Span::styled(text, style));
                    pos = seg_end;
                }
                if pos < buf_len {
                    let text: String = buf_chars[pos..].iter().collect();
                    spans.push(Span::styled(text, accent_style));
                }
            }
            lines.push(Line::from(spans));
        }

        if let Some(suffix) = self.visible_inline_prompt_suggestion_suffix() {
            let ghost_style = ratatui_style_from_inline(
                &InlineTextStyle {
                    color: self.placeholder_color(),
                    bg_color: None,
                    effects: Effects::ITALIC,
                    ..InlineTextStyle::default()
                },
                self.placeholder_color(),
            );
            if let Some(line) = lines.get_mut(cursor_y as usize) {
                line.spans.push(Span::styled(suffix, ghost_style));
            }
        }

        if lines.is_empty() {
            lines.push(Line::from(vec![Span::styled(self.prompt_prefix.clone(), prompt_style)]));
        }

        InputRender {
            text: Text::from(lines),
            cursor_x: layout.cursor_column,
            cursor_y,
        }
    }

    /// Whether a computer-use turn is active right now. Reads the runloop's
    /// footer status through the shared prefix predicate, so the accent can
    /// never disagree with the status text about what is running.
    pub(crate) fn computer_use_running(&self) -> bool {
        self.status_left_text()
            .is_some_and(vtcode_commons::tool_headlines::status_is_computer_use_running)
    }

    /// Gold running badge for the input border, mirroring the header's
    /// premium treatment. Present only while a turn runs; the border itself
    /// (accent style via the shared input branch) carries the running state.
    pub(crate) fn computer_use_running_input_title(&self) -> Option<Line<'static>> {
        self.computer_use_running().then(|| {
            Line::from(Span::styled(
                " COMPUTER USE ".to_string(),
                header::ultrafast_badge_style(
                    vtcode_commons::color_policy::current_color_output_policy().enabled,
                    crate::theme::is_safe_colors_only(),
                    crate::theme::is_bold_bright_mode(),
                ),
            ))
            .right_aligned()
        })
    }

    /// Premium badge for the input status line while the master switch is on.
    /// Presence follows the header's enabled signal exactly, so the pill
    /// appears when CUA activates and vanishes when it turns off.
    pub(super) fn computer_use_pill(&self) -> Option<(String, Style)> {
        self.header_computer_use_short_value().map(|_| {
            (
                "COMPUTER USE".to_string(),
                header::ultrafast_badge_style(
                    vtcode_commons::color_policy::current_color_output_policy().enabled,
                    crate::theme::is_safe_colors_only(),
                    crate::theme::is_bold_bright_mode(),
                ),
            )
        })
    }

    #[cfg_attr(feature = "profiling", hotpath::measure)]
    pub(super) fn build_input_status_line(&self, width: u16) -> Option<InputStatusLine> {
        if width == 0 {
            return None;
        }

        let copy_notification = self.copy_notification_text();
        let showing_progress = copy_notification.is_none() && self.progress.is_active() && !self.progress_row_visible();
        // Queued follow-ups are the freshest user action, so they take the
        // composer line ahead of configured context and the generic
        // "Thinking" label — but never ahead of a live phase status.
        //
        // While the transcript owns foreground progress, runtime/stage status
        // text stays suppressed so the line never repeats or reflows the
        // loading row between phases; a queued follow-up is a direct user
        // action rather than background churn, so it still surfaces when the
        // terminal is too short for its row in the composer stack.
        let left = copy_notification.or_else(|| {
            self.progress_footer_status_text().map(str::to_owned).or_else(|| {
                (!self.progress.is_active() && !self.footer_context_configured)
                    .then(|| self.status_left_text().map(str::to_owned))
                    .flatten()
            })
        });
        let thinking_spinner_line = || {
            (self.thinking_spinner.is_active && !self.progress.is_active()).then(|| {
                if self.appearance.should_animate_progress_status() {
                    format!("{} Thinking", self.thinking_spinner.current_frame())
                } else {
                    "Thinking".to_owned()
                }
            })
        };
        let left = left.or_else(|| self.queued_input_status_text()).or_else(thinking_spinner_line);
        let configured_right = if self.footer_context_configured {
            self.footer_context_right.as_deref()
        } else {
            self.status_right_text()
        };
        let right = configured_right.map(str::to_owned);
        let mode_pill = self.primary_mode_pill();
        // Bottom-line background affordances are idle-only. While anything is
        // busy — the transcript loading row, a foreground command, or an
        // in-flight turn — the composer line keeps only configured context so
        // it never reflows as progress phases or the PTY counter toggle
        // underneath (the `· Ctrl+B background` flicker after the branch
        // status). The live count moves to the transcript loading row plus a
        // static header badge, and `Ctrl+B` discovery moves to the header
        // suggestions line; the `Ctrl+B`, `Alt+S`, `/jobs`, and empty-Enter
        // entry points keep working while busy. When idle the copy is
        // width-deterministic (budget decides) rather than state-gated, so a
        // fitting count stays put across tool gaps.
        let busy = self.progress.is_active() || self.has_active_foreground_pty() || self.is_running_activity();
        let background_hint = if busy {
            None
        } else {
            self.local_agents_input_status_hint()
        };
        let background_status = if self.progress.is_active() || self.painted_stack.agents {
            None
        } else {
            self.background_activity_status_text()
        };
        let dim_style = {
            let mut style = self.styles.default_style().add_modifier(Modifier::DIM);
            if let Some(muted) = muted_color(&self.theme) {
                style = style.fg(ratatui_color_from_ansi(muted));
            }
            style
        };
        let key_style = {
            let mut style = self.styles.default_style().add_modifier(Modifier::BOLD);
            if let Some(primary) = self.theme.primary.or(self.theme.foreground) {
                style = style.fg(ratatui_color_from_ansi(primary));
            }
            style
        };
        let label_style = {
            let mut style = self.styles.default_style();
            if let Some(muted) = muted_color(&self.theme) {
                style = style.fg(ratatui_color_from_ansi(muted));
            }
            style
        };
        // Allocate persistent regions first. Mode has first claim, then the
        // computer-use pill while the switch is on, then the configured
        // right side, then context, then optional activity/hints.
        let mut right_spans = Vec::new();
        if let Some((label, style)) = mode_pill {
            right_spans =
                truncate_line_with_ellipsis_if_overflow(Line::from(Span::styled(label, style)), usize::from(width))
                    .spans;
        }
        if let Some((label, style)) = self.computer_use_pill() {
            let used = Line::from(right_spans.clone()).width() as u16;
            let separator = u16::from(used > 0);
            let budget = width.saturating_sub(used.saturating_add(separator));
            if budget > 0 {
                if separator > 0 {
                    right_spans.push(Span::raw(" "));
                }
                right_spans.extend(
                    truncate_line_with_ellipsis_if_overflow(
                        Line::from(Span::styled(label, style)),
                        usize::from(budget),
                    )
                    .spans,
                );
            }
        }
        let pinned_width = Line::from(right_spans.clone()).width() as u16;
        if let Some(value) = right {
            let separator = u16::from(pinned_width > 0);
            let budget = width.saturating_sub(pinned_width.saturating_add(separator));
            if budget > 0 {
                if separator > 0 {
                    right_spans.push(Span::raw(" "));
                }
                right_spans.extend(
                    truncate_line_with_ellipsis_if_overflow(
                        Line::from(Span::styled(value, dim_style)),
                        usize::from(budget),
                    )
                    .spans,
                );
            }
        }
        let right_width = Line::from(right_spans.clone()).width() as u16;
        let left_budget = width.saturating_sub(right_width.saturating_add(u16::from(right_width > 0)));
        let mut spans = left
            .as_ref()
            .map(|text| {
                if !self.footer_context_configured
                    && status_requires_shimmer(text)
                    && self.appearance.should_animate_progress_status()
                {
                    shimmer_spans_with_style_at_phase(
                        text,
                        self.styles.accent_style().add_modifier(Modifier::DIM),
                        self.shimmer_state.phase(),
                    )
                } else {
                    self.create_git_status_spans(text, dim_style)
                }
            })
            .unwrap_or_default();
        spans = if left_budget == 0 {
            Vec::new()
        } else {
            truncate_line_with_ellipsis_if_overflow(Line::from(spans), usize::from(left_budget)).spans
        };
        let mut ctas = Vec::new();
        let mut progress_start = 0;
        let mut progress_columns = 0;

        if showing_progress && let Some(text) = self.progress.text() {
            let used = Line::from(spans.clone()).width() as u16;
            let separator = u16::from(used > 0);
            let budget = left_budget.saturating_sub(used + separator).min(24);
            if budget > 1 {
                if separator > 0 {
                    spans.push(Span::raw(" "));
                }
                progress_start = used + separator;
                let truncated = measure_text_width(&text) > budget;
                let style = self.styles.accent_style().add_modifier(Modifier::DIM);
                let progress_spans = if self.progress.is_animated() && self.appearance.should_animate_progress_status()
                {
                    shimmer_spans_with_style_at_phase(&text, style, self.shimmer_state.phase())
                } else {
                    vec![Span::styled(text, dim_style)]
                };
                let line = truncate_line_with_ellipsis_if_overflow(Line::from(progress_spans), usize::from(budget));
                let actual = line.width() as u16;
                progress_columns = actual.saturating_sub(u16::from(truncated));
                spans.extend(line.spans);
                spans.push(Span::raw(" ".repeat(usize::from(budget.saturating_sub(actual)))));
            }
        }
        if let Some(status) = background_status {
            let used = Line::from(spans.clone()).width() as u16;
            let separator = u16::from(used > 0);
            let budget = left_budget.saturating_sub(used + separator * 3);
            if measure_text_width(&status) <= budget {
                let start = used + separator * 3;
                if separator > 0 {
                    spans.push(Span::raw(" · "));
                }
                ctas.push((start, start + measure_text_width(&status), CtaCommand::ToggleLocalAgents));
                // A finished summary is not loading: nothing ticks the phase,
                // so a shimmer would freeze on it.
                if self.has_background_activity() && self.appearance.should_animate_progress_status() {
                    spans.extend(shimmer_spans_with_style_at_phase(&status, dim_style, self.shimmer_state.phase()));
                } else {
                    spans.push(Span::styled(status, dim_style));
                }
            }
        }
        if let Some(hint) = background_hint {
            let used = Line::from(spans.clone()).width() as u16;
            let mut hint_spans = Vec::new();
            let hint_ctas = Self::append_background_hint_spans(
                &mut hint_spans,
                used > 0,
                &hint,
                self.background_shortcut_label(),
                dim_style,
                key_style,
                label_style,
            );
            if Line::from(hint_spans.clone()).width() <= usize::from(left_budget.saturating_sub(used)) {
                spans.extend(hint_spans);
                ctas.extend(
                    hint_ctas
                        .into_iter()
                        .map(|(start, end, command)| (used + start, used + end, command)),
                );
            }
        }
        // The whole scroll indicator returns to the newest content.
        let scroll_indicator = self
            .build_scroll_indicator()
            .map(|text| (text, Some(CtaCommand::Action(Action::JumpToLastChange))));
        let shell_hint = self.shell_mode_status_hint().map(|text| (text.to_owned(), None));
        for (hint, command) in [shell_hint, scroll_indicator].into_iter().flatten() {
            let used = Line::from(spans.clone()).width() as u16;
            let separator = u16::from(used > 0);
            if measure_text_width(&hint) + separator * 3 <= left_budget.saturating_sub(used) {
                if separator > 0 {
                    spans.push(Span::raw(" · "));
                }
                if let Some(command) = command {
                    let start = used + separator * 3;
                    ctas.push((start, start + measure_text_width(&hint), command));
                }
                spans.push(Span::styled(hint, dim_style));
            }
        }
        if !right_spans.is_empty() {
            let used = Line::from(spans.clone()).width() as u16;
            spans.push(Span::raw(" ".repeat(usize::from(width.saturating_sub(used + right_width)))));
            spans.extend(right_spans);
        }
        (!spans.is_empty()).then_some(InputStatusLine {
            line: Line::from(spans),
            ctas,
            progress_start,
            progress_columns,
        })
    }
}
