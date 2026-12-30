use super::*;
#[cfg_attr(not(vendored_crossterm), allow(unused_imports))]
use vtcode_commons::ansi_capabilities::ColorScheme;

impl Session {
    /// Number of trailing transcript rows owned by the live PTY block.
    pub(crate) fn trailing_pty_line_count(&self) -> usize {
        self.lines
            .iter()
            .rev()
            .skip(self.trailing_notice_count())
            .take_while(|line| line.kind == InlineMessageKind::Pty)
            .count()
    }

    #[cfg(test)]
    pub(crate) fn cursor(&self) -> usize {
        self.input_manager.cursor()
    }

    #[cfg(test)]
    pub(crate) fn set_input(&mut self, text: impl Into<String>) {
        self.input_manager.set_content(text.into());
        self.input_compact_mode = self.input_compact_placeholder().is_some();
        self.mark_dirty();
    }

    #[cfg(test)]
    pub(crate) fn set_cursor(&mut self, pos: usize) {
        self.input_manager.set_cursor(pos);
        self.mark_dirty();
    }

    #[cfg_attr(feature = "profiling", hotpath::measure)]
    #[cfg(test)]
    pub(crate) fn process_key(&mut self, key: KeyEvent) -> Option<InlineEvent> {
        events::process_key(self, key)
    }

    pub fn handle_command(&mut self, command: InlineCommand) {
        let mut command_needs_redraw = true;

        // Track streaming state: set when agent starts responding
        if matches!(
            &command,
            InlineCommand::AppendLine { kind: InlineMessageKind::Agent, segments }
                if !segments.is_empty()
        ) || matches!(
            &command,
            InlineCommand::AppendLines { lines }
                if lines
                    .iter()
                    .any(|line| line.kind == InlineMessageKind::Agent && !line.segments.is_empty())
        ) || matches!(
            &command,
            InlineCommand::AppendPastedMessage { kind: InlineMessageKind::Agent, text, .. }
                if !text.is_empty()
        ) || matches!(
            &command,
            InlineCommand::Inline { kind: InlineMessageKind::Agent, segment }
                if !segment.text.is_empty()
        ) {
            self.is_streaming_final_answer = true;
        }

        // Clear streaming state on turn completion (status cleared)
        if let InlineCommand::SetInputStatus { left, right } | InlineCommand::SetConfiguredInputStatus { left, right } =
            &command
            && self.is_streaming_final_answer
            && left.is_none()
            && right.is_none()
        {
            self.is_streaming_final_answer = false;
        }

        match command {
            InlineCommand::Diagnostic(diagnostic) => self.upsert_diagnostic(*diagnostic),
            InlineCommand::AppendLine { kind, segments } => {
                self.clear_thinking_spinner_if_active(kind);
                self.push_line(kind, segments);
                self.request_transcript_clear();
            }
            InlineCommand::AppendLines { lines } => {
                let pinned = self.pin_scroll_anchor();
                for line in lines {
                    self.clear_thinking_spinner_if_active(line.kind);
                    self.push_line_raw(line.kind, line.segments);
                }
                self.restore_pinned_anchor(pinned);
                self.request_transcript_clear();
            }
            InlineCommand::AppendPastedMessage { kind, text, line_count } => {
                let pinned = self.pin_scroll_anchor();
                self.clear_thinking_spinner_if_active(kind);
                self.append_pasted_message(kind, text, line_count);
                self.restore_pinned_anchor(pinned);
                self.request_transcript_clear();
            }
            InlineCommand::Inline { kind, segment } => {
                self.clear_thinking_spinner_if_active(kind);
                self.append_inline(kind, segment);
                self.request_transcript_clear();
            }
            InlineCommand::ReplaceLast { count, kind, lines, link_ranges } => {
                self.clear_thinking_spinner_if_active(kind);
                self.replace_last(count, kind, lines, link_ranges);
                self.request_transcript_clear();
            }
            InlineCommand::ReplaceTrailingPty { lines, link_ranges, .. } => {
                let count = self.trailing_pty_line_count();
                self.clear_thinking_spinner_if_active(InlineMessageKind::Pty);
                self.replace_last(count, InlineMessageKind::Pty, lines, link_ranges);
                self.request_transcript_clear();
            }
            InlineCommand::SetPrompt { prefix, style } => {
                self.prompt_prefix = prefix;
                self.prompt_style = style;
                self.ensure_prompt_style_color();
                self.input_render_cache = None;
            }
            InlineCommand::SetPlaceholder { hint, style } => {
                self.placeholder = hint;
                self.placeholder_style = style;
                self.input_render_cache = None;
            }
            InlineCommand::SetMessageLabels { agent, user } => {
                self.labels.agent = agent.filter(|label| !label.is_empty());
                self.labels.user = user.filter(|label| !label.is_empty());
                self.invalidate_transcript_cache();
                self.invalidate_scroll_metrics();
            }
            InlineCommand::SetHeaderContext { context } => {
                let mut next_context = *context;
                next_context.reasoning_stage = self.header_context.reasoning_stage.clone();
                next_context.primary_agent = self.header_context.primary_agent.clone();
                next_context.primary_agent_color = self.header_context.primary_agent_color.clone();
                self.header_context = next_context;
                self.invalidate_header_cache();
            }
            InlineCommand::SetInputStatus { left, right } => {
                self.apply_input_status(left, right);
            }
            InlineCommand::SetConfiguredInputStatus { left, right } => {
                self.footer_context_configured = true;
                self.footer_context_right = right.clone();
                self.footer_context_status = left
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned);
                self.apply_input_status(left, right);
            }
            InlineCommand::ProgramStatus(update) => {
                self.program_status.apply(update);
                if matches!(update, vtcode_commons::program_status::ProgramStatusUpdate::Configure { enabled: true }) {
                    self.program_status.children(&self.local_agents);
                }
                command_needs_redraw = false;
            }
            InlineCommand::ProgramResume(update) => {
                self.program_resume.apply(update);
                command_needs_redraw = false;
            }
            InlineCommand::UpdateProgress(update) => {
                self.program_status.progress(update);
                if self.progress.apply(update) {
                    self.request_transcript_clear();
                } else {
                    command_needs_redraw = false;
                }
            }
            InlineCommand::SetTurnActive(active) => {
                self.turn_active = active;
                if !active {
                    // A turn that ended without output never cleared it.
                    self.thinking_spinner.stop();
                }
            }
            InlineCommand::SetActivityState(state) => {
                self.program_status.activity(state);
                self.activity_state = state;
                self.input_status_left = state.status().map(ToOwned::to_owned);
                let enabled = !state.is_busy();
                self.set_input_enabled(enabled);
                if let Some(ActiveOverlay::Modal(overlay)) = self.active_overlay.as_mut() {
                    overlay.restore_cursor = enabled;
                }
                self.cursor_visible = enabled && !self.has_active_overlay();
                // ActivityState contributes the cached header badge as well as
                // the uncached footer/status presentation.
                self.invalidate_header_cache();
            }
            InlineCommand::SetTerminalTitleItems { items } => {
                if self.terminal_title_items != items {
                    self.terminal_title_items = items.clone();
                    self.mark_visual_dirty();
                } else {
                    command_needs_redraw = false;
                }
            }
            InlineCommand::SetTerminalTitleThreadLabel { label } => {
                let label = label.clone().filter(|value| !value.trim().is_empty());
                if self.terminal_title_thread_label != label {
                    self.terminal_title_thread_label = label;
                    self.mark_visual_dirty();
                } else {
                    command_needs_redraw = false;
                }
            }
            InlineCommand::SetTerminalTitleGitBranch { branch } => {
                let branch = branch.clone().filter(|value| !value.trim().is_empty());
                if self.terminal_title_git_branch != branch {
                    self.terminal_title_git_branch = branch;
                    self.mark_visual_dirty();
                } else {
                    command_needs_redraw = false;
                }
            }
            InlineCommand::SetTheme { theme } => {
                let previous_theme = self.theme.clone();
                self.theme = theme.clone();
                self.styles.set_theme(theme);
                // A new code theme or diff palette sends the same UI theme.
                if self.theme != previous_theme {
                    self.retint_lines_for_theme_change(&previous_theme);
                }
                self.repaint_diffs_for_active_palette();
                self.ensure_prompt_style_color();
                self.invalidate_header_cache();
                self.invalidate_transcript_cache();
            }
            InlineCommand::SetColorSchemeAuto { enabled } => {
                self.auto_color_scheme = enabled;
                command_needs_redraw = false;
            }
            InlineCommand::SetAppearance { appearance } => {
                self.appearance = appearance;
                self.invalidate_header_cache();
                self.invalidate_transcript_cache();
                self.invalidate_scroll_metrics();
            }
            InlineCommand::SetFullscreenInteraction { interaction } => {
                self.fullscreen.interaction = interaction;
                self.mark_visual_dirty();
            }
            InlineCommand::SetQueuedInputs { entries } => {
                self.set_queued_inputs_entries(entries);
                self.mark_visual_dirty();
            }
            InlineCommand::SetSubprocessEntries { entries } => {
                self.subprocess_entries = entries;
                self.invalidate_sidebar_cache();
            }
            InlineCommand::SetGoalTracker(row) => self.set_goal_tracker(row),
            InlineCommand::SetTaskTracker(row) => self.set_task_tracker(row),
            InlineCommand::SetSubagentPreview { text } => {
                self.subagent_preview = text.filter(|value| !value.trim().is_empty());
                self.invalidate_sidebar_cache();
            }
            InlineCommand::SetPrimaryAgent { name, color } => {
                self.header_context.primary_agent = name.filter(|value| !value.trim().is_empty());
                self.header_context.primary_agent_color = color.filter(|value| !value.trim().is_empty());
                self.invalidate_header_cache();
            }
            InlineCommand::SetCursorVisible(value) => {
                self.cursor_visible = value;
            }
            InlineCommand::SetInputEnabled(value) => {
                self.set_input_enabled(value);
            }
            InlineCommand::SetImageInputEnabled(value) => {
                self.image_input_enabled = value;
            }
            InlineCommand::SetInput(content) => {
                // Check if the content appears to be an error message
                // If it looks like an error, redirect to transcript instead
                if Self::is_error_content(&content) {
                    // Add error to transcript instead of input field
                    crate::tui::utils::transcript::display_error(&content);
                } else {
                    self.clear_suggested_prompt_state();
                    self.clear_inline_prompt_suggestion();
                    self.input_manager.set_content(content);
                    self.input_compact_mode = self.input_compact_placeholder().is_some();
                    self.scroll_manager.set_offset(0);
                    self.sync_follow_state();
                }
            }
            InlineCommand::RestoreInputDraft(input) => {
                self.clear_suggested_prompt_state();
                self.clear_inline_prompt_suggestion();
                self.input_manager.set_content(input.text);
                self.input_manager.set_attachments(input.attachments);
                self.input_compact_mode = self.input_compact_placeholder().is_some();
                self.scroll_manager.set_offset(0);
                self.sync_follow_state();
            }
            InlineCommand::ApplySuggestedPrompt(content) => {
                self.apply_suggested_prompt(content);
                self.scroll_manager.set_offset(0);
                self.sync_follow_state();
            }
            InlineCommand::SetInlinePromptSuggestion { suggestion, llm_generated } => {
                self.set_inline_prompt_suggestion(suggestion, llm_generated);
            }
            InlineCommand::ClearInlinePromptSuggestion => {
                self.clear_inline_prompt_suggestion();
            }
            InlineCommand::ClearInput => {
                command::clear_input(self);
            }
            InlineCommand::ForceRedraw => {
                self.mark_dirty();
            }
            InlineCommand::ShowOverlay { request } => {
                self.clear_inline_prompt_suggestion();
                self.show_overlay(*request);
            }
            InlineCommand::CloseOverlay => {
                self.close_overlay();
            }
            InlineCommand::ClearScreen => {
                self.clear_screen();
            }
            InlineCommand::SuspendEventLoop
            | InlineCommand::ResumeEventLoop
            | InlineCommand::ClearInputQueue
            | InlineCommand::StopEventStream
            | InlineCommand::StartEventStream => {
                // Handled by drive_terminal
            }
            InlineCommand::SetSkipConfirmations(skip) => {
                if skip {
                    // Permission bypass is handled by the runtime. Close only
                    // an approval overlay that was already open; user-started
                    // selection modals must remain interactive after this.
                    self.close_overlay();
                }
            }
            InlineCommand::Shutdown => {
                self.request_exit();
            }
            InlineCommand::SetReasoningStage(stage) => {
                self.header_context.reasoning_stage = stage;
                self.invalidate_header_cache();
            }
        }
        if command_needs_redraw {
            self.mark_visual_dirty();
        }
    }

    fn apply_input_status(&mut self, left: Option<String>, right: Option<String>) {
        self.input_status_left = left;
        self.input_status_right = right;
        if self.thinking_spinner.is_active {
            self.thinking_spinner.stop();
        }
        // The blocked/recovery badge can be derived from either status field.
        self.invalidate_header_cache();
    }

    /// Apply an unsolicited terminal color-scheme report (Contour VT extension,
    /// `CSI ? 997 ; Ps n`). No-op unless automatic color-scheme following is
    /// enabled via `SetColorSchemeAuto`, which the host wires from
    /// `ui.color_scheme_mode = "auto"`.
    ///
    /// The shared scheme override is updated first so theme matching and
    /// suggestions agree with the reported scheme; the switch itself goes
    /// through the regular `SetTheme` path so retinting and caches stay
    /// consistent. The user's persisted theme preference is never touched.
    #[cfg_attr(not(vendored_crossterm), allow(dead_code))]
    pub(crate) fn apply_terminal_color_scheme_report(&mut self, dark: bool) {
        if !self.auto_color_scheme {
            return;
        }
        let scheme = if dark { ColorScheme::Dark } else { ColorScheme::Light };
        vtcode_commons::ansi_capabilities::set_color_scheme_override(Some(scheme));
        let active = crate::theme::active_theme_id();
        if crate::theme::theme_matches_terminal_scheme(&active) {
            return;
        }
        let next = crate::theme::theme_for_terminal_scheme_change(&active, dark);
        if crate::theme::set_active_theme(next).is_err() {
            return;
        }
        let theme = crate::tui::core_tui::style::theme_from_styles(&crate::theme::active_styles());
        self.handle_command(InlineCommand::SetTheme { theme });
    }
}

impl Session {
    pub(crate) fn set_workspace_root(&mut self, workspace_root: Option<std::path::PathBuf>) {
        self.workspace_root = workspace_root;
        self.invalidate_header_cache();
    }
}
