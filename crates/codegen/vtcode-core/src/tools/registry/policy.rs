use rustc_hash::{FxHashMap, FxHashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::config::constants::tools;
use crate::config::mcp::McpAllowListConfig;
use crate::tool_policy::{ToolExecutionDecision, ToolPolicy, ToolPolicyManager};
use crate::tools::handlers::SessionToolsConfig;
use crate::tools::tool_intent::file_operation_action_is;

const ERR_POLICY_MANAGER_NOT_INITIALIZED: &str = "Tool policy manager not initialized";

#[cfg(test)]
#[derive(Clone, Default)]
pub(super) struct PolicyCatalogueTestPause {
    reached: Arc<tokio::sync::Notify>,
    resume: Arc<tokio::sync::Notify>,
}

#[cfg(test)]
impl PolicyCatalogueTestPause {
    async fn pause(&self) {
        self.reached.notify_one();
        self.resume.notified().await;
    }

    pub(super) async fn wait_until_reached(&self) {
        self.reached.notified().await;
    }

    pub(super) fn resume(&self) {
        self.resume.notify_one();
    }
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct PolicyCatalogueTestHooks {
    before_enable_lifecycle: parking_lot::Mutex<Option<PolicyCatalogueTestPause>>,
    before_disable_lifecycle: parking_lot::Mutex<Option<PolicyCatalogueTestPause>>,
    after_enable_snapshot: parking_lot::Mutex<Option<PolicyCatalogueTestPause>>,
    after_refresh_snapshot: parking_lot::Mutex<Option<PolicyCatalogueTestPause>>,
}

#[cfg(test)]
impl PolicyCatalogueTestHooks {
    pub(super) fn install_before_enable_lifecycle(&self, pause: PolicyCatalogueTestPause) {
        *self.before_enable_lifecycle.lock() = Some(pause);
    }

    pub(super) fn install_before_disable_lifecycle(&self, pause: PolicyCatalogueTestPause) {
        *self.before_disable_lifecycle.lock() = Some(pause);
    }

    pub(super) fn install_after_enable_snapshot(&self, pause: PolicyCatalogueTestPause) {
        *self.after_enable_snapshot.lock() = Some(pause);
    }

    pub(super) fn install_after_refresh_snapshot(&self, pause: PolicyCatalogueTestPause) {
        *self.after_refresh_snapshot.lock() = Some(pause);
    }

    pub(super) async fn pause_before_enable_lifecycle(&self) {
        let pause = self.before_enable_lifecycle.lock().take();
        if let Some(pause) = pause {
            pause.pause().await;
        }
    }

    pub(super) async fn pause_before_disable_lifecycle(&self) {
        let pause = self.before_disable_lifecycle.lock().take();
        if let Some(pause) = pause {
            pause.pause().await;
        }
    }

    pub(super) async fn pause_after_enable_snapshot(&self) {
        let pause = self.after_enable_snapshot.lock().take();
        if let Some(pause) = pause {
            pause.pause().await;
        }
    }

    pub(super) async fn pause_after_refresh_snapshot(&self) {
        let pause = self.after_refresh_snapshot.lock().take();
        if let Some(pause) = pause {
            pause.pause().await;
        }
    }
}

use super::ToolPermissionDecision;
use super::risk_scorer::{RiskLevel, ToolRiskContext, ToolRiskScorer, ToolSource, WorkspaceTrust};

#[derive(Default)]
pub(super) struct ToolPolicyGateway {
    tool_policy: Arc<Mutex<Option<ToolPolicyManager>>>,
    // A separate permission decision can approve each concurrent invocation of
    // the same tool. Keep one token per approval so one call cannot consume the
    // approval granted to another call.
    preapproved_tools: Arc<Mutex<FxHashMap<String, usize>>>,
    // Session-scoped policy overlay for the active primary agent's
    // `tool_policy_overrides` (e.g. build/auto allow `exec_command`). Held in
    // memory only: unlike `set_tool_policy` it never touches
    // tool-policy.json, so a mode switch cannot leak an Allow into other
    // agents or sessions, and cannot clobber an explicit persisted Deny.
    runtime_overrides: Arc<Mutex<FxHashMap<String, ToolPolicy>>>,
    full_auto_allowlist: Arc<Mutex<Option<FxHashSet<String>>>>,
    full_auto_catalogue_config: Arc<Mutex<Option<SessionToolsConfig>>>,
    full_auto_catalogue_lifecycle: Arc<Mutex<()>>,
    #[cfg(test)]
    full_auto_catalogue_test_hooks: Arc<PolicyCatalogueTestHooks>,
    revision: Arc<AtomicU64>,
    enforce_safe_mode_prompts: AtomicBool,
}

impl Clone for ToolPolicyGateway {
    fn clone(&self) -> Self {
        Self {
            tool_policy: Arc::clone(&self.tool_policy),
            preapproved_tools: Arc::clone(&self.preapproved_tools),
            runtime_overrides: Arc::clone(&self.runtime_overrides),
            full_auto_allowlist: self.full_auto_allowlist.clone(),
            full_auto_catalogue_config: self.full_auto_catalogue_config.clone(),
            full_auto_catalogue_lifecycle: Arc::clone(&self.full_auto_catalogue_lifecycle),
            #[cfg(test)]
            full_auto_catalogue_test_hooks: Arc::clone(&self.full_auto_catalogue_test_hooks),
            revision: Arc::clone(&self.revision),
            enforce_safe_mode_prompts: AtomicBool::new(self.enforce_safe_mode_prompts.load(Ordering::Relaxed)),
        }
    }
}

impl ToolPolicyGateway {
    pub(super) fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }
    fn from_policy_manager(tool_policy: Option<ToolPolicyManager>) -> Self {
        Self {
            tool_policy: Arc::new(Mutex::new(tool_policy)),
            preapproved_tools: Arc::new(Mutex::new(FxHashMap::default())),
            runtime_overrides: Arc::new(Mutex::new(FxHashMap::default())),
            full_auto_allowlist: Arc::new(Mutex::new(None)),
            full_auto_catalogue_config: Arc::new(Mutex::new(None)),
            full_auto_catalogue_lifecycle: Arc::new(Mutex::new(())),
            #[cfg(test)]
            full_auto_catalogue_test_hooks: Arc::new(PolicyCatalogueTestHooks::default()),
            revision: Arc::default(),
            enforce_safe_mode_prompts: AtomicBool::new(false),
        }
    }

    pub async fn new(workspace_root: &Path) -> Self {
        let tool_policy = match ToolPolicyManager::new_with_workspace(workspace_root).await {
            Ok(manager) => Some(manager),
            Err(err) => {
                tracing::warn!(%err, "Failed to initialize tool policy manager");
                None
            }
        };

        Self::from_policy_manager(tool_policy)
    }

    /// Build a gateway for metadata-only registries without creating policy files.
    pub(super) fn without_persistence() -> Self {
        Self::from_policy_manager(None)
    }

    pub fn with_policy_manager(manager: ToolPolicyManager) -> Self {
        Self::from_policy_manager(Some(manager))
    }

    pub fn set_enforce_safe_mode_prompts(&self, enabled: bool) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.enforce_safe_mode_prompts.store(enabled, Ordering::Relaxed);
    }

    fn requires_safe_mode_prompt(&self, safe_mode_prompt: bool) -> bool {
        self.enforce_safe_mode_prompts.load(Ordering::Relaxed) && safe_mode_prompt
    }

    pub async fn has_policy_manager(&self) -> bool {
        self.tool_policy.lock().await.is_some()
    }

    pub async fn sync_available_tools(&self, mut available: Vec<String>, mcp_keys: &[String]) {
        available.extend(mcp_keys.iter().cloned());
        available.sort();
        available.dedup();

        if let Some(ref mut policy) = *self.tool_policy.lock().await
            && let Err(err) = policy.update_available_tools(available).await
        {
            tracing::warn!(%err, "Failed to update tool policies");
        }
    }

    pub async fn apply_policy_constraints(&self, name: &str, args: &Value) -> Result<Value> {
        let mut args = args.clone();
        let normalized = name;
        let file_operation_read = normalized == tools::UNIFIED_FILE && file_operation_action_is(&args, "read");

        if let Some(constraints) = self
            .tool_policy
            .lock()
            .await
            .as_ref()
            .and_then(|tp| tp.get_constraints(normalized))
            .cloned()
        {
            let obj = args
                .as_object_mut()
                .ok_or_else(|| anyhow!("Error: tool arguments must be an object"))?;

            if let Some(fmt) = constraints.default_response_format {
                obj.entry("response_format").or_insert(json!(fmt));
            }

            if let Some(allowed) = constraints.allowed_modes
                && let Some(mode) = obj.get("mode").and_then(|v| v.as_str())
                && !allowed.iter().any(|m| m == mode)
            {
                return Err(anyhow!(
                    "Mode '{}' not allowed by policy for '{}'. Allowed: {}",
                    mode,
                    normalized,
                    allowed.join(", ")
                ));
            }

            match normalized {
                n if n == tools::CODE_SEARCH => {
                    let valid_cap = constraints.max_results_per_call.filter(|cap| (1..=100).contains(cap));
                    match (obj.get("max_results"), valid_cap) {
                        (None, cap) => {
                            obj.insert("max_results".to_string(), json!(cap.map_or(20, |cap| 20.min(cap))));
                        }
                        (Some(value), Some(cap)) if value.as_u64().is_some_and(|value| value > cap as u64) => {
                            obj.insert("max_results".to_string(), json!(cap));
                        }
                        (Some(_), _) => {}
                    }
                }
                n if n == tools::READ_FILE || file_operation_read => {
                    if let Some(cap) = constraints.max_bytes_per_read {
                        let requested = obj.get("max_bytes").and_then(|v| v.as_u64()).unwrap_or(cap as u64) as usize;
                        if requested > cap {
                            obj.insert("max_bytes".to_string(), json!(cap));
                            obj.insert(
                                "_policy_note".to_string(),
                                json!(format!("Capped max_bytes to {} by policy", cap)),
                            );
                        }
                    }
                }

                _ => {}
            }
        }

        Ok(args)
    }

    pub async fn policy_manager(&self) -> Option<ToolPolicyManager> {
        self.tool_policy.lock().await.clone()
    }

    pub async fn set_policy_manager(&self, manager: ToolPolicyManager) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        *self.tool_policy.lock().await = Some(manager);
        // Hydration replaces the policy source. Any approval granted while
        // the first-paint metadata defaults were active must be re-evaluated
        // against the hydrated policy instead of crossing that boundary.
        self.revoke_all_preapprovals().await;
    }

    pub async fn set_tool_policy(&self, tool_name: &str, policy: ToolPolicy) -> Result<()> {
        self.set_tool_policies(&[(tool_name.to_owned(), policy)]).await
    }

    /// Persist several tool policies with one save of each backing file.
    pub async fn set_tool_policies(&self, policies: &[(String, ToolPolicy)]) -> Result<()> {
        self.revision.fetch_add(1, Ordering::AcqRel);
        let result = if let Some(ref mut manager) = *self.tool_policy.lock().await {
            manager.set_policies(policies).await
        } else {
            Err(anyhow!(ERR_POLICY_MANAGER_NOT_INITIALIZED))
        };
        if result.is_ok() {
            // A one-shot approval is tied to the policy that was in effect when
            // it was granted. Restrictive changes must revoke pending tokens so
            // an already-approved call cannot bypass the new policy.
            for (tool_name, policy) in policies {
                if matches!(policy, ToolPolicy::Deny | ToolPolicy::Prompt) {
                    self.revoke_preapprovals(tool_name).await;
                }
            }
        }
        result
    }

    /// Set a session-scoped policy override without touching disk.
    ///
    /// Agent mode switches use this for `tool_policy_overrides`: the overlay
    /// adjusts evaluation only, so an agent Allow can neither leak into other
    /// sessions nor clobber an explicit persisted policy.
    pub async fn set_runtime_tool_policy(&self, tool_name: &str, policy: ToolPolicy) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.runtime_overrides.lock().await.insert(tool_name.to_owned(), policy.clone());
        if matches!(policy, ToolPolicy::Deny | ToolPolicy::Prompt) {
            self.revoke_preapprovals(tool_name).await;
        }
    }

    /// Drop every session-scoped override, restoring persisted evaluation.
    ///
    /// Agent (re)selection always clears before applying the newly selected
    /// agent's overrides, so a previous mode's Allow cannot survive the
    /// switch. Clearing changes the effective policy source, so pending
    /// one-shot approvals are revoked like a policy-manager replacement.
    pub async fn clear_runtime_tool_policies(&self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.runtime_overrides.lock().await.clear();
        self.revoke_all_preapprovals().await;
    }

    /// Resolve the overlay decision for a canonical tool name, if any.
    ///
    /// An explicit persisted Deny always wins, even over an overlay Allow:
    /// the user reviewed that risk, and a mode switch must not silently lift
    /// it. Otherwise the overlay decides on its own terms.
    async fn runtime_overlay_decision(&self, normalized: &str) -> Option<ToolPermissionDecision> {
        let overlay = self.runtime_overrides.lock().await.get(normalized).cloned()?;
        let persisted_deny = self
            .tool_policy
            .lock()
            .await
            .as_ref()
            .is_some_and(|manager| manager.get_policy(normalized) == ToolPolicy::Deny);
        if persisted_deny {
            return Some(ToolPermissionDecision::Deny);
        }
        Some(match overlay {
            ToolPolicy::Allow => ToolPermissionDecision::Allow,
            ToolPolicy::Deny => ToolPermissionDecision::Deny,
            ToolPolicy::Prompt => ToolPermissionDecision::Prompt,
        })
    }

    pub async fn add_approval_cache_key(&self, approval_key: &str) -> Result<()> {
        if let Some(ref mut manager) = *self.tool_policy.lock().await {
            manager.add_approval_cache_key_with_segments(approval_key).await
        } else {
            Err(anyhow!(ERR_POLICY_MANAGER_NOT_INITIALIZED))
        }
    }

    pub async fn add_approval_cache_prefix(&self, prefix_entry: &str) -> Result<()> {
        if let Some(ref mut manager) = *self.tool_policy.lock().await {
            manager.add_approval_cache_prefix(prefix_entry).await
        } else {
            Err(anyhow!(ERR_POLICY_MANAGER_NOT_INITIALIZED))
        }
    }

    pub async fn has_approval_cache_key(&self, approval_key: &str) -> bool {
        let mut guard = self.tool_policy.lock().await;
        guard.as_mut().is_some_and(|manager| {
            manager.prune_approval_cache();
            manager.has_approval_cache_key(approval_key)
        })
    }

    /// Every remembered approval currently in the cache (empty when no
    /// policy manager is initialized). Expired entries are pruned first
    /// so the list never shows approvals that no longer bypass.
    pub async fn approval_cache_entries(&self) -> Vec<crate::tool_policy::ApprovalCacheEntry> {
        let mut guard = self.tool_policy.lock().await;
        guard.as_mut().map_or_else(Vec::new, |manager| {
            manager.prune_approval_cache();
            manager.approval_cache_entries()
        })
    }

    /// Forget every remembered approval.
    pub async fn clear_approval_cache(&self) -> Result<()> {
        if let Some(ref mut manager) = *self.tool_policy.lock().await {
            manager.clear_approval_cache().await
        } else {
            Err(anyhow!(ERR_POLICY_MANAGER_NOT_INITIALIZED))
        }
    }

    pub async fn matching_shell_approval_prefix(
        &self,
        command_words: &[String],
        scope_signature: &str,
    ) -> Option<String> {
        let mut guard = self.tool_policy.lock().await;
        guard.as_mut().and_then(|manager| {
            manager.prune_approval_cache();
            manager.matching_shell_approval_prefix(command_words, scope_signature)
        })
    }

    pub async fn get_tool_policy(&self, tool_name: &str) -> ToolPolicy {
        self.tool_policy
            .lock()
            .await
            .as_ref()
            .map(|tp| tp.get_policy(tool_name))
            .unwrap_or(ToolPolicy::Allow)
    }

    pub async fn enable_full_auto_permission(
        &self,
        allowed_tools: &[String],
        available_tools: &[String],
        session_tools_config: SessionToolsConfig,
    ) {
        let mut normalized: FxHashSet<String> = FxHashSet::default();
        let wildcard = allowed_tools.iter().any(|tool| tool.trim() == tools::WILDCARD_ALL);
        if wildcard {
            for tool in available_tools {
                normalized.insert(tool.to_owned());
            }
        } else {
            for tool in allowed_tools {
                let trimmed = tool.trim();
                if !trimmed.is_empty() {
                    normalized.insert(trimmed.to_owned());
                }
            }
        }

        *self.full_auto_allowlist.lock().await = Some(normalized);
        *self.full_auto_catalogue_config.lock().await = wildcard.then_some(session_tools_config);
    }

    pub async fn disable_full_auto_permission(&self) {
        *self.full_auto_allowlist.lock().await = None;
        *self.full_auto_catalogue_config.lock().await = None;
    }

    pub async fn full_auto_catalogue_config(&self) -> Option<SessionToolsConfig> {
        self.full_auto_catalogue_config.lock().await.clone()
    }

    pub fn full_auto_catalogue_lifecycle(&self) -> Arc<Mutex<()>> {
        Arc::clone(&self.full_auto_catalogue_lifecycle)
    }

    pub(crate) fn tool_policy_arc(&self) -> Arc<Mutex<Option<ToolPolicyManager>>> {
        Arc::clone(&self.tool_policy)
    }

    #[cfg(test)]
    pub(super) fn full_auto_catalogue_test_hooks(&self) -> Arc<PolicyCatalogueTestHooks> {
        Arc::clone(&self.full_auto_catalogue_test_hooks)
    }

    pub async fn refresh_full_auto_catalogue(
        &self,
        session_tools_config: &SessionToolsConfig,
        available_tools: &[String],
    ) {
        if self.full_auto_catalogue_config.lock().await.as_ref() != Some(session_tools_config) {
            return;
        }

        *self.full_auto_allowlist.lock().await = Some(available_tools.iter().map(|tool| tool.to_owned()).collect());
    }

    pub async fn current_full_auto_allowlist(&self) -> Option<Vec<String>> {
        self.full_auto_allowlist.lock().await.as_ref().map(|set| {
            let mut items: Vec<String> = set.iter().cloned().collect();
            items.sort();
            items
        })
    }

    /// Full-auto allow-list that bounds delegated children. `None` when no
    /// allow-list is enforced or it came from the `*` wildcard: a wildcard
    /// means unrestricted, not "the catalog as it was at enable time".
    pub async fn delegation_tool_ceiling(&self) -> Option<Vec<String>> {
        if self.full_auto_catalogue_config.lock().await.is_some() {
            return None;
        }
        self.current_full_auto_allowlist().await
    }

    pub async fn is_allowed_in_full_auto(&self, name: &str) -> bool {
        if tools::is_workflow_coordination_tool(name) {
            return true;
        }
        self.full_auto_allowlist
            .lock()
            .await
            .as_ref()
            .map(|allowlist| allowlist.contains(name))
            .unwrap_or(true)
    }

    pub async fn is_denied_in_full_auto(&self, name: &str) -> bool {
        let allowlist = self.full_auto_allowlist.lock().await;
        if let Some(allowlist) = &*allowlist {
            if tools::is_workflow_coordination_tool(name) {
                return false;
            }
            !allowlist.contains(name)
        } else {
            false
        }
    }

    pub async fn evaluate_tool_policy(
        &self,
        name: &str,
        safe_mode_prompt: bool,
        default_permission: ToolPolicy,
    ) -> Result<ToolPermissionDecision> {
        let normalized = name;

        if self.requires_safe_mode_prompt(safe_mode_prompt) {
            tracing::debug!("Tool '{}' requires prompt in safe mode (tools_policy)", normalized);
            return Ok(ToolPermissionDecision::Prompt);
        }

        let allowlist = self.full_auto_allowlist.lock().await;
        let has_allowlist = allowlist.is_some();
        if let Some(allowlist) = &*allowlist
            && !allowlist.contains(normalized)
            && !tools::is_workflow_coordination_tool(normalized)
        {
            return Ok(ToolPermissionDecision::Deny);
        }
        drop(allowlist);

        // Session agent overlay: safe mode and the full-auto membership gate
        // above stay authoritative; an explicit persisted Deny still wins
        // inside the overlay decision itself.
        if let Some(decision) = self.runtime_overlay_decision(normalized).await {
            return Ok(decision);
        }

        if has_allowlist {
            if let Some(policy_manager) = self.tool_policy.lock().await.as_mut() {
                match policy_manager.get_policy(normalized) {
                    ToolPolicy::Deny => return Ok(ToolPermissionDecision::Deny),
                    ToolPolicy::Allow => return Ok(ToolPermissionDecision::Allow),
                    ToolPolicy::Prompt => {
                        return Ok(ToolPermissionDecision::Prompt);
                    }
                }
            }

            return Ok(ToolPermissionDecision::Allow);
        }

        if let Some(policy_manager) = self.tool_policy.lock().await.as_mut() {
            match policy_manager.get_policy(normalized) {
                ToolPolicy::Allow => Ok(ToolPermissionDecision::Allow),
                ToolPolicy::Deny => Ok(ToolPermissionDecision::Deny),
                ToolPolicy::Prompt => {
                    if Self::should_auto_approve_by_risk(normalized)
                        || ToolPolicyManager::is_auto_allow_tool(normalized)
                    {
                        policy_manager.set_policy(normalized, ToolPolicy::Allow).await?;
                        Ok(ToolPermissionDecision::Allow)
                    } else {
                        Ok(ToolPermissionDecision::Prompt)
                    }
                }
            }
        } else {
            Ok(match default_permission {
                ToolPolicy::Allow => ToolPermissionDecision::Allow,
                ToolPolicy::Deny => ToolPermissionDecision::Deny,
                ToolPolicy::Prompt => ToolPermissionDecision::Prompt,
            })
        }
    }

    /// Determine if a tool should be auto-approved based on risk level
    /// Low-risk read-only tools are auto-approved to reduce approval friction
    fn should_auto_approve_by_risk(tool_name: &str) -> bool {
        let mut ctx = ToolRiskContext::new(tool_name.to_string(), ToolSource::Internal, WorkspaceTrust::Trusted);
        // Reflect outbound network access in the score so network tools are not
        // silently auto-approved. Without this, the trusted-workspace risk
        // reduction can drop a network tool below the low-risk threshold and
        // bypass human-in-the-loop approval.
        if ToolRiskScorer::is_network_tool(tool_name) {
            ctx = ctx.accesses_network();
        }
        let risk = ToolRiskScorer::calculate_risk(&ctx);
        // Auto-approve only low-risk tools
        matches!(risk, RiskLevel::Low)
    }

    pub async fn take_preapproved(&self, name: &str) -> bool {
        let mut preapproved = self.preapproved_tools.lock().await;
        let was_preapproved = match preapproved.get_mut(name) {
            Some(count) if *count > 0 => {
                *count -= 1;
                true
            }
            _ => false,
        };
        if was_preapproved && preapproved.get(name).is_some_and(|count| *count == 0) {
            preapproved.remove(name);
        }
        tracing::trace!(
            "take_preapproved: tool='{}', was_preapproved={}, remaining={:?}",
            name,
            was_preapproved,
            *preapproved
        );
        was_preapproved
    }

    pub async fn preapprove(&self, name: &str) {
        let mut preapproved = self.preapproved_tools.lock().await;
        let count = preapproved.entry(name.to_owned()).or_default();
        *count = count.saturating_add(1);
        tracing::trace!("preapprove: tool='{}', preapproved_tools={:?}", name, *preapproved);
    }

    async fn revoke_preapprovals(&self, name: &str) {
        let mut preapproved = self.preapproved_tools.lock().await;
        preapproved.remove(name);
        tracing::trace!(tool = %name, "Revoked pending one-shot approvals after restrictive policy change");
    }

    async fn revoke_all_preapprovals(&self) {
        let mut preapproved = self.preapproved_tools.lock().await;
        preapproved.clear();
        tracing::trace!("Revoked pending one-shot approvals after policy manager replacement");
    }

    pub async fn should_execute_tool(&self, name: &str) -> Result<ToolExecutionDecision> {
        let full_auto_workflow_tool =
            tools::is_workflow_coordination_tool(name) && self.full_auto_allowlist.lock().await.is_some();
        if let Some(policy_manager) = self.tool_policy.lock().await.as_mut() {
            // Full-auto exempts workflow-coordination tools from the
            // allow-list; they must not then fall to an unanswerable Prompt
            // (headless runs have no permission handler). `agent` children are
            // capped by the parent tool ceiling. An explicit Deny still wins.
            if full_auto_workflow_tool && policy_manager.get_policy(name) != ToolPolicy::Deny {
                return Ok(ToolExecutionDecision::Allowed);
            }
            policy_manager.should_execute_tool(name).await
        } else {
            Ok(ToolExecutionDecision::Allowed)
        }
    }

    pub async fn update_mcp_tools(
        &self,
        mcp_tool_index: &hashbrown::HashMap<String, Vec<String>>,
    ) -> Result<Option<McpAllowListConfig>> {
        if let Some(policy_manager) = self.tool_policy.lock().await.as_mut() {
            policy_manager.update_mcp_tools(mcp_tool_index).await?;
            return Ok(Some(policy_manager.mcp_allowlist().clone()));
        }
        Ok(None)
    }

    pub async fn persist_mcp_tool_policy(&self, provider: &str, tool_name: &str, policy: ToolPolicy) -> Result<()> {
        if let Some(manager) = self.tool_policy.lock().await.as_mut() {
            manager.set_mcp_tool_policy(provider, tool_name, policy).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
