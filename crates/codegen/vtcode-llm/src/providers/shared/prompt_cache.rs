//! Stable prompt-prefix splitting and session cache lineage.

/// Whole-line section headers that start provider-uncached dynamic suffix
/// content. Single source of truth lives in `vtcode-config`
/// (`constants::prompt_cache`); the wire split and the vtcode-core stable
/// hash both read it so cache identity cannot diverge from the wire.
/// Prompt-caching discipline: static content first, dynamic last.
pub(crate) use vtcode_config::constants::prompt_cache::DYNAMIC_PROMPT_SECTION_HEADERS;

/// Split prompt text at the earliest dynamic section header.
///
/// Returns `(stable, dynamic)`: `stable` is the cacheable prefix (trimmed,
/// possibly empty when the text starts with a dynamic header), `dynamic` is
/// `None` when no header matches. Whole-line match semantics mirror the
/// Anthropic wire split and the core stable hash.
pub(crate) fn split_dynamic_prompt_suffix(text: &str) -> (String, Option<String>) {
    let mut offset = 0usize;
    let mut split_at = None;
    for line in text.split_inclusive('\n') {
        let line_end = offset + line.len();
        let content_end = line_end.saturating_sub(usize::from(line.ends_with('\n')));
        if DYNAMIC_PROMPT_SECTION_HEADERS.contains(&text[offset..content_end].trim()) {
            split_at = Some(offset);
            break;
        }
        offset = line_end;
    }
    match split_at {
        None => (text.trim().to_string(), None),
        Some(at) => {
            let (stable, dynamic) = text.split_at(at);
            let stable = stable.trim().to_string();
            let dynamic = dynamic.trim_start_matches('\n').trim().to_string();
            (stable, (!dynamic.is_empty()).then_some(dynamic))
        }
    }
}

/// Stable session lineage from a VT Code `prompt_cache_key`.
///
/// Strips the `vtcode:{namespace}:` prefix for any provider namespace, plus any
/// residual `-{16 hex}` prefix-hash suffix, so cache-routing identity does not
/// rotate when the system prefix or tool catalog changes. Keys without a
/// two-segment `vtcode:` prefix pass through untouched. Blank keys yield `None`.
pub(crate) fn session_lineage_from_prompt_cache_key(prompt_cache_key: Option<&str>) -> Option<String> {
    let key = prompt_cache_key?.trim();
    if key.is_empty() {
        return None;
    }
    let id = key
        .strip_prefix("vtcode:")
        .and_then(|rest| rest.split_once(':').map(|(_, id)| id))
        .unwrap_or(key)
        .trim();
    let id = strip_prefix_hash_suffix(id);
    (!id.is_empty()).then(|| id.to_string())
}

/// Drop a trailing `-{16 hex}` suffix used by legacy cache-key assembly.
fn strip_prefix_hash_suffix(id: &str) -> &str {
    if let Some((head, tail)) = id.rsplit_once('-')
        && tail.len() == 16
        && tail.chars().all(|c| c.is_ascii_hexdigit())
    {
        return head;
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_prompt_split_cuts_at_earliest_header() {
        for header in DYNAMIC_PROMPT_SECTION_HEADERS {
            let (stable, dynamic) = split_dynamic_prompt_suffix(&format!("stable instructions\n{header}\n- detail: 1"));
            assert_eq!(stable, "stable instructions", "header must split: {header}");
            assert_eq!(
                dynamic.as_deref(),
                Some(format!("{header}\n- detail: 1").as_str()),
                "header line stays with the dynamic part: {header}"
            );
        }
    }

    #[test]
    fn dynamic_prompt_split_keeps_static_prompts_whole() {
        let (stable, dynamic) = split_dynamic_prompt_suffix("stable instructions\nno headers here");
        assert_eq!(stable, "stable instructions\nno headers here");
        assert_eq!(dynamic, None);
    }

    #[test]
    fn dynamic_prompt_split_keeps_environment_in_stable_prefix() {
        // Environment is segment-frozen by the system-prompt cache and rides
        // inside the stable prefix; only dynamic headers cut. This also
        // keeps caller-appended project instructions (after Environment)
        // inside the cached block.
        let text = "stable instructions\n## Environment\n- Date: 2026-01-01";
        let (stable, dynamic) = split_dynamic_prompt_suffix(text);
        assert_eq!(stable, text);
        assert_eq!(dynamic, None);

        // Combined contract: with a dynamic header after Environment, the
        // stable part ends after the environment lines, not before them.
        let text = "stable instructions\n## Environment\n- Date: 2026-01-01\n## Active Tools\n- guidance";
        let (stable, dynamic) = split_dynamic_prompt_suffix(text);
        assert_eq!(stable, "stable instructions\n## Environment\n- Date: 2026-01-01");
        assert_eq!(dynamic.as_deref(), Some("## Active Tools\n- guidance"));
    }

    #[test]
    fn dynamic_prompt_split_treats_body_mentions_as_stable() {
        // A header name inside a body line must not split: only whole lines count.
        let text = "stable instructions mentioning [Harness Limits] inline\nmore stable";
        let (stable, dynamic) = split_dynamic_prompt_suffix(text);
        assert_eq!(stable, text);
        assert_eq!(dynamic, None);
    }

    #[test]
    fn session_lineage_strips_namespaces_and_hex_suffix() {
        assert_eq!(
            session_lineage_from_prompt_cache_key(Some("vtcode:merge:lineage-abc")),
            Some("lineage-abc".to_string())
        );
        assert_eq!(
            session_lineage_from_prompt_cache_key(Some("vtcode:openai:lineage-abc-deadbeef01234567")),
            Some("lineage-abc".to_string())
        );
        assert_eq!(
            session_lineage_from_prompt_cache_key(Some("vtcode:openrouter:session-1")),
            Some("session-1".to_string())
        );
        assert_eq!(session_lineage_from_prompt_cache_key(Some("vtcode:xai:session-2")), Some("session-2".to_string()));
        assert_eq!(
            session_lineage_from_prompt_cache_key(Some("vtcode:merge-gateway:session-3")),
            Some("session-3".to_string())
        );
        // Future namespaces strip without code changes; single-segment keys pass through.
        assert_eq!(
            session_lineage_from_prompt_cache_key(Some("vtcode:future-prov:session-9")),
            Some("session-9".to_string())
        );
        assert_eq!(
            session_lineage_from_prompt_cache_key(Some("vtcode:lone-segment")),
            Some("vtcode:lone-segment".to_string())
        );
        assert_eq!(
            session_lineage_from_prompt_cache_key(Some("  vtcode:xai:padded-4  ")),
            Some("padded-4".to_string())
        );
        assert_eq!(session_lineage_from_prompt_cache_key(Some("  ")), None);
        assert_eq!(session_lineage_from_prompt_cache_key(None), None);
        assert_eq!(session_lineage_from_prompt_cache_key(Some("plain-id")), Some("plain-id".to_string()));
    }
}
