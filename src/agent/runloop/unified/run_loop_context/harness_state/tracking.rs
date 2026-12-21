use super::*;

impl HarnessTurnState {
    /// Measured remainder of this turn's tool wall-clock budget: the cap
    /// minus recorded tool execution (explicit waits excluded by
    /// [`Self::record_tool_wall_clock`]). `None` when the budget is
    /// unlimited. Saturates at zero once exhausted.
    pub(crate) fn tool_wall_clock_remaining(&self) -> Option<Duration> {
        if self.max_tool_wall_clock.is_zero() {
            None
        } else {
            Some(self.max_tool_wall_clock.saturating_sub(self.effective_wall_clock_elapsed()))
        }
    }

    pub(crate) fn consume_recovery_pass(&mut self) -> bool {
        if !matches!(self.recovery_phase, RecoveryPhase::Pending) {
            return false;
        }
        self.recovery_phase = RecoveryPhase::InPass;
        true
    }

    /// Resume tools only after admitted navigation recovery or explicit missing-fact clarification.
    /// The caller retains request allowances, hard budgets, and permission boundaries.
    pub(crate) fn resume_after_navigation_synthesis(&mut self) {
        self.recovery_phase = RecoveryPhase::Inactive;
        self.recovery_mode = None;
        self.recovery_reason = None;
        self.recovery_prompt_reason = None;
    }

    pub(crate) fn finish_recovery_pass(&mut self) -> bool {
        if !matches!(self.recovery_phase, RecoveryPhase::InPass) {
            return false;
        }
        self.recovery_phase = RecoveryPhase::Completed;
        true
    }

    /// Retry the recovery pass by resetting the phase back to `Pending`
    /// so the next loop iteration re-enters tool-free recovery mode.
    /// Increments the retry counter; the caller is responsible for checking
    /// `recovery_retry_count()` against its own limit.
    /// Only works if a recovery pass has been consumed (phase is InPass or Completed).
    pub(crate) fn retry_recovery_pass(&mut self) -> bool {
        if matches!(self.recovery_phase, RecoveryPhase::InPass | RecoveryPhase::Completed) {
            self.recovery_phase = RecoveryPhase::Pending;
            self.recovery_retry_count += 1;
            true
        } else {
            false
        }
    }

    pub(crate) fn recovery_retry_count(&self) -> u8 {
        self.recovery_retry_count
    }

    /// Record best-effort prose salvaged from a rejected recovery synthesis
    /// response. Later rejections overwrite earlier ones (the latest attempt
    /// is the most complete).
    pub(crate) fn record_recovery_rejected_synthesis(&mut self, text: String) {
        if !text.trim().is_empty() {
            self.recovery_rejected_synthesis = Some(text);
        }
    }

    pub(crate) fn take_recovery_rejected_synthesis(&mut self) -> Option<String> {
        self.recovery_rejected_synthesis.take()
    }

    pub(crate) fn post_tool_recovery_cycles(&self) -> u8 {
        self.post_tool_recovery_cycles
    }

    /// Increment the tool-free post-tool recovery cycle counter. Returns the new value.
    pub(crate) fn increment_post_tool_recovery_cycle(&mut self) -> u8 {
        self.post_tool_recovery_cycles = self.post_tool_recovery_cycles.saturating_add(1);
        self.post_tool_recovery_cycles
    }

    pub(crate) fn record_spool_chunk_read(&mut self) -> usize {
        self.consecutive_spool_chunk_reads = self.consecutive_spool_chunk_reads.saturating_add(1);
        self.consecutive_spool_chunk_reads
    }

    pub(crate) fn reset_spool_chunk_read_streak(&mut self) {
        self.consecutive_spool_chunk_reads = 0;
    }

    pub(crate) fn record_shell_command_run(&mut self, signature: String) -> usize {
        if self.last_shell_command_signature.as_deref() == Some(signature.as_str()) {
            self.consecutive_same_shell_command_runs = self.consecutive_same_shell_command_runs.saturating_add(1);
        } else {
            self.last_shell_command_signature = Some(signature);
            self.consecutive_same_shell_command_runs = 1;
        }

        self.consecutive_same_shell_command_runs
    }

    pub(crate) fn reset_shell_command_run_streak(&mut self) {
        self.last_shell_command_signature = None;
        self.consecutive_same_shell_command_runs = 0;
    }

    pub(crate) fn record_admitted_shell_command(&mut self, signature: String) {
        self.last_admitted_shell_command_signature = Some(signature);
    }

    /// Remember this turn's failed shell execution, keyed by command plus
    /// first-line error text. The cross-turn tracker compares the key across
    /// turns; only byte-identical command/error pairs extend the streak, so
    /// retries after a genuine fix (changed error or success) start over.
    /// The last failure wins: one representative per turn is enough because
    /// the streak requires the *same* key in consecutive turns.
    pub(crate) fn record_failed_shell_command(&mut self, signature: String, error_signature: String) {
        self.last_failed_shell_key = Some(format!("{signature}::err::{error_signature}"));
    }

    pub(crate) fn last_failed_shell_key(&self) -> Option<&str> {
        self.last_failed_shell_key.as_deref()
    }

    pub(crate) fn record_file_read_family_call(&mut self, signature: String) -> usize {
        if self.last_file_read_family_signature.as_deref() == Some(signature.as_str()) {
            self.consecutive_same_file_read_family_calls =
                self.consecutive_same_file_read_family_calls.saturating_add(1);
        } else {
            self.last_file_read_family_signature = Some(signature);
            self.consecutive_same_file_read_family_calls = 1;
        }

        self.consecutive_same_file_read_family_calls
    }

    pub(crate) fn reset_file_read_family_streak(&mut self) {
        self.last_file_read_family_signature = None;
        self.consecutive_same_file_read_family_calls = 0;
    }

    /// Reserve the one path-cap exception before a batch starts executing.
    pub(crate) fn claim_patch_recovery_path(&mut self, path: std::path::PathBuf) -> bool {
        self.claimed_patch_recovery_paths.insert(path)
    }

    /// Record a read of `path` and return the total count of reads for that
    /// path this turn. Independent of slice (offset/limit/raw) — catches
    /// paginated reads of the same file that the slice-aware family key lets
    /// through.
    ///
    /// `path` must be workspace-normalized (`normalize_workspace_path`): the
    /// same file read via different spellings shares one counter, and
    /// [`Self::record_written_file`] resets this exact key on a write.
    pub(crate) fn record_file_read_path_call(&mut self, path: String) -> usize {
        self.record_file_read_path_extent(path, None)
    }

    /// Overlap-aware variant: a bounded `[start, end)` range that does not
    /// overlap any range already read for this path does not advance the
    /// counter (legitimate exploration of a large file), while overlapping
    /// re-reads and unbounded reads (`range: None`) always count.
    pub(crate) fn record_file_read_path_extent(&mut self, path: String, range: Option<(u64, u64)>) -> usize {
        if let Some((start, end)) = range {
            let seen = self.file_read_path_ranges.entry(path.clone()).or_default();
            if seen.iter().all(|&(s, e)| end <= s || start >= e) {
                seen.push((start, end));
                return self.file_read_path_counts.get(&path).copied().unwrap_or(0);
            }
        }
        let count = self.file_read_path_counts.entry(path).or_insert(0);
        *count = count.saturating_add(1);
        *count
    }

    /// Remember which workspace files (normalized) a spooled output was read
    /// from. Empty source lists are not stored.
    pub(crate) fn record_spool_sources(&mut self, spool_path: String, sources: Vec<String>) {
        if !sources.is_empty() {
            self.spool_source_paths.insert(spool_path, sources);
        }
    }

    /// Workspace files a spool recorded this turn was read from.
    pub(crate) fn spool_sources(&self, spool_path: &str) -> Vec<String> {
        self.spool_source_paths.get(spool_path).cloned().unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn reset_file_read_path_counts(&mut self) {
        self.file_read_path_counts.clear();
    }

    pub(crate) fn record_written_file(&mut self, path: &str) {
        self.recently_written_files.insert(path.to_string());
        // A successful write invalidates the looping re-read hypothesis for
        // this path: post-write reads verify new content instead of
        // paginating stale evidence, so the per-path counter restarts. The
        // identical-slice family cap still bounds true retry loops. Callers
        // record normalized paths (see `record_file_read_path_call`), so this
        // exact-key removal matches regardless of the model's spelling.
        self.file_read_path_counts.remove(path);
        self.file_read_path_ranges.remove(path);
    }

    pub(crate) fn was_recently_written(&self, path: &str) -> bool {
        self.recently_written_files.contains(path)
    }

    pub(crate) fn record_task_tracker_create_signature(&mut self, signature: String) -> bool {
        self.seen_task_tracker_create_signatures.insert(signature)
    }

    /// Record a failed `apply_patch` signature. Returns `false` when the
    /// identical patch already failed this turn, so the retry guard can
    /// block it before execution instead of re-running a doomed patch.
    pub(crate) fn record_failed_patch_signature(&mut self, signature: String) -> bool {
        self.failed_patch_signatures.insert(signature)
    }

    /// A successful write changes file content, so a patch that failed
    /// against the old content may legitimately apply afterwards. Forget
    /// recorded failures for the written path's patches.
    pub(crate) fn forget_failed_patch_signatures_for_path(&mut self, path: &str) {
        // Callers pass a workspace-normalized (usually absolute) path while
        // signatures embed the patch's relative target (`apply_patch::<targets>::<hash>`).
        // Match the path as a whole segment of the target list (suffix match
        // on `/`-joined paths) so `src/a.rs` clears but `other/a.rs` does not.
        let normalized = path.replace('\\', "/");
        self.failed_patch_signatures.retain(|sig| {
            let Some(targets) = sig.strip_prefix("apply_patch::").and_then(|rest| rest.rsplit_once("::")) else {
                return true;
            };
            !targets.0.split(',').any(|target| {
                let target = target.trim_start_matches("./");
                target == normalized
                    || normalized.ends_with(&format!("/{target}"))
                    || target.ends_with(&format!("/{normalized}"))
            })
        });
    }

    pub(crate) fn clear_task_tracker_create_signatures(&mut self) {
        self.seen_task_tracker_create_signatures.clear();
    }

    pub(crate) fn record_successful_readonly_signature(&mut self, signature: String) -> bool {
        self.seen_successful_readonly_signatures.insert(signature)
    }

    pub(crate) fn has_successful_readonly_signature(&self, signature: &str) -> bool {
        self.seen_successful_readonly_signatures.contains(signature)
    }

    pub(crate) fn remember_streamed_tool_call_items<I>(&mut self, items: I)
    where
        I: IntoIterator<Item = (String, StreamedToolCallItem)>,
    {
        self.streamed_tool_call_item_ids.extend(items);
    }

    pub(crate) fn take_streamed_tool_call_item_id(&mut self, tool_call_id: &str) -> Option<StreamedToolCallItem> {
        self.streamed_tool_call_item_ids.remove(tool_call_id)
    }

    /// Drain every streamed tool-call item still registered. Turn teardown
    /// uses this to close items the LLM runtime started but whose calls never
    /// reached the pipeline (rejected, dropped, or interrupted mid-batch), so
    /// they do not dangle as `item.started` forever.
    pub(crate) fn take_all_streamed_tool_call_item_ids(&mut self) -> Vec<(String, StreamedToolCallItem)> {
        self.streamed_tool_call_item_ids.drain().collect()
    }

    pub(crate) fn set_phase(&mut self, phase: TurnPhase) {
        self.phase = phase;
    }

    pub(crate) fn execution_snapshot(&self) -> TurnExecutionSnapshot {
        TurnExecutionSnapshot {
            run_id: self.run_id.0.clone(),
            turn_id: self.turn_id.0.clone(),
            phase: self.phase,
            max_tool_wall_clock_secs: self.max_tool_wall_clock.as_secs(),
            max_tool_retries: self.max_tool_retries,
        }
    }
}
