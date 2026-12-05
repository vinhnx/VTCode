//! JSON schemas for tools whose completed calls derive canonical thread items.
//!
//! `record_decision` becomes a `Decision` item and `message_user` a
//! `UserMessage` item. The core validators enforce the same bounds
//! independently, so a schema-bypassing call is still rejected.

use serde_json::{Value, json};

/// Wire schema for optional public decision recording.
pub fn record_decision_parameters() -> Value {
    json!({"type":"object","additionalProperties":false,"required":["summary","rationale"],"properties":{
        "summary":{"type":"string","minLength":1,"maxLength":240},
        "rationale":{"type":"string","minLength":1,"maxLength":1000},
        "alternatives":{"type":"array","maxItems":3,"items":{"type":"string","maxLength":1000}},
        "evidence_ids":{"type":"array","maxItems":8,"items":{"type":"string","minLength":1,"maxLength":240}}
    }})
}

/// Maximum characters in a `message_user` text body.
pub const MESSAGE_USER_MAX_TEXT_CHARS: usize = 8_000;

/// Wire schema for posting user-facing content to the conversation.
///
/// Bounds come from the `MESSAGE_USER_*` constants so the core validator,
/// which enforces them independently of this schema, cannot drift.
pub fn message_user_parameters() -> Value {
    json!({"type":"object","additionalProperties":false,"required":["text"],"properties":{
        "text":{"type":"string","minLength":1,"maxLength":MESSAGE_USER_MAX_TEXT_CHARS},
        "final":{"type":"boolean"}
    }})
}
