use hashbrown::HashMap;
/// ACP Permission caching - avoid re-prompting for same file in same session
///
/// Caches file-level permission grants so the agent doesn't repeatedly
/// ask the user for access to the same file during a single session.
///
/// This module uses a generic `PermissionCache<K>` to eliminate duplicate code
/// between file-based and tool-based permission caching.
use std::borrow::Borrow;
use std::hash::Hash;

/// Permission grant decision
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionGrant {
    /// Allow for this operation only
    Once,
    /// Allow for remainder of session
    Session,
    /// Allow permanently (stored to disk)
    Permanent,
    /// Explicitly denied by policy
    Denied,
    /// Temporary denial from execution failure (not policy-based)
    /// Should be invalidated on retry
    TemporaryDenial,
}

/// Generic permission cache that works for any hashable key type.
/// Eliminates duplication between file-based and tool-based caches.
#[derive(Debug)]
pub struct PermissionCache<K: Eq + Hash> {
    grants: HashMap<K, PermissionGrant>,
}

impl<K: Eq + Hash> PermissionCache<K> {
    /// Create new permission cache
    #[inline]
    pub fn new() -> Self {
        Self { grants: HashMap::new() }
    }

    /// Check if we have a cached permission for this key
    #[inline]
    pub fn get_permission<Q>(&self, key: &Q) -> Option<PermissionGrant>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.grants.get(key).copied()
    }

    /// Cache a permission grant
    #[inline]
    pub fn cache_grant(&mut self, key: K, grant: PermissionGrant) {
        self.grants.insert(key, grant);
    }

    /// Invalidate permission for a key
    #[inline]
    pub fn invalidate<Q>(&mut self, key: &Q)
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.grants.remove(key);
    }

    /// Clear all cached permissions
    #[cfg(test)]
    pub(crate) fn clear(&mut self) {
        self.grants.clear();
    }

    /// Check if key is denied by policy (not execution failure)
    #[inline]
    pub fn is_denied<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        matches!(self.grants.get(key), Some(PermissionGrant::Denied))
    }

    /// Check if we can use cached permission without prompting.
    ///
    /// `Once` grants are included so that a single user approval persists
    /// for the duration of the session — without this, every identical tool
    /// call would re-prompt even after the user already said "yes".
    #[inline]
    pub fn can_use_cached<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        matches!(
            self.grants.get(key),
            Some(
                PermissionGrant::Once | PermissionGrant::Session | PermissionGrant::Permanent | PermissionGrant::Denied
            )
        )
    }
}

impl<K: Eq + Hash> Default for PermissionCache<K> {
    fn default() -> Self {
        Self::new()
    }
}

/// Tool-level permission cache - caches approvals for tool execution
pub type ToolPermissionCache = PermissionCache<String>;

impl ToolPermissionCache {
    /// Cache a permission grant for a tool (accepts `impl Into<String>`)
    #[inline]
    pub fn cache_grant_tool(&mut self, tool_name: impl Into<String>, grant: PermissionGrant) {
        self.cache_grant(tool_name.into(), grant);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_temporary_denials_and_unknown_keys_prompt_again() {
        let mut cache = ToolPermissionCache::new();
        for (key, grant) in [
            ("once", PermissionGrant::Once),
            ("session", PermissionGrant::Session),
            ("permanent", PermissionGrant::Permanent),
            ("denied", PermissionGrant::Denied),
            ("temporary", PermissionGrant::TemporaryDenial),
        ] {
            cache.cache_grant_tool(key, grant);
        }

        for key in ["once", "session", "permanent", "denied"] {
            assert!(cache.can_use_cached(key), "{key}");
        }
        assert!(!cache.can_use_cached("temporary"));
        assert!(!cache.can_use_cached("unknown"));

        assert!(cache.is_denied("denied"));
        for key in ["once", "session", "permanent", "temporary", "unknown"] {
            assert!(!cache.is_denied(key), "{key}");
        }
    }

    #[test]
    fn invalidate_drops_one_key_and_clear_drops_all() {
        let mut cache = ToolPermissionCache::new();
        cache.cache_grant_tool("first", PermissionGrant::Session);
        cache.cache_grant_tool("second", PermissionGrant::Denied);
        cache.cache_grant_tool("third", PermissionGrant::Session);

        cache.invalidate("first");
        assert_eq!(cache.get_permission("first"), None);
        assert_eq!(cache.get_permission("second"), Some(PermissionGrant::Denied));

        cache.clear();
        assert_eq!(cache.get_permission("second"), None);
        assert_eq!(cache.get_permission("third"), None);
    }
}
