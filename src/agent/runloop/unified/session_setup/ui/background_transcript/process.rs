//! The viewer's rows for a background command or a managed subprocess.

use anyhow::Result;
use vtcode_core::subagents::{BackgroundSubprocessSnapshot, BackgroundSubprocessStatus};
use vtcode_core::tools::exec_session::ExecSessionUiSnapshot;
use vtcode_core::tools::types::VTCodeSessionLifecycleState;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};

#[derive(Hash)]
pub(super) struct ProcessView {
    title: String,
    facts: String,
    output: String,
    error: Option<String>,
    /// Whether the viewer follows this at the live pace.
    live_command: bool,
    running: bool,
}

impl ProcessView {
    pub(super) fn of_command(snapshot: &ExecSessionUiSnapshot) -> Self {
        let metadata = &snapshot.metadata;
        let running = metadata.lifecycle_state == Some(VTCodeSessionLifecycleState::Running);
        Self {
            title: format!("$ {}", redacted(&metadata.command_label())),
            facts: facts(metadata.working_dir.as_deref(), metadata.child_pid),
            output: readable_output(&snapshot.preview),
            error: None,
            live_command: running,
            running,
        }
    }

    pub(super) fn of_subprocess(snapshot: &BackgroundSubprocessSnapshot) -> Self {
        let entry = &snapshot.entry;
        Self {
            title: entry.description.trim().to_string(),
            facts: facts(None, entry.pid),
            output: readable_output(&snapshot.preview),
            error: entry.error.as_deref().map(redacted),
            live_command: false,
            running: matches!(entry.status, BackgroundSubprocessStatus::Starting | BackgroundSubprocessStatus::Running),
        }
    }

    pub(super) fn is_live_command(&self) -> bool {
        self.live_command
    }

    pub(super) fn render(&self, renderer: &mut AnsiRenderer) -> Result<()> {
        for text in [&self.title, &self.facts] {
            if !text.is_empty() {
                renderer.line(MessageStyle::Info, text)?;
            }
        }
        renderer.line(MessageStyle::Info, "")?;
        if !self.output.is_empty() {
            for line in self.output.lines() {
                renderer.line(MessageStyle::Info, line)?;
            }
        } else if self.running {
            renderer.line(MessageStyle::Info, "(no output yet)")?;
        } else {
            renderer.line(MessageStyle::Info, "(no output)")?;
        }
        if let Some(error) = self.error.as_deref() {
            renderer.line(MessageStyle::Info, "")?;
            renderer.line(MessageStyle::Info, &format!("Failed: {error}"))?;
        }
        Ok(())
    }
}

fn facts(working_dir: Option<&str>, pid: Option<u32>) -> String {
    let cwd = working_dir.map(|dir| format!("cwd {dir}"));
    let pid = pid.map(|pid| format!("pid {pid}"));
    [cwd, pid].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

pub(in super::super) fn redacted(text: &str) -> String {
    vtcode_commons::sanitizer::redact_secrets(text.to_string())
}

/// Process output as text to read: no escape codes, no secrets, and only the
/// last state of a line that the process redrew with carriage returns.
pub(in super::super) fn readable_output(raw: &str) -> String {
    let stripped = vtcode_commons::ansi::strip_ansi(raw);
    let mut text = String::with_capacity(stripped.len());
    for line in stripped.lines() {
        let last_state = line.rsplit('\r').find(|part| !part.trim().is_empty()).unwrap_or_default();
        text.push_str(last_state.trim_end());
        text.push('\n');
    }
    redacted(text.trim_end())
}
