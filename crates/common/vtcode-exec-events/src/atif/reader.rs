//! Lenient ATIF format detection (v1.x JSON vs v2.0 NDJSON).
//!
//! Implements the normative 4-step detection order from the ATIF v2.0
//! migration spec plus the Universal Reader leniency rules VT Code needs
//! today: dispatch on line 1 (never the file extension), skip unknown
//! record types, and accept numbers or decimal strings for integers.
//! Full strict validation stays with external conformance tooling.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use serde_json::Value;

/// Detected on-disk ATIF format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DetectedFormat {
    /// v2.0 `document_type: "trajectories"` NDJSON.
    V2Trajectories,
    /// v2.0 `document_type: "events"` NDJSON (or headerless event stream).
    V2Events,
    /// Minified single-document v1.x JSON (`ATIF-v1.*`).
    V1Json,
    /// Unrecognized; callers should treat the content as unusable.
    Unknown,
}

/// Classify one document from its first line, per the migration spec order:
/// `type == "meta"`, then `schema_version` `ATIF-v1*`, then `type == "event"`.
fn detect_format(first_line: &str) -> DetectedFormat {
    let Ok(value) = serde_json::from_str::<Value>(first_line.trim()) else {
        return DetectedFormat::Unknown;
    };
    let Some(object) = value.as_object() else {
        return DetectedFormat::Unknown;
    };
    let record_type = object.get("type").and_then(Value::as_str);
    if record_type == Some("meta") {
        return match object
            .get("meta")
            .and_then(|meta| meta.get("document_type"))
            .and_then(Value::as_str)
        {
            Some("events") => DetectedFormat::V2Events,
            _ => DetectedFormat::V2Trajectories,
        };
    }
    let schema_version = object.get("schema_version").and_then(Value::as_str).unwrap_or_default();
    if schema_version.starts_with("ATIF-v1") {
        return DetectedFormat::V1Json;
    }
    if record_type == Some("event") {
        return DetectedFormat::V2Events;
    }
    DetectedFormat::Unknown
}

/// Lenient integer read: JSON number or decimal string (`"1200"`), matching
/// the protojson `int64` quoting the spec tells readers to accept.
pub fn lenient_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|text| text.trim().parse::<u64>().ok()))
}

fn line_has_step_or_event(line: &str, format: DetectedFormat) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return false;
    };
    let record_type = value.get("type").and_then(Value::as_str);
    match format {
        DetectedFormat::V2Trajectories => record_type == Some("step"),
        DetectedFormat::V2Events => record_type == Some("event"),
        _ => false,
    }
}

/// True when the content already holds at least one step (v1/v2 trajectories)
/// or event (v2 events). Pretty-printed v1 JSON that fails first-line
/// detection falls back to a whole-document parse.
pub(crate) fn content_has_steps(content: &str) -> bool {
    let mut lines = content.lines();
    let Some(first) = lines.next() else {
        return false;
    };
    match detect_format(first) {
        DetectedFormat::V2Trajectories | DetectedFormat::V2Events => {
            let format = detect_format(first);
            line_has_step_or_event(first, format) || lines.any(|line| line_has_step_or_event(line, format))
        }
        DetectedFormat::V1Json => v1_steps_nonempty(first),
        DetectedFormat::Unknown => serde_json::from_str::<Value>(content).is_ok_and(|value| v1_value_has_steps(&value)),
    }
}

fn v1_steps_nonempty(first_line: &str) -> bool {
    serde_json::from_str::<Value>(first_line).is_ok_and(|value| v1_value_has_steps(&value))
}

fn v1_value_has_steps(value: &Value) -> bool {
    value
        .get("steps")
        .and_then(Value::as_array)
        .is_some_and(|steps| !steps.is_empty())
}

/// Streaming probe used by the exporter overwrite guard: reads line by line
/// for NDJSON and only materializes a v1 document when detected.
pub fn path_has_steps(path: &Path) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let mut reader = BufReader::new(file);
    let mut first = String::new();
    if reader.read_line(&mut first).unwrap_or(0) == 0 {
        return false;
    }
    match detect_format(&first) {
        DetectedFormat::V2Trajectories | DetectedFormat::V2Events => {
            let format = detect_format(&first);
            if line_has_step_or_event(&first, format) {
                return true;
            }
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => return false,
                    Ok(_) => {
                        if line_has_step_or_event(&line, format) {
                            return true;
                        }
                    }
                }
            }
        }
        DetectedFormat::V1Json => v1_steps_nonempty(&first),
        DetectedFormat::Unknown => {
            // Pretty-printed single JSON: fall back to the whole file.
            std::fs::read_to_string(path).is_ok_and(|content| content_has_steps(&content))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_order_meta_then_v1_then_event() {
        let meta = r#"{"type":"meta","meta":{"schema_version":"ATIF-v2.0","document_type":"events"}}"#;
        assert_eq!(detect_format(meta), DetectedFormat::V2Events);
        let meta_traj = r#"{"type":"meta","meta":{"schema_version":"ATIF-v2.0","document_type":"trajectories"}}"#;
        assert_eq!(detect_format(meta_traj), DetectedFormat::V2Trajectories);
        assert_eq!(detect_format(r#"{"schema_version":"ATIF-v1.4","steps":[]}"#), DetectedFormat::V1Json);
        assert_eq!(detect_format(r#"{"type":"event","event":{}}"#), DetectedFormat::V2Events);
        assert_eq!(detect_format("not json"), DetectedFormat::Unknown);
        assert_eq!(detect_format(r#"{"hello":1}"#), DetectedFormat::Unknown);
    }

    #[test]
    fn lenient_u64_accepts_numbers_and_decimal_strings() {
        assert_eq!(lenient_u64(&serde_json::json!(1200)), Some(1200));
        assert_eq!(lenient_u64(&serde_json::json!("1200")), Some(1200));
        assert_eq!(lenient_u64(&serde_json::json!(" 42 ")), Some(42));
        assert_eq!(lenient_u64(&serde_json::json!("12.5")), None);
        assert_eq!(lenient_u64(&serde_json::json!(true)), None);
    }

    #[test]
    fn content_probe_sees_both_formats_and_skips_unknown_records() {
        let v2 = concat!(
            "{\"type\":\"meta\",\"meta\":{\"schema_version\":\"ATIF-v2.0\",\"document_type\":\"trajectories\"}}\n",
            "{\"type\":\"future_record\",\"x\":1}\n",
            "{\"type\":\"step\",\"step\":{\"step_id\":1}}\n",
        );
        assert!(content_has_steps(v2), "unknown record types are skipped, steps still found");

        let v2_empty =
            "{\"type\":\"meta\",\"meta\":{\"schema_version\":\"ATIF-v2.0\",\"document_type\":\"trajectories\"}}\n";
        assert!(!content_has_steps(v2_empty));

        let v1 = r#"{"schema_version":"ATIF-v1.4","steps":[{"step_id":1}]}"#;
        assert!(content_has_steps(v1));
        assert!(!content_has_steps(r#"{"schema_version":"ATIF-v1.4","steps":[]}"#));
        assert!(!content_has_steps("{not json"));
        assert!(!content_has_steps(""));
    }
}
