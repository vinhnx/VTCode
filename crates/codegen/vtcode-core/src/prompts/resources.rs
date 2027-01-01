//! Shared prompt resource discovery for system prompt layers and prompt templates.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Deserialize;
use tokio::fs;
use tracing::warn;
use vtcode_commons::VtCodePaths;

use super::resource_cache::{ResourceCache, fingerprint_files, fingerprint_markdown_directories};

const PROMPTS_DIR: &str = ".vtcode/prompts";
const TEMPLATES_DIR: &str = "templates";
const SYSTEM_PROMPT_FILENAME: &str = "system.md";
const APPEND_SYSTEM_PROMPT_FILENAME: &str = "append-system.md";

static SYSTEM_PROMPT_LAYERS_CACHE: OnceLock<ResourceCache<PromptResourceCacheKey, SystemPromptLayers>> =
    OnceLock::new();
static PROMPT_TEMPLATES_CACHE: OnceLock<ResourceCache<PromptResourceCacheKey, Vec<PromptTemplate>>> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptTemplate {
    pub name: String,
    pub description: String,
    pub body: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemPromptLayers {
    pub(crate) override_body: Option<String>,
    pub(crate) append_bodies: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
enum PromptResourceScope {
    User,
    Workspace,
}

#[derive(Debug, Clone)]
struct PromptResourceOptions<'a> {
    workspace_root: &'a Path,
    home_dir: Option<PathBuf>,
    /// Explicit system prompt override file (`--system-prompt-file`); highest
    /// precedence when present.
    system_prompt_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct PromptTemplateFrontmatter {
    description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PromptResourceCacheKey {
    workspace_root: PathBuf,
    home_dir: Option<PathBuf>,
    system_prompt_file: Option<PathBuf>,
}

impl PromptResourceCacheKey {
    fn new(options: &PromptResourceOptions<'_>) -> Self {
        Self {
            workspace_root: normalize_cache_path(options.workspace_root),
            home_dir: options.home_dir.as_deref().map(normalize_cache_path),
            system_prompt_file: options.system_prompt_file.as_deref().map(normalize_cache_path),
        }
    }
}

fn normalize_cache_path(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub(crate) fn user_prompts_dir(home: &Path) -> PathBuf {
    if dirs::home_dir().as_deref() == Some(home)
        && let Ok(paths) = VtCodePaths::resolve()
        && let Ok(prompt_dir) = paths.config_path("prompts")
    {
        return prompt_dir;
    }
    home.join(PROMPTS_DIR)
}

pub async fn resolve_system_prompt_layers(workspace_root: &Path) -> SystemPromptLayers {
    resolve_system_prompt_layers_with_options(PromptResourceOptions::new(workspace_root)).await
}

/// Resolve system prompt layers with an explicit override file
/// (`--system-prompt-file` / `agent.system_prompt_file`). When the file
/// exists, its contents become the override body, taking precedence over
/// workspace and user `SYSTEM.md` files.
pub(crate) async fn resolve_system_prompt_layers_with_file(
    workspace_root: &Path,
    system_prompt_file: Option<&Path>,
) -> SystemPromptLayers {
    let mut options = PromptResourceOptions::new(workspace_root);
    options.system_prompt_file = system_prompt_file.map(Path::to_path_buf);
    resolve_system_prompt_layers_with_options(options).await
}

pub async fn discover_prompt_templates(workspace_root: &Path) -> Vec<PromptTemplate> {
    discover_prompt_templates_with_options(PromptResourceOptions::new(workspace_root)).await
}

pub async fn find_prompt_template(workspace_root: &Path, name: &str) -> Option<PromptTemplate> {
    let normalized = name.trim();
    if normalized.is_empty() {
        return None;
    }

    find_prompt_template_with_options(PromptResourceOptions::new(workspace_root), normalized).await
}

impl SystemPromptLayers {
    /// Override body that reaches the final prompt: trimmed and non-empty.
    fn effective_override_body(&self) -> Option<&str> {
        self.override_body.as_deref().map(str::trim).filter(|body| !body.is_empty())
    }

    /// Append bodies that reach the final prompt: trimmed, non-empty, in order.
    fn effective_append_bodies(&self) -> impl Iterator<Item = &str> {
        self.append_bodies
            .iter()
            .map(|body| body.trim())
            .filter(|body| !body.is_empty())
    }

    /// Exact layer text spliced into the composed prompt: the effective
    /// override (if any) plus every effective append body, joined the way
    /// [`apply_system_prompt_layers`] splices them. Empty when no layer file
    /// contributes. Token accounting measures this string so the figure tracks
    /// what the model sees, modulo separators and later identity substitutions.
    pub(crate) fn applied_text(&self) -> String {
        let mut text = String::new();
        let bodies = self.effective_override_body().into_iter().chain(self.effective_append_bodies());
        for body in bodies {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(body);
        }
        text
    }
}

pub(crate) fn apply_system_prompt_layers(base_prompt: &str, layers: &SystemPromptLayers) -> String {
    let mut prompt = String::new();

    if let Some(override_body) = layers.effective_override_body() {
        prompt.push_str(override_body);
    } else {
        prompt.push_str(base_prompt);
    }

    for append_body in layers.effective_append_bodies() {
        if !prompt.is_empty() {
            prompt.push_str("\n\n");
        }
        prompt.push_str(append_body);
    }

    prompt
}

pub fn expand_prompt_template(body: &str, args: &[String]) -> String {
    let joined_args = args.join(" ");
    let mut expanded = String::with_capacity(body.len() + joined_args.len());
    let chars: Vec<char> = body.chars().collect();
    let mut index = 0;

    while index < chars.len() {
        if chars[index] != '$' {
            expanded.push(chars[index]);
            index += 1;
            continue;
        }

        if index + 1 >= chars.len() {
            expanded.push('$');
            index += 1;
            continue;
        }

        match chars[index + 1] {
            '@' => {
                expanded.push_str(&joined_args);
                index += 2;
            }
            'A' => {
                const ARGUMENTS_TOKEN: &str = "ARGUMENTS";
                let remaining: String = chars[index + 1..].iter().collect();
                if remaining.starts_with(ARGUMENTS_TOKEN) {
                    expanded.push_str(&joined_args);
                    index += ARGUMENTS_TOKEN.chars().count() + 1;
                } else {
                    expanded.push('$');
                    index += 1;
                }
            }
            digit if digit.is_ascii_digit() => {
                let mut cursor = index + 1;
                while cursor < chars.len() && chars[cursor].is_ascii_digit() {
                    cursor += 1;
                }
                let ordinal: String = chars[index + 1..cursor].iter().collect();
                let replacement = ordinal
                    .parse::<usize>()
                    .ok()
                    .and_then(|value| value.checked_sub(1))
                    .and_then(|position| args.get(position))
                    .map(String::as_str)
                    .unwrap_or("");
                expanded.push_str(replacement);
                index = cursor;
            }
            _ => {
                expanded.push('$');
                index += 1;
            }
        }
    }

    expanded
}

impl<'a> PromptResourceOptions<'a> {
    fn new(workspace_root: &'a Path) -> Self {
        #[cfg(test)]
        let home_dir = None;

        #[cfg(not(test))]
        let home_dir = dirs::home_dir();

        Self { workspace_root, home_dir, system_prompt_file: None }
    }
}

/// Every file that can contribute a layer, present or not.
fn system_prompt_sources(options: &PromptResourceOptions<'_>) -> Vec<PathBuf> {
    let prompt_dirs = options
        .home_dir
        .as_deref()
        .map(user_prompts_dir)
        .into_iter()
        .chain([options.workspace_root.join(PROMPTS_DIR)]);
    prompt_dirs
        .flat_map(|directory| [SYSTEM_PROMPT_FILENAME, APPEND_SYSTEM_PROMPT_FILENAME].map(|name| directory.join(name)))
        .chain(options.system_prompt_file.clone())
        .collect()
}

async fn resolve_system_prompt_layers_with_options(options: PromptResourceOptions<'_>) -> SystemPromptLayers {
    let cache = SYSTEM_PROMPT_LAYERS_CACHE.get_or_init(ResourceCache::default);
    let cache_key = PromptResourceCacheKey::new(&options);
    let sources = system_prompt_sources(&options);
    // Taken before loading, so an edit during the load invalidates the entry.
    let fingerprint = fingerprint_files(&sources.iter().map(PathBuf::as_path).collect::<Vec<_>>());
    if let Some(cached) = cache.get_if_unchanged(&cache_key, &fingerprint) {
        return cached.as_ref().clone();
    }

    let layers = resolve_system_prompt_layers_uncached(&options).await;
    cache.insert(cache_key, layers.clone(), fingerprint);
    layers
}

async fn resolve_system_prompt_layers_uncached(options: &PromptResourceOptions<'_>) -> SystemPromptLayers {
    let mut layers = SystemPromptLayers::default();

    let user_system_path = options
        .home_dir
        .as_ref()
        .map(|home| user_prompts_dir(home).join(SYSTEM_PROMPT_FILENAME));
    let workspace_system_path = options.workspace_root.join(PROMPTS_DIR).join(SYSTEM_PROMPT_FILENAME);

    if let Some(path) = user_system_path.as_ref() {
        layers.override_body = read_optional_markdown(path).await;
    }

    if let Some(workspace_override) = read_optional_markdown(&workspace_system_path).await {
        layers.override_body = Some(workspace_override);
    }

    // Explicit `--system-prompt-file` wins over both SYSTEM.md layers.
    if let Some(path) = options.system_prompt_file.as_deref()
        && let Some(contents) = read_optional_markdown(path).await
    {
        layers.override_body = Some(contents);
    }

    if let Some(path) = options
        .home_dir
        .as_ref()
        .map(|home| user_prompts_dir(home).join(APPEND_SYSTEM_PROMPT_FILENAME))
        && let Some(contents) = read_optional_markdown(&path).await
    {
        layers.append_bodies.push(contents);
    }

    let workspace_append = options.workspace_root.join(PROMPTS_DIR).join(APPEND_SYSTEM_PROMPT_FILENAME);
    if let Some(contents) = read_optional_markdown(&workspace_append).await {
        layers.append_bodies.push(contents);
    }

    layers
}

async fn discover_prompt_templates_with_options(options: PromptResourceOptions<'_>) -> Vec<PromptTemplate> {
    let cache = PROMPT_TEMPLATES_CACHE.get_or_init(ResourceCache::default);
    let cache_key = PromptResourceCacheKey::new(&options);
    let directories: Vec<PathBuf> = options
        .home_dir
        .as_deref()
        .map(user_prompts_dir)
        .into_iter()
        .chain([options.workspace_root.join(PROMPTS_DIR)])
        .map(|directory| directory.join(TEMPLATES_DIR))
        .collect();
    // Taken before loading, so an edit during the load invalidates the entry.
    let fingerprint = fingerprint_markdown_directories(&directories.iter().map(PathBuf::as_path).collect::<Vec<_>>());
    if let Some(cached) = cache.get_if_unchanged(&cache_key, &fingerprint) {
        return cached.as_ref().clone();
    }

    let templates = discover_prompt_templates_uncached(&options).await;
    cache.insert(cache_key, templates.clone(), fingerprint);
    templates
}

async fn discover_prompt_templates_uncached(options: &PromptResourceOptions<'_>) -> Vec<PromptTemplate> {
    let mut discovered = BTreeMap::new();

    if let Some(home) = options.home_dir.as_deref() {
        let user_templates = user_prompts_dir(home).join(TEMPLATES_DIR);
        merge_prompt_templates(&mut discovered, &user_templates, PromptResourceScope::User).await;
    }

    let workspace_templates = options.workspace_root.join(PROMPTS_DIR).join(TEMPLATES_DIR);
    merge_prompt_templates(&mut discovered, &workspace_templates, PromptResourceScope::Workspace).await;

    discovered.into_values().collect()
}

async fn find_prompt_template_with_options(options: PromptResourceOptions<'_>, name: &str) -> Option<PromptTemplate> {
    if !is_safe_template_name(name) {
        return None;
    }

    discover_prompt_templates_with_options(options)
        .await
        .into_iter()
        .find(|template| template.name == name)
}

async fn merge_prompt_templates(
    discovered: &mut BTreeMap<String, PromptTemplate>,
    directory: &Path,
    scope: PromptResourceScope,
) {
    let Ok(mut entries) = fs::read_dir(directory).await else {
        return;
    };

    let mut markdown_files = Vec::new();
    loop {
        match entries.next_entry().await {
            Ok(Some(entry)) => {
                let path = entry.path();
                if path.extension().and_then(|ext| ext.to_str()) == Some("md") {
                    markdown_files.push(path);
                }
            }
            Ok(None) => break,
            Err(err) => {
                warn!("failed to read prompt templates directory {}: {}", directory.display(), err);
                break;
            }
        }
    }

    markdown_files.sort();

    for path in markdown_files {
        let Some(name) = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::trim)
            .filter(|stem| !stem.is_empty())
            .map(str::to_string)
        else {
            continue;
        };

        match load_prompt_template(&path, name.clone()).await {
            Some(template) => {
                if matches!(scope, PromptResourceScope::Workspace) {
                    discovered.insert(name, template);
                } else {
                    discovered.entry(name).or_insert(template);
                }
            }
            None => continue,
        }
    }
}

async fn load_prompt_template(path: &Path, name: String) -> Option<PromptTemplate> {
    let raw = read_optional_markdown(path).await?;
    let normalized = normalize_newlines(&raw);
    let (frontmatter, body) = parse_frontmatter(&normalized);
    let description = frontmatter
        .description
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| derive_template_description(&body, &name));

    Some(PromptTemplate {
        name,
        description,
        body: body.trim().to_string(),
        path: path.to_path_buf(),
    })
}

async fn read_optional_markdown(path: &Path) -> Option<String> {
    match fs::read_to_string(path).await {
        Ok(contents) => Some(contents),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            warn!("failed to read prompt resource {}: {}", path.display(), err);
            None
        }
    }
}

fn parse_frontmatter(content: &str) -> (PromptTemplateFrontmatter, String) {
    if !content.starts_with("---\n") {
        return (PromptTemplateFrontmatter::default(), content.to_string());
    }

    let Some(frontmatter_end) = content[4..].find("\n---\n").map(|idx| idx + 4) else {
        return (PromptTemplateFrontmatter::default(), content.to_string());
    };

    let yaml = &content[4..frontmatter_end];
    let body_start = frontmatter_end + 5;
    let body = if body_start < content.len() {
        content[body_start..].to_string()
    } else {
        String::new()
    };

    let metadata = match serde_saphyr::from_str::<PromptTemplateFrontmatter>(yaml.trim()) {
        Ok(value) => value,
        Err(err) => {
            warn!("failed to parse prompt template frontmatter: {}", err);
            PromptTemplateFrontmatter::default()
        }
    };

    (metadata, body)
}

fn derive_template_description(body: &str, name: &str) -> String {
    for line in body.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        if let Some(heading) = line.strip_prefix('#') {
            let trimmed = heading.trim_start_matches('#').trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        return line.to_string();
    }

    format!("Prompt template `{name}`")
}

fn normalize_newlines(content: &str) -> String {
    content.replace("\r\n", "\n")
}

fn is_safe_template_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && !name.contains('\\') && !name.contains("..")
}

#[cfg(test)]
mod tests;
