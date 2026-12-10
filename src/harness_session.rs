//! Line-mode REPL and session-archive helpers shared by external harness
//! runtimes (the Codex app-server sidecar and external ACP agents).
//!
//! These runtimes drive a vendor loop rather than VT Code's own, so they keep
//! a plain prompt/response transcript and persist it through
//! [`SessionArchive`]. Every helper takes the harness's display label so
//! warnings name the agent the user actually selected.

use anyhow::{Context, Result};
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::core::threads::build_thread_archive_metadata;
use vtcode_core::llm::provider::MessageRole;
use vtcode_core::utils::session_archive::{
    SessionArchive, SessionArchiveMetadata, SessionMessage, SessionProgressArgs, generate_session_archive_identifier,
    reserve_session_archive_identifier,
};
use vtcode_tui_runtime::ui::terminal;

/// Read one line from stdin after a `> ` prompt. `None` means EOF.
pub(crate) fn read_user_prompt() -> Result<Option<String>> {
    tokio::task::block_in_place(|| -> Result<Option<String>> {
        print!("> ");
        terminal::flush_stdout();
        let mut buffer = String::new();
        let bytes_read = std::io::stdin().read_line(&mut buffer).context("failed to read user input")?;
        if bytes_read == 0 {
            Ok(None)
        } else {
            Ok(Some(buffer.trim().to_string()))
        }
    })
}

/// Whether the line ends a harness REPL session.
#[must_use]
pub(crate) fn should_exit_session(input: &str) -> bool {
    matches!(input.trim(), "exit" | "quit" | "/exit" | "/quit")
}

/// Archive label for a workspace: its directory name, or `workspace`.
#[must_use]
pub(crate) fn workspace_archive_label(workspace: &std::path::Path) -> String {
    workspace
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("workspace")
        .to_string()
}

/// Archive metadata for a harness session. `external_thread_id` is the
/// vendor's own session id, which resume hands back to the vendor.
#[must_use]
pub(crate) fn harness_archive_metadata(
    config: &CoreAgentConfig,
    owner: HarnessArchiveOwner<'_>,
    external_thread_id: &str,
) -> SessionArchiveMetadata {
    build_thread_archive_metadata(
        &config.workspace,
        owner.model,
        owner.provider_id,
        &config.theme,
        config.reasoning_effort.as_str(),
    )
    .with_external_thread_id(external_thread_id.to_string())
    .with_debug_log_path(crate::main_helpers::runtime_debug_log_path().map(|path| path.to_string_lossy().to_string()))
}

/// Identity of the harness that owns an archive.
#[derive(Debug, Clone, Copy)]
pub(crate) struct HarnessArchiveOwner<'a> {
    /// Config provider id recorded in the archive (`codex`, `antigravity`, ...).
    pub(crate) provider_id: &'a str,
    /// Display label used in warnings (`Codex`, `Antigravity`, ...).
    pub(crate) label: &'a str,
    /// Model recorded in the archive; harnesses that pick their own model
    /// record the configured override or the agent's default label.
    pub(crate) model: &'a str,
}

/// Create a fresh archive, or `None` when history persistence is disabled.
/// `reserved_id` is an identifier the host already chose (VT Code Desktop
/// names a session before its runtime starts); otherwise one is reserved,
/// with `custom_suffix` when given.
pub(crate) async fn create_harness_archive(
    config: &CoreAgentConfig,
    owner: HarnessArchiveOwner<'_>,
    external_thread_id: &str,
    history_enabled: bool,
    custom_suffix: Option<String>,
    reserved_id: Option<String>,
) -> Result<Option<SessionArchive>> {
    if !history_enabled {
        return Ok(None);
    }
    let archive_id = match reserved_id {
        Some(reserved_id) => reserved_id,
        None => {
            let workspace_label = workspace_archive_label(config.workspace.as_path());
            reserve_session_archive_identifier(&workspace_label, custom_suffix.clone())
                .await
                .unwrap_or_else(|_| generate_session_archive_identifier(&workspace_label, custom_suffix))
        }
    };
    let metadata = harness_archive_metadata(config, owner, external_thread_id);
    Ok(Some(
        SessionArchive::new_with_identifier(metadata, archive_id)
            .await
            .with_context(|| format!("failed to create {} session archive", owner.label))?,
    ))
}

/// Persist progress after a turn. Returns a warning when saving failed; the
/// session continues either way.
pub(crate) fn persist_archive_progress(
    archive: Option<&SessionArchive>,
    messages: &[SessionMessage],
    turn_number: usize,
    label: &str,
) -> Option<String> {
    let archive = archive?;
    archive
        .persist_progress(SessionProgressArgs {
            total_messages: messages.len(),
            distinct_tools: Vec::new(),
            messages: messages.to_vec(),
            recent_messages: messages.to_vec(),
            turn_number,
            token_usage: None,
            max_context_tokens: None,
            loaded_skills: None,
            turn_diagnostics: None,
        })
        .err()
        .map(|err| archive_save_warning_message(label, "after turn completion", &err))
}

/// Finalize the archive at session end. Returns a warning when saving failed.
pub(crate) fn finalize_archive(
    archive: Option<SessionArchive>,
    messages: Vec<SessionMessage>,
    label: &str,
) -> Option<String> {
    let archive = archive?;
    let transcript = messages
        .iter()
        .map(|message| {
            let role = match message.role {
                MessageRole::User => "user",
                MessageRole::Assistant => "assistant",
                MessageRole::System => "system",
                MessageRole::Tool => "tool",
            };
            format!("{role}: {}", message.content.as_text())
        })
        .collect::<Vec<_>>();
    archive
        .finalize(transcript, messages.len(), Vec::new(), messages)
        .err()
        .map(|err| archive_save_warning_message(label, "during session shutdown", &err))
}

#[must_use]
pub(crate) fn archive_save_warning_message(label: &str, context: &str, err: &anyhow::Error) -> String {
    format!(
        "Failed to save the {label} session archive {context}; VT Code will continue, but persisted session history may be stale. Error: {err}"
    )
}

#[cfg(test)]
mod tests {
    use super::{
        archive_save_warning_message, finalize_archive, persist_archive_progress, should_exit_session,
        workspace_archive_label,
    };
    use anyhow::anyhow;
    use std::path::Path;
    use vtcode_core::llm::provider::MessageRole;
    use vtcode_core::utils::session_archive::SessionMessage;

    #[test]
    fn archive_save_warning_names_harness_context_and_continuation() {
        let warning = archive_save_warning_message(
            "Antigravity",
            "after turn completion",
            &anyhow!("disk full while writing archive"),
        );
        assert!(warning.contains("Failed to save the Antigravity session archive after turn completion"));
        assert!(warning.contains("VT Code will continue"));
        assert!(warning.contains("disk full while writing archive"));
    }

    #[test]
    fn archive_helpers_without_archive_are_noops() {
        let messages = vec![SessionMessage::new(MessageRole::User, "hello")];
        assert!(persist_archive_progress(None, &messages, 1, "Codex").is_none());
        assert!(finalize_archive(None, messages, "Codex").is_none());
    }

    #[test]
    fn exit_words_end_the_session_but_other_slash_input_does_not() {
        for input in ["exit", " quit ", "/exit", "/quit"] {
            assert!(should_exit_session(input), "{input}");
        }
        for input in ["exit now", "/help", "Exit", ""] {
            assert!(!should_exit_session(input), "{input}");
        }
    }

    #[test]
    fn workspace_archive_label_uses_directory_name_or_fallback() {
        assert_eq!(workspace_archive_label(Path::new("/tmp/demo")), "demo");
        assert_eq!(workspace_archive_label(Path::new("/")), "workspace");
    }
}
