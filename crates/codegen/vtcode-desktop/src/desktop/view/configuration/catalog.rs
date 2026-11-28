//! CLI config catalog projection: grouping, paging, cache, icons, deep-link
//! target resolution, palette groups, and per-setting value state. Pure
//! functions over the settings snapshot; no view state.

use super::*;

pub(in crate::desktop::view) fn config_target_label(target: protocol::ConfigTarget) -> String {
    match target {
        protocol::ConfigTarget::User => rust_i18n::t!("app.configuration.target_user").to_string(),
        protocol::ConfigTarget::Workspace => rust_i18n::t!("app.configuration.target_workspace").to_string(),
        protocol::ConfigTarget::Project => rust_i18n::t!("app.configuration.target_project").to_string(),
    }
}

/// Curated CLI `/config` group, defaulting to the shared advanced bucket.
pub(in crate::desktop::view) fn config_group_name(setting: &protocol::ConfigSetting) -> &str {
    setting.group.as_deref().unwrap_or("Advanced settings")
}

/// Catalog rows rendered per group before the "Show more" control. The
/// catalog holds ~900 settings, so an unbounded group would build thousands
/// of elements per render; paging keeps every frame under a fixed budget.
/// Twenty rows cover roughly two viewports while keeping frames cheap.
pub(in crate::desktop::view) const CONFIG_GROUP_PAGE_SIZE: usize = 20;

/// One filtered catalog group. Snapshot indices keep the cache small and let
/// render borrow current values without cloning settings.
#[derive(Clone, Debug, Default)]
pub(in crate::desktop::view) struct ConfigCatalogGroup {
    pub(in crate::desktop::view) name: String,
    pub(in crate::desktop::view) description: Option<String>,
    pub(in crate::desktop::view) indices: Vec<usize>,
}

/// Memoized catalog grouping for one snapshot epoch plus search query.
/// Rebuilt by `refresh_config_catalog` on every snapshot/query change so
/// render skips the O(settings) scan on unrelated updates (hover, focus,
/// target switches, editor open/close).
#[derive(Clone, Debug, Default)]
pub(in crate::desktop::view) struct ConfigCatalogCache {
    pub(in crate::desktop::view) query: String,
    pub(in crate::desktop::view) epoch: u64,
    pub(in crate::desktop::view) groups: Vec<ConfigCatalogGroup>,
    pub(in crate::desktop::view) total: usize,
    pub(in crate::desktop::view) editable_total: usize,
    pub(in crate::desktop::view) visible_count: usize,
}

impl ConfigCatalogCache {
    pub(in crate::desktop::view) fn is_fresh(&self, query: &str, epoch: u64) -> bool {
        self.epoch == epoch && self.query == query
    }

    pub(in crate::desktop::view) fn group(&self, name: &str) -> Option<&ConfigCatalogGroup> {
        self.groups.iter().find(|group| group.name == name)
    }
}

/// Pure grouping pass: filter by query, bucket by group name in catalog
/// order, and precompute the header counts. Shared by the cache refresh and
/// render's cold-start fallback so there is a single grouping code path.
/// The corpus must be fresh for `snapshot`/`epoch`; a stale entry falls back
/// to a direct match so grouping stays total.
pub(in crate::desktop::view) fn build_config_catalog_cache(
    snapshot: &protocol::ConfigSettingsSnapshot,
    corpus: &ConfigSearchCorpus,
    query: &str,
    epoch: u64,
) -> ConfigCatalogCache {
    debug_assert!(corpus.is_fresh(snapshot, epoch), "config search corpus must match the snapshot it filters");
    let terms = config_search_terms(query);
    let mut grouped = std::collections::BTreeMap::<&str, Vec<usize>>::new();
    for (index, setting) in snapshot.settings.iter().enumerate() {
        let matched = match corpus.haystacks.get(index) {
            Some(haystack) => terms.is_empty() || haystack_matches_terms(haystack, &terms),
            None => setting_matches_query(setting, &terms),
        };
        if matched {
            grouped.entry(config_group_name(setting)).or_default().push(index);
        }
    }
    let mut groups = Vec::with_capacity(grouped.len());
    let mut visible_count = 0;
    for (name, indices) in grouped {
        visible_count += indices.len();
        let description = indices
            .iter()
            .filter_map(|index| snapshot.settings.get(*index))
            .find_map(|setting| setting.group_description.clone());
        groups.push(ConfigCatalogGroup { name: name.to_owned(), description, indices });
    }
    let editable_total = snapshot.settings.iter().filter(|setting| setting.editable).count();
    ConfigCatalogCache {
        query: query.to_owned(),
        epoch,
        groups,
        total: snapshot.settings.len(),
        editable_total,
        visible_count,
    }
}

/// Rail icon per catalog group. Unknown groups (CLI additions, test fixtures)
/// fall back to a neutral glyph so the rail never breaks.
pub(in crate::desktop::view) fn config_group_icon(group: &str) -> UiIcon {
    if group == curated::CURATED_GROUP_NAME {
        return UiIcon::Named(IconName::House);
    }
    match group {
        "Model & Provider" => UiIcon::BrandV,
        "Agent & Automation" => UiIcon::Named(IconName::RefreshCw),
        "Approvals & Security" => UiIcon::Named(IconName::ShieldCheck),
        "Tools & Integrations" => UiIcon::Named(IconName::Wrench),
        "Context & Memory" => UiIcon::Named(IconName::FileText),
        "Interface & Terminal" => UiIcon::Named(IconName::Terminal),
        "Performance & Diagnostics" => UiIcon::Named(IconName::Activity),
        "Advanced settings" => UiIcon::Named(IconName::Settings2),
        _ => UiIcon::Named(IconName::Ellipsis),
    }
}

/// How a `/config <target>` deep link resolved against the loaded catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ConfigTargetResolution {
    /// An exact setting path: narrow the page to it within its group.
    Setting { group: String, path: String },
    /// An exact group name (case-insensitive): select the group.
    Group { name: String },
    /// Anything else: filter the catalog by it as a search query.
    Search { query: String },
}

pub(super) fn resolve_config_target(settings: &[protocol::ConfigSetting], target: &str) -> ConfigTargetResolution {
    let target = target.trim();
    if let Some(setting) = settings.iter().find(|setting| setting.path == target) {
        return ConfigTargetResolution::Setting {
            group: config_group_name(setting).to_owned(),
            path: setting.path.clone(),
        };
    }
    if let Some(name) = settings
        .iter()
        .map(config_group_name)
        .find(|name| name.eq_ignore_ascii_case(target))
    {
        return ConfigTargetResolution::Group { name: name.to_owned() };
    }
    ConfigTargetResolution::Search { query: target.to_owned() }
}

pub(in crate::desktop::view) fn config_palette_groups(
    snapshot: &protocol::ConfigSettingsSnapshot,
) -> Vec<(String, Vec<PaletteCommand>)> {
    let mut groups = std::collections::BTreeMap::<String, Vec<PaletteCommand>>::new();
    for setting in &snapshot.settings {
        if !setting.editable {
            continue;
        }
        let label = setting.label.as_deref().unwrap_or(&setting.path);
        let mut entry = command(label.to_string(), PaletteAction::EditConfigSetting(setting.path.clone()));
        let summary = if setting.value.is_null() {
            rust_i18n::t!(i18n::CONFIGURATION_UNSET).to_string()
        } else {
            value_summary(&setting.value)
        };
        let origin = setting.origin.as_deref().map_or(String::new(), |origin| {
            let layer = match origin {
                "user" => config_target_label(protocol::ConfigTarget::User),
                "workspace" => config_target_label(protocol::ConfigTarget::Workspace),
                "project" => config_target_label(protocol::ConfigTarget::Project),
                _ => origin.to_string(),
            };
            rust_i18n::t!(i18n::CONFIGURATION_ORIGIN_HINT, origin = layer.as_str()).to_string()
        });
        let action_hint = setting.value.as_bool().map_or_else(String::new, |value| {
            if value {
                rust_i18n::t!("app.configuration.click_turn_off").to_string()
            } else {
                rust_i18n::t!("app.configuration.click_turn_on").to_string()
            }
        });
        let description = setting.description.as_deref().unwrap_or_default();
        let default = setting
            .default_value
            .as_deref()
            .map_or(String::new(), |value| rust_i18n::t!(i18n::CONFIGURATION_DEFAULT_HINT, value = value).to_string());
        let options = if setting.options.is_empty() {
            String::new()
        } else {
            let joined = setting.options.join(", ");
            rust_i18n::t!("app.configuration.options_hint", options = joined.as_str()).to_string()
        };
        entry.description = Some(format!("{summary}{origin}{action_hint} · {description}{default}{options}").into());
        entry.keywords = vec![setting.path.clone(), summary];
        entry.keywords.extend(setting.options.iter().cloned());
        if let Some(origin) = setting.origin.as_ref() {
            entry.keywords.push(origin.clone());
        }
        if let Some(default) = setting.default_value.as_ref() {
            entry.keywords.push(default.clone());
        }
        if let Some(description) = setting.description.as_ref() {
            entry.keywords.push(description.clone());
        }
        let group = config_group_name(setting).to_owned();
        groups.entry(group).or_default().push(entry);
    }
    groups.into_iter().collect()
}

/// Applied-state of one catalog value, driving row emphasis: overridden
/// values read semibold, effective defaults regular, unset muted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop::view) enum ConfigValueState {
    Unset,
    Default,
    Overridden,
}

/// Classify a setting by provenance first, documented default second. A layer
/// origin always means explicitly applied; without one, the value is at
/// default only when no default is documented or it matches the documented
/// JSON (with a plain-string fallback for unquoted documented strings).
pub(in crate::desktop::view) fn config_value_state(setting: &protocol::ConfigSetting) -> ConfigValueState {
    if setting.value.is_null() {
        return ConfigValueState::Unset;
    }
    if setting.origin.as_deref().is_some_and(|origin| !origin.trim().is_empty()) {
        return ConfigValueState::Overridden;
    }
    let at_default = setting.default_value.as_deref().is_none_or(|default| {
        serde_json::from_str::<Value>(default).is_ok_and(|parsed| parsed == setting.value)
            || matches!(&setting.value, Value::String(current) if current == default)
    });
    if at_default {
        ConfigValueState::Default
    } else {
        ConfigValueState::Overridden
    }
}

/// Provenance line shared by catalog and curated rows: the dotted path plus
/// the origin and documented-default hints, so both surfaces name the same
/// tier markers for one setting.
pub(in crate::desktop::view) fn config_setting_meta(setting: &protocol::ConfigSetting) -> String {
    let mut meta = setting.path.clone();
    if let Some(origin) = setting.origin.as_deref() {
        meta.push_str(rust_i18n::t!(i18n::CONFIGURATION_ORIGIN_HINT, origin = origin).as_ref());
    }
    if let Some(default) = setting.default_value.as_deref() {
        meta.push_str(rust_i18n::t!(i18n::CONFIGURATION_DEFAULT_HINT, value = default).as_ref());
    }
    meta
}
