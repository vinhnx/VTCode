//! Per-kind command builders for the modal palette: base command,
//! header/footer applicators per palette kind, and quick-model controls.

use super::*;

impl DesktopView {
    pub(super) fn palette_base_command(
        &self,
        state: &Entity<CommandState>,
        placeholder: String,
        empty_title: String,
        empty_description: String,
        quick_model: bool,
    ) -> Command {
        Command::new(state)
            .placeholder(placeholder)
            .max_h(px(360.))
            .empty(move |_, _, _| {
                if quick_model {
                    div().h(px(0.)).into_any_element()
                } else {
                    empty_state(empty_title.clone(), empty_description.clone(), IconName::Search).into_any_element()
                }
            })
    }

    pub(super) fn with_models_header(&self, command: Command) -> Command {
        let title = rust_i18n::t!(i18n::COMPOSER_CHOOSE_MODEL).to_string();
        command.header(move |_, _, _| div().px_3().py_2().font_semibold().child(title.clone()))
    }

    pub(super) fn with_conversation_header(
        &self,
        command: Command,
        colors: gpui_kit::component::theme::ThemeColor,
    ) -> Command {
        let muted_foreground = colors.muted_foreground;
        command.header(move |_, _, _| {
            div()
                .px_3()
                .py_2()
                .text_xs()
                .text_color(muted_foreground)
                .child(rust_i18n::t!("app.palette.conversation_search_header").to_string())
        })
    }

    pub(super) fn with_prompt_history_header(
        &self,
        command: Command,
        state: &Entity<CommandState>,
        weak: &WeakEntity<Self>,
        colors: gpui_kit::component::theme::ThemeColor,
    ) -> Command {
        let mut command = command;
        let scope_weak = weak.clone();
        let palette_id = state.entity_id();
        let current = self.palette_panel.history_scope;
        let focus = self.palette_panel.history_scope_focus.clone();
        let ring = colors.ring;
        let scopes = [HistoryScope::Everywhere, HistoryScope::Project, HistoryScope::Session];
        let selected = scopes.iter().position(|scope| *scope == current).unwrap_or_default();
        let choice_label: gpui_kit::SharedString =
            format!("{}: {}", rust_i18n::t!("app.palette.title.prompt_history"), current.title()).into();
        command = command.header(move |_, _, cx| {
            let key_weak = scope_weak.clone();
            let click_weak = scope_weak.clone();
            let focus = focus.clone();
            let choice_label = choice_label.clone();
            div().id("history-scope-header").px_3().py_2().child(segmented_choice_wrapper(
                "history-scope-tabs",
                &focus,
                selected,
                scopes.len(),
                move |next, _, cx| {
                    let _updated = key_weak.update(cx, |view, cx| {
                        if view.palette_panel.palette_kind != PaletteKind::PromptHistory
                            || !view.palette_is_current(palette_id)
                        {
                            return;
                        }
                        if let Some(scope) = scopes.get(next).copied() {
                            view.set_history_scope(scope, cx);
                        }
                    });
                },
                ring,
                choice_label,
                desktop_segmented_tab_bar("history-scope-segmented", cx)
                    .selected_index(selected)
                    .on_click(move |index: &usize, _, cx| {
                        let _updated = click_weak.update(cx, |view, cx| {
                            if view.palette_panel.palette_kind != PaletteKind::PromptHistory
                                || !view.palette_is_current(palette_id)
                            {
                                return;
                            }
                            if let Some(scope) = scopes.get(*index).copied() {
                                view.set_history_scope(scope, cx);
                            }
                        });
                    })
                    .children(scopes.map(|scope| Tab::new().label(scope.title()).aria_label(scope.title()))),
            ))
        });
        command
    }

    pub(super) fn with_history_footer(
        &self,
        command: Command,
        state: &Entity<CommandState>,
        weak: &WeakEntity<Self>,
        colors: gpui_kit::component::theme::ThemeColor,
    ) -> Command {
        let older_history_available = self.session_load.history_has_earlier;
        let history_page_loading = self.session_load.history_page_loading;
        let history_page_failed = self.session_load.history_page_error.is_some();
        let transcript_has_capacity = self.transcript.remaining_capacity() > 0;
        let show_history_control = self.palette_panel.palette_kind == PaletteKind::ConversationSearch
            && (older_history_available || history_page_loading || history_page_failed);
        if !show_history_control {
            return command;
        }
        let mut command = command;
        let weak = weak.clone();
        let palette_id = state.entity_id();
        let session_id = self.selected_session_id.clone();
        let can_load_history =
            older_history_available && transcript_has_capacity && !history_page_loading && !self.running;
        let history_label = if history_page_loading {
            rust_i18n::t!(i18n::PALETTE_HISTORY_LOADING).to_string()
        } else if !transcript_has_capacity && older_history_available {
            rust_i18n::t!("app.palette.history.limit_reached").to_string()
        } else if history_page_failed {
            rust_i18n::t!("app.palette.history.retry").to_string()
        } else {
            rust_i18n::t!(i18n::PALETTE_HISTORY_LOAD).to_string()
        };
        let history_error = rust_i18n::t!("app.palette.history.retry_hint").to_string();
        command = command.footer(move |_, _, _| {
            let weak = weak.clone();
            let session_id = session_id.clone();
            let history_label = history_label.clone();
            let history_error = history_error.clone();
            div()
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .when(history_page_failed, |footer| {
                    footer.child(accessible_error("history-load-error", history_error, &colors))
                })
                .child(
                    desktop_ghost_button("conversation-search-load-earlier")
                        .label(history_label)
                        .icon(IconName::ArrowUp)
                        .small()
                        .desktop_disabled(!can_load_history)
                        .on_click(move |_, _, cx| {
                            let _updated = weak.update(cx, |view, cx| {
                                if view.palette_panel.palette_kind != PaletteKind::ConversationSearch
                                    || !view.palette_is_current(palette_id)
                                    || view.selected_session_id != session_id
                                {
                                    return;
                                }
                                view.request_earlier_history(cx);
                            });
                        }),
                )
        });
        command
    }

    pub(super) fn with_quick_model_controls(
        &self,
        command: Command,
        state: &Entity<CommandState>,
        weak: &WeakEntity<Self>,
    ) -> Command {
        let mut command = command;
        let slider = self.appearance_controls.effort_slider.clone();
        let configuration = self.configuration.clone();
        let speed_toggle = configuration.as_ref().and_then(|configuration| {
            let options = configuration.session_options.as_ref()?;
            if !options.fast_mode_supported {
                return None;
            }
            Some((
                composer_controls::runtime_option_label(options.fast_mode_label.as_deref()?),
                options.fast_mode_enabled,
                configuration.provider.clone(),
                configuration.model.clone(),
                self.palette_panel.palette.as_ref().map(|state| state.entity_id()),
            ))
        });
        let speed_toggle_view = weak.clone();
        let label = configuration.as_ref().map(|config| {
            self.model_display_name(&config.provider, &config.model)
                .map(str::to_owned)
                .unwrap_or_else(|| config.model.clone())
        });
        let effort_focus = self.appearance_controls.effort_focus.clone();
        let effort_levels = self.visible_effort_levels();
        // Same gate as the composer model button: the effort rows and the
        // speed toggle must darken exactly when the model button darkens.
        let options_enabled = self.model_selection_allowed();
        command = command.searchable(false).header(move |_, _, cx| {
            let speed_control = speed_toggle.as_ref().map(|(label, enabled, provider, model, palette_id)| {
                let weak = speed_toggle_view.clone();
                let label = label.clone();
                let enabled = *enabled;
                let provider = provider.clone();
                let model = model.clone();
                let palette_id = *palette_id;
                Toggle::new("fast-mode-toggle")
                    .label(label.clone())
                    .icon(IconName::Activity)
                    .tooltip(if enabled {
                        rust_i18n::t!("app.palette.disable_processing", label = label.as_str()).to_string()
                    } else {
                        rust_i18n::t!("app.palette.enable_processing", label = label.as_str()).to_string()
                    })
                    .outline()
                    .small()
                    .checked(enabled)
                    .rounded_full()
                    .px_2()
                    .font_semibold()
                    .disabled(!options_enabled)
                    .when(options_enabled, |toggle| toggle.cursor_pointer())
                    .on_click(move |checked, _window, cx| {
                        let _updated = weak.update(cx, |view, cx| {
                            if view.palette_panel.palette_kind != PaletteKind::ModelOptions
                                || view.palette_panel.palette.as_ref().map(|state| state.entity_id()) != palette_id
                                || !view.model_is_current(&provider, &model)
                            {
                                return;
                            }
                            // Keep the model options panel open so processing-tier
                            // toggles do not dismiss the knob.
                            let _selected = view.select_session_options(
                                protocol::SessionOptionsSelectParams {
                                    fast_mode: Some(*checked),
                                    ..Default::default()
                                },
                                cx,
                            );
                        });
                    })
                    .into_any_element()
            });
            composer_controls::model_options_header(
                configuration.as_ref(),
                &effort_levels,
                slider.as_ref(),
                &effort_focus,
                label.as_deref(),
                speed_control,
                options_enabled,
                cx,
            )
        });
        let search_all_view = weak.clone();
        let search_all_palette_id = state.entity_id();
        command = command.footer(move |_, _, _| {
            let view = search_all_view.clone();
            div().id("model-search-all-footer").px_3().py_2().child(
                desktop_ghost_button("model-search-all")
                    .label(rust_i18n::t!("app.composer.search_all_models").to_string())
                    .icon(IconName::Search)
                    .small()
                    .w_full()
                    .on_click(move |_, window, cx| {
                        let _updated = view.update(cx, |view, cx| {
                            if view.palette_panel.palette_kind == PaletteKind::ModelOptions
                                && view.palette_is_current(search_all_palette_id)
                            {
                                view.open_model_palette(window, cx);
                            }
                        });
                    }),
            )
        });
        command
    }
}
