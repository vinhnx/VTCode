use crate::loader::layers::ConfigLayerMetadata;
use hashbrown::HashMap;

/// Recursively merge two TOML values.
///
/// If both values are tables, they are merged recursively.
/// Otherwise, the `overlay` value replaces the `base` value.
pub fn merge_toml_values(base: &mut toml::Value, overlay: &toml::Value) {
    match (base, overlay) {
        (toml::Value::Table(base_table), toml::Value::Table(overlay_table)) => {
            for (key, value) in overlay_table {
                if let Some(base_value) = base_table.get_mut(key) {
                    merge_toml_values(base_value, value);
                } else {
                    base_table.insert(key.clone(), value.clone());
                }
            }
        }
        (base, overlay) => {
            *base = overlay.clone();
        }
    }
}

/// Recursively merge two TOML values and record which layer last wrote each path.
pub fn merge_toml_values_with_origins(
    base: &mut toml::Value,
    overlay: &toml::Value,
    origins: &mut HashMap<String, ConfigLayerMetadata>,
    layer: &ConfigLayerMetadata,
) {
    merge_with_origins(base, overlay, "", origins, layer);
}

fn merge_with_origins(
    base: &mut toml::Value,
    overlay: &toml::Value,
    path: &str,
    origins: &mut HashMap<String, ConfigLayerMetadata>,
    layer: &ConfigLayerMetadata,
) {
    match (base, overlay) {
        (toml::Value::Table(base_table), toml::Value::Table(overlay_table)) => {
            for (key, value) in overlay_table {
                let child_path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };

                if let Some(base_value) = base_table.get_mut(key) {
                    if base_value.is_table() && value.is_table() {
                        merge_with_origins(base_value, value, &child_path, origins, layer);
                    } else {
                        *base_value = value.clone();
                        assign_origins(value, &child_path, origins, layer);
                    }
                } else {
                    base_table.insert(key.clone(), value.clone());
                    assign_origins(value, &child_path, origins, layer);
                }
            }
        }
        (base, overlay) => {
            *base = overlay.clone();
            if !path.is_empty() {
                assign_origins(overlay, path, origins, layer);
            }
        }
    }
}

fn assign_origins(
    value: &toml::Value,
    path: &str,
    origins: &mut HashMap<String, ConfigLayerMetadata>,
    layer: &ConfigLayerMetadata,
) {
    match value {
        toml::Value::Table(table) => {
            for (key, child) in table {
                let child_path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                assign_origins(child, &child_path, origins, layer);
            }
        }
        _ => {
            origins.insert(path.to_string(), layer.clone());
        }
    }
}

/// Promote legacy top-level `default_provider` / `default_model` keys into the
/// canonical `[agent]` table within a single layer value.
///
/// Older global files (and hand-edited configs) use bare
/// `default_provider = "ollama"` / `default_model = "..."` at the document
/// root. `VTCodeConfig` only deserializes `agent.provider` /
/// `agent.default_model`, so without this promotion those keys are silently
/// dropped and the runtime falls back to the compiled-in default.
/// The promotion is per-layer so normal layer precedence still applies: an
/// explicit `[agent] provider` in the same file wins over its own top-level
/// alias, and higher-precedence layers win over lower ones.
pub(crate) fn normalize_legacy_top_level_provider_aliases(value: &mut toml::Value) {
    promote_legacy_provider_aliases(value, "agent", "provider");
}

/// Copy bare root `default_provider` / `default_model` keys into `[section]`
/// as `provider_key` / `default_model`. Keys the section already has win.
pub fn promote_legacy_provider_aliases(value: &mut toml::Value, section: &str, provider_key: &str) {
    let Some(table) = value.as_table_mut() else {
        return;
    };
    let aliases: Vec<(&str, String)> = [("default_provider", provider_key), ("default_model", "default_model")]
        .into_iter()
        .filter_map(|(alias, key)| {
            let text = table.get(alias)?.as_str()?.trim();
            (!text.is_empty()).then(|| (key, text.to_owned()))
        })
        .collect();
    if aliases.is_empty() {
        return;
    }
    let entry = table
        .entry(section.to_string())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    if let Some(section) = entry.as_table_mut() {
        for (key, text) in aliases {
            section.entry(key.to_string()).or_insert(toml::Value::String(text));
        }
    }
}
