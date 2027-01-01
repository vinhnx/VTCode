//! Conversation search palette: message/output indexing and copy affordances.

use super::*;

impl DesktopView {
    pub(in crate::desktop::view) fn open_conversation_search(
        &mut self,
        session_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_session_id.as_deref() != Some(session_id.as_str())
            || !self.has_searchable_conversation_content()
        {
            return;
        }
        if self.toggle_palette_kind(PaletteKind::ConversationSearch, window, cx) {
            return;
        }

        self.show_palette(PaletteKind::ConversationSearch, self.conversation_search_groups(&session_id), window, cx);
    }

    fn conversation_search_groups(&self, session_id: &str) -> Vec<(String, Vec<PaletteCommand>)> {
        let messages = self.conversation_search_messages(session_id);
        let outputs = self.conversation_search_outputs(session_id);
        let mut groups = Vec::with_capacity(2);
        if !messages.is_empty() {
            groups.push((rust_i18n::t!("app.palette.sections.loaded_messages").to_string(), messages));
        }
        if !outputs.is_empty() {
            groups.push((rust_i18n::t!("app.palette.sections.loaded_tool_output").to_string(), outputs));
        }
        groups
    }

    fn conversation_search_messages(&self, session_id: &str) -> Vec<PaletteCommand> {
        self.transcript
            .items_newest_first()
            .filter(|item| item.is_conversation_searchable())
            .take(MAX_CONVERSATION_SEARCH_ROWS)
            .map(|item| {
                let speaker = if item.is_user() {
                    rust_i18n::t!("app.palette.command.you").to_string()
                } else if item.title.trim().is_empty() && item.is_assistant() {
                    rust_i18n::t!("app.palette.command.vtcode").to_string()
                } else if item.title.trim().is_empty() {
                    rust_i18n::t!("app.palette.command.tool_activity").to_string()
                } else {
                    item.title.to_string()
                };
                let label = format!("{speaker} · {}", transcript_search_snippet(&item.text));
                let mut entry = command(
                    label,
                    PaletteAction::JumpToTranscriptItem {
                        session_id: session_id.to_string(),
                        item_id: item.id.clone(),
                        from_search: true,
                    },
                );
                entry.shared_keywords.extend(item.search_keywords());
                entry
            })
            .collect()
    }

    fn conversation_search_outputs(&self, session_id: &str) -> Vec<PaletteCommand> {
        let mut seen = HashSet::new();
        // Newest first, matching the message group: restored history is older
        // than the live transcript, so the reversed chain reads newest-first.
        self.restored_history
            .restored_activity
            .iter()
            .chain(self.transcript.items())
            .rev()
            .filter(|item| item.is_tool() && item.output.as_ref().is_some_and(|output| !output.trim().is_empty()))
            .filter(|item| seen.insert(item.id.as_str()))
            .take(MAX_CONVERSATION_SEARCH_ROWS)
            .filter_map(|item| {
                let output = item.output.as_ref()?;
                let searchable_output = crate::desktop::output_tail::display_output_tail(output);
                let mut entry = command(
                    format!(
                        "{} · {} · {}",
                        rust_i18n::t!("app.palette.command.output"),
                        item.title,
                        transcript_search_snippet(&searchable_output)
                    ),
                    PaletteAction::ShowActivityOutput {
                        session_id: session_id.to_string(),
                        item_id: item.id.clone(),
                    },
                );
                entry.shared_keywords.extend([searchable_output, item.title.clone()]);
                Some(entry)
            })
            .collect()
    }

    pub(in crate::desktop::view) fn refresh_conversation_search(&mut self, session_id: &str) {
        if self.palette_panel.palette_kind != PaletteKind::ConversationSearch
            || self.selected_session_id.as_deref() != Some(session_id)
        {
            return;
        }
        self.palette_panel.palette_groups = share_palette_commands(self.conversation_search_groups(session_id));
    }

    /// Raw text of the newest user/assistant message, for the keyboard
    /// copy path that backs the hover-only message actions.
    pub(in crate::desktop::view) fn latest_copyable_message(&self) -> Option<gpui_kit::SharedString> {
        self.transcript
            .items_newest_first()
            .find(|item| (item.is_user() || item.is_assistant()) && !item.text.trim().is_empty())
            .map(|item| item.text.clone().into())
    }

    pub(in crate::desktop::view) fn copy_latest_message(&self, window: &mut Window, cx: &mut App) {
        if let Some(text) = self.latest_copyable_message() {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text.to_string()));
            crate::desktop::notifications::copied_to_clipboard(window, cx);
        }
    }

    pub(in crate::desktop::view) fn has_searchable_conversation_content(&self) -> bool {
        self.transcript.items().any(|item| {
            item.is_conversation_searchable()
                || (item.is_tool() && item.output.as_ref().is_some_and(|output| !output.trim().is_empty()))
        }) || self
            .restored_history
            .restored_activity
            .iter()
            .any(|item| item.is_tool() && item.output.as_ref().is_some_and(|output| !output.trim().is_empty()))
    }
}
