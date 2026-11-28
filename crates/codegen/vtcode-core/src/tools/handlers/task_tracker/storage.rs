//! Task tracker persistence: the workspace task file, the plan-mirror
//! sidecar (markdown parse and write), and newest-source selection when
//! loading the checklist.

use super::*;

pub(super) fn parse_plan_mirror_markdown(content: &str) -> Option<TaskChecklist> {
    let mut title = String::new();
    let mut items: Vec<TaskItem> = Vec::new();
    let mut notes_lines = Vec::new();
    let mut in_notes = false;
    let mut in_verify_block = false;
    let mut idx = 1usize;

    for raw in content.lines() {
        let trimmed = raw.trim();

        if title.is_empty()
            && let Some(rest) = trimmed.strip_prefix("# ")
        {
            title = rest.trim().to_string();
            continue;
        }

        if trimmed == "## Notes" {
            in_notes = true;
            continue;
        }

        if let Some(header) = trimmed.strip_prefix("## ") {
            let lowered = header.trim().to_ascii_lowercase();
            in_notes = lowered == "notes";
            continue;
        }

        if in_notes {
            notes_lines.push(raw.to_string());
            continue;
        }

        if let Some(last) = items.last_mut() {
            let indent = raw.chars().take_while(|c| *c == ' ').count();
            if indent >= 2 && apply_metadata_line(&mut last.metadata, raw, &mut in_verify_block) {
                continue;
            }
            in_verify_block = false;
        }

        let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        else {
            continue;
        };

        if let Some((status, description)) = parse_marked_status_prefix(rest) {
            let leading_spaces = raw.chars().take_while(|c| *c == ' ').count();
            let description = format!("{}{}", " ".repeat(leading_spaces), description.trim());
            items.push(TaskItem {
                index: idx,
                description,
                status,
                metadata: TaskStepMetadata::default(),
            });
            idx += 1;
            in_verify_block = false;
        }
    }

    if title.is_empty() && items.is_empty() {
        return None;
    }

    let notes = if notes_lines.is_empty() {
        None
    } else {
        Some(notes_lines.join("\n").trim().to_string())
    };

    Some(TaskChecklist { title, items, notes })
}

pub(super) fn newer_source(
    global_modified: Option<std::time::SystemTime>,
    plan_modified: Option<std::time::SystemTime>,
    planning_active: bool,
) -> TrackerSource {
    if planning_active {
        return if plan_modified.is_some() {
            TrackerSource::Plan
        } else {
            TrackerSource::Global
        };
    }

    match (global_modified, plan_modified) {
        (Some(global), Some(plan)) => {
            if global > plan {
                TrackerSource::Global
            } else if plan > global {
                TrackerSource::Plan
            } else {
                TrackerSource::Global
            }
        }
        (Some(_), None) => TrackerSource::Global,
        (None, Some(_)) => TrackerSource::Plan,
        (None, None) => {
            if planning_active {
                TrackerSource::Plan
            } else {
                TrackerSource::Global
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TrackerSource {
    Global,
    Plan,
}

impl TaskTrackerTool {
    pub(super) fn tasks_dir(&self) -> PathBuf {
        self.workspace_root.join(".vtcode").join("tasks")
    }

    pub(super) fn task_file(&self) -> PathBuf {
        self.tasks_dir().join("current_task.md")
    }

    /// Workspace-relative path of the flat tracker file, reported under the
    /// same `tracker_file` key the planning tracker uses for its sidecar.
    pub(super) fn tracker_file_display(&self) -> String {
        self.display_path(&self.task_file())
    }

    pub(super) fn display_path(&self, path: &Path) -> String {
        workspace_relative_display(&self.workspace_root, path)
    }

    pub(super) async fn plan_task_file(&self) -> Option<PathBuf> {
        let plan_file = self.planning_workflow_state.get_plan_file()?;
        tracker_file_for_plan_file(&plan_file)
    }

    pub(super) async fn save_checklist(&self, checklist: &TaskChecklist) -> Result<()> {
        let dir = self.tasks_dir();
        ensure_dir_exists(&dir)
            .await
            .with_context(|| format!("Failed to create tasks directory: {}", dir.display()))?;
        let md = self.global_markdown(checklist).await;
        write_tracker_artifact(&self.task_file(), &md, "task checklist")
            .await
            .with_context(|| "Failed to write task checklist")?;
        Ok(())
    }

    /// `current_task.md` body for `checklist`, stamped with the active plan
    /// tracker it mirrors (see `with_plan_tracker_provenance`).
    async fn global_markdown(&self, checklist: &TaskChecklist) -> String {
        let markdown = checklist.to_markdown();
        match self.plan_task_file().await {
            Some(tracker_file) => crate::core::agent::harness_artifacts::with_plan_tracker_provenance(
                &markdown,
                &self.workspace_root,
                &tracker_file,
            ),
            None => markdown,
        }
    }

    pub(super) async fn save_plan_mirror_to_file(&self, tracker_file: &Path, checklist: &TaskChecklist) -> Result<()> {
        persist_tracker_artifacts(Self::plan_mirror_artifacts(tracker_file, checklist).await?).await
    }

    pub(super) async fn plan_mirror_artifacts(
        tracker_file: &Path,
        checklist: &TaskChecklist,
    ) -> Result<Vec<TrackerArtifact>> {
        let markdown = checklist.to_plan_markdown();
        let mut artifacts =
            vec![TrackerArtifact::new(tracker_file.to_path_buf(), markdown.clone(), "plan task tracker file").await?];
        if let Some(plan_file) = plan_file_for_tracker_file(tracker_file)
            && let Some(artifact) = TrackerArtifact::embedded_plan(plan_file, &markdown).await?
        {
            artifacts.push(artifact);
        }
        Ok(artifacts)
    }

    pub(super) async fn load_global_checklist(&self) -> Result<Option<TaskChecklist>> {
        let file = self.task_file();
        if !tokio::fs::try_exists(&file).await.unwrap_or(false) {
            return Ok(None);
        }
        let content = read_file_with_context(&file, "task checklist").await?;

        let mut title = String::new();
        let mut items: Vec<TaskItem> = Vec::new();
        let mut notes_lines = Vec::new();
        let mut in_notes = false;
        let mut in_verify_block = false;
        let mut idx = 1;

        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("# ") && title.is_empty() {
                title = trimmed.trim_prefix("# ").to_string();
                continue;
            }
            if trimmed == "## Notes" {
                in_notes = true;
                continue;
            }
            if in_notes {
                notes_lines.push(line.to_string());
                continue;
            }
            if let Some(last) = items.last_mut() {
                let indent = line.chars().take_while(|c| *c == ' ').count();
                if indent >= 2 && apply_metadata_line(&mut last.metadata, line, &mut in_verify_block) {
                    continue;
                }
                in_verify_block = false;
            }
            if let Some(rest) = trimmed.strip_prefix("- ")
                && let Some((status, description)) = parse_marked_status_prefix(rest)
            {
                items.push(TaskItem {
                    index: idx,
                    description,
                    status,
                    metadata: TaskStepMetadata::default(),
                });
                idx += 1;
                in_verify_block = false;
            }
        }

        if title.is_empty() && items.is_empty() {
            return Ok(None);
        }

        let notes = if notes_lines.is_empty() {
            None
        } else {
            Some(notes_lines.join("\n").trim().to_string())
        };

        Ok(Some(TaskChecklist { title, items, notes }))
    }

    pub(super) async fn load_plan_checklist_from(&self, tracker_file: &Path) -> Result<Option<TaskChecklist>> {
        if !tokio::fs::try_exists(tracker_file).await.unwrap_or(false) {
            return Ok(None);
        }
        let content = read_file_with_context(tracker_file, "plan task tracker file").await?;
        Ok(parse_plan_mirror_markdown(&content))
    }

    pub(super) async fn load_preferred_checklist(&self) -> Result<Option<TaskChecklist>> {
        let task_file = self.task_file();
        let plan_file = self.plan_task_file().await;

        let global_exists = tokio::fs::try_exists(&task_file).await.unwrap_or(false);
        let plan_exists = match plan_file.as_ref() {
            Some(path) => tokio::fs::try_exists(path).await.unwrap_or(false),
            None => false,
        };

        if !global_exists && !plan_exists {
            return Ok(None);
        }

        let selected = if global_exists
            && plan_exists
            && let Some(path) = plan_file.as_ref()
            && !self.global_mirrors_plan(&task_file, path).await
        {
            // The shared `current_task.md` was not written from this plan's
            // tracker (another session, another plan, or a plain tracker):
            // never adopt it, whatever its mtime.
            TrackerSource::Plan
        } else if global_exists && plan_exists {
            let global_modified = tokio::fs::metadata(&task_file).await.ok().and_then(|meta| meta.modified().ok());
            let plan_modified = match &plan_file {
                Some(path) => tokio::fs::metadata(path).await.ok().and_then(|meta| meta.modified().ok()),
                None => None,
            };
            newer_source(global_modified, plan_modified, self.planning_workflow_state.is_active())
        } else if plan_exists {
            TrackerSource::Plan
        } else {
            TrackerSource::Global
        };

        let loaded = match selected {
            TrackerSource::Global => self.load_global_checklist().await?,
            TrackerSource::Plan => {
                if let Some(path) = plan_file.as_ref() {
                    self.load_plan_checklist_from(path).await?
                } else {
                    None
                }
            }
        };

        if let Some(checklist) = loaded.as_ref() {
            match selected {
                TrackerSource::Global => {
                    if let Some(path) = plan_file.as_ref() {
                        self.save_plan_mirror_to_file(path, checklist).await?;
                    }
                }
                TrackerSource::Plan => {
                    self.save_checklist(checklist).await?;
                }
            }
        }

        Ok(loaded)
    }

    async fn global_mirrors_plan(&self, task_file: &Path, tracker_file: &Path) -> bool {
        tokio::fs::read_to_string(task_file).await.is_ok_and(|content| {
            crate::core::agent::harness_artifacts::mirrors_plan_tracker(&content, &self.workspace_root, tracker_file)
        })
    }

    pub(super) async fn persist_edit_mode_snapshot(&self, checklist: &TaskChecklist) -> Result<()> {
        let mut artifacts = vec![
            TrackerArtifact::new(self.task_file(), self.global_markdown(checklist).await, "task checklist").await?,
        ];
        if let Some(tracker_file) = self.plan_task_file().await {
            artifacts.extend(Self::plan_mirror_artifacts(&tracker_file, checklist).await?);
        }
        persist_tracker_artifacts(artifacts).await
    }

    pub(super) async fn persist_and_build_view(&self, checklist: &TaskChecklist) -> Result<(Value, Value)> {
        self.persist_edit_mode_snapshot(checklist).await?;
        Ok((checklist.summary(), checklist.view()))
    }

    pub(super) async fn persist_update(
        &self,
        previous: Option<&TaskChecklist>,
        checklist: &TaskChecklist,
        message: String,
    ) -> Result<Value> {
        let unchanged = previous == Some(checklist);
        if !unchanged {
            self.persist_edit_mode_snapshot(checklist).await?;
        }
        Ok(json!({
            "status": if unchanged { "unchanged" } else { "updated" },
            "message": if unchanged { "Checklist already matches requested state.".to_string() } else { message },
            "tracker_file": self.tracker_file_display(),
            "checklist": checklist.summary(),
            "view": checklist.view(),
        }))
    }
}
