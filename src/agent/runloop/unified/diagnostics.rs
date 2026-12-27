use anyhow::Result;

use vtcode_core::config::LifecycleHooksConfig;
use vtcode_core::config::ToolPolicy;
use vtcode_core::config::api_keys::{ApiKeySources, get_api_key_with_mode};
use vtcode_core::config::loader::{ConfigManager, VTCodeConfig};
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};

use super::async_mcp_manager::{AsyncMcpManager, McpInitStatus};
use super::workspace_links::LinkedDirectory;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CheckupOptions {
    pub quick: bool,
}

#[derive(Default)]
struct DoctorSummary {
    passed: usize,
    warnings: usize,
    failures: usize,
}

impl DoctorSummary {
    fn record(&mut self, outcome: &DoctorCheckOutcome) {
        match outcome {
            DoctorCheckOutcome::Pass(_) => self.passed += 1,
            DoctorCheckOutcome::Warn(_) => self.warnings += 1,
            DoctorCheckOutcome::Fail(_) => self.failures += 1,
        }
    }
}

enum DoctorCheckOutcome {
    Pass(String),
    Warn(String),
    Fail(String),
}

/// Report connected MCP servers, and why each server that startup could not connect is missing.
fn check_mcp_connections(status: &vtcode_core::mcp::McpClientStatus, failures: &[String]) -> DoctorCheckOutcome {
    use vtcode_commons::sanitizer::join_sanitized_truncated;

    let active = status.active_connections;
    if failures.is_empty() {
        return DoctorCheckOutcome::Pass(format!(
            "{} configured, {active} active connection(s)",
            status.configured_providers.len()
        ));
    }
    // The renderer shows the first line and folds the rest into the details.
    let detail = format!(
        "{active} active connection(s), {} server(s) unavailable. Use /mcp to see why.\n{}",
        failures.len(),
        join_sanitized_truncated(failures, 5, 300)
    );
    if active == 0 {
        DoctorCheckOutcome::Fail(detail)
    } else {
        DoctorCheckOutcome::Warn(detail)
    }
}

/// Validate permission rules compile; unparseable rules enforce nothing.
///
/// A typo in `deny` silently weakens policy (the runtime keeps only a warning
/// log), so broken deny rules fail the checkup while broken ask/allow/auto
/// rules warn. Path matchers compile against the workspace for diagnostics;
/// the runtime re-compiles per evaluation with the live current directory.
fn check_permission_rules(cfg: &VTCodeConfig, config: &CoreAgentConfig) -> DoctorCheckOutcome {
    use vtcode_core::permissions::invalid_permission_rules;

    let workspace = &config.workspace;
    let mut invalid_deny = invalid_permission_rules(&cfg.permissions.deny, workspace, workspace);
    let mut invalid_other = invalid_permission_rules(&cfg.permissions.ask, workspace, workspace);
    invalid_other.extend(invalid_permission_rules(&cfg.permissions.allow, workspace, workspace));
    let mut total = cfg.permissions.deny.len() + cfg.permissions.ask.len() + cfg.permissions.allow.len();
    if let Some(agent) = &cfg.runtime_agent_permissions {
        invalid_deny.extend(invalid_permission_rules(&agent.deny, workspace, workspace));
        invalid_other.extend(invalid_permission_rules(&agent.ask, workspace, workspace));
        invalid_other.extend(invalid_permission_rules(&agent.auto, workspace, workspace));
        invalid_other.extend(invalid_permission_rules(&agent.allow, workspace, workspace));
        total += agent.deny.len() + agent.ask.len() + agent.auto.len() + agent.allow.len();
    }

    if !invalid_deny.is_empty() {
        return DoctorCheckOutcome::Fail(format!(
            "{} unparseable deny rule(s) enforce nothing: {}",
            invalid_deny.len(),
            format_invalid_rules(&invalid_deny),
        ));
    }
    if !invalid_other.is_empty() {
        return DoctorCheckOutcome::Warn(format!(
            "{} unparseable ask/allow/auto rule(s) are ignored: {}",
            invalid_other.len(),
            format_invalid_rules(&invalid_other),
        ));
    }
    DoctorCheckOutcome::Pass(format!("{total} rule(s) compile; no unparseable rules"))
}

/// Join invalid rules for display, bounding length and count.
fn format_invalid_rules(rules: &[String]) -> String {
    const MAX_SHOWN: usize = 3;
    const MAX_RULE_CHARS: usize = 60;
    let mut shown: Vec<String> = rules
        .iter()
        .take(MAX_SHOWN)
        .map(|rule| {
            let truncated: String = rule.chars().take(MAX_RULE_CHARS).collect();
            format!("'{truncated}'")
        })
        .collect();
    if rules.len() > MAX_SHOWN {
        shown.push(format!("+{} more", rules.len() - MAX_SHOWN));
    }
    shown.join(", ")
}

#[allow(
    clippy::too_many_arguments,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
pub(crate) async fn run_checkup_diagnostics(
    renderer: &mut AnsiRenderer,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    provider_name: &str,
    async_mcp_manager: Option<&AsyncMcpManager>,
    linked_directories: &[LinkedDirectory],
    loaded_skills: Option<
        &std::sync::Arc<tokio::sync::RwLock<hashbrown::HashMap<String, vtcode_core::skills::types::Skill>>>,
    >,
    options: CheckupOptions,
) -> Result<()> {
    let mut summary = DoctorSummary::default();

    renderer.line(MessageStyle::Info, "")?;
    renderer.line(MessageStyle::Status, "═══════════════════════════════════════════════════════════════")?;
    renderer.line(MessageStyle::Status, &format!("VT Code Doctor v{}", env!("CARGO_PKG_VERSION")))?;
    renderer.line(MessageStyle::Status, "═══════════════════════════════════════════════════════════════")?;
    if options.quick {
        renderer
            .line(MessageStyle::Info, "Mode: quick (skips dependency, external service, and session context checks)")?;
    }
    renderer.line(MessageStyle::Info, "")?;

    renderer.line(MessageStyle::Status, "[Core Environment]")?;

    let workspace_result = if config.workspace.is_dir() {
        DoctorCheckOutcome::Pass(format!("{}", config.workspace.display()))
    } else {
        DoctorCheckOutcome::Fail("Workspace directory is missing or inaccessible".to_string())
    };
    render_doctor_check(renderer, &mut summary, "Workspace", workspace_result)?;

    let cli_version = format!("VT Code {}", env!("CARGO_PKG_VERSION"));
    render_doctor_check(renderer, &mut summary, "CLI Version", DoctorCheckOutcome::Pass(cli_version))?;

    renderer.line(MessageStyle::Info, "")?;
    renderer.line(MessageStyle::Status, "[Configuration]")?;

    let config_result = match ConfigManager::load_from_workspace(&config.workspace) {
        Ok(manager) => {
            if let Some(path) = manager.config_path() {
                DoctorCheckOutcome::Pass(format!("Loaded from {}", path.display()))
            } else {
                DoctorCheckOutcome::Warn("Using runtime defaults (no vtcode.toml found)".to_string())
            }
        }
        Err(err) => DoctorCheckOutcome::Fail(err.to_string()),
    };
    render_doctor_check(renderer, &mut summary, "Config File", config_result)?;

    if let Some(cfg) = vt_cfg {
        render_doctor_check(renderer, &mut summary, "Theme", DoctorCheckOutcome::Pass(cfg.agent.theme.clone()))?;

        let model_info = if cfg.agent.small_model.enabled {
            let lightweight_model = if cfg.agent.small_model.model.is_empty() {
                "auto-select".to_string()
            } else {
                cfg.agent.small_model.model.clone()
            };
            format!("{} (+ lightweight model: {})", cfg.agent.default_model, lightweight_model)
        } else {
            cfg.agent.default_model.clone()
        };
        render_doctor_check(renderer, &mut summary, "Model", DoctorCheckOutcome::Pass(model_info))?;

        render_doctor_check(
            renderer,
            &mut summary,
            "Max Turns",
            DoctorCheckOutcome::Pass(format!("{}", cfg.agent.max_conversation_turns)),
        )?;

        render_doctor_check(
            renderer,
            &mut summary,
            "Context Tokens",
            DoctorCheckOutcome::Pass(format!("{}", cfg.context.max_context_tokens)),
        )?;

        render_doctor_check(renderer, &mut summary, "Token Budget", DoctorCheckOutcome::Pass("Disabled".to_string()))?;

        let ledger_status = if cfg.context.ledger.enabled {
            format!("Enabled (max {} entries)", cfg.context.ledger.max_entries)
        } else {
            "Disabled".to_string()
        };
        render_doctor_check(renderer, &mut summary, "Decision Ledger", DoctorCheckOutcome::Pass(ledger_status))?;

        render_doctor_check(
            renderer,
            &mut summary,
            "HITL Enabled",
            DoctorCheckOutcome::Pass((if cfg.security.human_in_the_loop { "Yes" } else { "No" }).to_string()),
        )?;

        let policy = match cfg.tools.default_policy {
            ToolPolicy::Allow => "Allow all (no confirmation)",
            ToolPolicy::Deny => "Deny all (security)",
            ToolPolicy::Prompt => "Prompt on tool use",
        };
        render_doctor_check(renderer, &mut summary, "Tool Policy", DoctorCheckOutcome::Pass(policy.to_string()))?;

        render_doctor_check(renderer, &mut summary, "Permission Rules", check_permission_rules(cfg, config))?;

        let sandbox_status = if cfg.sandbox.enabled {
            format!("OS-enforced ({:?})", cfg.sandbox.default_policy)
        } else {
            "Prompt/policy-based (OS enforcement off; set [sandbox] enabled=true to harden)".to_string()
        };
        render_doctor_check(renderer, &mut summary, "Sandbox", DoctorCheckOutcome::Pass(sandbox_status))?;

        let mcp_status = match (cfg.mcp.allowlist.enforce, cfg.mcp.requirements.enforce) {
            (true, true) => "Allowlist + requirements enforced".to_string(),
            (true, false) => "Allowlist enforced, requirements off".to_string(),
            (false, true) => "Requirements enforced, allowlist off".to_string(),
            (false, false) => "Off (opt-in via [mcp] allowlist/requirements enforce)".to_string(),
        };
        render_doctor_check(renderer, &mut summary, "MCP Enforcement", DoctorCheckOutcome::Pass(mcp_status))?;

        render_doctor_check(
            renderer,
            &mut summary,
            "PTY Enabled",
            DoctorCheckOutcome::Pass((if cfg.pty.enabled { "Yes" } else { "No" }).to_string()),
        )?;
    }

    renderer.line(MessageStyle::Info, "")?;
    renderer.line(MessageStyle::Status, "[API & Providers]")?;

    let configured_provider = canonical_provider_name(&config.provider);
    let runtime_provider_source = if provider_name.trim().is_empty() {
        config.provider.as_str()
    } else {
        provider_name
    };
    let runtime_provider = canonical_provider_name(runtime_provider_source);

    if runtime_provider == "openresponses" {
        render_doctor_check(
            renderer,
            &mut summary,
            "Provider",
            DoctorCheckOutcome::Pass(format!(
                "Configured '{configured_provider}', runtime adapter '{runtime_provider}'"
            )),
        )?;
    } else if configured_provider == runtime_provider {
        render_doctor_check(
            renderer,
            &mut summary,
            "Provider",
            DoctorCheckOutcome::Pass(format!("Configured and active: {runtime_provider}")),
        )?;
    } else {
        render_doctor_check(
            renderer,
            &mut summary,
            "Provider",
            DoctorCheckOutcome::Warn(format!("Configured '{configured_provider}', active '{runtime_provider}'")),
        )?;
    }

    let provider_for_api_check = if runtime_provider == "openresponses" {
        configured_provider.as_str()
    } else {
        runtime_provider.as_str()
    };

    let api_key_result = if let Some(guidance) = managed_auth_guidance(provider_for_api_check) {
        DoctorCheckOutcome::Pass(guidance)
    } else if provider_requires_api_key(provider_for_api_check) {
        let storage_mode = vt_cfg.map(|cfg| cfg.agent.credential_storage_mode).unwrap_or_default();
        match get_api_key_with_mode(provider_for_api_check, &ApiKeySources::default(), storage_mode) {
            Ok(_) => DoctorCheckOutcome::Pass(format!("API key configured for '{provider_for_api_check}'")),
            Err(err) => {
                let detail = err.to_string();
                if detail.contains("Unsupported provider") {
                    DoctorCheckOutcome::Warn(format!(
                        "Skipped API-key validation for unsupported provider '{provider_for_api_check}'"
                    ))
                } else {
                    DoctorCheckOutcome::Fail(format!(
                        "Missing API key for '{}': {} (expected: {})",
                        provider_for_api_check,
                        detail,
                        api_key_env_hint(provider_for_api_check)
                    ))
                }
            }
        }
    } else {
        DoctorCheckOutcome::Pass(format!("Not required for local provider '{provider_for_api_check}'"))
    };
    render_doctor_check(renderer, &mut summary, "API Key", api_key_result)?;

    if options.quick {
        renderer.line(MessageStyle::Info, "")?;
        renderer.line(MessageStyle::Status, "[Skipped Checks]")?;
        renderer.line(
            MessageStyle::Info,
            "Dependencies, MCP status, workspace links, and loaded skills are skipped in quick mode.",
        )?;
    } else {
        renderer.line(MessageStyle::Info, "")?;
        renderer.line(MessageStyle::Status, "[Dependencies]")?;

        let node_result = match detect_command_version("node", &["--version"]) {
            Ok(version) => DoctorCheckOutcome::Pass(format!("Node.js {version}")),
            Err(err) => DoctorCheckOutcome::Warn(err),
        };
        render_doctor_check(renderer, &mut summary, "Node.js", node_result)?;

        let bun_result = match detect_command_version("bun", &["--version"]) {
            Ok(version) => DoctorCheckOutcome::Pass(format!("Bun {version}")),
            Err(err) => DoctorCheckOutcome::Warn(err),
        };
        render_doctor_check(renderer, &mut summary, "Bun", bun_result)?;

        renderer.line(MessageStyle::Info, "")?;
        renderer.line(MessageStyle::Status, "[External Services]")?;

        let mcp_result = if let Some(cfg) = vt_cfg {
            if cfg.mcp.enabled {
                if let Some(manager) = async_mcp_manager {
                    let status = manager.get_status().await;
                    match status {
                        McpInitStatus::Ready { client } => {
                            check_mcp_connections(&client.get_status(), &client.startup_failures())
                        }
                        McpInitStatus::Initializing { progress } => {
                            DoctorCheckOutcome::Warn(format!("Initializing: {progress}"))
                        }
                        McpInitStatus::Error { message } => DoctorCheckOutcome::Fail(format!("Init error: {message}")),
                        McpInitStatus::Disabled => DoctorCheckOutcome::Pass("Disabled in config".to_string()),
                    }
                } else {
                    DoctorCheckOutcome::Fail("Enabled in config but manager not initialized".to_string())
                }
            } else {
                DoctorCheckOutcome::Pass("Disabled".to_string())
            }
        } else {
            DoctorCheckOutcome::Warn("No MCP configuration".to_string())
        };
        render_doctor_check(renderer, &mut summary, "MCP", mcp_result)?;

        renderer.line(MessageStyle::Info, "")?;
        renderer.line(MessageStyle::Status, "[Workspace Links]")?;

        if linked_directories.is_empty() {
            renderer.line(MessageStyle::Output, "  No linked directories")?;
        } else {
            for (idx, entry) in linked_directories.iter().enumerate() {
                renderer.line(
                    MessageStyle::Output,
                    &format!("  [{}] {} -> {}", idx + 1, entry.display_path, entry.original.display()),
                )?;
            }
        }

        renderer.line(MessageStyle::Info, "")?;
        renderer.line(MessageStyle::Status, "[Skills]")?;

        if let Some(skills_map) = loaded_skills {
            let skills = skills_map.read().await;
            if skills.is_empty() {
                renderer.line(MessageStyle::Output, "  No skills loaded in session")?;
            } else {
                renderer.line(MessageStyle::Output, &format!("  {} loaded skill(s):", skills.len()))?;
                let mut sorted_skills: Vec<_> = skills.iter().collect();
                sorted_skills.sort_by_key(|(name_a, _)| *name_a);
                for (idx, (name, skill)) in sorted_skills.iter().enumerate() {
                    let scope = format!("{:?}", skill.scope).to_lowercase();
                    renderer.line(MessageStyle::Output, &format!("    [{}] {} ({})", idx + 1, name, scope))?;
                }
            }
        } else {
            renderer.line(MessageStyle::Output, "  Skills context unavailable")?;
        }
    }

    renderer.line(MessageStyle::Info, "")?;
    renderer.line(MessageStyle::Status, "═══════════════════════════════════════════════════════════════")?;

    render_checkup_optimizations(renderer, vt_cfg, config)?;

    renderer.line(MessageStyle::Info, "")?;
    renderer.line(MessageStyle::Status, "[Summary]")?;
    renderer.line(
        MessageStyle::Status,
        &format!("  {} passed, {} warning(s), {} failure(s)", summary.passed, summary.warnings, summary.failures),
    )?;
    if summary.failures > 0 {
        renderer.line(MessageStyle::Error, "[FAIL] Resolve failures first, then rerun `/doctor`.")?;
    } else if summary.warnings > 0 {
        renderer.line(MessageStyle::Warning, "[WARN] Core checks passed, but there are warnings to review.")?;
    } else {
        renderer.line(MessageStyle::Status, "[OK] All checks passed. You are ready to use VT Code.")?;
    }

    render_setup_repair_section(renderer, &config.workspace)?;

    renderer.line(MessageStyle::Info, "")?;
    renderer.line(MessageStyle::Status, "[Recommended Next Actions]")?;
    if summary.failures > 0 {
        renderer.line(MessageStyle::Info, "[FAIL] Follow the remediation hints above and run `/doctor` again.")?;
    }
    if summary.warnings > 0 {
        renderer.line(
            MessageStyle::Info,
            "[WARN] Address warnings for better reliability (they are not always blocking).",
        )?;
    }
    if options.quick {
        renderer.line(
            MessageStyle::Info,
            "[TIP] Run `/doctor --full` to include dependencies, MCP, links, and skills checks.",
        )?;
    }
    renderer.line(
        MessageStyle::Info,
        "[TIP] For more details: `/skills list` (available skills), `/status` (session), `/compact` (conversation compaction)",
    )?;
    renderer.line(
        MessageStyle::Info,
        "[TIP] Audit always-loaded guidance (AGENTS.md/CLAUDE.md, skills, MCP cost) with `/doctor prompt-audit`.",
    )?;
    renderer.line(MessageStyle::Info, "[DOCS] See docs/ide/troubleshooting.md for troubleshooting guidance.")?;

    renderer.line(MessageStyle::Info, "")?;
    renderer.line(MessageStyle::Status, "═══════════════════════════════════════════════════════════════")?;
    renderer.line(MessageStyle::Info, "")?;
    Ok(())
}

/// Emit report-only optimization suggestions derived from the active config.
///
/// These mirror the `/doctor` setup checkup spec (auto mode, slow hooks,
/// pre-approved read-only commands, keeping skills/MCPs and AGENTS.md lean).
/// They are surfaced as tips rather than pass/fail checks because `/doctor`
/// confirms with the user before making any change.
fn render_checkup_optimizations(
    renderer: &mut AnsiRenderer,
    vt_cfg: Option<&VTCodeConfig>,
    _config: &CoreAgentConfig,
) -> Result<()> {
    renderer.line(MessageStyle::Status, "[Optimization Suggestions]")?;

    if let Some(cfg) = vt_cfg {
        if !cfg.automation.full_auto.enabled {
            renderer.line(
                MessageStyle::Info,
                "[TIP] Auto mode is disabled. Enable [automation.full_auto] in vtcode.toml (or run `vtcode --auto`) to let VT Code run unattended.",
            )?;
        }

        let hook_count = count_configured_hooks(&cfg.hooks.lifecycle);
        if hook_count > 0 {
            renderer.line(
                MessageStyle::Info,
                &format!(
                    "[TIP] {hook_count} lifecycle hook group(s) configured. Disable slow hooks (e.g. pre/post-tool-use) when not needed to speed up runs."
                ),
            )?;
        }
    }

    match vt_cfg.map(|c| &c.tools.default_policy) {
        Some(ToolPolicy::Prompt) => renderer.line(
            MessageStyle::Info,
            "[TIP] Tool policy is 'prompt': every tool use asks for confirmation. Pre-approve frequently-used read-only commands to reduce interruptions.",
        )?,
        Some(ToolPolicy::Deny) => renderer.line(
            MessageStyle::Info,
            "[TIP] Tool policy is 'deny': most tools are blocked. Allow the commands you trust to avoid manual overrides.",
        )?,
        Some(ToolPolicy::Allow) | None => {}
    }

    renderer.line(MessageStyle::Info, "[TIP] Run `/update` or `vtcode update` to check for the latest version.")?;
    renderer.line(
        MessageStyle::Info,
        "[TIP] Remove unused skills/MCPs and deduplicate or split your AGENTS.md (or CLAUDE.md) into nested files to save context.",
    )?;
    Ok(())
}

pub(crate) fn count_configured_hooks(hooks: &LifecycleHooksConfig) -> usize {
    [
        hooks.session_start.len(),
        hooks.session_end.len(),
        hooks.subagent_start.len(),
        hooks.subagent_stop.len(),
        hooks.user_prompt_submit.len(),
        hooks.pre_tool_use.len(),
        hooks.post_tool_use.len(),
        hooks.permission_request.len(),
        hooks.pre_compact.len(),
        hooks.stop.len(),
        hooks.task_completion.len(),
        hooks.task_completed.len(),
        hooks.notification.len(),
    ]
    .into_iter()
    .sum()
}

/// List applicable setup repairs with their apply path. Quiet when healthy.
fn render_setup_repair_section(renderer: &mut AnsiRenderer, workspace: &std::path::Path) -> Result<()> {
    let repairs = super::setup_repairs::compute_setup_repairs(workspace);
    if repairs.is_empty() {
        return Ok(());
    }
    renderer.line(MessageStyle::Info, "")?;
    renderer.line(MessageStyle::Status, "[Setup Repairs]")?;
    for repair in &repairs {
        let marker = if repair.destructive { "[!]" } else { "[+]" };
        renderer.line(MessageStyle::Info, &format!("{marker} {} — {}", repair.title, repair.subtitle))?;
        for line in super::setup_repairs::preview_lines(repair) {
            renderer.line(MessageStyle::Info, &format!("    {line}"))?;
        }
    }
    if renderer.supports_inline_ui() {
        renderer.line(MessageStyle::Info, "Run `/doctor` (no flags) to apply these from the repairs menu.")?;
    } else {
        renderer.line(
            MessageStyle::Info,
            "Headless session: apply these from a terminal with `/doctor`, or fix manually.",
        )?;
    }
    Ok(())
}

fn render_doctor_check(
    renderer: &mut AnsiRenderer,
    summary: &mut DoctorSummary,
    label: &str,
    outcome: DoctorCheckOutcome,
) -> Result<()> {
    summary.record(&outcome);
    match outcome {
        DoctorCheckOutcome::Pass(detail) => renderer.line(MessageStyle::Status, &format!("✓  {label}: {detail}"))?,
        DoctorCheckOutcome::Warn(detail) => {
            renderer.line(MessageStyle::Warning, &format!("!  {label}: {detail}"))?;
            if let Some(suggestion) = get_suggestion_for_issue(label, &detail) {
                renderer.line(MessageStyle::Info, &format!("   -> {suggestion}"))?;
            }
        }
        DoctorCheckOutcome::Fail(detail) => {
            renderer.line(MessageStyle::Error, &format!("✗  {label}: {detail}"))?;
            if let Some(suggestion) = get_suggestion_for_issue(label, &detail) {
                renderer.line(MessageStyle::Info, &format!("   -> {suggestion}"))?;
            }
        }
    }
    Ok(())
}

fn get_suggestion_for_issue(label: &str, detail: &str) -> Option<String> {
    let label_lower = label.to_ascii_lowercase();
    let detail_lower = detail.to_ascii_lowercase();

    if label_lower.contains("workspace") {
        Some("Ensure workspace directory is accessible and not deleted.".to_string())
    } else if label_lower.contains("api key") {
        Some("Set the provider API key in your environment or vtcode.toml, then rerun `/doctor`.".to_string())
    } else if label_lower.contains("config file") && detail_lower.contains("no vtcode.toml") {
        Some("Run `/init` to generate vtcode.toml with guided setup.".to_string())
    } else if label_lower.contains("node.js") {
        Some("Install Node.js: brew install node (macOS) or see nodejs.org".to_string())
    } else if label_lower == "bun" {
        Some("Install Bun: curl -fsSL https://bun.sh/install | bash (macOS/Linux) or see bun.sh".to_string())
    } else if label_lower.contains("mcp") && detail_lower.contains("error") {
        Some("Check MCP configuration in vtcode.toml, server availability, and timeouts.".to_string())
    } else {
        None
    }
}

fn canonical_provider_name(raw: &str) -> String {
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return "gemini".to_string();
    }

    match normalized.as_str() {
        "open-responses" => "openresponses".to_string(),
        "lm studio" | "lm_studio" | "lm-studio" => "lmstudio".to_string(),
        "llama.cpp" | "llama-cpp" | "llama_cpp" | "llama cpp" | "llama.app" | "llama-app" => "llamacpp".to_string(),
        "z.ai" | "z-ai" => "zai".to_string(),
        "meta-ai" | "meta_ai" => "meta".to_string(),
        _ => normalized,
    }
}

pub(crate) fn provider_requires_api_key(provider: &str) -> bool {
    !matches!(
        provider,
        "ollama"
            | "lmstudio"
            | "lm-studio"
            | "lm_studio"
            | "llamacpp"
            | "llama.cpp"
            | "llama-cpp"
            | "llama_cpp"
            | "llama.app"
            | "llama-app"
    )
}

/// Guidance for providers authenticated outside VT Code. These must never
/// report a missing API key: their login flows own auth, and no repair here
/// could help.
fn managed_auth_guidance(provider: &str) -> Option<String> {
    if provider.eq_ignore_ascii_case("copilot") {
        Some(
            "Authentication is managed by the GitHub Copilot CLI (run `vtcode login copilot` if unauthenticated)"
                .to_string(),
        )
    } else if provider.eq_ignore_ascii_case(crate::codex_app_server::CODEX_PROVIDER) {
        Some(
            "Authentication is managed by the Codex app-server (run `vtcode login codex` if unauthenticated)"
                .to_string(),
        )
    } else {
        None
    }
}

fn api_key_env_hint(provider: &str) -> String {
    match provider {
        "gemini" => "GEMINI_API_KEY or GOOGLE_API_KEY".to_string(),
        "openai" => "OPENAI_API_KEY".to_string(),
        "anthropic" => "ANTHROPIC_API_KEY".to_string(),
        "deepseek" => "DEEPSEEK_API_KEY".to_string(),
        "meta" => "META_API_KEY or MODEL_API_KEY".to_string(),
        "openrouter" => "OPENROUTER_API_KEY".to_string(),
        "zai" => "ZAI_API_KEY".to_string(),
        "moonshot" => "MOONSHOT_API_KEY".to_string(),
        "minimax" => "MINIMAX_API_KEY".to_string(),
        "huggingface" => "HF_TOKEN".to_string(),
        "ollama" => "OLLAMA_API_KEY".to_string(),
        "ollama-cloud" => "OLLAMA_API_KEY".to_string(),
        "lmstudio" => "LMSTUDIO_API_KEY".to_string(),
        "llamacpp" => "LLAMACPP_API_KEY".to_string(),
        other => format!("{}_API_KEY", other.to_ascii_uppercase()),
    }
}

fn detect_command_version(command: &str, args: &[&str]) -> std::result::Result<String, String> {
    use std::process::Command;

    match Command::new(command).args(args).output() {
        Ok(output) => {
            if output.status.success() {
                let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                let version_text = if !stdout.is_empty() { stdout } else { stderr };
                if version_text.is_empty() {
                    Err(format!("{} {} returned no version output", command, args.join(" ")))
                } else {
                    Ok(version_text)
                }
            } else {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                let reason = if !stderr.is_empty() {
                    stderr
                } else {
                    output.status.to_string()
                };
                Err(format!("{} {} exited with error: {}", command, args.join(" "), reason))
            }
        }
        Err(err) => {
            if err.kind() == std::io::ErrorKind::NotFound {
                Err(format!("{command} not found in PATH"))
            } else {
                Err(format!("Failed to execute {command}: {err}"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DoctorCheckOutcome, api_key_env_hint, canonical_provider_name, check_mcp_connections, format_invalid_rules,
        managed_auth_guidance, provider_requires_api_key,
    };

    #[test]
    fn mcp_check_passes_only_when_every_server_started() {
        let status = |active: usize| vtcode_core::mcp::McpClientStatus {
            enabled: true,
            provider_count: active,
            active_connections: active,
            configured_providers: (0..active).map(|index| format!("server-{index}")).collect(),
        };
        let failures = ["server 'a' timed out".to_string(), "server 'b' exited".to_string()];
        assert!(matches!(check_mcp_connections(&status(1), &[]), DoctorCheckOutcome::Pass(_)));
        let DoctorCheckOutcome::Warn(partial) = check_mcp_connections(&status(1), &failures) else {
            panic!("a missing server must warn");
        };
        let DoctorCheckOutcome::Fail(none) = check_mcp_connections(&status(0), &failures) else {
            panic!("no working server must fail");
        };
        for detail in [partial, none] {
            assert!(detail.contains("'a' timed out") && detail.contains("'b' exited"), "{detail}");
            let headline = detail.lines().next().unwrap_or_default();
            assert!(headline.contains("2 server(s) unavailable") && headline.len() <= 180, "{headline}");
        }
    }

    #[test]
    fn canonical_provider_keeps_openresponses_runtime_adapter() {
        assert_eq!(canonical_provider_name("openresponses"), "openresponses");
        assert_eq!(canonical_provider_name("open-responses"), "openresponses");
    }

    #[test]
    fn managed_auth_guidance_covers_companion_providers_only() {
        let copilot = managed_auth_guidance("copilot").expect("copilot guidance");
        assert!(copilot.contains("Copilot CLI"), "guidance: {copilot}");
        assert!(copilot.contains("vtcode login copilot"), "guidance: {copilot}");
        let codex = managed_auth_guidance("Codex").expect("codex guidance");
        assert!(codex.contains("app-server"), "guidance: {codex}");
        assert!(codex.contains("vtcode login codex"), "guidance: {codex}");
        assert!(managed_auth_guidance("openai").is_none());
        assert!(managed_auth_guidance("ollama").is_none());
        assert!(managed_auth_guidance("mycorp").is_none());
    }

    #[test]
    fn canonical_provider_normalizes_variants() {
        assert_eq!(canonical_provider_name(" LM Studio "), "lmstudio");
        assert_eq!(canonical_provider_name("Z.AI"), "zai");
        assert_eq!(canonical_provider_name("meta-ai"), "meta");
        assert_eq!(canonical_provider_name(""), "gemini");
    }

    #[test]
    fn local_providers_do_not_require_api_keys() {
        assert!(!provider_requires_api_key("ollama"));
        assert!(!provider_requires_api_key("lmstudio"));
        assert!(provider_requires_api_key("openai"));
    }

    #[test]
    fn api_key_hint_is_provider_specific() {
        assert_eq!(api_key_env_hint("openrouter"), "OPENROUTER_API_KEY");
        assert_eq!(api_key_env_hint("meta"), "META_API_KEY or MODEL_API_KEY");
        assert_eq!(api_key_env_hint("huggingface"), "HF_TOKEN");
    }

    #[test]
    fn invalid_rule_display_bounds_count_and_length() {
        let rules = vec!["bad(rule".to_string(), "x".repeat(100)];
        let shown = format_invalid_rules(&rules);
        assert!(shown.contains("bad(rule"), "{shown}");
        assert!(!shown.contains(&"x".repeat(100)), "long rules must be truncated: {shown}");

        let many: Vec<String> = (0..6).map(|n| format!("bad{n}(")).collect();
        let folded = format_invalid_rules(&many);
        assert!(folded.contains("+3 more"), "{folded}");
    }
}
