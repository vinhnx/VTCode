//! Modal command palette and anchored composer popups.
use super::*;
use gpui_kit::EntityId;
use gpui_kit::component::kbd::Kbd;

mod command;
mod rows;
mod texts;

impl DesktopView {
    /// Modal ⌘K palette. The state entity is created on open, never during
    /// render; confirm and cancel run through the owning view.
    pub(super) fn render_command_palette(
        &self,
        state: Entity<CommandState>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let ui_font_size = cx.theme().font_size;
        let popup_margin = ui_font_size * 0.75;
        let viewport_width = window.viewport_size().width;
        let max_popup_width = if viewport_width > popup_margin * 2. {
            viewport_width - popup_margin * 2.
        } else {
            px(0.)
        };
        let weak = cx.entity().downgrade();
        let groups = if self.palette_panel.palette_kind == PaletteKind::AddContext {
            share_palette_commands(self.composer_resource_groups())
        } else {
            self.palette_panel.palette_groups.clone()
        };
        let confirm_groups = groups
            .iter()
            .map(|(label, entries)| {
                (
                    label.clone(),
                    entries
                        .iter()
                        .filter(|entry| {
                            self.palette_panel.palette_kind == PaletteKind::AddContext
                                || self.palette_action_available(&entry.action, cx)
                        })
                        .cloned()
                        .collect::<Vec<_>>(),
                )
            })
            .filter(|(_, entries)| self.palette_panel.palette_kind == PaletteKind::AddContext || !entries.is_empty())
            .collect::<Vec<_>>();
        let models = self.palette_panel.palette_kind == PaletteKind::Models;
        let prompt_history = self.palette_panel.palette_kind == PaletteKind::PromptHistory;
        let conversation_search = self.palette_panel.palette_kind == PaletteKind::ConversationSearch;
        let older_history_available = self.session_load.history_has_earlier;
        let composer_popup = self.palette_panel.palette_kind.is_composer_popup();
        let inline_completion =
            matches!(self.palette_panel.palette_kind, PaletteKind::FileMentions | PaletteKind::SlashCommands);
        let quick_model = self.palette_panel.palette_kind == PaletteKind::ModelOptions;
        // Prompt history filters host-side, so its rows are empty whenever the
        // query misses. "No history yet" must then come from the unfiltered
        // catalog, never from an empty filtered list — otherwise a typo reads
        // as a wiped history.
        let catalog_empty = if prompt_history {
            self.prompt_history_is_empty()
        } else {
            confirm_groups.is_empty()
        };
        let texts = self.palette_texts(catalog_empty, older_history_available);
        let title = texts.title;

        let mut command = self.palette_base_command(
            &state,
            texts.placeholder,
            texts.empty_title,
            texts.empty_description,
            quick_model,
        );
        if models {
            command = self.with_models_header(command);
        }
        if conversation_search {
            command = self.with_conversation_header(command, colors);
        }
        if prompt_history {
            command = self.with_prompt_history_header(command, &state, &weak, colors);
        }
        if inline_completion {
            command = command.searchable(false);
        }
        if prompt_history {
            // The prompt-history rows are already matched, ranked, deduped and
            // capped by the shared CLI ranker, so Kit must not re-filter them:
            // its substring test is exactly the divergence this replaced.
            command = command.filterable(false);
            // Reverse search is inline: the composer text is the filter, so
            // the panel shows rows only and keeps no search field of its own.
            command = command.searchable(false);
        }
        command = self.with_history_footer(command, &state, &weak, colors);
        if quick_model {
            command = self.with_quick_model_controls(command, &state, &weak);
        }

        let palette_query = self.palette_panel.palette_query.clone();
        command = self.add_palette_groups(command, &confirm_groups, palette_query, colors, cx);

        let confirm_weak = weak.clone();
        let cancel_weak = weak.clone();
        let query_weak = weak.clone();
        let palette_id = state.entity_id();
        let command = command
            .on_query(move |query, _, cx| {
                let _updated = query_weak.update(cx, |view, cx| {
                    if !view.palette_is_current(palette_id) {
                        return;
                    }
                    // No PromptHistory arm: the panel is rows-only
                    // (`searchable(false)`), so Kit never calls back — the
                    // draft drives refreshes instead.
                    view.palette_panel.palette_query = query.into();
                    cx.notify();
                });
            })
            .on_confirm(move |path, _window, cx: &mut App| {
                let Some(action) = confirm_groups
                    .get(path.section)
                    .and_then(|(_, entries)| entries.get(path.row))
                    .map(|entry| entry.action.clone())
                else {
                    return;
                };
                let _updated = confirm_weak.update(cx, |view, cx| {
                    if !view.palette_is_current(palette_id) {
                        return;
                    }
                    view.run_palette_action(action, _window, cx);
                });
            })
            .on_cancel(move |window, cx: &mut App| {
                let _updated = cancel_weak.update(cx, |view, cx| {
                    if view.palette_is_current(palette_id) {
                        view.close_palette(window, cx);
                    }
                });
            });

        if self.current_route() == Route::Settings && self.palette_panel.palette_kind == PaletteKind::SettingsSearch {
            // The embedded search keeps its own mouse-downs: the settings
            // panel dismisses the search on any other press inside it.
            return div()
                .id(COMMAND_PALETTE_ELEMENT_ID)
                .test_support()
                .role(gpui_kit::Role::Group)
                .aria_label(title.clone())
                .w_full()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(command)
                .into_any_element();
        }

        let popup_rems = if quick_model {
            22.
        } else if models {
            24.5
        } else {
            35.
        };
        let panel = div()
            .id(COMMAND_PALETTE_ELEMENT_ID)
            .test_support()
            .role(gpui_kit::Role::Dialog)
            .aria_label(title)
            .w(gpui_kit::rems(popup_rems))
            .max_w(max_popup_width)
            .when(models || quick_model || inline_completion, |panel| {
                panel.rounded_xl().bg(colors.popover).overflow_hidden()
            })
            .on_mouse_down_out(move |event, window, cx| {
                let _updated = weak.update(cx, |view, cx| {
                    if !view.palette_is_current(palette_id) {
                        return;
                    }
                    // A click on this popup's own trigger CTA must stay a
                    // toggle. Closing on mouse-down here would let the
                    // trigger's click re-open the palette on mouse-up, so
                    // leave the dismissal to the trigger's own action (the
                    // same-kind openers already call `toggle_palette_kind`).
                    if view
                        .composer_panel
                        .composer_pill_bounds
                        .for_kind(&view.palette_panel.palette_kind)
                        .is_some_and(|bounds| bounds.contains(&event.position))
                    {
                        return;
                    }
                    view.close_palette(window, cx);
                });
            })
            .on_action(|_: &gpui_kit::base::actions::Cancel, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(command.navigation_fade(("command-palette-content", state.entity_id()), true, false, cx.theme()))
            .focus_trap(COMMAND_PALETTE_ELEMENT_ID, &self.palette_panel.palette_focus);
        if composer_popup {
            // Pill-owned kinds anchor to their trigger pill's recorded
            // window bounds: the panel's bottom-left lands on the pill's
            // top-left (minus half a line), so the panel opens above the
            // CTA with left edges aligned. `snap_to_window_with_margin`
            // adapts to window size and edges; popups without a pill
            // trigger keep the composer-relative placement.
            let mut anchor = anchored()
                .offset(point(px(0.), ui_font_size * -0.5))
                .snap_to_window_with_margin(popup_margin);
            anchor = if let Some(pill_bounds) = self
                .composer_panel
                .composer_pill_bounds
                .for_kind(&self.palette_panel.palette_kind)
            {
                // Snapping keeps its margin only once the popup already
                // overflows the window, so hold the trailing margin here.
                let popup_width = gpui_kit::rems(popup_rems).to_pixels(window.rem_size()).min(max_popup_width);
                let mut target = pill_bounds;
                target.origin.x = target.origin.x.min(viewport_width - popup_margin - popup_width);
                anchor.attach(target, Anchor::TopLeft).anchor(Anchor::BottomLeft)
            } else {
                anchor.anchor(Anchor::BottomLeft)
            };
            return deferred(anchor.child(panel)).priority(2).into_any_element();
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .pt(gpui_kit::rems(5.625))
            .bg(modal_scrim(&colors))
            .child(panel)
            .into_any_element()
    }

    /// Whether the live palette is still the popup that installed this
    /// callback. Guards against a superseded popup executing or dismissing
    /// its replacement.
    #[must_use]
    fn palette_is_current(&self, palette_id: EntityId) -> bool {
        self.palette_panel
            .palette
            .as_ref()
            .is_some_and(|palette| palette.entity_id() == palette_id)
    }
}

impl DesktopView {
    /// Saved binding behind a palette action for the trailing badge viewer.
    /// Reads saved preferences (never the staged settings draft) and hides
    /// unbound or invalid values instead of badgeing them.
    pub(super) fn palette_action_keystroke(&self, action: &PaletteAction) -> Option<gpui_kit::Keystroke> {
        let id = palette_action_command_id(action)?;
        let command = shortcuts::COMMANDS.iter().find(|command| command.id == id)?;
        let staged = shortcuts::staged_value(&self.preferences.shortcuts, command);
        if staged.is_empty() {
            return None;
        }
        gpui_kit::Keystroke::parse_with_os(staged, shortcuts::host_operating_system()).ok()
    }
}

/// Configurable command behind a palette action, when the action runs the
/// command exactly. Near-miss neighbors (theme toggle vs theme sync, a
/// specific model vs the model picker, the shortcuts deeplink itself) stay
/// badge-free so the viewer never implies a chord that runs something else.
pub(super) fn palette_action_command_id(action: &PaletteAction) -> Option<shortcuts::CommandId> {
    match action {
        PaletteAction::NewSession => Some(shortcuts::CommandId::NewSession),
        PaletteAction::CloseSession => Some(shortcuts::CommandId::CloseSession),
        PaletteAction::OpenConversationSearch { .. } => Some(shortcuts::CommandId::ConversationSearch),
        PaletteAction::ChooseModel => Some(shortcuts::CommandId::Model),
        PaletteAction::ChooseWorkspace => Some(shortcuts::CommandId::Workspace),
        PaletteAction::ToggleZenMode => Some(shortcuts::CommandId::ZenMode),
        // Browse threads runs exactly the same `OpenThreadBrowser` action the
        // new `cmd-t` binding dispatches, so it earns a badge too.
        PaletteAction::BrowseThreads => Some(shortcuts::CommandId::BrowseThreads),
        PaletteAction::RunCommand(id) => Some(*id),
        PaletteAction::OpenSidePane(tab) => tab.command(),
        _ => None,
    }
}

/// Keep palette label identity attached to the command when search/filtering changes row order.
/// Hash payloads so file paths and draft text do not appear in rendered element IDs.
pub(super) fn palette_entry_element_id(action: &PaletteAction) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(action).hash(&mut hasher);
    match action {
        PaletteAction::SelectFont { target, family } => {
            match target {
                FontTarget::Ui => 0_u8,
                FontTarget::Code => 1_u8,
            }
            .hash(&mut hasher);
            family.hash(&mut hasher);
        }
        PaletteAction::EditConfigSetting(value)
        | PaletteAction::LoadSession(value)
        | PaletteAction::SelectWorkspaceReviewFile(value)
        | PaletteAction::AttachFile(value)
        | PaletteAction::InsertFileMention(value)
        | PaletteAction::CompleteSlashCommand(value)
        | PaletteAction::InsertHistoryPrompt(value)
        | PaletteAction::InsertDraft(value) => value.hash(&mut hasher),
        PaletteAction::SelectReviewComparison(comparison) => match comparison {
            protocol::WorkspaceReviewComparison::Uncommitted => 0_u8.hash(&mut hasher),
            protocol::WorkspaceReviewComparison::Branch { name } => (1_u8, name).hash(&mut hasher),
            protocol::WorkspaceReviewComparison::Commit { id } => (2_u8, id).hash(&mut hasher),
        },
        PaletteAction::OpenConversationSearch { session_id } => session_id.hash(&mut hasher),
        PaletteAction::JumpToTranscriptItem { session_id, item_id, from_search } => {
            session_id.hash(&mut hasher);
            item_id.hash(&mut hasher);
            from_search.hash(&mut hasher);
        }
        PaletteAction::ShowActivityOutput { session_id, item_id } => {
            session_id.hash(&mut hasher);
            item_id.hash(&mut hasher);
        }
        PaletteAction::SelectSettingsTab(tab) => std::mem::discriminant(tab).hash(&mut hasher),
        PaletteAction::SelectModel { provider, model } => {
            provider.hash(&mut hasher);
            model.hash(&mut hasher);
        }
        PaletteAction::SelectSessionOptions(options) => {
            match options.permission_mode {
                None => 0_u8,
                Some(protocol::PermissionMode::Ask) => 1,
                Some(protocol::PermissionMode::AutoApproveCommands) => 2,
                Some(protocol::PermissionMode::FullAccess) => 3,
            }
            .hash(&mut hasher);
            options.mode.hash(&mut hasher);
            options.reasoning_effort.hash(&mut hasher);
            options.fast_mode.hash(&mut hasher);
        }
        PaletteAction::RunCommand(id) => id.as_str().hash(&mut hasher),
        PaletteAction::OpenSidePane(tab) => tab.hash(&mut hasher),
        PaletteAction::NewSession
        | PaletteAction::CloseSession
        | PaletteAction::CopyThreadTitle
        | PaletteAction::CloseOtherTabs
        | PaletteAction::OpenInCli
        | PaletteAction::CopyLatestMessage
        | PaletteAction::ChooseModel
        | PaletteAction::ChooseWorkspace
        | PaletteAction::RefreshSessions
        | PaletteAction::BrowseThreads
        | PaletteAction::ToggleZenMode
        | PaletteAction::ToggleTheme
        | PaletteAction::ToggleComputerUse
        | PaletteAction::AttachFiles
        | PaletteAction::OpenGoTo
        | PaletteAction::OpenOptionsSearch => {}
    }
    format!("palette-label-{:016x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_shortcut_badges_cover_exact_commands_only() {
        use shortcuts::CommandId;
        // Mapped: the action runs the command exactly.
        assert_eq!(palette_action_command_id(&PaletteAction::NewSession), Some(CommandId::NewSession));
        assert_eq!(palette_action_command_id(&PaletteAction::CloseSession), Some(CommandId::CloseSession));
        assert_eq!(
            palette_action_command_id(&PaletteAction::OpenConversationSearch { session_id: "s".into() }),
            Some(CommandId::ConversationSearch)
        );
        assert_eq!(palette_action_command_id(&PaletteAction::ChooseModel), Some(CommandId::Model));
        assert_eq!(palette_action_command_id(&PaletteAction::ChooseWorkspace), Some(CommandId::Workspace));
        assert_eq!(palette_action_command_id(&PaletteAction::ToggleZenMode), Some(CommandId::ZenMode));
        assert_eq!(palette_action_command_id(&PaletteAction::BrowseThreads), Some(CommandId::BrowseThreads));
        // Unmapped asymmetric sides: near-miss neighbors stay badge-free so no
        // badge implies a chord that runs something else.
        assert_eq!(palette_action_command_id(&PaletteAction::ToggleTheme), None);
        assert_eq!(palette_action_command_id(&PaletteAction::CopyLatestMessage), None);
        assert_eq!(
            palette_action_command_id(&PaletteAction::SelectModel { provider: "p".into(), model: "m".into() }),
            None
        );
        assert_eq!(
            palette_action_command_id(&PaletteAction::SelectSettingsTab(settings::SettingsTab::Shortcuts)),
            None
        );
        assert_eq!(palette_action_command_id(&PaletteAction::InsertHistoryPrompt("hi".into())), None);
    }
}
