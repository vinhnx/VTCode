//! Composer suggestion engine: resource/slash groups, the inline
//! suggestion list, keyboard selection, acceptance, and trigger completion.

use super::*;

/// Bounded workspace file walk for `@` mentions: skips VCS/build dirs and
/// hidden entries, caps the result so a huge tree cannot stall the composer.
/// The visit cap bounds total entries examined (including empty dirs),
/// not just files kept, since this runs synchronously on the UI thread.
pub(super) fn scan_mention_files(root: &Path) -> Vec<String> {
    const MAX_RESULTS: usize = 2000;
    const MAX_VISITS: usize = 100_000;

    fn walk(dir: &Path, root: &Path, depth: usize, out: &mut Vec<String>, visits: &mut usize) {
        if depth > 8 || out.len() >= MAX_RESULTS || *visits >= MAX_VISITS {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            *visits += 1;
            if out.len() >= MAX_RESULTS || *visits >= MAX_VISITS {
                return;
            }
            // Non-UTF-8 names can never resolve through the lossy mention
            // text, so skip them (and their subtrees) outright.
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => {
                    if !matches!(name.as_str(), "target" | "node_modules" | "dist" | "__pycache__") {
                        walk(&path, root, depth + 1, out, visits);
                    }
                }
                Ok(kind) if kind.is_file() => {
                    if let Ok(rel) = path.strip_prefix(root)
                        && let Some(rel) = rel.to_str()
                    {
                        out.push(rel.replace('\\', "/"));
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, 0, &mut out, &mut 0);
    out.sort();
    out
}

impl DesktopView {
    pub(in crate::desktop::view) fn composer_resource_groups(&self) -> Vec<(String, Vec<PaletteCommand>)> {
        let mut groups = vec![(
            rust_i18n::t!("app.palette.sections.add").to_string(),
            vec![command(
                rust_i18n::t!("app.palette.command.add_files").to_string(),
                PaletteAction::AttachFiles,
            )],
        )];
        let files = self
            .mention_files
            .iter()
            .take(MAX_FILE_ROWS)
            .map(|rel_path| command(rel_path.clone(), PaletteAction::AttachFile(rel_path.clone())))
            .collect::<Vec<_>>();
        // Preserve section identities while asynchronous discovery fills empty groups.
        groups.push((rust_i18n::t!("app.palette.sections.workspace_files").to_string(), files));
        for (kind, title) in [
            (protocol::ComposerResourceKind::Skill, rust_i18n::t!("app.palette.sections.skills").to_string()),
            (protocol::ComposerResourceKind::Plugin, rust_i18n::t!("app.palette.sections.plugins").to_string()),
        ] {
            let entries = self
                .composer_panel
                .composer_resources
                .iter()
                .filter(|resource| resource.kind == kind)
                .map(|resource| {
                    let text = match kind {
                        protocol::ComposerResourceKind::Skill => format!("${}", resource.name),
                        protocol::ComposerResourceKind::Plugin => {
                            rust_i18n::t!("app.palette.command.use_plugin", plugin = resource.name.as_str()).to_string()
                        }
                    };
                    let mut entry = command(resource.name.clone(), PaletteAction::InsertDraft(text));
                    entry.description = Some(resource.description.clone().into());
                    entry
                })
                .collect::<Vec<_>>();
            groups.push((title, entries));
        }
        groups.push((
            rust_i18n::t!("app.palette.sections.commands").to_string(),
            vec![
                command(rust_i18n::t!(i18n::PALETTE_COMMAND_CHOOSE_MODEL).to_string(), PaletteAction::ChooseModel),
                command(
                    rust_i18n::t!(i18n::PALETTE_COMMAND_SWITCH_WORKSPACE).to_string(),
                    PaletteAction::ChooseWorkspace,
                ),
            ],
        ));
        let slash_commands = self
            .composer_panel
            .slash_commands
            .iter()
            .map(|entry| {
                let mut command =
                    command(format!("/{}", entry.name), PaletteAction::CompleteSlashCommand(entry.name.clone()));
                command.description = Some(entry.description.clone().into());
                command.keywords = vec![entry.name.clone(), format!("/{}", entry.name)];
                command
            })
            .collect();
        groups.push((rust_i18n::t!(i18n::PALETTE_SECTIONS_VTCODE_COMMANDS).to_string(), slash_commands));
        groups
    }

    pub(in crate::desktop::view) fn update_composer_suggestions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.palette_panel.palette.is_some() && self.palette_panel.palette_kind == PaletteKind::PromptHistory {
            // Reverse search is inline: the panel shows rows only, so every
            // draft change re-ranks from the composer text. History owns the
            // session until accept/cancel — triggers must not hijack a search
            // just because the filter contains `@` or `/`.
            let draft = self.composer_panel.composer.read(cx).value();
            if draft == self.palette_panel.palette_query {
                // Cursor moves and clicks re-enter here with identical text:
                // skip the re-rank so arrow-key navigation keeps its row.
                return;
            }
            self.refresh_prompt_history(&draft, window, cx);
            return;
        }
        let value = self.composer_panel.composer.read(cx).value();
        let cursor = self.composer_panel.composer.read(cx).cursor();
        let Some(trigger) = composer_trigger(&value, cursor) else {
            if matches!(self.palette_panel.palette_kind, PaletteKind::FileMentions | PaletteKind::SlashCommands) {
                self.close_palette(window, cx);
            }
            return;
        };

        let query_changed = self.palette_panel.palette_query.as_ref() != trigger.query.as_str();
        let query = trigger.query;
        let (kind, groups) = match trigger.kind {
            ComposerTriggerKind::FileMention => {
                // Typing `@` directly must populate mentions too: kick off
                // the background scan (no-op once scanned or in flight).
                // The completion refreshes suggestions when results land.
                self.ensure_mention_scan(cx);
                let needle = query.to_lowercase();
                let entries = self
                    .mention_files
                    .iter()
                    .filter_map(|rel_path| {
                        if rel_path.chars().any(char::is_control) || !rel_path.to_lowercase().contains(&needle) {
                            return None;
                        }
                        let mention = file_mention_token(rel_path)?;
                        let mut command = command(mention, PaletteAction::InsertFileMention(rel_path.clone()));
                        command.description =
                            Some(rust_i18n::t!("app.palette.command.workspace_file").to_string().into());
                        Some(command)
                    })
                    .take(48)
                    .collect();
                (
                    PaletteKind::FileMentions,
                    vec![(rust_i18n::t!("app.composer.palette_group_files").to_string(), entries)],
                )
            }
            ComposerTriggerKind::SlashCommand => {
                let needle = query.to_lowercase();
                let matching = self
                    .composer_panel
                    .slash_commands
                    .iter()
                    .filter(|entry| {
                        needle.is_empty()
                            || entry.name.to_lowercase().starts_with(&needle)
                            || entry.name.to_lowercase().contains(&needle)
                            || entry.description.to_lowercase().contains(&needle)
                    })
                    .map(|entry| {
                        let mut command = command(
                            format!("/{}", entry.name),
                            PaletteAction::CompleteSlashCommand(entry.name.clone()),
                        );
                        command.description = Some(entry.description.clone().into());
                        command.keywords = vec![entry.name.clone(), format!("/{}", entry.name)];
                        command
                    })
                    .collect();
                (
                    PaletteKind::SlashCommands,
                    vec![(rust_i18n::t!("app.composer.palette_group_commands").to_string(), matching)],
                )
            }
        };

        self.palette_panel.palette_query = query.clone().into();
        if self.palette_panel.palette_kind == kind && self.palette_panel.palette.is_some() {
            self.palette_panel.palette_groups = share_palette_commands(groups);
            if query_changed {
                let first = self
                    .palette_panel
                    .palette_groups
                    .first()
                    .is_some_and(|(_, entries)| !entries.is_empty())
                    .then(|| gpui_kit::component::IndexPath::new(0));
                if let Some(state) = self.palette_panel.palette.clone() {
                    state.update(cx, |state, cx| state.set_selected_index(first, window, cx));
                }
            }
            cx.notify();
        } else {
            self.show_palette(kind, groups, window, cx);
            self.palette_panel.palette_query = query.into();
        }
    }

    pub(in crate::desktop::view) fn move_composer_suggestion(
        &mut self,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(
            self.palette_panel.palette_kind,
            PaletteKind::FileMentions | PaletteKind::SlashCommands | PaletteKind::PromptHistory
        ) {
            return false;
        }
        let Some(state) = self.palette_panel.palette.clone() else {
            return false;
        };
        // Flat row order across sections; the history palette appends a
        // cross-thread recents section under the live thread.
        let section_lens: Vec<usize> = self
            .palette_panel
            .palette_groups
            .iter()
            .map(|(_, entries)| entries.len())
            .collect();
        let item_count: usize = section_lens.iter().sum();
        if item_count == 0 {
            return false;
        }
        let to_flat = |section: usize, row: usize| section_lens.iter().take(section).sum::<usize>() + row;
        let from_flat = |flat: usize| {
            let mut rest = flat;
            for (section, len) in section_lens.iter().enumerate() {
                if rest < *len {
                    return Some((section, rest));
                }
                rest -= len;
            }
            None
        };
        let current = state.read(cx).selected_index().and_then(|index| {
            section_lens
                .get(index.section)
                .is_some_and(|&len| index.row < len)
                .then(|| to_flat(index.section, index.row))
        });
        let step_from = |flat: usize| {
            if down {
                (flat + 1) % item_count
            } else if flat == 0 {
                item_count - 1
            } else {
                flat - 1
            }
        };
        // The highlight resolves against Kit's installed model, which lags the
        // host rows between a refresh and its render: step until a row sticks.
        // No `on_select` is wired, so probes are side-effect-free notifies.
        let mut candidate = current.map_or(if down { 0 } else { item_count - 1 }, step_from);
        state.update(cx, |state, cx| {
            for _ in 0..item_count {
                let Some((section, row)) = from_flat(candidate) else {
                    candidate = step_from(candidate);
                    continue;
                };
                state.set_selected_index(Some(gpui_kit::component::IndexPath::new(row).section(section)), window, cx);
                if state
                    .selected_index()
                    .is_some_and(|index| index.section == section && index.row == row)
                {
                    break;
                }
                candidate = step_from(candidate);
            }
        });
        true
    }

    pub(super) fn selected_composer_suggestion(&self, cx: &App) -> Option<PaletteAction> {
        let state = self.palette_panel.palette.as_ref()?;
        let selected = state.read(cx).selected_index()?;
        self.palette_panel
            .palette_groups
            .get(selected.section)?
            .1
            .get(selected.row)
            .map(|entry| entry.action.clone())
    }

    pub(in crate::desktop::view) fn accept_composer_suggestion(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(
            self.palette_panel.palette_kind,
            PaletteKind::FileMentions | PaletteKind::SlashCommands | PaletteKind::PromptHistory
        ) {
            return false;
        }
        let Some(action) = self.selected_composer_suggestion(cx) else {
            return false;
        };
        self.run_palette_action(action, window, cx);
        true
    }

    pub(in crate::desktop::view) fn complete_composer_trigger(
        &mut self,
        kind: ComposerTriggerKind,
        token: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.composer_panel.composer.read(cx).value().to_string();
        let cursor = self.composer_panel.composer.read(cx).cursor();
        let active = composer_trigger(&current, cursor).filter(|trigger| trigger.kind == kind);
        if let Some(trigger) = active {
            let Some(suffix) = current.get(trigger.range.end..) else {
                return;
            };
            let needs_space = !suffix.is_empty() && !suffix.chars().next().is_some_and(char::is_whitespace);
            let insertion = if suffix.is_empty() || needs_space {
                format!("{token} ")
            } else {
                token
            };
            let mut updated = String::with_capacity(current.len() + insertion.len());
            let Some(prefix) = current.get(..trigger.range.start) else {
                return;
            };
            updated.push_str(prefix);
            updated.push_str(&insertion);
            updated.push_str(suffix);
            let cursor = trigger.range.start + insertion.len();
            let position = position_at(&updated, cursor);
            self.composer_panel.composer.update(cx, |input, cx| {
                input.replace_all(updated, window, cx);
                input.set_cursor_position(position, window, cx);
            });
        } else {
            let prefix = current.get(..cursor).unwrap_or(current.as_str());
            let suffix = current.get(cursor..).unwrap_or_default();
            let needs_prefix_space = !prefix.is_empty() && !prefix.chars().next_back().is_some_and(char::is_whitespace);
            let needs_suffix_space = !suffix.is_empty() && !suffix.chars().next().is_some_and(char::is_whitespace);
            let insertion = format!(
                "{}{token}{}",
                if needs_prefix_space { " " } else { "" },
                if suffix.is_empty() || needs_suffix_space {
                    " "
                } else {
                    ""
                }
            );
            self.composer_panel
                .composer
                .update(cx, |input, cx| input.replace(insertion, window, cx));
        }
        self.focus_composer(window, cx);
    }

    pub(in crate::desktop::view) fn refresh_composer_suggestions_after_input_navigation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composer_panel.composer.read(cx).focus_handle(cx).is_focused(window) {
            cx.on_next_frame(window, |view, window, cx| view.update_composer_suggestions(window, cx));
        }
    }
}
