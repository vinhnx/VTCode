//! `InlineHandle`: progress guards, deferred-event backlog, and input submission.

use super::*;

impl InlineHandle {
    pub fn new_for_tests(sender: UnboundedSender<InlineCommand>) -> Self {
        Self::new(sender)
    }

    fn new(sender: UnboundedSender<InlineCommand>) -> Self {
        Self::new_with_transient_signal_and_ownership(
            InlineCommandSender::Unbounded(sender),
            Arc::new(TransientActivitySignal::default()),
            false,
        )
    }

    pub(crate) fn new_bounded_host(sender: SyncSender<InlineCommand>, receiver_closed: Arc<AtomicBool>) -> Self {
        Self::new_with_transient_signal_and_ownership(
            InlineCommandSender::Bounded { sender, receiver_closed },
            Arc::new(TransientActivitySignal::default()),
            false,
        )
    }

    pub(crate) fn new_with_transient_signal(
        sender: InlineCommandSender,
        transient_activity: Arc<TransientActivitySignal>,
    ) -> Self {
        Self::new_with_transient_signal_and_ownership(sender, transient_activity, true)
    }

    fn new_with_transient_signal_and_ownership(
        sender: InlineCommandSender,
        transient_activity: Arc<TransientActivitySignal>,
        ui_owned_transient_activity: bool,
    ) -> Self {
        Self {
            sender,
            diagnostic_observer: Default::default(),
            message_layout: Arc::new(InlineLayoutState::default()),
            deferred_events: Arc::new(Mutex::new(VecDeque::new())),
            deferred_notify: Arc::new(Notify::new()),
            transient_activity,
            ui_owned_transient_activity,
            next_tool_output_id: Arc::new(AtomicU64::new(0)),
            progress_operation: Arc::new(Mutex::new(None)),
            submission_open: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Defer an input event until the current transient overlay closes.
    pub fn defer_event(&self, event: InlineEvent) -> anyhow::Result<()> {
        let mut deferred_events = self
            .deferred_events
            .lock()
            .map_err(|error| anyhow::anyhow!("deferred input queue poisoned: {error}"))?;
        if deferred_events.len() >= MAX_DEFERRED_EVENTS {
            return Err(anyhow::anyhow!("deferred input queue is full"));
        }
        deferred_events.push_back(event);
        drop(deferred_events);
        self.deferred_notify.notify_one();
        Ok(())
    }

    pub(crate) async fn wait_for_deferred_event(&self) {
        self.deferred_notify.notified().await;
    }

    pub(crate) fn take_deferred_event(&self) -> Option<InlineEvent> {
        self.deferred_events.lock().ok()?.pop_front()
    }

    pub fn has_deferred_event(&self) -> bool {
        self.deferred_events.lock().is_ok_and(|events| !events.is_empty())
    }

    /// Take the deferred events that change the prompt queue, oldest first, and
    /// leave the others. They are older than everything in the event channel, so
    /// a host applies them before it reads the channel.
    pub fn take_deferred_queue_events(&self) -> Vec<InlineEvent> {
        let Ok(mut deferred) = self.deferred_events.lock() else {
            return Vec::new();
        };
        let (queue_events, others): (Vec<_>, Vec<_>) = std::mem::take(&mut *deferred).into_iter().partition(|event| {
            matches!(event, InlineEvent::QueueSubmit(_) | InlineEvent::EditQueue { .. } | InlineEvent::ClearQueue)
        });
        *deferred = others.into();
        queue_events
    }

    /// Whether a dialog that captures input is open.
    pub fn transient_active(&self) -> bool {
        self.transient_activity.is_active()
    }

    /// Mark a host's dialog closed once its answer arrives.
    ///
    /// The terminal UI releases ownership itself before it emits an answer. A
    /// host has no UI to do that, and most answer paths never close the dialog
    /// explicitly, so deferred input would wait forever.
    pub fn release_answered_transient(&self, event: &InlineEvent) {
        if !self.ui_owned_transient_activity
            && matches!(event, InlineEvent::Transient(TransientEvent::Submitted(_) | TransientEvent::Cancelled))
        {
            self.transient_activity.set_active(false);
        }
    }

    /// Print one row while a turn may be running. The turn replaces its live
    /// block by row count, so a plain append would be overwritten.
    #[track_caller]
    pub fn append_aside(&self, kind: InlineMessageKind, segments: Vec<InlineSegment>) {
        if matches!(kind, InlineMessageKind::Error | InlineMessageKind::Warning) {
            self.append_line(kind, segments);
            return;
        }
        self.send_command(InlineCommand::AppendAside {
            lines: vec![InlineTranscriptLine { kind, segments }],
        });
    }

    /// Return an externally edited `draft` to the composer. Text typed since
    /// the draft was taken is kept below it.
    pub fn apply_edited_draft(&self, draft: String, edited: String) {
        self.send_command(InlineCommand::ApplyEditedDraft { draft, edited });
    }

    pub fn set_submission_phase(&self, phase: SubmissionPhase) {
        self.submission_open
            .store(phase == SubmissionPhase::Accepted, Ordering::Release);
        self.send_command(InlineCommand::SetSubmissionPhase(phase));
    }

    /// Send a host one printed text of a submission that has not started a turn.
    ///
    /// A host renders turns from their events, so its renderer sends no
    /// transcript lines. A slash command has no events; without this its output
    /// would be lost.
    pub fn report_submission_output(&self, kind: InlineMessageKind, text: &str) {
        if !self.submission_open.load(Ordering::Acquire) {
            return;
        }
        let text = vtcode_commons::sanitizer::redact_secrets(vtcode_commons::ansi::strip_ansi(text));
        let lines = text
            .split('\n')
            .map(|line| InlineTranscriptLine {
                kind,
                segments: vec![InlineSegment { text: line.to_owned(), style: Arc::default() }],
            })
            .collect();
        self.send_command(InlineCommand::AppendLines { lines });
    }

    pub fn set_context_usage(&self, used_tokens: u64, limit_tokens: u64) {
        self.send_command(InlineCommand::SetContextUsage { used_tokens, limit_tokens });
    }

    pub(crate) async fn wait_for_transient_activity_change(&self) {
        self.transient_activity.wait_for_change().await;
    }

    /// Whether the UI side has gone away; background pushers use this to stop.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }

    fn send_command(&self, command: InlineCommand) {
        if self.sender.is_closed() {
            return;
        }
        let _ = self.sender.send(command);
    }

    pub fn set_diagnostic_sink(&self, sink: vtcode_commons::diagnostics::DiagnosticSink) -> anyhow::Result<()> {
        self.diagnostic_observer.set_sink(sink)
    }

    pub fn diagnostic(&self, diagnostic: vtcode_commons::diagnostics::Diagnostic) {
        self.present_diagnostic(self.diagnostic_observer.prepare(&diagnostic));
    }

    /// Presentation-only path for renderer output and durable resume replay.
    pub fn present_diagnostic(&self, diagnostic: vtcode_commons::diagnostics::Diagnostic) {
        self.send_command(InlineCommand::Diagnostic(Box::new(vtcode_commons::diagnostics::redact_diagnostic(
            &diagnostic,
        ))));
    }

    #[track_caller]
    fn try_append_diagnostic(&self, kind: InlineMessageKind, text: &str) -> bool {
        use vtcode_commons::diagnostics::DiagnosticSeverity;
        let severity = match kind {
            InlineMessageKind::Error => DiagnosticSeverity::Error,
            InlineMessageKind::Warning => DiagnosticSeverity::Warning,
            _ => return false,
        };
        if !text.trim().is_empty() {
            self.diagnostic(vtcode_commons::diagnostics::legacy_ui_diagnostic(severity, text));
        }
        true
    }

    #[track_caller]
    pub fn append_line(&self, kind: InlineMessageKind, segments: Vec<InlineSegment>) {
        if matches!(kind, InlineMessageKind::Error | InlineMessageKind::Warning) {
            let text = segments.iter().map(|segment| segment.text.as_str()).collect::<String>();
            if self.try_append_diagnostic(kind, &text) {
                return;
            }
        }
        self.send_command(InlineCommand::AppendLine { kind, segments });
    }

    #[track_caller]
    pub fn append_pasted_message(&self, kind: InlineMessageKind, text: String, line_count: usize) {
        if self.try_append_diagnostic(kind, &text) {
            return;
        }
        self.send_command(InlineCommand::AppendPastedMessage { kind, text, line_count });
    }

    pub fn inline(&self, kind: InlineMessageKind, segment: InlineSegment) {
        self.send_command(InlineCommand::Inline { kind, segment });
    }

    pub fn replace_last(&self, count: usize, kind: InlineMessageKind, lines: Vec<Vec<InlineSegment>>) {
        self.send_command(InlineCommand::ReplaceLast { count, kind, lines, link_ranges: None });
    }

    pub fn replace_last_with_links(
        &self,
        count: usize,
        kind: InlineMessageKind,
        lines: Vec<Vec<InlineSegment>>,
        link_ranges: Vec<Vec<InlineLinkRange>>,
    ) {
        self.send_command(InlineCommand::ReplaceLast { count, kind, lines, link_ranges: Some(link_ranges) });
    }

    /// Replace the trailing PTY rows in place (count resolved by the
    /// session), so consecutive exec-session polls share one live block.
    pub fn replace_trailing_pty_with_links(
        &self,
        owner: Option<String>,
        lines: Vec<Vec<InlineSegment>>,
        link_ranges: Vec<Vec<InlineLinkRange>>,
    ) {
        self.send_command(InlineCommand::ReplaceTrailingPty { owner, lines, link_ranges: Some(link_ranges) });
    }

    #[track_caller]
    pub fn append_lines(&self, lines: Vec<InlineTranscriptLine>) {
        if lines.is_empty() {
            self.send_command(InlineCommand::AppendLines { lines });
            return;
        }
        if !lines
            .iter()
            .any(|line| matches!(line.kind, InlineMessageKind::Error | InlineMessageKind::Warning))
        {
            self.send_command(InlineCommand::AppendLines { lines });
            return;
        }
        let mut pending = Vec::new();
        for line in lines {
            if matches!(line.kind, InlineMessageKind::Error | InlineMessageKind::Warning) {
                if !pending.is_empty() {
                    self.send_command(InlineCommand::AppendLines { lines: std::mem::take(&mut pending) });
                }
                let text = line.segments.iter().map(|segment| segment.text.as_str()).collect::<String>();
                self.try_append_diagnostic(line.kind, &text);
            } else {
                pending.push(line);
            }
        }
        if !pending.is_empty() {
            self.send_command(InlineCommand::AppendLines { lines: pending });
        }
    }

    pub fn suspend_event_loop(&self) {
        self.send_command(InlineCommand::SuspendEventLoop);
    }

    pub fn resume_event_loop(&self) {
        self.send_command(InlineCommand::ResumeEventLoop);
    }

    pub fn clear_input_queue(&self) {
        self.send_command(InlineCommand::ClearInputQueue);
    }

    pub fn stop_event_stream(&self) {
        self.send_command(InlineCommand::StopEventStream);
    }

    pub fn start_event_stream(&self) {
        self.send_command(InlineCommand::StartEventStream);
    }

    pub fn set_prompt(&self, prefix: String, style: InlineTextStyle) {
        self.send_command(InlineCommand::SetPrompt { prefix, style });
    }

    pub fn set_placeholder(&self, hint: Option<String>) {
        self.set_placeholder_with_style(hint, None);
    }

    pub fn set_header_context(&self, context: InlineHeaderContext) {
        self.send_command(InlineCommand::SetHeaderContext { context: Box::new(context) });
    }

    pub fn set_input_status(&self, left: Option<String>, right: Option<String>) {
        self.send_command(InlineCommand::SetInputStatus { left, right });
    }

    /// Set the configured status line, retained while progress occupies the transcript.
    pub fn set_configured_input_status(&self, left: Option<String>, right: Option<String>) {
        self.send_command(InlineCommand::SetConfiguredInputStatus { left, right });
    }

    pub fn update_progress(&self, update: vtcode_commons::ui_protocol::ProgressUpdate) {
        self.send_command(InlineCommand::UpdateProgress(update));
    }

    pub fn program_status(&self, update: vtcode_commons::program_status::ProgramStatusUpdate) {
        self.send_command(InlineCommand::ProgramStatus(update));
    }

    pub fn program_resume(&self, update: vtcode_commons::program_resume::ProgramResumeUpdate) {
        self.send_command(InlineCommand::ProgramResume(update));
    }

    pub fn program_status_wait(
        &self,
        kind: vtcode_commons::program_status::InteractionKind,
    ) -> crate::tui::core_tui::types::ProgramStatusWaitGuard {
        use crate::tui::core_tui::types::ProgramStatusWaitGuard;
        use vtcode_commons::program_status::ProgramStatusUpdate;
        let token = ProgramStatusWaitGuard::token();
        self.program_status(ProgramStatusUpdate::Wait { token, kind });
        let handle = self.clone();
        ProgramStatusWaitGuard::new(move || handle.program_status(ProgramStatusUpdate::Resume { token }))
    }

    pub fn set_activity_state(&self, state: ActivityState) {
        self.send_command(InlineCommand::SetActivityState(state));
    }

    pub fn set_turn_active(&self, active: bool) {
        self.send_command(InlineCommand::SetTurnActive(active));
    }

    pub fn set_terminal_title_items(&self, items: Option<Vec<String>>) {
        self.send_command(InlineCommand::SetTerminalTitleItems { items });
    }

    pub fn set_terminal_title_thread_label(&self, label: Option<String>) {
        self.send_command(InlineCommand::SetTerminalTitleThreadLabel { label });
    }

    pub fn set_terminal_title_git_branch(&self, branch: Option<String>) {
        self.send_command(InlineCommand::SetTerminalTitleGitBranch { branch });
    }

    pub fn set_theme(&self, theme: InlineTheme) {
        self.send_command(InlineCommand::SetTheme { theme });
    }

    pub(crate) fn set_color_scheme_auto(&self, enabled: bool) {
        self.send_command(InlineCommand::SetColorSchemeAuto { enabled });
    }

    pub fn set_appearance(&self, appearance: AppearanceConfig) {
        self.send_command(InlineCommand::SetAppearance { appearance });
    }

    pub fn set_fullscreen_interaction(&self, interaction: FullscreenInteractionSettings) {
        self.send_command(InlineCommand::SetFullscreenInteraction { interaction });
    }

    pub fn set_queued_inputs(&self, entries: Vec<QueueEntrySnapshot>) {
        self.send_command(InlineCommand::SetQueuedInputs { entries });
    }

    /// Show, refresh, or hide (`None`) the live `/goal` tracker row.
    pub fn set_goal_tracker(&self, row: Option<crate::tui::core_tui::types::GoalTrackerRow>) {
        self.send_command(InlineCommand::SetGoalTracker(row));
    }

    /// Show, refresh, or hide (`None`) the live task-tracker row.
    pub fn set_task_tracker(&self, row: Option<crate::tui::core_tui::types::TaskTrackerRow>) {
        self.send_command(InlineCommand::SetTaskTracker(row));
    }

    pub fn set_primary_agent(&self, name: Option<String>, color: Option<String>) {
        self.send_command(InlineCommand::SetPrimaryAgent { name, color });
    }

    pub fn set_input(&self, content: String) {
        self.send_command(InlineCommand::SetInput(content));
    }

    pub fn restore_input_draft(&self, input: SubmittedInput) {
        self.send_command(InlineCommand::RestoreInputDraft(input));
    }

    pub fn set_inline_prompt_suggestion(&self, suggestion: String, llm_generated: bool) {
        self.send_command(InlineCommand::SetInlinePromptSuggestion { suggestion, llm_generated });
    }

    pub fn clear_inline_prompt_suggestion(&self) {
        self.send_command(InlineCommand::ClearInlinePromptSuggestion);
    }

    pub fn clear_input(&self) {
        self.send_command(InlineCommand::ClearInput);
    }

    pub fn force_redraw(&self) {
        self.send_command(InlineCommand::ForceRedraw);
    }

    pub fn shutdown(&self) {
        self.send_command(InlineCommand::Shutdown);
    }

    pub fn clear_screen(&self) {
        self.send_command(InlineCommand::ClearScreen);
    }

    pub fn set_skip_confirmations(&self, skip: bool) {
        self.send_command(InlineCommand::SetSkipConfirmations(skip));
    }

    pub fn set_reasoning_stage(&self, stage: Option<String>) {
        self.send_command(InlineCommand::SetReasoningStage(stage));
    }

    /// Own a transient row through completion, errors and cancellation.
    pub fn begin_progress(&self, phase: vtcode_commons::ui_protocol::ProgressPhase) -> ProgressGuard {
        let operation = vtcode_commons::ui_protocol::ProgressOperation::start();
        if let Ok(mut current) = self.progress_operation.lock() {
            *current = Some(HandleProgress { operation, phase });
        }
        self.update_progress(vtcode_commons::ui_protocol::ProgressUpdate::Begin { operation, phase });
        ProgressGuard {
            handle: self.clone(),
            operation,
            clear_on_drop: true,
        }
    }

    /// Resume ownership after the interaction loop transfers a submitted turn.
    pub fn resume_progress(&self, phase: vtcode_commons::ui_protocol::ProgressPhase) -> ProgressGuard {
        if let Some(operation) = self.current_progress_operation() {
            self.set_progress_phase(phase);
            ProgressGuard {
                handle: self.clone(),
                operation,
                clear_on_drop: true,
            }
        } else {
            self.begin_progress(phase)
        }
    }

    pub fn current_progress_operation(&self) -> Option<vtcode_commons::ui_protocol::ProgressOperation> {
        self.progress_operation
            .lock()
            .ok()
            .and_then(|current| current.as_ref().map(|current| current.operation))
    }

    pub fn set_progress_phase(&self, phase: vtcode_commons::ui_protocol::ProgressPhase) {
        let _ = self.replace_progress_phase(phase);
    }

    /// Update the current owner in place and retain its previous phase for scoped work.
    pub fn replace_progress_phase(
        &self,
        phase: vtcode_commons::ui_protocol::ProgressPhase,
    ) -> Option<vtcode_commons::ui_protocol::ProgressUpdate> {
        let mut current = self.progress_operation.lock().ok()?;
        let current = current.as_mut()?;
        let previous =
            vtcode_commons::ui_protocol::ProgressUpdate::Phase { operation: current.operation, phase: current.phase };
        current.phase = phase;
        self.update_progress(vtcode_commons::ui_protocol::ProgressUpdate::Phase {
            operation: current.operation,
            phase,
        });
        Some(previous)
    }

    /// Restore scoped feedback only while the original operation and phase
    /// still own it. Match and update under one lock so replacements cannot
    /// inherit a stale phase between an ownership check and the update.
    pub fn restore_progress_phase(
        &self,
        operation: vtcode_commons::ui_protocol::ProgressOperation,
        expected_phase: vtcode_commons::ui_protocol::ProgressPhase,
        previous_phase: vtcode_commons::ui_protocol::ProgressPhase,
    ) -> bool {
        let Ok(mut current) = self.progress_operation.lock() else {
            return false;
        };
        let Some(current) = current.as_mut() else { return false };
        if current.operation != operation || current.phase != expected_phase {
            return false;
        }
        current.phase = previous_phase;
        self.update_progress(vtcode_commons::ui_protocol::ProgressUpdate::Phase { operation, phase: previous_phase });
        true
    }

    pub fn record_tool_output(&self, lines: Vec<String>) -> ToolOutputId {
        let id = self.next_tool_output_id.fetch_add(1, Ordering::Relaxed);
        self.send_command(InlineCommand::RecordToolOutput { id, lines });
        id
    }

    /// Display retained canonical evidence using the existing review geometry.
    pub fn review_evidence(&self, lines: Vec<String>) -> bool {
        let id = self.next_tool_output_id.fetch_add(1, Ordering::Relaxed);
        self.sender.send(InlineCommand::RecordToolOutput { id, lines }).is_ok()
            && self.sender.send(InlineCommand::FocusTranscriptReview { id }).is_ok()
    }

    pub fn append_tool_output_line(&self, id: ToolOutputId, kind: InlineMessageKind, segments: Vec<InlineSegment>) {
        self.send_command(InlineCommand::AppendToolOutputLine { id, kind, segments });
    }

    pub fn append_compact_activity(&self, activity: CompactActivityMetadata) {
        self.send_command(InlineCommand::AppendCompactActivity(activity));
    }
    pub fn record_diff_review(&self, anchor: vtcode_commons::ui_protocol::DiffReviewAnchor) {
        self.send_command(InlineCommand::RecordDiffReview(anchor));
    }

    pub fn replace_compact_activity(&self, activity: CompactActivityMetadata) {
        self.send_command(InlineCommand::ReplaceCompactActivity(activity));
    }

    pub fn collapse_pty_block(&self, activity: CompactActivityMetadata) {
        self.send_command(InlineCommand::CollapsePtyBlock(activity));
    }

    fn set_placeholder_with_style(&self, hint: Option<String>, style: Option<InlineTextStyle>) {
        self.send_command(InlineCommand::SetPlaceholder { hint, style });
    }

    pub fn set_message_labels(&self, agent: Option<String>, user: Option<String>) {
        let agent_label_frame_width = agent
            .as_deref()
            .filter(|label| !label.is_empty())
            .map(|label| crate::tui::core_tui::session::text_utils::display_width(label) + 1)
            .unwrap_or_default();
        self.message_layout
            .agent_label_frame_width
            .store(agent_label_frame_width, Ordering::Relaxed);
        self.send_command(InlineCommand::SetMessageLabels { agent, user });
    }

    /// Return the display width of the current agent label and its separator.
    pub fn agent_label_frame_width(&self) -> usize {
        self.message_layout.agent_label_frame_width.load(Ordering::Relaxed)
    }

    pub fn set_key_bindings(&self, bindings: HashMap<String, Vec<String>>) {
        self.send_command(InlineCommand::SetKeyBindings { bindings });
    }

    pub fn set_local_agents(&self, entries: Vec<LocalAgentEntry>) {
        self.send_command(InlineCommand::SetLocalAgents { entries });
    }

    /// Replace what the background viewer shows for `target`.
    pub fn set_background_transcript(&self, target: BackgroundTarget, lines: Vec<InlineTranscriptLine>) {
        self.send_command(InlineCommand::SetBackgroundTranscript { target, lines });
    }

    pub fn set_active_plan(&self, entry: Option<ActivePlanEntry>) {
        self.send_command(InlineCommand::SetActivePlan { entry });
    }

    pub fn set_archived_history(&self, entries: Vec<ArchivedPromptEntry>) {
        self.send_command(InlineCommand::SetArchivedHistory { entries });
    }

    pub fn show_transient(&self, request: TransientRequest) {
        if let Some(active) = transient_input_state(&request) {
            // Eagerly acquire ownership so bridge input cannot overtake the
            // queued UI command. A UI-owned close is released by AppSession,
            // which can account for any lower captured surface on its stack.
            if self.sender.is_closed() && self.ui_owned_transient_activity {
                // A production UI that has already torn down cannot process
                // this request, so do not strand deferred input as active.
                self.transient_activity.set_active(false);
            } else if active || !self.ui_owned_transient_activity {
                self.transient_activity.set_active(active);
            }
        }
        self.send_command(InlineCommand::ShowTransient { request: Box::new(request) });
    }

    pub fn show_modal(&self, title: String, lines: Vec<String>, secure_prompt: Option<SecurePromptConfig>) {
        self.show_transient(TransientRequest::Modal(ModalOverlayRequest {
            title,
            lines,
            secure_prompt,
            is_help_modal: false,
        }));
    }

    pub fn show_list_modal(
        &self,
        title: String,
        lines: Vec<String>,
        items: Vec<InlineListItem>,
        selected: Option<InlineListSelection>,
        search: Option<InlineListSearchConfig>,
    ) {
        self.show_list_modal_with_footer(title, lines, items, selected, search, None);
    }

    fn show_list_modal_with_footer(
        &self,
        title: String,
        lines: Vec<String>,
        items: Vec<InlineListItem>,
        selected: Option<InlineListSelection>,
        search: Option<InlineListSearchConfig>,
        footer_hint: Option<String>,
    ) {
        self.show_list_modal_with_status(title, lines, items, selected, search, footer_hint, None);
    }

    /// Show a list modal with an optional status strip (last action feedback).
    pub fn show_list_modal_with_status(
        &self,
        title: String,
        lines: Vec<String>,
        items: Vec<InlineListItem>,
        selected: Option<InlineListSelection>,
        search: Option<InlineListSearchConfig>,
        footer_hint: Option<String>,
        status: Option<crate::tui::core_tui::types::InlineStatus>,
    ) {
        self.show_transient(TransientRequest::List(ListOverlayRequest {
            title,
            lines,
            items,
            selected,
            search,
            footer_hint,
            status,
            ..Default::default()
        }));
    }

    pub fn configure_file_palette(
        &self,
        workspace: std::path::PathBuf,
        dir_lister: crate::tui::core_tui::app::session::file_palette::DirLister,
    ) {
        self.show_transient(TransientRequest::FilePalette(FilePaletteTransientRequest {
            dir_lister,
            workspace,
            visible: None,
        }));
    }

    /// Push the full recursive file list discovered in the background so Search
    /// mode has a corpus to match against. Browse mode does not require it.
    pub fn set_file_palette_search_index(&self, files: Vec<String>) {
        self.send_command(InlineCommand::UpdateFilePaletteSearch { files });
    }

    /// Replace slash palette commands after background template discovery.
    pub fn set_slash_commands(&self, commands: Vec<SlashCommandItem>) {
        self.send_command(InlineCommand::SetSlashCommands { commands });
    }

    pub fn configure_agent_palette(&self, agents: Vec<AgentPaletteItem>) {
        self.show_transient(TransientRequest::AgentPalette(AgentPaletteTransientRequest { agents, visible: None }));
    }

    pub fn show_history_picker(&self) {
        self.show_transient(TransientRequest::HistoryPicker);
    }

    pub fn show_task_panel(&self) {
        self.show_transient(TransientRequest::TaskPanel(TaskPanelTransientRequest {
            lines: Vec::new(),
            statuses: Vec::new(),
            current: None,
            visible: Some(true),
            metadata: None,
        }));
    }

    /// Show the goal panel, or hide it when it is showing.
    pub fn toggle_goal_panel(&self) {
        self.show_transient(TransientRequest::ToggleGoalPanel);
    }

    pub fn show_local_agents(&self) {
        self.show_transient(TransientRequest::LocalAgents(LocalAgentsTransientRequest { visible: Some(true) }));
    }

    pub fn hide_local_agents(&self) {
        self.show_transient(TransientRequest::LocalAgents(LocalAgentsTransientRequest { visible: Some(false) }));
    }

    pub fn hide_task_panel(&self) {
        self.show_transient(TransientRequest::TaskPanel(TaskPanelTransientRequest {
            lines: Vec::new(),
            statuses: Vec::new(),
            current: None,
            visible: Some(false),
            metadata: None,
        }));
    }

    pub fn update_task_panel(&self, lines: Vec<String>) {
        self.update_task_panel_with_metadata(lines);
    }

    fn update_task_panel_with_metadata(&self, lines: Vec<String>) {
        self.update_task_panel_with_statuses(lines, Vec::new(), None, None);
    }

    /// Update the panel body with per-row statuses for text-styling.
    ///
    /// `statuses` runs parallel to `lines`; `current` is the focused-row
    /// index for accent emphasis. Length mismatches fall back to the uniform
    /// base style so legacy callers keep working.
    pub fn update_task_panel_with_statuses(
        &self,
        lines: Vec<String>,
        statuses: Vec<TaskItemStatus>,
        current: Option<usize>,
        metadata: Option<TaskPanelMetadata>,
    ) {
        self.show_transient(TransientRequest::TaskPanel(TaskPanelTransientRequest {
            lines,
            statuses,
            current,
            visible: None,
            metadata,
        }));
    }

    pub fn close_transient(&self) {
        // AppSession synchronizes the shared signal from its nested transient
        // stack. Clearing eagerly here would briefly release deferred bridge
        // input while a lower captured-input surface remains visible.
        if !self.ui_owned_transient_activity || self.sender.is_closed() {
            self.transient_activity.set_active(false);
        }
        self.send_command(InlineCommand::CloseTransient);
    }

    pub fn close_modal(&self) {
        self.close_transient();
    }
}
