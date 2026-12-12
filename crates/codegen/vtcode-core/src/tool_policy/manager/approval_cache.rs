//! Remembered approvals: the persisted approval cache on `ToolPolicyManager`
//! (lookup, recording, pruning, and clearing).

use super::*;

impl ToolPolicyManager {
    /// Check whether an explicit approval key is remembered for this workspace.
    ///
    /// Performs three levels of matching:
    /// 1. Exact match against persisted allowed keys
    /// 2. Word-prefix match: checks if the approval key starts with any persisted prefix
    /// 3. Regex match against persisted regex patterns
    pub fn has_approval_cache_key(&self, approval_key: &str) -> bool {
        // Exact match: simplest and fastest
        if self.config.approval_cache.allowed.contains(approval_key) {
            return true;
        }

        // Word-prefix match: check if any cached key is a word-prefix of the approval_key
        // e.g., "cargo check" matches "cargo check --target x86_64"
        for cached in &self.config.approval_cache.allowed {
            if cached.len() < approval_key.len()
                && approval_key.starts_with(cached.as_str())
                && approval_key.as_bytes().get(cached.len()) == Some(&b' ')
            {
                return true;
            }
        }

        // Word-prefix match against cached prefixes. Prefer shell tokenization
        // so persisted command approvals preserve argument/option boundaries
        // instead of raw whitespace quirks from display/rendering.
        let (approval_text, approval_scope) = split_shell_approval_entry(approval_key);
        let approval_words = shell_words_lossy(approval_text);
        for cached in &self.config.approval_cache.prefixes {
            let (prefix_text, prefix_scope) = split_shell_approval_entry(cached.as_str());
            let prefix_words = shell_words_lossy(prefix_text);
            let scope_matches = prefix_scope.unwrap_or(DEFAULT_APPROVAL_SCOPE_SIGNATURE)
                == approval_scope.unwrap_or(DEFAULT_APPROVAL_SCOPE_SIGNATURE);
            if !prefix_words.is_empty()
                && scope_matches
                && shell_command_words_match_prefix(&approval_words, &prefix_words)
            {
                return true;
            }
        }

        // Regex match against persisted regex patterns. Compiled regexes are
        // memoized per unique pattern list and shared across cache hits.
        APPROVAL_REGEX_CACHE
            .regexes(&self.config.approval_cache.regexes)
            .iter()
            .any(|regex| regex.is_match(approval_key))
    }

    /// Find the best matching cache key for a given approval key using fuzzy prefix matching.
    /// Returns the longest matching prefix key if one exists.
    pub fn find_matching_cache_prefix(&self, approval_key: &str) -> Option<String> {
        let mut best_match: Option<String> = None;
        let mut best_len = 0usize;

        for cached in &self.config.approval_cache.allowed {
            if cached.len() < approval_key.len()
                && approval_key.starts_with(cached.as_str())
                && approval_key.as_bytes().get(cached.len()) == Some(&b' ')
                && cached.len() > best_len
            {
                best_len = cached.len();
                best_match = Some(cached.clone());
            }
        }

        best_match
    }

    /// Persist an explicit approval key for future prompts in this workspace.
    /// Re-approving an already-remembered key refreshes its stamp, so the
    /// TTL runs from the latest approval, not the first.
    pub async fn add_approval_cache_key(&mut self, approval_key: impl Into<String>) -> Result<()> {
        let key = approval_key.into();
        let now = epoch_secs_now();
        let inserted = self.config.approval_cache.allowed.insert(key.clone());
        let restamped = self.config.approval_cache.recorded_at.get(&key) != Some(&now);
        self.config.approval_cache.stamp(&key, now);
        if inserted || restamped {
            let pruned = self.config.approval_cache.prune_expired(now);
            let trimmed = self.config.approval_cache.trim_to_budget();
            if inserted || restamped || pruned || trimmed {
                self.save_config().await?;
            }
        }
        Ok(())
    }

    /// Persist an approval key and automatically derive shorter segment-prefix keys
    /// so that future similar commands also match without re-prompting.
    ///
    /// For example, approving "cargo check --target x86_64" also caches
    /// "cargo check" as a segment prefix, so "cargo check --release" also matches.
    pub async fn add_approval_cache_key_with_segments(&mut self, approval_key: impl Into<String>) -> Result<()> {
        let key: String = approval_key.into();
        let now = epoch_secs_now();
        let mut changed = false;

        // Add the exact key
        if self.config.approval_cache.allowed.insert(key.clone()) {
            changed = true;
        }
        if self.config.approval_cache.recorded_at.get(&key) != Some(&now) {
            changed = true;
        }
        self.config.approval_cache.stamp(&key, now);

        for prefix in derived_shell_approval_prefixes(&key) {
            if self.config.approval_cache.prefixes.insert(prefix.clone()) {
                changed = true;
            }
            if self.config.approval_cache.recorded_at.get(&prefix) != Some(&now) {
                changed = true;
            }
            self.config.approval_cache.stamp(&prefix, now);
        }

        if changed {
            let pruned = self.config.approval_cache.prune_expired(now);
            let trimmed = self.config.approval_cache.trim_to_budget();
            if changed || pruned || trimmed {
                self.save_config().await?;
            }
        }
        Ok(())
    }

    /// Persist a shell prefix approval entry for future prompts in this workspace.
    pub async fn add_approval_cache_prefix(&mut self, prefix_entry: impl Into<String>) -> Result<()> {
        let entry = prefix_entry.into();
        let now = epoch_secs_now();
        let inserted = self.config.approval_cache.prefixes.insert(entry.clone());
        let restamped = self.config.approval_cache.recorded_at.get(&entry) != Some(&now);
        self.config.approval_cache.stamp(&entry, now);
        if inserted || restamped {
            let pruned = self.config.approval_cache.prune_expired(now);
            let trimmed = self.config.approval_cache.trim_to_budget();
            if inserted || restamped || pruned || trimmed {
                self.save_config().await?;
            }
        }
        Ok(())
    }

    /// Check whether a persisted shell prefix approval matches the command words and scope.
    pub fn matching_shell_approval_prefix(&self, command_words: &[String], scope_signature: &str) -> Option<String> {
        self.config.approval_cache.prefixes.iter().find_map(|entry| {
            let (prefix_text, entry_scope_signature) = split_shell_approval_entry(entry.as_str());
            let prefix_words = shell_words::split(prefix_text).ok()?;
            let entry_scope_signature = entry_scope_signature.unwrap_or(DEFAULT_APPROVAL_SCOPE_SIGNATURE);
            (entry_scope_signature == scope_signature && shell_command_words_match_prefix(command_words, &prefix_words))
                .then(|| entry.clone())
        })
    }

    /// Every remembered approval across the cache collections, for
    /// management surfaces that let the user inspect what friction was
    /// traded away.
    pub fn approval_cache_entries(&self) -> Vec<ApprovalCacheEntry> {
        self.config.approval_cache.entries()
    }

    /// Drop remembered approvals past the TTL. Called on the check paths
    /// (not only load/record) so a long-lived process cannot keep
    /// bypassing prompts on approvals that expired while it ran; the
    /// pruned state persists on the next save.
    pub fn prune_approval_cache(&mut self) -> bool {
        self.config.approval_cache.prune_expired(epoch_secs_now())
    }

    /// Remove all persisted approval cache entries.
    pub async fn clear_approval_cache(&mut self) -> Result<()> {
        if !self.config.approval_cache.allowed.is_empty()
            || !self.config.approval_cache.prefixes.is_empty()
            || !self.config.approval_cache.regexes.is_empty()
            || !self.config.approval_cache.recorded_at.is_empty()
        {
            self.config.approval_cache.clear();
            self.save_config().await?;
        }
        Ok(())
    }
}
