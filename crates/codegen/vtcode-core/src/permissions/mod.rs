use glob::Pattern;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tracing::warn;
use url::Url;

use crate::config::PermissionsConfig;
use crate::config::constants::tools;
use crate::sandboxing::PROTECTED_WRITABLE_ROOT_DIR_NAMES;
use crate::tools::command_args;
use crate::tools::mcp::{MCP_QUALIFIED_TOOL_PREFIX, legacy_mcp_tool_name, parse_canonical_mcp_tool_name};
use crate::tools::tool_intent;
use vtcode_config::core::permissions::{AgentPermissionsConfig, PermissionDefault, normalize_permission_rule};

mod broad_rules;
mod invalid_rules;
use broad_rules::{command_is_broad_code_execution, is_broad_code_execution_allow_rule};
pub use invalid_rules::invalid_permission_rules;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "permission decisions must be enforced"]
pub enum PermissionRuleDecision {
    Allow,
    Auto,
    Ask,
    Deny,
    NoMatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "permission decisions must be enforced"]
pub enum ResolvedPermissionDecision {
    Allow,
    Auto,
    Ask,
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PermissionRuleMatches {
    pub deny: bool,
    pub ask: bool,
    pub(crate) auto: bool,
    pub allow: bool,
}

impl PermissionRuleMatches {
    /// Converts these matches into a single [`PermissionRuleDecision`] using deny > ask > auto > allow precedence.
    #[cfg(test)]
    pub(crate) const fn decision(self) -> PermissionRuleDecision {
        if self.deny {
            PermissionRuleDecision::Deny
        } else if self.ask {
            PermissionRuleDecision::Ask
        } else if self.auto {
            PermissionRuleDecision::Auto
        } else if self.allow {
            PermissionRuleDecision::Allow
        } else {
            PermissionRuleDecision::NoMatch
        }
    }
}

/// Categorizes a permission request by the type of operation being performed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionRequestKind {
    /// A shell command execution request.
    Bash { command: String },
    /// A file read request targeting the given paths.
    Read { paths: Vec<PathBuf> },
    /// A file edit request targeting the given paths.
    Edit { paths: Vec<PathBuf> },
    /// A file write/create/delete request targeting the given paths.
    Write { paths: Vec<PathBuf> },
    /// A web fetch request targeting the given domains.
    WebFetch { domains: Vec<String> },
    /// An MCP tool invocation for the given server and tool.
    Mcp { server: String, tool: String },
    /// A tool call that does not fit the categories above.
    Other,
}

/// A fully described permission request carrying the tool name, operation kind,
/// and any protected-path metadata needed for prompting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionRequest {
    /// Exact (normalized) tool name that originated this request.
    pub(crate) exact_tool_name: String,
    /// Categorized operation kind for rule matching.
    pub kind: PermissionRequestKind,
    /// Whether this request mutates a file via a builtin file tool.
    pub builtin_file_mutation: bool,
    /// Paths within protected directories (`.git`, `.vtcode`, etc.) that require extra confirmation.
    pub protected_write_paths: Vec<PathBuf>,
}

impl PermissionRequest {
    /// Returns `true` if this request targets one or more protected write paths.
    pub fn requires_protected_write_prompt(&self) -> bool {
        !self.protected_write_paths.is_empty()
    }
}

/// Constructs a [`PermissionRequest`] from a normalized tool name and its arguments.
pub fn build_permission_request(
    workspace_root: &Path,
    current_dir: &Path,
    normalized_tool_name: &str,
    tool_args: Option<&Value>,
) -> PermissionRequest {
    let kind = build_request_kind(workspace_root, current_dir, normalized_tool_name, tool_args);
    let protected_write_paths = protected_write_paths(workspace_root, &kind);
    let builtin_file_mutation =
        matches!(kind, PermissionRequestKind::Edit { .. } | PermissionRequestKind::Write { .. });

    PermissionRequest {
        exact_tool_name: normalized_tool_name.to_string(),
        kind,
        builtin_file_mutation,
        protected_write_paths,
    }
}

/// Build representative permission requests for advertised tool availability.
///
/// Runtime dispatch still evaluates the concrete call arguments. Advertisement cannot know future
/// arguments, so multi-action tools include each category they can expose and callers should treat
/// any denied representative request as a reason not to grant provider-native availability.
pub fn build_advertised_permission_requests(
    workspace_root: &Path,
    current_dir: &Path,
    normalized_tool_name: &str,
) -> Vec<PermissionRequest> {
    let representative_args = advertised_permission_args(normalized_tool_name);
    if representative_args.is_empty() {
        return vec![build_permission_request(
            workspace_root,
            current_dir,
            normalized_tool_name,
            None,
        )];
    }

    representative_args
        .iter()
        .map(|args| build_permission_request(workspace_root, current_dir, normalized_tool_name, Some(args)))
        .collect()
}

/// Evaluates a permission request against the global permission configuration and
/// returns which rule tiers matched.
pub fn evaluate_permissions(
    config: &PermissionsConfig,
    workspace_root: &Path,
    current_dir: &Path,
    request: &PermissionRequest,
) -> PermissionRuleMatches {
    let evaluator = PermissionRuleSet::from_global_config(config, workspace_root, current_dir);
    evaluator.evaluate_matches(request)
}

/// Evaluates a permission request against an agent's permission configuration,
/// returning the resolved decision using the agent's default when no rule matches.
pub fn evaluate_agent_permissions(
    agent_permissions: &AgentPermissionsConfig,
    workspace_root: &Path,
    current_dir: &Path,
    request: &PermissionRequest,
) -> ResolvedPermissionDecision {
    let evaluator =
        PermissionRuleSet::from_agent_config(agent_permissions, workspace_root, current_dir, false, request);
    evaluator.resolve(request, agent_permissions.default)
}

/// Evaluates a permission request by combining global and agent-level rules.
/// Global deny is a hard ceiling; global ask forces a prompt unless the agent denies.
/// When the active agent defaults to `auto` and `permissions.auto.drop_broad_allow_rules` is enabled,
/// broad code-execution allow rules are ignored so shell and delegation calls still reach classifier review.
pub fn evaluate_effective_permissions(
    global_config: &PermissionsConfig,
    agent_permissions: &AgentPermissionsConfig,
    workspace_root: &Path,
    current_dir: &Path,
    request: &PermissionRequest,
) -> ResolvedPermissionDecision {
    let global = PermissionRuleSet::from_global_config(global_config, workspace_root, current_dir);
    let global_matches = global.evaluate_matches(request);
    if global_matches.deny {
        return ResolvedPermissionDecision::Deny;
    }

    let drop_broad_allow_rules =
        agent_permissions.default == PermissionDefault::Auto && global_config.auto_permission.drop_broad_allow_rules;
    let agent = PermissionRuleSet::from_agent_config(
        agent_permissions,
        workspace_root,
        current_dir,
        drop_broad_allow_rules,
        request,
    );
    let agent_decision = agent.resolve(request, agent_permissions.default);
    if global_matches.ask && agent_decision != ResolvedPermissionDecision::Deny {
        return ResolvedPermissionDecision::Ask;
    }

    agent_decision
}

struct PermissionRuleSet {
    deny: Vec<CompiledPermissionRule>,
    ask: Vec<CompiledPermissionRule>,
    auto: Vec<CompiledPermissionRule>,
    allow: Vec<CompiledPermissionRule>,
}

impl PermissionRuleSet {
    fn from_global_config(config: &PermissionsConfig, workspace_root: &Path, current_dir: &Path) -> Self {
        Self {
            deny: compile_rules(&config.deny, workspace_root, current_dir),
            ask: compile_rules(&config.ask, workspace_root, current_dir),
            auto: Vec::new(),
            allow: compile_rules(&config.allow, workspace_root, current_dir),
        }
    }

    fn from_agent_config(
        config: &AgentPermissionsConfig,
        workspace_root: &Path,
        current_dir: &Path,
        drop_broad_allow_rules: bool,
        request: &PermissionRequest,
    ) -> Self {
        let drop_allow_bucket = drop_broad_allow_rules
            && matches!(&request.kind, PermissionRequestKind::Bash { command } if command_is_broad_code_execution(command));
        Self {
            deny: compile_rules(&config.deny, workspace_root, current_dir),
            ask: compile_rules(&config.ask, workspace_root, current_dir),
            auto: compile_rules(&config.auto, workspace_root, current_dir),
            allow: if drop_allow_bucket {
                Vec::new()
            } else if drop_broad_allow_rules {
                compile_rules_filtered(&config.allow, workspace_root, current_dir, |rule| {
                    !is_broad_code_execution_allow_rule(rule)
                })
            } else {
                compile_rules(&config.allow, workspace_root, current_dir)
            },
        }
    }

    fn evaluate_matches(&self, request: &PermissionRequest) -> PermissionRuleMatches {
        PermissionRuleMatches {
            deny: self.deny.iter().any(|rule| rule.matches(request)),
            ask: self.ask.iter().any(|rule| rule.matches(request)),
            auto: self.auto.iter().any(|rule| rule.matches(request)),
            allow: self.allow.iter().any(|rule| rule.matches(request)),
        }
    }

    fn resolve(&self, request: &PermissionRequest, default: PermissionDefault) -> ResolvedPermissionDecision {
        let matches = self.evaluate_matches(request);
        if matches.deny {
            ResolvedPermissionDecision::Deny
        } else if matches.ask {
            ResolvedPermissionDecision::Ask
        } else if matches.auto {
            ResolvedPermissionDecision::Auto
        } else if matches.allow {
            ResolvedPermissionDecision::Allow
        } else {
            default.into()
        }
    }
}

impl From<PermissionDefault> for ResolvedPermissionDecision {
    fn from(default: PermissionDefault) -> Self {
        match default {
            PermissionDefault::Ask => Self::Ask,
            PermissionDefault::Allow => Self::Allow,
            PermissionDefault::Auto => Self::Auto,
            PermissionDefault::Deny => Self::Deny,
        }
    }
}

fn compile_rules(rules: &[String], workspace_root: &Path, current_dir: &Path) -> Vec<CompiledPermissionRule> {
    compile_rules_filtered(rules, workspace_root, current_dir, |_| true)
}

fn compile_rules_filtered<F>(
    rules: &[String],
    workspace_root: &Path,
    current_dir: &Path,
    keep: F,
) -> Vec<CompiledPermissionRule>
where
    F: Fn(&str) -> bool,
{
    rules
        .iter()
        .filter(|rule| keep(rule))
        .filter_map(|rule| {
            let compiled = CompiledPermissionRule::compile(rule, workspace_root, current_dir);
            if compiled.is_none() {
                // A rule that compiles to nothing silently enforces nothing;
                // say so loudly, since a typo here usually means a missing deny.
                warn!("Ignoring unparseable permission rule: {rule}");
            }
            compiled
        })
        .collect()
}

#[derive(Debug)]
enum CompiledPermissionRule {
    Bash(Option<Pattern>),
    Read(Option<PathRuleMatcher>),
    Edit(Option<PathRuleMatcher>),
    Write(Option<PathRuleMatcher>),
    WebFetchAll,
    WebFetchDomain(String),
    McpServer(String),
    McpWildcard(String),
    McpTool { server: String, tool: String },
    ExactTool(String),
}

impl CompiledPermissionRule {
    fn compile(raw: &str, workspace_root: &Path, current_dir: &Path) -> Option<Self> {
        let rule = normalize_permission_rule(raw);
        let rule = rule.trim();
        if rule.is_empty() {
            return None;
        }

        if rule.eq_ignore_ascii_case("bash") || rule.eq_ignore_ascii_case("bash(*)") {
            return Some(Self::Bash(None));
        }
        if let Some(specifier) = parse_tool_specifier(rule, "bash") {
            return compile_bash_rule(specifier).map(Self::Bash);
        }

        if rule.eq_ignore_ascii_case("read") || rule.eq_ignore_ascii_case("read(*)") {
            return Some(Self::Read(None));
        }
        if let Some(specifier) = parse_tool_specifier(rule, "read") {
            return PathRuleMatcher::compile(specifier, workspace_root, current_dir)
                .map(Some)
                .map(Self::Read);
        }

        if rule.eq_ignore_ascii_case("edit") || rule.eq_ignore_ascii_case("edit(*)") {
            return Some(Self::Edit(None));
        }
        if let Some(specifier) = parse_tool_specifier(rule, "edit") {
            return PathRuleMatcher::compile(specifier, workspace_root, current_dir)
                .map(Some)
                .map(Self::Edit);
        }

        if rule.eq_ignore_ascii_case("write") || rule.eq_ignore_ascii_case("write(*)") {
            return Some(Self::Write(None));
        }
        if let Some(specifier) = parse_tool_specifier(rule, "write") {
            return PathRuleMatcher::compile(specifier, workspace_root, current_dir)
                .map(Some)
                .map(Self::Write);
        }

        if rule.eq_ignore_ascii_case("webfetch") || rule.eq_ignore_ascii_case("webfetch(*)") {
            return Some(Self::WebFetchAll);
        }
        if let Some(specifier) = parse_tool_specifier(rule, "webfetch") {
            let domain = specifier.strip_prefix("domain:")?.trim().to_ascii_lowercase();
            if domain.is_empty() {
                return None;
            }
            return Some(Self::WebFetchDomain(domain));
        }

        if let Some(server) = rule.strip_prefix(MCP_QUALIFIED_TOOL_PREFIX) {
            if let Some((server, tool)) = server.split_once("__") {
                if tool == "*" {
                    return Some(Self::McpWildcard(server.to_string()));
                }
                if !server.is_empty() && !tool.is_empty() {
                    return Some(Self::McpTool { server: server.to_string(), tool: tool.to_string() });
                }
                return None;
            }
            if !server.is_empty() {
                return Some(Self::McpServer(server.to_string()));
            }
            return None;
        }

        if rule.contains('(') || rule.contains(')') {
            return None;
        }

        Some(Self::ExactTool(rule.to_string()))
    }

    fn matches(&self, request: &PermissionRequest) -> bool {
        match self {
            Self::Bash(pattern) => match &request.kind {
                PermissionRequestKind::Bash { command } => {
                    pattern.as_ref().is_none_or(|pattern| pattern.matches(command))
                }
                _ => false,
            },
            Self::Read(matcher) => match &request.kind {
                PermissionRequestKind::Read { paths } => matcher
                    .as_ref()
                    .is_none_or(|matcher| paths.iter().any(|path| matcher.matches(path))),
                _ => false,
            },
            Self::Edit(matcher) => match &request.kind {
                PermissionRequestKind::Edit { paths } => matcher
                    .as_ref()
                    .is_none_or(|matcher| paths.iter().any(|path| matcher.matches(path))),
                _ => false,
            },
            Self::Write(matcher) => match &request.kind {
                PermissionRequestKind::Write { paths } => matcher
                    .as_ref()
                    .is_none_or(|matcher| paths.iter().any(|path| matcher.matches(path))),
                _ => false,
            },
            Self::WebFetchAll => matches!(request.kind, PermissionRequestKind::WebFetch { .. }),
            Self::WebFetchDomain(domain) => match &request.kind {
                PermissionRequestKind::WebFetch { domains } => {
                    domains.iter().any(|candidate| domain_matches_allowed(candidate, domain))
                }
                _ => false,
            },
            Self::McpServer(server) | Self::McpWildcard(server) => match &request.kind {
                PermissionRequestKind::Mcp { server: candidate, tool } => {
                    candidate == server
                        || (tool.is_empty()
                            && candidate
                                .strip_prefix(server.as_str())
                                .is_some_and(|rest| rest.starts_with('_')))
                }
                _ => false,
            },
            Self::McpTool { server, tool } => match &request.kind {
                PermissionRequestKind::Mcp { server: candidate_server, tool: candidate_tool } => {
                    candidate_server == server && candidate_tool == tool
                }
                _ => false,
            },
            Self::ExactTool(tool_name) => request.exact_tool_name == *tool_name,
        }
    }
}

fn parse_tool_specifier<'a>(rule: &'a str, tool_name: &str) -> Option<&'a str> {
    let open = rule.find('(')?;
    let close = rule.rfind(')')?;
    if close <= open || close + 1 != rule.len() {
        return None;
    }
    let prefix = &rule[..open];
    prefix.eq_ignore_ascii_case(tool_name).then_some(rule[open + 1..close].trim())
}

fn compile_bash_rule(specifier: &str) -> Option<Option<Pattern>> {
    if specifier.is_empty() || specifier == "*" {
        return Some(None);
    }
    Pattern::new(specifier).ok().map(Some)
}

#[derive(Debug)]
struct PathRuleMatcher {
    matcher: Gitignore,
}

impl PathRuleMatcher {
    fn compile(raw: &str, workspace_root: &Path, current_dir: &Path) -> Option<Self> {
        let home_dir = dirs::home_dir();
        let (root, pattern) = if let Some(path) = raw.strip_prefix("//") {
            (PathBuf::from("/"), format!("/{path}"))
        } else if let Some(path) = raw.strip_prefix("~/") {
            (home_dir?, format!("/{path}"))
        } else if raw.starts_with('/') {
            (workspace_root.to_path_buf(), raw.to_string())
        } else if let Some(path) = raw.strip_prefix("./") {
            (current_dir.to_path_buf(), path.to_string())
        } else {
            (current_dir.to_path_buf(), raw.to_string())
        };

        let mut builder = GitignoreBuilder::new(root);
        builder.add_line(None, &pattern).ok()?;
        let matcher = builder.build().ok()?;
        Some(Self { matcher })
    }

    fn matches(&self, candidate: &Path) -> bool {
        self.matcher.matched_path_or_any_parents(candidate, false).is_ignore()
    }
}

fn build_request_kind(
    workspace_root: &Path,
    current_dir: &Path,
    normalized_tool_name: &str,
    tool_args: Option<&Value>,
) -> PermissionRequestKind {
    if let Some((server, tool)) = parse_mcp_request(normalized_tool_name) {
        return PermissionRequestKind::Mcp { server, tool };
    }

    if normalized_tool_name == tools::CODE_SEARCH {
        let paths = tool_args.map_or_else(Vec::new, |args| {
            extract_candidate_paths(workspace_root, current_dir, normalized_tool_name, args)
        });
        return PermissionRequestKind::Read { paths };
    }

    let Some(args) = tool_args else {
        return PermissionRequestKind::Other;
    };

    if normalized_tool_name == tools::EXEC_COMMAND {
        let command = command_args::command_text(args).ok().flatten().unwrap_or_default();
        return PermissionRequestKind::Bash { command };
    }

    if tool_intent::is_command_run_tool_call(normalized_tool_name, args)
        && let Ok(Some(command)) = command_args::command_text(args)
    {
        return PermissionRequestKind::Bash { command };
    }

    if is_web_fetch_request(normalized_tool_name) {
        let domains = extract_web_domains(args);
        return PermissionRequestKind::WebFetch { domains };
    }

    if let Some(kind) = file_request_kind(workspace_root, current_dir, normalized_tool_name, args) {
        return kind;
    }

    PermissionRequestKind::Other
}

fn advertised_permission_args(normalized_tool_name: &str) -> Vec<Value> {
    match normalized_tool_name {
        tools::UNIFIED_EXEC | tools::EXEC_PTY_CMD | "exec" => {
            vec![json!({ "action": "run", "command": "true" })]
        }
        tools::EXEC_COMMAND => vec![json!({ "cmd": "rg --files" })],
        tools::RUN_PTY_CMD | tools::CREATE_PTY_SESSION | tools::SHELL | "bash" => {
            vec![json!({ "command": "true" })]
        }
        tools::READ_FILE | tools::GREP_FILE | tools::LIST_FILES => {
            vec![json!({ "path": "." })]
        }
        tools::CODE_SEARCH => vec![json!({ "query": "probe", "path": "." })],
        tools::WRITE_FILE | tools::CREATE_FILE | tools::DELETE_FILE => {
            vec![json!({ "path": "advertised-permission-probe.txt" })]
        }
        tools::MOVE_FILE | tools::COPY_FILE => vec![json!({
            "path": "advertised-permission-probe.txt",
            "destination": "advertised-permission-probe-copy.txt"
        })],
        tools::EDIT_FILE | tools::SEARCH_REPLACE => {
            vec![json!({ "path": "advertised-permission-probe.txt" })]
        }
        tools::APPLY_PATCH => vec![json!({
            "patch": "*** Begin Patch\n*** Update File: advertised-permission-probe.txt\n@@\n-old\n+new\n*** End Patch\n"
        })],
        tools::FILE_OP => vec![json!({ "path": "advertised-permission-probe.txt" })],
        tools::UNIFIED_FILE => vec![
            json!({ "action": "read", "path": "." }),
            json!({ "action": "edit", "path": "advertised-permission-probe.txt" }),
            json!({ "action": "write", "path": "advertised-permission-probe.txt" }),
        ],
        tools::WEB_FETCH | tools::FETCH_URL => vec![json!({ "url": "https://example.com/" })],
        _ => Vec::new(),
    }
}

fn parse_mcp_request(normalized_tool_name: &str) -> Option<(String, String)> {
    if let Some((server, tool)) = parse_canonical_mcp_tool_name(normalized_tool_name) {
        return Some((server.to_string(), tool.to_string()));
    }

    if let Some((server, tool)) = parse_qualified_mcp_tool_name(normalized_tool_name) {
        return Some((server.to_string(), tool.to_string()));
    }

    // Legacy `mcp_<provider>_<tool>` names carry no provider/tool delimiter,
    // so the server is ambiguous. Report the whole remainder with an empty
    // tool: server rules match it by prefix (fail-closed), exact tool rules
    // cannot match it.
    legacy_mcp_tool_name(normalized_tool_name).map(|remainder| (remainder.to_string(), String::new()))
}

fn parse_qualified_mcp_tool_name(normalized_tool_name: &str) -> Option<(&str, &str)> {
    let stripped = normalized_tool_name.strip_prefix(MCP_QUALIFIED_TOOL_PREFIX)?;
    let (server, tool) = stripped.split_once("__")?;
    if server.is_empty() || tool.is_empty() || tool == "*" {
        return None;
    }
    Some((server, tool))
}

fn is_web_fetch_request(normalized_tool_name: &str) -> bool {
    normalized_tool_name == tools::WEB_FETCH || normalized_tool_name == tools::FETCH_URL
}

fn file_request_kind(
    workspace_root: &Path,
    current_dir: &Path,
    normalized_tool_name: &str,
    args: &Value,
) -> Option<PermissionRequestKind> {
    let paths = extract_candidate_paths(workspace_root, current_dir, normalized_tool_name, args);

    match normalized_tool_name {
        tools::READ_FILE | tools::GREP_FILE | tools::LIST_FILES | tools::CODE_SEARCH => {
            Some(PermissionRequestKind::Read { paths })
        }
        tools::WRITE_FILE | tools::CREATE_FILE | tools::DELETE_FILE | tools::MOVE_FILE | tools::COPY_FILE => {
            Some(PermissionRequestKind::Write { paths })
        }
        tools::EDIT_FILE | tools::APPLY_PATCH | tools::SEARCH_REPLACE | tools::FILE_OP => {
            Some(PermissionRequestKind::Edit { paths })
        }
        tools::UNIFIED_FILE => match tool_intent::file_operation_action(args) {
            Some("read") => Some(PermissionRequestKind::Read { paths }),
            Some("edit") | Some("patch") => Some(PermissionRequestKind::Edit { paths }),
            Some(_) => Some(PermissionRequestKind::Write { paths }),
            None => None,
        },
        _ => None,
    }
}

fn extract_candidate_paths(
    workspace_root: &Path,
    current_dir: &Path,
    normalized_tool_name: &str,
    args: &Value,
) -> Vec<PathBuf> {
    let mut paths = Vec::new();

    if let Some(obj) = args.as_object() {
        for key in ["path", "file_path", "filepath", "target_path", "destination"] {
            if let Some(path) = obj.get(key).and_then(Value::as_str) {
                push_resolved_path(&mut paths, workspace_root, current_dir, path);
            }
        }
    }

    if normalized_tool_name == tools::APPLY_PATCH {
        // Decode and parse through the same path the executor uses: a naive
        // line scan would miss base64 payloads entirely (deny bypass).
        for patch_path in crate::tools::apply_patch::mutation_target_paths(normalized_tool_name, args) {
            push_resolved_path(&mut paths, workspace_root, current_dir, &patch_path.to_string_lossy());
        }
    }

    paths.sort();
    paths.dedup();
    paths
}

fn push_resolved_path(paths: &mut Vec<PathBuf>, workspace_root: &Path, current_dir: &Path, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }

    let resolved = if Path::new(trimmed).is_absolute() {
        PathBuf::from(trimmed)
    } else if current_dir.starts_with(workspace_root) {
        current_dir.join(trimmed)
    } else {
        workspace_root.join(trimmed)
    };
    paths.push(crate::utils::path::normalize_path(&resolved));
}

fn extract_web_domains(args: &Value) -> Vec<String> {
    args.get("url")
        .and_then(Value::as_str)
        .and_then(extract_url_domain)
        .into_iter()
        .collect::<Vec<_>>()
}

fn extract_url_domain(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    parsed.host_str().map(|host| host.trim_end_matches('.').to_ascii_lowercase())
}

fn protected_write_paths(workspace_root: &Path, kind: &PermissionRequestKind) -> Vec<PathBuf> {
    let paths = match kind {
        PermissionRequestKind::Edit { paths } | PermissionRequestKind::Write { paths } => paths,
        _ => return Vec::new(),
    };

    paths
        .iter()
        .filter(|path| is_protected_write_path(workspace_root, path))
        .cloned()
        .collect()
}

/// Whether a builtin file-tool write targets agent or editor configuration that
/// runs with the user's privileges outside any sandbox.
///
/// Every subtree is protected, including agent definitions and skills
/// (`.vtcode/agents`, `.vtcode/skills`, `.agents/skills`): a definition can
/// widen its own tools, permissions, and hooks and takes effect at the next
/// discovery, so authoring one needs the same confirmation as `.git` hooks.
/// The first component is compared ASCII case-insensitively because macOS and
/// Windows filesystems resolve `.VTCODE` to `.vtcode`.
///
/// `path` is only lexically normalized, so the check also resolves symlinks:
/// a link with an ordinary name that points into a protected tree is
/// protected too. A link that cannot be resolved (dangling, or unreadable)
/// fails closed, because writing through it can still create its target.
fn is_protected_write_path(workspace_root: &Path, path: &Path) -> bool {
    if !path.starts_with(workspace_root) {
        return false;
    }
    if lexically_protected(workspace_root, path) {
        return true;
    }
    match resolve_existing_prefix(path) {
        Some(resolved) => {
            let canonical_root = vtcode_commons::paths::canonicalize_workspace(workspace_root);
            lexically_protected(&canonical_root, &resolved)
        }
        None => true,
    }
}

fn lexically_protected(workspace_root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(workspace_root) else {
        return false;
    };
    let Some(first) = relative.components().next() else {
        return false;
    };
    let first = first.as_os_str().to_string_lossy();
    PROTECTED_WRITABLE_ROOT_DIR_NAMES
        .iter()
        .any(|name| first.eq_ignore_ascii_case(name))
}

/// Canonicalize the longest existing prefix of `path` and re-append the
/// missing tail, so a file about to be created still resolves through any
/// symlinked parent. Returns `None` when an existing component cannot be
/// resolved: a dangling symlink, or an I/O error other than "not found".
fn resolve_existing_prefix(path: &Path) -> Option<PathBuf> {
    let mut prefix = path;
    let mut missing_tail = Vec::new();
    loop {
        match vtcode_commons::paths::canonicalize(prefix) {
            Ok(mut resolved) => {
                resolved.extend(missing_tail.iter().rev());
                return Some(resolved);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // The entry itself exists, so its symlink target is missing.
                if std::fs::symlink_metadata(prefix).is_ok() {
                    return None;
                }
                let (Some(name), Some(parent)) = (prefix.file_name(), prefix.parent()) else {
                    return Some(path.to_path_buf());
                };
                missing_tail.push(name);
                prefix = parent;
            }
            Err(_) => return None,
        }
    }
}

fn domain_matches_allowed(domain: &str, allowed: &str) -> bool {
    let normalized_domain = domain.trim_end_matches('.').to_ascii_lowercase();
    let normalized_allowed = allowed.trim_start_matches('.').trim_end_matches('.').to_ascii_lowercase();

    normalized_domain == normalized_allowed || normalized_domain.ends_with(&format!(".{normalized_allowed}"))
}

#[cfg(test)]
mod tests;
