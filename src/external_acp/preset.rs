//! External ACP preset table: launch defaults, derived spawn flags, advertised
//! client capabilities and child environment policy per vendor agent.
//!
//! [`ExternalAcpPresetId`] owns the provider-id spelling; this module owns
//! everything VT Code needs to launch and talk to the matching binary. Wire
//! facts (flag names, auth hints) come from the Phase 0 spike recorded in
//! `docs/project/external-acp-agents-plan.md` §14.

use std::ffi::{OsStr, OsString};

use agent_client_protocol::v1::schema::ClientCapabilities;
use vtcode_commons::provider::ExternalAcpPresetId;

/// Whether a preset may be selected yet.
///
/// Frozen set (2026-12-10, plan §16 item 8): this feature is in maintenance
/// mode. Do not add presets, entry points, or client-rendered surfaces
/// (elicitation, `fs/*`, `terminal/*`). Flipping a preset to `Supported`
/// requires a real-binary turn pass, a per-preset legal audit (plan §2.7),
/// the gated-presets test update, and an explicit user decision. Flipping
/// one back to `Deferred` reactivates every refusal path (launch, picker,
/// Desktop) from this one field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PresetStatus {
    /// The preset passed its spike/smoke gate and can run.
    Supported,
    /// The preset is known but blocked; the reason is shown to the user.
    /// No preset is deferred today (all three passed their gates on
    /// 2026-12-10); the variant stays so re-gating needs no new machinery.
    #[allow(
        dead_code,
        reason = "gate variant retained so re-gating a preset reactivates every refusal path"
    )]
    Deferred { reason: &'static str },
}

/// Static launch and policy facts for one external ACP agent.
#[derive(Debug)]
pub(crate) struct PresetSpec {
    pub(crate) id: ExternalAcpPresetId,
    /// Human-facing agent name for messages.
    pub(crate) display_name: &'static str,
    pub(crate) default_command: &'static str,
    pub(crate) default_args: &'static [&'static str],
    /// Flag that enables the agent's own sandbox, when it has one.
    pub(crate) sandbox_flag: Option<&'static str>,
    /// Spawn-time reasoning-effort flag; changing effort requires a respawn.
    pub(crate) reasoning_effort_flag: Option<&'static str>,
    /// Spawn-time model flag for agents without a model session option.
    pub(crate) model_flag: Option<&'static str>,
    /// Flag that isolates sessions in worker processes; required when HTTP MCP
    /// servers are attached.
    pub(crate) http_mcp_isolation_flag: Option<&'static str>,
    /// Exact environment variable names forwarded to the child, in addition to
    /// [`BASE_ENV_ALLOWLIST`]. Values are never logged.
    pub(crate) env_passthrough: &'static [&'static str],
    /// Environment variable name prefixes forwarded to the child.
    pub(crate) env_passthrough_prefixes: &'static [&'static str],
    /// What the user runs, outside VT Code, to sign in to the vendor agent.
    pub(crate) login_hint: &'static str,
    pub(crate) status: PresetStatus,
}

/// Process environment every preset needs to start: executable lookup, home
/// and temp directories, locale, terminal and corporate proxy/CA settings.
/// Credentials are excluded; presets opt into their own.
const BASE_ENV_ALLOWLIST: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TERM",
    "COLORTERM",
    "LANG",
    "TMPDIR",
    "TZ",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_STATE_HOME",
    "XDG_RUNTIME_DIR",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "all_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
    // Windows process essentials.
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "TEMP",
    "TMP",
];

const BASE_ENV_PREFIXES: &[&str] = &["LC_"];

/// Google credentials for the Google-backed agent (Antigravity). `GEMINI_API_KEY` switches the
/// agent from subscription quota to API billing; the runtime announces that.
const GOOGLE_AGENT_ENV: &[&str] = &[
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_CLOUD_PROJECT",
    "GOOGLE_CLOUD_LOCATION",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GOOGLE_GENAI_USE_VERTEXAI",
];

const ANTIGRAVITY: PresetSpec = PresetSpec {
    id: ExternalAcpPresetId::Antigravity,
    display_name: "Antigravity",
    default_command: "agy",
    default_args: &["acp"],
    sandbox_flag: Some("--sandbox"),
    reasoning_effort_flag: None,
    model_flag: None,
    http_mcp_isolation_flag: Some("--process-per-session"),
    env_passthrough: GOOGLE_AGENT_ENV,
    env_passthrough_prefixes: &[],
    login_hint: "run `agy acp --login`",
    status: PresetStatus::Supported,
};

const COPILOT_CLI: PresetSpec = PresetSpec {
    id: ExternalAcpPresetId::CopilotCli,
    display_name: "GitHub Copilot CLI",
    default_command: "copilot",
    default_args: &["--acp", "--stdio"],
    sandbox_flag: Some("--sandbox"),
    reasoning_effort_flag: Some("--reasoning-effort"),
    model_flag: Some("--model"),
    http_mcp_isolation_flag: None,
    env_passthrough: &["COPILOT_PROVIDERS_CONFIG", "COPILOT_GITHUB_TOKEN"],
    env_passthrough_prefixes: &["COPILOT_PROVIDER_"],
    login_hint: "run `copilot login`",
    status: PresetStatus::Supported,
};

// The supported adapter is `@agentclientprotocol/codex-acp` (binary
// `codex-acp`, Apache-2.0); the older `@zed-industries/codex-acp` 0.16.0
// fails `session/prompt` (rpc -32603) against current Codex. The model is
// chosen through the agent's `model` session config option, applied by
// the runtime after session creation, so there is no spawn-time model flag.
const CODEX_ACP: PresetSpec = PresetSpec {
    id: ExternalAcpPresetId::CodexAcp,
    display_name: "Codex (ACP adapter)",
    default_command: "codex-acp",
    default_args: &[],
    sandbox_flag: None,
    reasoning_effort_flag: None,
    model_flag: None,
    http_mcp_isolation_flag: None,
    env_passthrough: &["CODEX_PATH", "CODEX_HOME"],
    env_passthrough_prefixes: &[],
    login_hint: "run `codex login`",
    status: PresetStatus::Supported,
};

impl PresetSpec {
    /// The table entry for a preset id.
    #[must_use]
    pub(crate) const fn for_id(id: ExternalAcpPresetId) -> &'static Self {
        match id {
            ExternalAcpPresetId::Antigravity => &ANTIGRAVITY,
            ExternalAcpPresetId::CopilotCli => &COPILOT_CLI,
            ExternalAcpPresetId::CodexAcp => &CODEX_ACP,
        }
    }

    /// What to tell the user when `sandbox = true` was requested but this
    /// agent has no sandbox VT Code can turn on at launch.
    #[must_use]
    pub(crate) fn sandbox_notice(&self, sandbox_requested: bool) -> Option<String> {
        (sandbox_requested && self.sandbox_flag.is_none()).then(|| {
            format!(
                "{} has no sandbox VT Code can enable over ACP; its tools run with your user permissions. \
                 Use the agent's own settings to restrict them.",
                self.display_name
            )
        })
    }

    /// Client capabilities advertised in `initialize`. None are advertised
    /// in v1: filesystem, terminal, elicitation, plan and notice support stay
    /// off until VT Code renders them (elicitation requests are declined, not
    /// advertised for).
    #[must_use]
    pub(crate) fn client_capabilities(&self) -> ClientCapabilities {
        ClientCapabilities::new()
    }

    /// Whether the child may inherit the environment variable `name`.
    #[must_use]
    pub(crate) fn allows_env(&self, name: &OsStr) -> bool {
        let Some(name) = name.to_str() else {
            return false;
        };
        let exact = BASE_ENV_ALLOWLIST.iter().chain(self.env_passthrough);
        let prefixes = BASE_ENV_PREFIXES.iter().chain(self.env_passthrough_prefixes);
        let mut matched = false;
        for allowed in exact {
            matched |= env_name_eq(name, allowed);
        }
        for prefix in prefixes {
            matched |= env_name_has_prefix(name, prefix);
        }
        matched
    }

    /// Filter a parent environment down to what this preset forwards.
    #[must_use]
    pub(crate) fn child_env(
        &self,
        parent: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Vec<(OsString, OsString)> {
        parent.into_iter().filter(|(name, _)| self.allows_env(name)).collect()
    }
}

/// Effective spawn inputs, resolved from configuration by the runtime.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct SpawnOptions<'a> {
    /// User-configured argument list; replaces the preset default when set.
    pub(crate) args_override: Option<&'a [String]>,
    pub(crate) sandbox: bool,
    pub(crate) reasoning_effort: Option<&'a str>,
    pub(crate) model: Option<&'a str>,
    pub(crate) has_http_mcp: bool,
}

/// Build the child argument vector.
///
/// Order is deterministic: base arguments (the user's `args` when configured,
/// otherwise the preset default), then `sandbox`, `model`, `reasoning effort`,
/// and HTTP-MCP session isolation. A derived flag the base arguments already
/// contain is not repeated, so a user-specified value always wins.
#[must_use]
pub(crate) fn derive_spawn_args(spec: &PresetSpec, options: &SpawnOptions<'_>) -> Vec<String> {
    let mut args: Vec<String> = match options.args_override {
        Some(args) => args.to_vec(),
        None => spec.default_args.iter().map(|arg| (*arg).to_string()).collect(),
    };
    let base_len = args.len();
    let push_flag = |args: &mut Vec<String>, flag: &str, value: Option<&str>| {
        if args[..base_len]
            .iter()
            .any(|arg| arg == flag || arg.starts_with(&format!("{flag}=")))
        {
            return;
        }
        args.push(flag.to_string());
        if let Some(value) = value {
            args.push(value.to_string());
        }
    };

    if options.sandbox
        && let Some(flag) = spec.sandbox_flag
    {
        push_flag(&mut args, flag, None);
    }
    if let (Some(flag), Some(model)) = (spec.model_flag, non_empty(options.model)) {
        push_flag(&mut args, flag, Some(model));
    }
    if let (Some(flag), Some(effort)) = (spec.reasoning_effort_flag, non_empty(options.reasoning_effort)) {
        push_flag(&mut args, flag, Some(effort));
    }
    if options.has_http_mcp
        && let Some(flag) = spec.http_mcp_isolation_flag
    {
        push_flag(&mut args, flag, None);
    }
    args
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn env_name_eq(name: &str, allowed: &str) -> bool {
    if cfg!(windows) {
        name.eq_ignore_ascii_case(allowed)
    } else {
        name == allowed
    }
}

fn env_name_has_prefix(name: &str, prefix: &str) -> bool {
    name.len() > prefix.len() && name.get(..prefix.len()).is_some_and(|head| env_name_eq(head, prefix))
}

#[cfg(test)]
mod tests;
