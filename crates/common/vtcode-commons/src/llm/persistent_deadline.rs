use serde::{Deserialize, Serialize};

/// A persistent-reasoning deadline reported by the provider via a
/// `reasoning_deadline` timing item: the absolute UTC cutoff at which the
/// current persistent window ends (`cutoff_unix_secs`), plus the server
/// activation reason (`activated`, `turn_start`, `updated`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PersistentDeadline {
    pub cutoff_unix_secs: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

impl PersistentDeadline {
    /// Whole seconds left until the cutoff at `now_unix_secs` (negative
    /// once the deadline has passed).
    #[must_use]
    pub(crate) const fn remaining_secs(&self, now_unix_secs: i64) -> i64 {
        self.cutoff_unix_secs - now_unix_secs
    }

    /// Short human label for status surfaces, e.g. `23h41m left`,
    /// `41m left`, or `deadline passed`.
    #[must_use]
    pub fn remaining_label(&self, now_unix_secs: i64) -> String {
        let remaining = self.remaining_secs(now_unix_secs);
        if remaining <= 0 {
            return "deadline passed".to_string();
        }
        let hours = remaining / 3600;
        let minutes = (remaining % 3600) / 60;
        if hours >= 24 {
            format!("{}d{}h left", hours / 24, hours % 24)
        } else if hours > 0 {
            format!("{hours}h{minutes:02}m left")
        } else if minutes > 0 {
            format!("{minutes}m left")
        } else {
            "under a minute left".to_string()
        }
    }

    /// Extract the last `reasoning_deadline` item from raw Responses output
    /// items. Items with an unparseable deadline are skipped.
    #[must_use]
    pub fn from_output_items(items: &[serde_json::Value]) -> Option<Self> {
        items.iter().filter_map(Self::from_item).next_back()
    }

    /// Extract the deadline carried in a response's serialized reasoning
    /// details (the Responses parser preserves timing items there).
    #[must_use]
    pub fn from_reasoning_details(details: &[String]) -> Option<Self> {
        let items: Vec<serde_json::Value> = details.iter().filter_map(|text| serde_json::from_str(text).ok()).collect();
        Self::from_output_items(&items)
    }

    fn from_item(item: &serde_json::Value) -> Option<Self> {
        if item.get("type").and_then(serde_json::Value::as_str) != Some("reasoning_deadline") {
            return None;
        }
        let deadline = item.get("deadline").and_then(serde_json::Value::as_str)?;
        let parsed = chrono::DateTime::parse_from_rfc3339(deadline).ok()?;
        Some(Self {
            cutoff_unix_secs: parsed.timestamp(),
            reason: item
                .get("reason")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string(),
        })
    }
}
