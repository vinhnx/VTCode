//! Submissions that end without a turn.
//!
//! Slash commands such as `/status` print to the terminal and start no turn, so
//! no thread event carries their output or marks their end. The runloop reports
//! where each submission stands (`SubmissionPhase`); this module keeps the lines
//! printed in between and ends the client's turn with them.

use super::*;
use vtcode_commons::diagnostics::DiagnosticSeverity;
use vtcode_commons::ui_protocol::{InlineMessageKind, InlineSegment};
use vtcode_ui::tui::app::SubmissionPhase;

/// Output kept per submission. Longer output is cut with a marker.
const MAX_OUTPUT_BYTES: usize = 64 * 1024;
const TRUNCATED_MARKER: &str = "[output truncated]";

/// What a submission printed before it settled.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct SettledSubmission {
    pub(super) output: String,
    /// The runloop reported a warning or an error.
    pub(super) warning: bool,
    /// The runloop refused the prompt and handed the draft back.
    pub(super) restore_draft: bool,
}

/// Collects the printed lines of the open submission.
#[derive(Default)]
pub(super) struct CommandOutput {
    open: bool,
    lines: Vec<String>,
    bytes: usize,
    warning: bool,
    restore_draft: bool,
}

impl CommandOutput {
    /// Apply one runtime command. Returns the collected output once the
    /// submission settled without a turn.
    pub(super) fn apply(&mut self, command: &InlineCommand) -> Option<SettledSubmission> {
        if let InlineCommand::SetSubmissionPhase(phase) = command {
            let finished = std::mem::take(self);
            return match phase {
                SubmissionPhase::Accepted => {
                    self.open = true;
                    None
                }
                SubmissionPhase::TurnStarted => None,
                SubmissionPhase::Settled => Some(finished.finish()),
            };
        }
        if !self.open {
            return None;
        }
        match command {
            InlineCommand::AppendLine { kind, segments } => self.push(*kind, joined(segments)),
            InlineCommand::AppendLines { lines } => {
                for line in lines {
                    self.push(line.kind, joined(&line.segments));
                }
            }
            InlineCommand::Diagnostic(diagnostic) => {
                let kind = match diagnostic.severity {
                    DiagnosticSeverity::Info => InlineMessageKind::Info,
                    DiagnosticSeverity::Warning => InlineMessageKind::Warning,
                    DiagnosticSeverity::Error => InlineMessageKind::Error,
                };
                self.push(kind, diagnostic.text());
            }
            InlineCommand::AppendPastedMessage { kind, text, .. } => self.push(*kind, text.clone()),
            InlineCommand::Inline { kind, segment } => self.extend_last(*kind, &segment.text),
            InlineCommand::ReplaceLast { count, kind, lines, .. } => {
                for line in self.lines.drain(self.lines.len().saturating_sub(*count)..) {
                    self.bytes = self.bytes.saturating_sub(line.len() + 1);
                }
                for line in lines {
                    self.push(*kind, joined(line));
                }
            }
            InlineCommand::ClearScreen => {
                self.lines.clear();
                self.bytes = 0;
            }
            InlineCommand::RestoreInputDraft(_) => self.restore_draft = true,
            _ => {}
        }
        None
    }

    fn push(&mut self, kind: InlineMessageKind, line: String) {
        // The client already shows the prompt it sent.
        if kind == InlineMessageKind::User {
            return;
        }
        self.warning |= matches!(kind, InlineMessageKind::Warning | InlineMessageKind::Error);
        if self.bytes > MAX_OUTPUT_BYTES {
            return;
        }
        let line = if self.bytes + line.len() > MAX_OUTPUT_BYTES {
            self.bytes = MAX_OUTPUT_BYTES + 1;
            TRUNCATED_MARKER.to_owned()
        } else {
            self.bytes += line.len() + 1;
            line
        };
        self.lines.push(line);
    }

    fn extend_last(&mut self, kind: InlineMessageKind, text: &str) {
        let mut parts = text.split('\n');
        let first = parts.next().unwrap_or_default();
        match self.lines.last_mut() {
            Some(last) if self.bytes + first.len() <= MAX_OUTPUT_BYTES => {
                last.push_str(first);
                self.bytes += first.len();
            }
            _ => self.push(kind, first.to_owned()),
        }
        for part in parts {
            self.push(kind, part.to_owned());
        }
    }

    fn finish(self) -> SettledSubmission {
        SettledSubmission {
            output: self.lines.join("\n").trim_matches('\n').to_owned(),
            warning: self.warning,
            restore_draft: self.restore_draft,
        }
    }
}

fn joined(segments: &[InlineSegment]) -> String {
    segments.iter().map(|segment| segment.text.as_str()).collect()
}

/// End the active turn of a submission that started none, and let the queue
/// continue.
pub(super) async fn publish_settled_submission(
    session_id: &str,
    settled: SettledSubmission,
    state: &Mutex<ServerState>,
    notifications: &mpsc::Sender<OutboundNotification>,
    turn_finished: &Notify,
    generation: Option<uuid::Uuid>,
) -> Result<()> {
    // Room for the status first, so it is published before the turn slot is
    // free: a prompt sent meanwhile would otherwise start its turn first, and
    // the client ignores the end of a turn that is no longer the active one.
    let room = notifications.reserve().await;
    let published = {
        let mut state = state.lock().await;
        if state.session_id.as_deref() != Some(session_id) || state.runtime_generation != generation {
            return Ok(());
        }
        let Some(turn_id) = state.take_active_turn(session_id) else {
            return Ok(());
        };
        let status = runtime_notification(
            protocol::method::TURN_STATUS,
            json!({
                "sessionId": session_id,
                "turnId": turn_id,
                "status": "completed",
                "settled": true,
                "output": settled.output,
                "warning": settled.warning,
                "restoreDraft": settled.restore_draft,
            }),
            generation,
        );
        match (room, status) {
            (Ok(room), Ok(status)) => {
                room.send(status);
                Ok(())
            }
            (Err(_), _) => Err(anyhow!("desktop client disconnected")),
            (_, Err(error)) => Err(error),
        }
    };
    turn_finished.notify_waiters();
    published
}

#[cfg(test)]
mod tests {
    use super::*;
    use vtcode_ui::tui::app::SubmittedInput;

    fn line(kind: InlineMessageKind, text: &str) -> InlineCommand {
        InlineCommand::AppendLine {
            kind,
            segments: vec![InlineSegment { text: text.into(), style: Default::default() }],
        }
    }

    fn phase(phase: SubmissionPhase) -> InlineCommand {
        InlineCommand::SetSubmissionPhase(phase)
    }

    fn run(commands: impl IntoIterator<Item = InlineCommand>) -> Vec<SettledSubmission> {
        let mut output = CommandOutput::default();
        commands.into_iter().filter_map(|command| output.apply(&command)).collect()
    }

    #[test]
    fn only_lines_of_a_submission_without_a_turn_are_reported() {
        let settled = run([
            line(InlineMessageKind::Info, "before"),
            phase(SubmissionPhase::Accepted),
            line(InlineMessageKind::Info, "of a turn"),
            phase(SubmissionPhase::TurnStarted),
            line(InlineMessageKind::Agent, "answer"),
            phase(SubmissionPhase::Accepted),
            line(InlineMessageKind::User, "/status"),
            line(InlineMessageKind::Info, "Model: x"),
            line(InlineMessageKind::Info, "Trust: y"),
            phase(SubmissionPhase::Settled),
            line(InlineMessageKind::Info, "after"),
        ]);
        assert_eq!(
            settled,
            [SettledSubmission {
                output: "Model: x\nTrust: y".into(),
                ..Default::default()
            }]
        );
    }

    #[test]
    fn replaced_lines_and_refused_drafts_are_kept() {
        let settled = run([
            phase(SubmissionPhase::Accepted),
            line(InlineMessageKind::Info, "kept"),
            line(InlineMessageKind::Info, "old"),
            InlineCommand::ReplaceLast {
                count: 1,
                kind: InlineMessageKind::Warning,
                lines: vec![vec![InlineSegment { text: "new".into(), style: Default::default() }]],
                link_ranges: None,
            },
            InlineCommand::RestoreInputDraft(SubmittedInput::new("draft", Vec::new())),
            phase(SubmissionPhase::Settled),
        ]);
        assert_eq!(
            settled,
            [SettledSubmission {
                output: "kept\nnew".into(),
                warning: true,
                restore_draft: true
            }]
        );
    }

    #[test]
    fn a_direct_diagnostic_is_reported_as_a_warning() {
        let diagnostic =
            vtcode_commons::diagnostics::legacy_ui_diagnostic(DiagnosticSeverity::Error, "Session is in use");
        let settled = run([
            phase(SubmissionPhase::Accepted),
            InlineCommand::Diagnostic(Box::new(diagnostic)),
            phase(SubmissionPhase::Settled),
        ]);
        assert!(settled[0].warning);
        assert!(settled[0].output.contains("Session is in use"), "{}", settled[0].output);
    }

    #[test]
    fn long_output_is_cut_with_a_marker() {
        let long = "x".repeat(MAX_OUTPUT_BYTES / 2);
        let settled = run([
            phase(SubmissionPhase::Accepted),
            line(InlineMessageKind::Info, &long),
            line(InlineMessageKind::Info, &long),
            line(InlineMessageKind::Info, "dropped"),
            phase(SubmissionPhase::Settled),
        ]);
        assert_eq!(settled[0].output, format!("{long}\n{TRUNCATED_MARKER}"));
    }
}
