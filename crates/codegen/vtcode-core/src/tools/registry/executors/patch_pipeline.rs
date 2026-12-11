use super::ToolRegistry;
use crate::tools::edited_file_monitor::{MutationLease, conflict_override_snapshot};
use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use std::path::PathBuf;
use tokio::fs;

/// Outcome of one operation's pre-write conflict check. A disk-anchored
/// acceptance is only *recorded* here; the caller applies it after every
/// operation clears, so a later operation's conflict cannot leave an
/// earlier file's baseline silently advanced by a patch that never ran.
struct PatchConflictCheck {
    conflict: Option<crate::tools::edited_file_monitor::FileConflict>,
    accepted_disk_snapshot: Option<(PathBuf, crate::tools::edited_file_monitor::FileSnapshot)>,
}

enum PlannedPatchWrite {
    Text {
        path: PathBuf,
        before: Option<String>,
        content: String,
    },
    Removal {
        path: PathBuf,
        before: Option<String>,
    },
}

impl ToolRegistry {
    pub(super) async fn execute_apply_patch_internal(&self, args: Value) -> Result<Value> {
        let patch_input = crate::tools::apply_patch::decode_apply_patch_input(&args)?
            .ok_or_else(|| anyhow!("Missing patch input {}", crate::tools::error_helpers::PATCH_PARAMETER_HINT))?;
        let override_snapshot = conflict_override_snapshot(&args);

        let patch = crate::tools::editing::Patch::parse(&patch_input.text)?;
        let mutation_paths = self.patch_mutation_paths(&patch).await?;
        let _mutation_leases = self.acquire_patch_mutations(&mutation_paths).await;
        let mut accepted_disk_snapshots = Vec::new();
        for operation in patch.operations() {
            let check = self
                .detect_patch_operation_conflict(operation, override_snapshot.clone())
                .await?;
            if let Some(conflict) = check.conflict {
                return Ok(conflict.to_tool_output(self.workspace_root()));
            }
            if let Some(accepted) = check.accepted_disk_snapshot {
                accepted_disk_snapshots.push(accepted);
            }
        }
        // Deferred until every operation cleared its conflict check: a
        // multi-operation patch that conflicts on a later operation must
        // not silently advance an earlier file's baseline (the patch is
        // atomic — its bookkeeping should be too).
        for (path, snapshot) in accepted_disk_snapshots {
            self.edited_file_monitor_ref().record_read_snapshot(&path, snapshot)?;
            tracing::info!(
                path = %path.display(),
                "Patch anchors match current disk content; accepted external change and applying without file-conflict prompt"
            );
        }

        let inspection = self.edited_file_monitor_ref().source_inspection();
        let inspection_plan = inspection.prepare_patch(&patch, self.workspace_root()).await?;
        let planned_writes = self.planned_patch_writes(&patch).await?;

        let diff = self.patch_diff_previews(&planned_writes);
        let results = patch.apply(&self.workspace_root_owned()).await?;
        inspection.commit_patch(
            inspection_plan,
            crate::tools::source_inspection::call_key(crate::config::constants::tools::APPLY_PATCH, &args),
        );
        for write in planned_writes {
            let (path, result) = match write {
                PlannedPatchWrite::Text { path, content, .. } => {
                    let result = self.edited_file_monitor_ref().record_agent_write_text(&path, &content);
                    (path, result)
                }
                PlannedPatchWrite::Removal { path, .. } => {
                    let result = self.edited_file_monitor_ref().record_agent_removal(&path);
                    (path, result)
                }
            };

            if let Err(err) = result {
                tracing::warn!(
                    path = %path.display(),
                    error = %err,
                    "Failed to refresh edited-file snapshot after apply_patch"
                );
            }
        }

        let mut response = json!({
            "success": true,
            "applied": results,
            "modified_files": mutation_paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
        });
        response["diff"] = Value::Array(diff);
        Ok(response)
    }

    async fn patch_mutation_paths(&self, patch: &crate::tools::editing::Patch) -> Result<Vec<PathBuf>> {
        let mut paths = Vec::new();
        for path in crate::tools::apply_patch::patch_mutation_target_paths(patch) {
            let path = path.to_str().ok_or_else(|| anyhow!("apply_patch path is not valid UTF-8"))?;
            paths.push(self.file_ops_tool().normalize_user_path(path).await?);
        }
        paths.sort();
        paths.dedup();
        Ok(paths)
    }

    async fn planned_patch_writes(&self, patch: &crate::tools::editing::Patch) -> Result<Vec<PlannedPatchWrite>> {
        let mut writes = Vec::new();
        for operation in patch.operations() {
            writes.extend(self.planned_patch_writes_for_operation(operation).await?);
        }
        Ok(writes)
    }

    fn patch_diff_previews(&self, writes: &[PlannedPatchWrite]) -> Vec<Value> {
        writes
            .iter()
            .map(|write| {
                let (path, before, after) = match write {
                    PlannedPatchWrite::Text { path, before, content } => (path, before.as_deref(), content.as_str()),
                    PlannedPatchWrite::Removal { path, before } => (path, before.as_deref(), ""),
                };
                let operation = match write {
                    PlannedPatchWrite::Text { before: None, .. } => "created",
                    PlannedPatchWrite::Text { before: Some(_), .. } => "updated",
                    PlannedPatchWrite::Removal { .. } => "deleted",
                };
                let relative_path = path
                    .strip_prefix(self.workspace_root())
                    .unwrap_or(path)
                    .to_string_lossy()
                    .into_owned();
                let mut preview = crate::tools::file_ops::build_diff_preview(&relative_path, before, after);
                if let Some(fields) = preview.as_object_mut() {
                    fields.insert("path".to_string(), Value::String(relative_path));
                    fields.insert("operation".to_string(), Value::String(operation.to_string()));
                }
                preview
            })
            .collect()
    }

    async fn acquire_patch_mutations(&self, mutation_paths: &[PathBuf]) -> Vec<MutationLease> {
        let mut leases = Vec::new();
        for path in mutation_paths {
            leases.push(self.edited_file_monitor_ref().acquire_mutation(path).await);
        }
        leases
    }

    async fn detect_patch_operation_conflict(
        &self,
        operation: &crate::tools::editing::PatchOperation,
        override_snapshot: Option<crate::tools::edited_file_monitor::FileSnapshot>,
    ) -> Result<PatchConflictCheck> {
        let monitor = self.edited_file_monitor_ref();
        match operation {
            crate::tools::editing::PatchOperation::AddFile { path, content } => {
                let canonical_path = self.file_ops_tool().normalize_user_path(path).await?;
                let conflict = monitor
                    .detect_conflict(&canonical_path, Some(content.clone()), override_snapshot)
                    .await?;
                Ok(PatchConflictCheck { conflict, accepted_disk_snapshot: None })
            }
            crate::tools::editing::PatchOperation::DeleteFile { path } => {
                let canonical_path = self.file_ops_tool().normalize_user_path(path).await?;
                let conflict = monitor
                    .detect_conflict(&canonical_path, Some(String::new()), override_snapshot)
                    .await?;
                Ok(PatchConflictCheck { conflict, accepted_disk_snapshot: None })
            }
            crate::tools::editing::PatchOperation::UpdateFile { path, chunks, .. } => {
                let canonical_path = self.file_ops_tool().normalize_user_path(path).await?;
                let intended_content = if let Some(content) = monitor.tracked_read_text(&canonical_path).await {
                    match crate::tools::editing::patch::render_patch_update_content(
                        &canonical_path,
                        &content,
                        chunks,
                        path,
                    )
                    .await
                    {
                        Ok(rendered) => Some(rendered),
                        Err(err) => {
                            tracing::debug!(
                                path = %canonical_path.display(),
                                error = %err,
                                "Failed to render patch conflict preview content"
                            );
                            None
                        }
                    }
                } else {
                    None
                };

                let conflict = monitor
                    .detect_conflict(&canonical_path, intended_content, override_snapshot.clone())
                    .await?;

                // Disk-anchored apply: a stale tracked snapshot usually means
                // a *concurrent writer* (another session, a formatter) touched
                // the file, not that this patch is unsafe. When every chunk
                // still renders against the current disk bytes, the patch
                // context is unambiguous — accept the disk version as the new
                // baseline (exactly what the Reload resolution does) and
                // apply without parking the turn on a HITL prompt. When the
                // anchors no longer match disk, keep the conflict for the
                // prompt; a race after this check still fails safely in the
                // applicator's matcher before any write.
                // Enforce-mode inspection keeps the older ordering: the
                // external conflict surfaces first (and its Reload path
                // re-baselines), so the inspection gate then judges a fresh
                // revision the agent actually read.
                let disk_apply_allowed =
                    monitor.source_inspection().mode() != vtcode_config::core::agent::InspectionMode::Enforce;
                match conflict {
                    Some(conflict) if override_snapshot.is_none() && disk_apply_allowed => {
                        let disk_anchored = match conflict
                            .disk_snapshot
                            .as_ref()
                            .and_then(|snapshot| snapshot.text_content.as_deref())
                        {
                            Some(disk_content) => crate::tools::editing::patch::render_patch_update_content(
                                &canonical_path,
                                disk_content,
                                chunks,
                                path,
                            )
                            .await
                            .is_ok(),
                            None => false,
                        };
                        if disk_anchored && let Some(disk_snapshot) = conflict.disk_snapshot.clone() {
                            Ok(PatchConflictCheck {
                                conflict: None,
                                accepted_disk_snapshot: Some((canonical_path, disk_snapshot)),
                            })
                        } else {
                            Ok(PatchConflictCheck {
                                conflict: Some(conflict),
                                accepted_disk_snapshot: None,
                            })
                        }
                    }
                    other => Ok(PatchConflictCheck { conflict: other, accepted_disk_snapshot: None }),
                }
            }
        }
    }

    async fn planned_patch_writes_for_operation(
        &self,
        operation: &crate::tools::editing::PatchOperation,
    ) -> Result<Vec<PlannedPatchWrite>> {
        match operation {
            crate::tools::editing::PatchOperation::AddFile { path, content } => Ok(vec![PlannedPatchWrite::Text {
                path: self.file_ops_tool().normalize_user_path(path).await?,
                before: None,
                content: content.clone(),
            }]),
            crate::tools::editing::PatchOperation::DeleteFile { path } => {
                let path = self.file_ops_tool().normalize_user_path(path).await?;
                let before = fs::read_to_string(&path).await.ok();
                Ok(vec![PlannedPatchWrite::Removal { path, before }])
            }
            crate::tools::editing::PatchOperation::UpdateFile { path, new_path, chunks } => {
                let canonical_path = self.file_ops_tool().normalize_user_path(path).await?;
                let source_content = fs::read_to_string(&canonical_path)
                    .await
                    .with_context(|| format!("Failed to read patch source {}", canonical_path.display()))?;

                let rendered = crate::tools::editing::patch::render_patch_update_content(
                    &canonical_path,
                    &source_content,
                    chunks,
                    path,
                )
                .await
                .with_context(|| format!("Failed to plan patch output for {}", canonical_path.display()))?;

                let mut writes = Vec::new();
                if let Some(destination) = new_path.as_ref().filter(|candidate| candidate.as_str() != path.as_str()) {
                    writes.push(PlannedPatchWrite::Removal {
                        path: canonical_path,
                        before: Some(source_content.clone()),
                    });
                    writes.push(PlannedPatchWrite::Text {
                        path: self.file_ops_tool().normalize_user_path(destination).await?,
                        before: None,
                        content: rendered,
                    });
                } else {
                    writes.push(PlannedPatchWrite::Text {
                        path: canonical_path,
                        before: Some(source_content),
                        content: rendered,
                    });
                }

                Ok(writes)
            }
        }
    }
}
