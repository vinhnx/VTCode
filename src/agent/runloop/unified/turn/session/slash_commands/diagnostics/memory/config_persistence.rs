use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use toml::Value as TomlValue;
use vtcode_core::config::current_config_defaults;
use vtcode_core::config::loader::ConfigManager;

use crate::agent::runloop::unified::palettes::refresh_runtime_config;

use super::super::super::config_toml::{edit_toml_value, ensure_child_table, preferred_workspace_config_path};
use super::Session;

const MEMORY: &[&str] = &["agent", "persistent_memory"];
const SMALL_MODEL: &[&str] = &["agent", "small_model"];

pub(crate) async fn persist_workspace_config_change<F>(s: &mut Session<'_>, update: F) -> Result<()>
where
    F: FnOnce(&mut toml::map::Map<String, TomlValue>) -> Result<()>,
{
    let manager =
        ConfigManager::load_from_workspace(&s.config.workspace).context("Failed to load VT Code configuration")?;
    let workspace_config_path = preferred_workspace_config_path(&manager, &s.config.workspace);
    edit_toml_value(&workspace_config_path, update)?;
    refresh_runtime_config(s).await
}

pub(super) async fn persist_user_directory_override(s: &mut Session<'_>, value: Option<String>) -> Result<()> {
    let manager =
        ConfigManager::load_from_workspace(&s.config.workspace).context("Failed to load VT Code configuration")?;
    let user_config_path = preferred_user_config_path(&manager).context("Could not resolve user config path")?;
    write_user_directory_override(&user_config_path, value)?;
    refresh_runtime_config(s).await
}

pub(super) fn write_user_directory_override(path: &Path, value: Option<String>) -> Result<()> {
    edit_toml_value(path, |root| {
        if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
            set_in(root, MEMORY, "directory_override", value);
            return Ok(());
        }
        // Drop the key, then the tables that it leaves empty.
        let agent = ensure_child_table(root, "agent");
        let memory = ensure_child_table(agent, "persistent_memory");
        memory.remove("directory_override");
        if memory.is_empty() {
            agent.remove("persistent_memory");
        }
        if agent.is_empty() {
            root.remove("agent");
        }
        Ok(())
    })
}

type Table = toml::map::Map<String, TomlValue>;

/// Set `key` in the table at `path`, creating the tables on the way.
fn set_in(root: &mut Table, path: &[&str], key: &str, value: impl Into<TomlValue>) {
    let table = path.iter().fold(root, |table, name| ensure_child_table(table, name));
    table.insert(key.to_string(), value.into());
}

fn set_limit_in(root: &mut Table, path: &[&str], key: &str, value: usize) -> Result<()> {
    let value = i64::try_from(value).with_context(|| format!("{key} is too large to persist"))?;
    set_in(root, path, key, value);
    Ok(())
}

pub(super) fn set_workspace_memory_enabled(root: &mut Table, value: bool) {
    set_in(root, &["features"], "memories", value);
    set_in(root, MEMORY, "enabled", value);
}

pub(super) fn set_workspace_memory_auto_write(root: &mut Table, value: bool) {
    set_in(root, MEMORY, "auto_write", value);
}

pub(super) fn set_workspace_memory_line_limit(root: &mut Table, value: usize) -> Result<()> {
    set_limit_in(root, MEMORY, "startup_line_limit", value)
}

pub(super) fn set_workspace_memory_byte_limit(root: &mut Table, value: usize) -> Result<()> {
    set_limit_in(root, MEMORY, "startup_byte_limit", value)
}

pub(super) fn set_workspace_instruction_import_depth(root: &mut Table, value: usize) -> Result<()> {
    set_limit_in(root, &["agent"], "instruction_import_max_depth", value)
}

pub(super) fn set_workspace_instruction_excludes(root: &mut Table, values: Vec<String>) {
    set_in(root, &["agent"], "instruction_excludes", values);
}

pub(super) fn set_workspace_small_model_for_memory(root: &mut Table, value: bool) {
    set_in(root, SMALL_MODEL, "use_for_memory", value);
}

pub(super) fn set_workspace_small_model_model(root: &mut Table, value: String) {
    set_in(root, SMALL_MODEL, "model", value);
}

pub(super) fn preferred_user_config_path(manager: &ConfigManager) -> Option<PathBuf> {
    manager.preferred_user_config_path().or_else(|| {
        current_config_defaults()
            .canonical_user_config_path(manager.config_file_name())
            .ok()
            .flatten()
    })
}

pub(super) fn parse_positive_usize(value: &str, label: &str) -> Result<usize> {
    let parsed = value
        .trim()
        .parse::<usize>()
        .with_context(|| format!("Failed to parse {label}"))?;
    if parsed == 0 {
        bail!("{label} must be greater than 0");
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn write_user_directory_override_removes_empty_file() {
        let temp = tempdir().expect("tempdir");
        let path = temp.path().join("config.toml");

        write_user_directory_override(&path, Some("/tmp/memory".to_string())).expect("write");
        assert!(path.exists());

        write_user_directory_override(&path, None).expect("clear");
        assert!(!path.exists());
    }

    #[test]
    fn workspace_memory_settings_preserve_unrelated_keys() {
        let temp = tempdir().expect("tempdir");
        let path = temp.path().join("vtcode.toml");
        std::fs::write(&path, "[agent]\ntheme = \"ciapre\"\n[agent.small_model]\nmodel = \"gpt-5-mini\"\n")
            .expect("seed config");

        edit_toml_value(&path, |root_table| {
            set_workspace_memory_enabled(root_table, false);
            set_workspace_memory_auto_write(root_table, false);
            set_workspace_memory_line_limit(root_table, 111).expect("line limit");
            set_workspace_memory_byte_limit(root_table, 222).expect("byte limit");
            set_workspace_instruction_import_depth(root_table, 7).expect("import depth");
            set_workspace_instruction_excludes(root_table, vec!["**/other-team/.vtcode/rules/**".to_string()]);
            set_workspace_small_model_for_memory(root_table, false);
            Ok(())
        })
        .expect("save config");

        let saved: TomlValue =
            toml::from_str(&std::fs::read_to_string(&path).expect("read config")).expect("parse config");
        let agent = saved.get("agent").and_then(TomlValue::as_table).expect("agent table");
        assert_eq!(agent.get("theme").and_then(TomlValue::as_str), Some("ciapre"));
        assert!(agent.get("provider").is_none());
        assert_eq!(agent.get("instruction_import_max_depth").and_then(TomlValue::as_integer), Some(7));
        assert_eq!(agent.get("instruction_excludes").and_then(TomlValue::as_array).map(Vec::len), Some(1));

        let memory = agent
            .get("persistent_memory")
            .and_then(TomlValue::as_table)
            .expect("persistent memory table");
        assert_eq!(memory.get("enabled").and_then(TomlValue::as_bool), Some(false));
        assert_eq!(memory.get("auto_write").and_then(TomlValue::as_bool), Some(false));
        assert_eq!(memory.get("startup_line_limit").and_then(TomlValue::as_integer), Some(111));
        assert_eq!(memory.get("startup_byte_limit").and_then(TomlValue::as_integer), Some(222));

        let small_model = agent
            .get("small_model")
            .and_then(TomlValue::as_table)
            .expect("small model table");
        assert_eq!(small_model.get("model").and_then(TomlValue::as_str), Some("gpt-5-mini"));
        assert_eq!(small_model.get("use_for_memory").and_then(TomlValue::as_bool), Some(false));
    }

    #[test]
    fn user_directory_override_preserves_comments_and_unrelated_values() {
        let temp = tempdir().expect("tempdir");
        let path = temp.path().join("vtcode.toml");
        std::fs::write(&path, "# my header\n\n[agent]\n# theme note\ntheme = \"ciapre\"\n").expect("seed config");

        write_user_directory_override(&path, Some("/tmp/mem".to_string())).expect("write override");

        let saved = std::fs::read_to_string(&path).expect("read saved config");
        assert!(saved.contains("# my header"), "lost header comment:\n{saved}");
        assert!(saved.contains("# theme note"), "lost field comment:\n{saved}");
        assert!(saved.contains("theme = \"ciapre\""), "lost unrelated value:\n{saved}");
        assert!(saved.contains("directory_override = \"/tmp/mem\""), "new value missing:\n{saved}");
    }

    #[test]
    fn workspace_memory_settings_preserve_comments_and_key_order() {
        let temp = tempdir().expect("tempdir");
        let path = temp.path().join("vtcode.toml");
        std::fs::write(
            &path,
            "# my config\n\n[agent]\n# keep this theme\ntheme = \"ciapre\"\n\n[ui]\n# display note\ntool_display_mode = \"compact\"\n",
        )
        .expect("seed config");

        edit_toml_value(&path, |root_table| {
            set_workspace_memory_enabled(root_table, false);
            Ok(())
        })
        .expect("save config");

        let saved = std::fs::read_to_string(&path).expect("read saved config");
        assert!(saved.contains("# my config"), "lost header comment:\n{saved}");
        assert!(saved.contains("# keep this theme"), "lost field comment:\n{saved}");
        assert!(saved.contains("# display note"), "lost section comment:\n{saved}");
        assert!(saved.contains("theme = \"ciapre\""), "lost unrelated setting:\n{saved}");
        assert!(saved.contains("tool_display_mode = \"compact\""), "lost unrelated table:\n{saved}");
        assert!(saved.contains("enabled = false"), "new setting missing:\n{saved}");
        let agent = saved.find("[agent]").expect("agent table");
        let ui = saved.find("[ui]").expect("ui table");
        assert!(agent < ui, "key order changed:\n{saved}");
    }
}
