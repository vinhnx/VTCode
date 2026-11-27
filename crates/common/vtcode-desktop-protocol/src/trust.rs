//! Typed workspace-trust wire DTOs shared by Desktop and the local service.

use serde::{Deserialize, Serialize};

/// Upper bound on trust entries sent to the GUI in one snapshot.
pub const MAX_WORKSPACE_TRUST_ENTRIES: usize = 64;
/// Upper bound on one canonical workspace key carried over the wire.
pub const MAX_WORKSPACE_TRUST_KEY_LEN: usize = 1024;

/// Trust level recorded in the shared CLI trust store.
///
/// Wire values match the CLI config representation, so a level written by one
/// side reads back identically on the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceTrustLevelWire {
    /// Normal policy: safe-mode prompts are still enforced.
    ToolsPolicy,
    /// Unattended execution: safe-mode prompts no longer gate trusted actions.
    FullAuto,
}

/// One persisted trust entry, with its canonical store key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTrustEntryWire {
    /// Canonical workspace path used as the store key.
    pub workspace: String,
    /// Recorded trust level.
    pub level: WorkspaceTrustLevelWire,
    /// Unix timestamp when trust was granted.
    pub trusted_at: u64,
}

/// Authoritative trust state for the service's active workspace.
///
/// A missing level means restricted: no trust entry is recorded, so full-auto
/// runs and WebMCP turns remain unavailable and safe-mode prompts are enforced.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTrustSnapshot {
    /// Trust level recorded for the active workspace, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<WorkspaceTrustLevelWire>,
    /// Bounded, path-ordered list of all persisted trust entries.
    #[serde(default)]
    pub entries: Vec<WorkspaceTrustEntryWire>,
}

impl WorkspaceTrustSnapshot {
    /// Whether the active workspace is restricted (no trust entry recorded).
    pub fn is_restricted(&self) -> bool {
        self.current.is_none()
    }

    /// Whether the active workspace has been granted full-auto trust.
    pub fn is_full_auto(&self) -> bool {
        self.current == Some(WorkspaceTrustLevelWire::FullAuto)
    }
}

/// One trust grant or revocation requested by the GUI.
///
/// The service targets its own active workspace when `workspace` is absent;
/// a supplied key is matched against existing entries only and is never
/// interpreted as a filesystem path. `None` level revokes trust; `Some(level)`
/// grants it. `confirmed` is a one-shot attestation from the checkbox-gated
/// consent surface and is required for any grant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTrustUpdateParams {
    /// Exact canonical store key to change, or the service workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// Level to grant; absent means revoke the entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<WorkspaceTrustLevelWire>,
    /// One-shot consent attestation; grants are rejected without it.
    #[serde(default)]
    pub confirmed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_level_wire_values_match_cli_config() {
        assert_eq!(
            serde_json::to_string(&WorkspaceTrustLevelWire::ToolsPolicy).expect("serialize"),
            "\"tools_policy\""
        );
        assert_eq!(serde_json::to_string(&WorkspaceTrustLevelWire::FullAuto).expect("serialize"), "\"full_auto\"");
    }

    #[test]
    fn absent_snapshot_is_fail_closed_restricted() {
        let snapshot: WorkspaceTrustSnapshot = serde_json::from_str("{}").expect("missing fields default");
        assert!(snapshot.is_restricted());
        assert!(!snapshot.is_full_auto());
        assert!(snapshot.entries.is_empty());
    }

    #[test]
    fn update_params_round_trip_with_optional_level() {
        let params = WorkspaceTrustUpdateParams {
            workspace: Some("/tmp/example".to_owned()),
            level: None,
            confirmed: true,
        };
        let json = serde_json::to_value(&params).expect("serialize");
        assert_eq!(json["workspace"], "/tmp/example");
        assert!(json.get("level").is_none(), "revoke omits the level");
        let decoded: WorkspaceTrustUpdateParams = serde_json::from_value(json).expect("decode");
        assert_eq!(decoded, params);
    }
}
