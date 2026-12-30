//! Transcript row type: one rendered row plus its prepared render projections.

use super::request_card::ChangedFiles;
use gpui_kit::SharedString;

use super::super::markdown::prepare_markdown;
use super::user_attachments::UserAttachment;
use super::{
    ActivityGroupSummary, ActivityState, AppPreviewItem, DiffCard, NoticePayload, NoticeSeverity, RunClock,
    TranscriptRole, TurnFile, TurnWorkSummary, status,
};
use vtcode_commons::activity_summary::ToolCategory;

/// How many ephemeral notices one callout absorbs before a fresh head starts.
/// Caps both the rendered stack and the accessibility string it carries.
pub(crate) const NOTICE_STACK_LIMIT: usize = 6;

/// Per-call added/deleted line counts stamped onto an edit row. `Copy` so
/// re-projections can read it through a row borrow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EditTotals {
    pub additions: u64,
    pub deletions: u64,
}

/// Coalescing identity of a session poll/wait run survivor: consecutive
/// follow-ups for `session_id` merge into this row instead of projecting one
/// row per round-trip, and `count` feeds the `×N` title suffix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionPollRun {
    pub session_id: String,
    pub base_title: String,
    pub count: usize,
    pub latest_call_id: String,
}

#[derive(Clone, Debug)]
pub(crate) struct PendingToolOutput {
    pub capture_id: String,
    pub text: SharedString,
    pub truncated: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct TranscriptItem {
    pub id: String,
    pub role: String,
    pub notice_severity: NoticeSeverity,
    pub title: SharedString,
    /// Row body. Plain `String` (not `SharedString`) so streaming appends
    /// are amortized O(delta) instead of copying the whole body per delta;
    /// render projections snapshot it into `SharedString` at prepare time.
    pub text: String,
    pub markdown: SharedString,
    pub accessibility_text: SharedString,
    /// Set when `text` changed after the projections above were prepared.
    /// Streaming appends set this instead of re-running the full Markdown
    /// parse per delta; the render path re-prepares once per frame via
    /// `Transcript::prepare_visible` before reading the projections.
    pub render_dirty: bool,
    /// When the projections were last prepared. `prepare_visible` throttles
    /// re-parsing a large, still-growing row (see `prepare_render_content`).
    pub prepared_at: Option<std::time::Instant>,
    /// Body length covered by the last preparation. The streaming throttle
    /// only applies when the last parse already covered a large body.
    pub prepared_len: usize,
    pub completed_at: Option<SharedString>,
    /// Humanized turn duration (e.g. `13m 24s`) rendered next to
    /// `completed_at`; `None` while the turn runs or when the restored
    /// timeline lacks a start stamp to diff against.
    pub completed_elapsed: Option<SharedString>,
    pub turn_id: Option<SharedString>,
    pub canonical_turn_id: Option<SharedString>,
    pub canonical_item_id: Option<SharedString>,
    pub archived_final: bool,
    pub archived_phase: Option<SharedString>,
    pub turn_group_head: bool,
    pub turn_grouped: bool,
    pub turn_group_expanded: bool,
    /// Compact work metrics shown on the collapsed turn disclosure. Kept on
    /// the head row so rendering never rescans the turn; the final assistant
    /// row remains the source of truth and refreshes this snapshot.
    pub turn_work: Option<TurnWorkSummary>,
    pub turn_files: Vec<TurnFile>,
    pub turn_file_totals: Option<(u64, u64)>,
    pub turn_files_incomplete: bool,
    /// First file on the shown page of this row's changes card.
    pub changed_files_offset: usize,
    /// The user-started turn whose request this row belongs to.
    pub request_id: Option<SharedString>,
    /// Files of the whole request, on the answer that shows its card. Set only
    /// when the request's edits span several turns.
    pub request_files: Option<Box<ChangedFiles>>,
    /// Whether the prepared Markdown contains a list. Lists need a definite
    /// bubble width (see `PreparedMarkdown::has_list`); kept beside the other
    /// render projections so every prepare/clone path carries it together.
    pub has_list: bool,
    pub expanded: bool,
    /// Whether the inline tool output tail is shown as a wrapped, scrollable
    /// code view instead of a single horizontally clipped line.
    pub output_expanded: bool,
    /// Whether the full shell command is shown instead of its short preview.
    /// Independent of `expanded` (which owns the whole tool row) so collapsing
    /// and reopening a row keeps the reader's place in a long command.
    pub command_expanded: bool,
    /// Whether this notice row carries collapsible operational details behind
    /// a Show/Hide toggle. Every notice with a body now offers this CTA; the
    /// collapsed state shows only a short lead line.
    pub collapsible_details: bool,
    /// Goal notices carry markdown objectives; their expanded body is rendered
    /// through the hardened markdown pipeline like diagnostic evidence.
    pub notice_markdown: bool,
    /// Diagnostic notices carry Markdown evidence and may be upserted by id,
    /// so they never fold into a consecutive notice stack.
    pub notice_is_diagnostic: bool,
    /// This notice reports that the session was compacted.
    pub is_compaction: bool,
    /// Ephemeral plain notices absorbed into this callout. The head keeps its
    /// own title/text/severity as the visible first entry.
    pub notice_stack: Vec<NoticePayload>,
    /// Shared expansion state for the folded stack, toggled from the head.
    pub notice_stack_expanded: bool,
    /// Shared expansion state copied to each row so virtualized rendering stays constant-time.
    pub activity_expanded: bool,
    /// Whether this tool row is part of a consecutive group of at least two rows.
    pub activity_grouped: bool,
    /// Whether this row owns the visible header for its tool group.
    pub activity_group_head: bool,
    /// Status totals kept on the group head so streamed updates do not rescan every tool row.
    pub activity_group_summary: ActivityGroupSummary,
    /// Verb category for the group summary, set at projection from the live
    /// event details. `None` for rows that never pass through projection;
    /// those groups keep the legacy count label.
    pub activity_category: Option<ToolCategory>,
    /// Whether this row carries structured activity status rather than archive text.
    pub has_activity_status: bool,
    /// Per-call added/deleted line counts for an edit row, stamped from its
    /// `{call_id}:changes` sibling when the FileChange event lands. `None`
    /// until then (or when the emitter had no counts); doubles as the
    /// already-stamped guard so replays never double-suffix the title.
    pub edit_totals: Option<EditTotals>,
    /// Unambiguous path associated with this edit call's change record.
    pub edit_path: Option<SharedString>,
    /// A plan, shown as a card that opens the Plan tab.
    pub is_plan: bool,
    /// Workspace file a read call names in its arguments.
    pub read_path: Option<SharedString>,
    /// File an edit call names. It only tells whether edits share a file;
    /// `edit_path` is the one with a recorded change to open.
    pub edit_target: Option<SharedString>,
    /// Raw tool name for an invocation row (`exec_command`), kept verbatim so
    /// search matches snake_case queries the prettified title cannot. `None`
    /// for rows without an invoking tool (messages, executions, diffs).
    pub tool_name: Option<SharedString>,
    /// Full shell command, retained separately from its compact title and output.
    pub command: Option<SharedString>,
    pub diff: Option<DiffCard>,
    /// A tool row links to this change, its turn has a summary card, or its
    /// turn still runs.
    pub change_covered: bool,
    /// Raw aggregated command/tool output for the output viewer.
    pub output: Option<SharedString>,
    /// Canonical output item identity when capture is attached to an invocation.
    pub output_item_id: Option<String>,
    /// Whitespace from a newer poll capture while the previous capture is displayed.
    pub pending_tool_output: Option<PendingToolOutput>,
    /// Earlier live output was discarded from the bounded preview.
    pub output_truncated: bool,
    /// MCP Apps referenced by this output, for preview cards. Empty for non-app results.
    pub app_previews: Vec<AppPreviewItem>,
    /// Agents this call started or spoke to, as its result names them.
    pub subagent_ids: Vec<String>,
    /// Structured attachments for user echo rows; history rows and other roles leave this empty.
    pub user_attachments: Vec<UserAttachment>,
    /// Session poll/wait run this row survives, if any. `None` for every
    /// other row; set at projection and preserved across re-projections.
    pub session_poll: Option<SessionPollRun>,
    /// Run time seen by this window. Tool items carry no start on the wire.
    pub run_clock: Option<RunClock>,
    /// Provider call id, which permission events name.
    pub tool_call_id: Option<String>,
    /// The call waits for the user's approval and has not started, although
    /// the wire already reports it as in progress.
    pub awaiting_approval: bool,
}

impl TranscriptItem {
    pub(in crate::desktop) fn accepts_tool_capture(&self, output_id: &str, call_id: &str) -> bool {
        // A detached exec session's `:exec-session-output` is the authoritative
        // late capture for the invocation. It supersedes the ordinary
        // `{call_id}:output` item even after that item was absorbed, so the
        // command card stays one row from launch through live progress to exit.
        let exec_session_output_id = format!("{call_id}{}", vtcode_exec_events::EXEC_SESSION_OUTPUT_ITEM_SUFFIX);
        if self.session_poll.is_none() && output_id == exec_session_output_id {
            return true;
        }
        self.session_poll.as_ref().map_or_else(
            || self.output_item_id.as_deref().is_none_or(|id| id == output_id),
            |run| run.latest_call_id == call_id,
        )
    }

    /// Whether this command outlived its tool call: its capture is the
    /// session output of a background process.
    pub(in crate::desktop) fn captures_detached_command(&self) -> bool {
        self.output_item_id
            .as_deref()
            .is_some_and(|id| id.ends_with(vtcode_exec_events::EXEC_SESSION_OUTPUT_ITEM_SUFFIX))
    }

    /// Whether the turn waits for this command, so it can still move to the
    /// background. One that waits for approval has not started, and a poll row
    /// waits on a command that has a row of its own.
    pub(in crate::desktop) fn runs_in_foreground(&self) -> bool {
        self.is_running_tool()
            && !self.awaiting_approval
            && self.is_command_run_row()
            && self.session_poll.is_none()
            && !self.captures_detached_command()
    }

    /// Observed run time: live for a running row, final once it settles.
    /// `None` for restored rows, whose start was never seen.
    pub(in crate::desktop) fn observed_elapsed(&self) -> Option<std::time::Duration> {
        self.run_clock.and_then(|clock| clock.elapsed(self.is_running_tool()))
    }

    fn has_role(&self, role: TranscriptRole) -> bool {
        self.role == role.as_str()
    }

    pub(crate) fn is_user(&self) -> bool {
        self.has_role(TranscriptRole::User)
    }

    pub(crate) fn is_assistant(&self) -> bool {
        self.has_role(TranscriptRole::Assistant)
    }

    /// An assistant row with nothing to read, such as a restored message that
    /// only carried tool calls. It keeps its identity but takes no space.
    pub(crate) fn is_blank_assistant(&self) -> bool {
        self.is_assistant() && self.text.trim().is_empty()
    }

    pub(crate) fn is_reasoning(&self) -> bool {
        self.has_role(TranscriptRole::Reasoning)
    }

    pub(crate) fn is_tool(&self) -> bool {
        self.has_role(TranscriptRole::Tool)
    }

    /// Whether this row is a command/run row. Such rows render in group form
    /// from birth (even as a singleton run) so a later tool row joining the
    /// run never flips the head's presentation and shifts layout. The
    /// category is stamped at projection; `command` covers rows that carry
    /// the shell text without a category.
    pub(crate) fn is_command_run_row(&self) -> bool {
        self.activity_category == Some(ToolCategory::Run) || self.command.is_some()
    }

    pub(crate) fn is_diff(&self) -> bool {
        self.has_role(TranscriptRole::Diff)
    }

    /// Whether this change needs no card of its own. A failed change always
    /// keeps one, because only the card says so.
    pub(in crate::desktop) fn is_hidden_change(&self) -> bool {
        self.change_covered && self.is_applied_change()
    }

    /// Whether this row can sit inside an activity group: a tool row, or a
    /// change that draws nothing of its own.
    pub(super) fn continues_activity_group(&self) -> bool {
        self.is_tool() || self.is_hidden_change()
    }

    /// Whether this command searched and found nothing, which `rg` and `grep`
    /// report with exit code 1.
    pub(in crate::desktop) fn is_empty_search(&self) -> bool {
        self.text
            .lines()
            .next()
            .and_then(|status| status.strip_prefix(status::FAILED_EXIT_PREFIX))
            == Some("1)")
            && self
                .command
                .as_deref()
                .is_some_and(vtcode_commons::activity_summary::is_search_command)
    }

    /// Whether this row records an edit that applied. Its patch preview may be
    /// incomplete, which the card that sums it up also says.
    pub(in crate::desktop) fn is_applied_change(&self) -> bool {
        self.diff.as_ref().is_some_and(|diff| !diff.failed)
    }

    /// The one edit this row's changes card shows. `None` when the card sums
    /// up a turn, which an edit row does while its turn has no answer.
    pub(in crate::desktop) fn card_diff(&self) -> Option<&DiffCard> {
        self.diff.as_ref().filter(|_| self.turn_files.is_empty())
    }

    /// Files a changes card lists before its first "show more".
    pub(in crate::desktop) const CHANGED_FILES_PREVIEW: usize = 3;

    /// The files a summary card lists: the request's when it spans several
    /// turns, else the turn's.
    pub(in crate::desktop) fn card_files(&self) -> &[TurnFile] {
        self.request_files.as_ref().map_or(&self.turn_files, |request| &request.files)
    }

    /// Line totals of the summary card, and whether its files are incomplete.
    pub(in crate::desktop) fn card_totals(&self) -> (Option<(u64, u64)>, bool) {
        self.request_files
            .as_ref()
            .map_or((self.turn_file_totals, self.turn_files_incomplete), |request| (request.totals, request.incomplete))
    }

    /// Whether an answer shows its changes card. The newest answer of a
    /// request that spans several turns shows one card for all of them.
    pub(in crate::desktop) fn shows_summary_card(&self) -> bool {
        !self.is_diff() && !self.change_covered && !self.card_files().is_empty()
    }

    /// Files behind this row's changes card: one edit's, or a whole turn's.
    pub(in crate::desktop) fn changed_files_len(&self) -> usize {
        self.card_diff().map_or(self.card_files().len(), |diff| diff.files.len())
    }

    pub(in crate::desktop) fn first_changed_path(&self) -> Option<&str> {
        match self.card_diff() {
            Some(diff) => diff.first_path(),
            None => self.card_files().first().map(|entry| entry.file.path.as_str()),
        }
    }

    /// Files on the shown page of the changes card.
    pub(in crate::desktop) const fn changed_files_page(&self) -> usize {
        if self.changed_files_offset == 0 {
            Self::CHANGED_FILES_PREVIEW
        } else {
            50
        }
    }

    pub(crate) fn is_notice(&self) -> bool {
        self.has_role(TranscriptRole::Notice)
    }

    /// Whether this row offers searchable conversation content: a searchable
    /// role with non-empty body. Shared by the palette search list, its
    /// availability check, and the filter-match snapshot.
    pub(crate) fn is_conversation_searchable(&self) -> bool {
        TranscriptRole::from_str(&self.role).is_some_and(TranscriptRole::is_searchable_conversation)
            && !self.text.trim().is_empty()
    }

    /// Whether this row carries captured output worth jumping to. Shared by
    /// the activity projection, the transcript output CTA, and conversation
    /// search so the affordance can never disagree across surfaces.
    pub(crate) fn has_output(&self) -> bool {
        self.output.is_some()
    }

    /// Whether this tool row is still running, so live output may keep
    /// arriving. Shared by the live-tail projection and the transcript render
    /// so the two can never disagree on which rows are live.
    pub(crate) fn is_running_tool(&self) -> bool {
        self.is_tool()
            && self.has_activity_status
            && ActivityState::from_status(self.text.lines().next().unwrap_or_default()) == ActivityState::Running
    }

    /// Command cards retain their captured output after completion. Other
    /// tools show a compact live tail or leave settled output to the output viewer.
    pub(crate) fn shows_inline_tail(&self) -> bool {
        if !self.is_tool() || self.has_archived_output() {
            return false;
        }
        if self.command.is_some() {
            return self.output.as_deref().is_some_and(|output| !output.is_empty());
        }
        if !self.has_output() {
            return true;
        }
        self.is_running_tool() && self.output.as_deref().is_some_and(|output| !output.is_empty())
    }

    /// Older archive rows retain tool results as their message text.
    pub(crate) fn has_archived_output(&self) -> bool {
        self.is_tool() && !self.has_activity_status && !self.text.trim().is_empty()
    }

    /// Notice row (runtime errors, compaction/reset notices, run status) with
    /// its severity set at construction. A non-empty body gets a Details CTA;
    /// the collapsed callout shows only a short lead line.
    pub fn notice(id: String, title: SharedString, text: String, severity: NoticeSeverity) -> Self {
        let collapsible = !text.trim().is_empty();
        let mut item = Self::new(id, TranscriptRole::Notice.as_str().to_string(), title, text);
        item.notice_severity = severity;
        item.collapsible_details = collapsible;
        item
    }

    /// Diagnostic notice from a `ThreadEvent` reasoning payload: a
    /// severity-styled summary with Markdown evidence behind a Details CTA.
    /// Empty evidence offers no toggle, mirroring the terminal transcript.
    /// Diagnostics are upserted by id, so they never join a folded stack.
    pub fn diagnostic_notice(id: String, title: SharedString, details: String, severity: NoticeSeverity) -> Self {
        let mut item = Self::notice(id, title, details, severity);
        item.notice_is_diagnostic = true;
        item
    }

    /// Total notices represented by this callout, including folded entries.
    pub(crate) fn notice_count(&self) -> usize {
        1 + self.notice_stack.len()
    }

    /// Whether this ephemeral notice can be absorbed by the preceding callout.
    pub(crate) fn can_fold_notice(&self) -> bool {
        self.is_notice() && !self.notice_is_diagnostic && self.notice_stack.len() + 1 < NOTICE_STACK_LIMIT
    }

    pub fn new(id: String, role: String, title: SharedString, text: String) -> Self {
        let is_tool = role == TranscriptRole::Tool.as_str();
        let activity_group_summary = if is_tool {
            ActivityGroupSummary::ONE
        } else {
            ActivityGroupSummary::default()
        };
        Self {
            id,
            has_activity_status: is_tool,
            role,
            notice_severity: NoticeSeverity::Info,
            title,
            text,
            markdown: SharedString::default(),
            accessibility_text: SharedString::default(),
            render_dirty: false,
            prepared_at: None,
            prepared_len: 0,
            completed_at: None,
            completed_elapsed: None,
            turn_id: None,
            canonical_turn_id: None,
            canonical_item_id: None,
            archived_final: false,
            archived_phase: None,
            turn_group_head: false,
            turn_grouped: false,
            turn_group_expanded: false,
            turn_work: None,
            turn_files: Vec::new(),
            turn_file_totals: None,
            turn_files_incomplete: false,
            changed_files_offset: 0,
            request_id: None,
            request_files: None,
            has_list: false,
            expanded: false,
            output_expanded: false,
            command_expanded: false,
            collapsible_details: false,
            notice_markdown: false,
            notice_is_diagnostic: false,
            is_compaction: false,
            notice_stack: Vec::new(),
            notice_stack_expanded: false,
            activity_expanded: false,
            activity_grouped: false,
            activity_group_head: false,
            activity_group_summary,
            activity_category: None,
            edit_totals: None,
            edit_path: None,
            is_plan: false,
            read_path: None,
            edit_target: None,
            tool_name: None,
            command: None,
            diff: None,
            change_covered: false,
            output: None,
            output_item_id: None,
            pending_tool_output: None,
            output_truncated: false,
            app_previews: Vec::new(),
            subagent_ids: Vec::new(),
            user_attachments: Vec::new(),
            session_poll: None,
            run_clock: None,
            tool_call_id: None,
            awaiting_approval: false,
        }
    }

    pub(crate) fn prepare_render_content(&mut self) {
        // Record the body size this parse covered, so the streaming
        // throttle in `prepare_visible` only skips rows whose last parse
        // was already large — a first parse of a just-grown row must run.
        let parsed_len = self.text.len();
        if self.is_tool() || self.is_diff() {
            self.markdown = SharedString::default();
            self.accessibility_text = SharedString::default();
            self.has_list = false;
            self.render_dirty = false;
            self.prepared_at = Some(std::time::Instant::now());
            self.prepared_len = parsed_len;
            return;
        }
        // Notices render as plain severity text: error bodies must not
        // reinterpret backticks or brackets as Markdown.
        if self.is_notice() {
            if self.notice_markdown {
                let prepared = prepare_markdown(&self.text.as_str().into());
                self.markdown = prepared.markdown;
                self.accessibility_text = prepared.accessible_text;
                self.has_list = prepared.has_list;
            } else {
                self.markdown = SharedString::default();
                self.accessibility_text = self.text.clone().into();
                self.has_list = false;
            }
            self.render_dirty = false;
            self.prepared_at = Some(std::time::Instant::now());
            self.prepared_len = parsed_len;
            return;
        }

        let prepared = prepare_markdown(&self.text.as_str().into());
        self.markdown = prepared.markdown;
        self.accessibility_text = prepared.accessible_text;
        self.append_attachment_accessibility_suffix();
        self.has_list = prepared.has_list;
        self.render_dirty = false;
        self.prepared_at = Some(std::time::Instant::now());
        self.prepared_len = parsed_len;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool_row(text: &str) -> TranscriptItem {
        TranscriptItem::new("row".to_string(), "tool".to_string(), "Ran cargo".into(), text.to_string())
    }

    #[test]
    fn inline_tail_matrix_running_live_settled_to_output() {
        let mut running = tool_row("in progress\ncargo check");
        running.output = Some("live".into());
        assert!(running.is_running_tool());
        assert!(running.shows_inline_tail(), "live rows preview the tail inline");

        let mut settled = tool_row("completed");
        settled.output = Some("done".into());
        assert!(!settled.is_running_tool());
        assert!(!settled.shows_inline_tail(), "settled output belongs to the Output tab");

        let pending = tool_row("started");
        assert!(pending.is_running_tool());
        assert!(pending.shows_inline_tail(), "rows without output always excerpt");

        let mut empty_live = tool_row("in progress");
        empty_live.output = Some("".into());
        assert!(empty_live.is_running_tool());
        assert!(!empty_live.shows_inline_tail(), "empty live capture renders no excerpt");

        let mut archived = tool_row("old result");
        archived.has_activity_status = false;
        assert!(!archived.is_running_tool());
        assert!(!archived.shows_inline_tail());

        let user = TranscriptItem::new("user".to_string(), "user".to_string(), "You".into(), "in progress".to_string());
        assert!(!user.is_running_tool(), "status text alone never marks a non-tool row live");
        assert!(!user.shows_inline_tail(), "the tail predicate is tool-only");
    }
}
