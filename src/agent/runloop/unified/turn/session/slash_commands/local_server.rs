use crate::agent::runloop::ui_list;
use crate::agent::runloop::ui_list::Tone;
use anyhow::Result;
use vtcode_core::llm::providers::local_server::{self, LocalProvider, LocalServerStatus};
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::{InlineListItem, InlineListSearchConfig, InlineListSelection};

use crate::agent::runloop::slash_commands::LocalServerAction;

use super::ui::{ensure_selection_ui_available, wait_for_list_modal_selection};
use super::{Session, SlashCommandControl};

const LOCAL_ACTION_PREFIX: &str = "local.action.";
const LOCAL_ACTION_BACK: &str = "local.action.back";
const LOCAL_PROVIDER_PREFIX: &str = "local.provider.";
const LOCAL_DETAIL_BACK: &str = "local.detail.back";

fn action_key(action: &str) -> String {
    format!("{LOCAL_ACTION_PREFIX}{action}")
}

fn provider_key(provider: &LocalProvider) -> String {
    format!("{}{}", LOCAL_PROVIDER_PREFIX, provider.key())
}

pub(crate) async fn handle_manage_local_server(
    s: &mut Session<'_>,
    action: LocalServerAction,
) -> Result<SlashCommandControl> {
    match action {
        LocalServerAction::Interactive => run_interactive_local_manager(s).await?,
        LocalServerAction::Provider(provider) => run_provider_action_loop(s, provider).await?,
        LocalServerAction::Status(provider) => {
            for status in probe(provider).await {
                render_provider_status_text(s, &status)?;
            }
        }
        LocalServerAction::Start(provider) => {
            s.renderer
                .line(MessageStyle::Info, &format!("Starting {} server...", provider.display_name()))?;
            render_result(s, local_server::start(provider).await)?;
        }
        LocalServerAction::Stop(provider) => render_result(s, local_server::stop(provider).await)?,
        LocalServerAction::Configure(provider) => {
            for &provider in selected(provider.as_ref()) {
                render_provider_config_text(s, provider)?;
                s.renderer.line(MessageStyle::Info, "")?;
            }
        }
        LocalServerAction::Guide(provider) => match execute_guide(s, provider).await? {
            Some(LocalGuideTarget::Desktop) => {
                if let Err(error) = super::desktop::open_desktop_settings("local-models", s.config.workspace.as_path())
                {
                    s.renderer
                        .line(MessageStyle::Error, &format!("Failed to open Desktop settings: {error:#}"))?;
                }
            }
            Some(LocalGuideTarget::Cli) => run_interactive_local_manager(s).await?,
            None => {}
        },
        LocalServerAction::Troubleshoot(provider) => {
            for status in probe(provider).await {
                let capabilities = local_server::capabilities(status.provider);
                for line in local_server::troubleshoot(&status, &capabilities) {
                    s.renderer.line(MessageStyle::Info, &line)?;
                }
                s.renderer.line(MessageStyle::Info, "")?;
            }
        }
    }
    s.renderer.line_if_not_empty(MessageStyle::Output)?;
    Ok(SlashCommandControl::Continue)
}

// ---------------------------------------------------------------------------
// Interactive manager
// ---------------------------------------------------------------------------

async fn run_interactive_local_manager(s: &mut Session<'_>) -> Result<()> {
    if !ensure_selection_ui_available(s, "local server manager")? {
        return Ok(());
    }

    if !s.renderer.supports_inline_ui() {
        // Non-inline fallback: show all statuses as text
        let statuses = local_server::probe_all().await;
        for status in &statuses {
            render_provider_status_text(s, status)?;
        }
        return Ok(());
    }

    loop {
        let statuses = local_server::probe_all().await;
        show_local_providers_modal(s, &statuses);

        let Some(selection) = wait_for_list_modal_selection(s).await else {
            return Ok(());
        };

        let InlineListSelection::ConfigAction(action) = selection else {
            continue;
        };
        if action == LOCAL_ACTION_BACK {
            return Ok(());
        }

        let Some(provider_key) = action.strip_prefix(LOCAL_PROVIDER_PREFIX) else {
            continue;
        };
        let Some(provider) = LocalProvider::from_key(provider_key) else {
            continue;
        };

        run_provider_action_loop(s, provider).await?;
    }
}

async fn run_provider_action_loop(s: &mut Session<'_>, provider: LocalProvider) -> Result<()> {
    loop {
        let status = local_server::probe(provider).await;
        show_local_actions_modal(s, provider, &status);

        let Some(selection) = wait_for_list_modal_selection(s).await else {
            return Ok(());
        };

        let InlineListSelection::ConfigAction(action) = selection else {
            continue;
        };
        if action == LOCAL_ACTION_BACK {
            return Ok(());
        }

        let Some(action_key) = action.strip_prefix(LOCAL_ACTION_PREFIX) else {
            continue;
        };

        match action_key {
            "status" => {
                let status = local_server::probe(provider).await;
                let lines = format_provider_status(&status);
                show_local_detail_modal(s, &format!("{} Status", provider.display_name()), lines);
                wait_for_list_modal_selection(s).await;
            }
            "start" => {
                let result = local_server::start(provider).await;
                let lines = format_result("Start", &result);
                show_local_detail_modal(s, &format!("{} Start", provider.display_name()), lines);
                wait_for_list_modal_selection(s).await;
            }
            "stop" => {
                let result = local_server::stop(provider).await;
                let lines = format_result("Stop", &result);
                show_local_detail_modal(s, &format!("{} Stop", provider.display_name()), lines);
                wait_for_list_modal_selection(s).await;
            }
            "configure" => {
                let lines = format_provider_config(provider);
                show_local_detail_modal(s, &format!("{} Configure", provider.display_name()), lines);
                wait_for_list_modal_selection(s).await;
            }
            "troubleshoot" => {
                let status = local_server::probe(provider).await;
                let caps = local_server::capabilities(provider);
                let guidance = local_server::troubleshoot(&status, &caps);
                show_local_detail_modal(s, &format!("{} Troubleshoot", provider.display_name()), guidance);
                wait_for_list_modal_selection(s).await;
            }
            _ => continue,
        }
    }
}

// ---------------------------------------------------------------------------
// Modal rendering
// ---------------------------------------------------------------------------

fn show_local_providers_modal(s: &mut Session<'_>, statuses: &[LocalServerStatus]) {
    let items: Vec<InlineListItem> = statuses
        .iter()
        .map(|status| {
            let (badge, subtitle) = if status.running {
                let model_count = status.available_models.len();
                let model_text = if model_count == 1 {
                    "1 model".to_string()
                } else {
                    format!("{model_count} models")
                };
                ("Running".to_string(), format!("{} | {}", status.endpoint, model_text))
            } else {
                let err = status.error.as_deref().unwrap_or("Not running");
                ("Stopped".to_string(), format!("{} | {}", status.endpoint, err))
            };
            ui_list::action(
                status.provider.display_name().to_string(),
                subtitle,
                Some(badge),
                Tone::Accent,
                Some(InlineListSelection::ConfigAction(provider_key(&status.provider))),
            )
            .with_search_value(format!(
                "{} {} {}",
                status.provider.display_name(),
                status.endpoint,
                if status.running { "running" } else { "stopped" }
            ))
        })
        .collect();

    let back_item = ui_list::action(
        "Back",
        "Close local server manager".to_string(),
        None,
        Tone::Neutral,
        Some(InlineListSelection::ConfigAction(LOCAL_ACTION_BACK.to_string())),
    )
    .with_search_value("back close".to_string());
    let mut all_items = items;
    all_items.push(back_item);

    s.renderer.show_list_modal(
        "Local Inference Servers",
        vec!["Manage local LLM backends. Select a provider.".to_string()],
        all_items,
        None,
        Some(InlineListSearchConfig {
            label: "Search providers".to_string(),
            placeholder: Some("ollama, lmstudio, llamacpp".to_string()),
            fuzzy: false,
        }),
    );
}

fn show_local_actions_modal(s: &mut Session<'_>, provider: LocalProvider, status: &LocalServerStatus) {
    let header = if status.running {
        let model_info = if status.available_models.is_empty() {
            "no models loaded".to_string()
        } else {
            format!("{} model(s)", status.available_models.len())
        };
        let ver = status.version.as_deref().map(|v| format!(" v{v}")).unwrap_or_default();
        let mut header = format!("{} | {}{}", status.endpoint, model_info, ver);
        if !status.running_models.is_empty() {
            header.push_str(&format!(" | running: {}", status.running_models.join(", ")));
        }
        header
    } else {
        format!("{} | {}", status.endpoint, status.error.as_deref().unwrap_or("Not running"))
    };

    let items = vec![
        ui_list::action(
            "Status",
            "Check server health and loaded models".to_string(),
            Some("Info".to_string()),
            Tone::Accent,
            Some(InlineListSelection::ConfigAction(action_key("status"))),
        )
        .with_search_value("status health check models".to_string()),
        ui_list::action(
            "Start server",
            "Launch the inference server".to_string(),
            None,
            Tone::Neutral,
            Some(InlineListSelection::ConfigAction(action_key("start"))),
        )
        .with_search_value("start launch run".to_string()),
        ui_list::action(
            "Stop server",
            "Shut down the inference server".to_string(),
            None,
            Tone::Neutral,
            Some(InlineListSelection::ConfigAction(action_key("stop"))),
        )
        .with_search_value("stop shutdown kill".to_string()),
        ui_list::action(
            "Configure",
            "Show environment variables and settings".to_string(),
            None,
            Tone::Neutral,
            Some(InlineListSelection::ConfigAction(action_key("configure"))),
        )
        .with_search_value("configure settings env variables".to_string()),
        ui_list::action(
            "Troubleshoot",
            "Diagnose and fix connection issues".to_string(),
            None,
            Tone::Neutral,
            Some(InlineListSelection::ConfigAction(action_key("troubleshoot"))),
        )
        .with_search_value("troubleshoot diagnose fix debug".to_string()),
        ui_list::action(
            "Back",
            "Return to provider list".to_string(),
            None,
            Tone::Neutral,
            Some(InlineListSelection::ConfigAction(LOCAL_ACTION_BACK.to_string())),
        )
        .with_search_value("back return".to_string()),
    ];

    s.renderer.show_list_modal(
        provider.display_name(),
        vec![header],
        items,
        Some(InlineListSelection::ConfigAction(action_key("status"))),
        None,
    );
}

fn show_local_detail_modal(s: &mut Session<'_>, title: &str, lines: Vec<String>) {
    let items = vec![
        ui_list::action(
            "Back",
            "Return to actions".to_string(),
            None,
            Tone::Neutral,
            Some(InlineListSelection::ConfigAction(LOCAL_DETAIL_BACK.to_string())),
        )
        .with_search_value("back return".to_string()),
    ];

    s.renderer.show_list_modal(
        title,
        lines,
        items,
        Some(InlineListSelection::ConfigAction(LOCAL_DETAIL_BACK.to_string())),
        None,
    );
}

// ---------------------------------------------------------------------------
// Non-interactive execution (for explicit subcommands and non-inline fallback)
// ---------------------------------------------------------------------------

/// One provider, or all of them.
fn selected(provider: Option<&LocalProvider>) -> &[LocalProvider] {
    provider.map_or(LocalProvider::all(), std::slice::from_ref)
}

async fn probe(provider: Option<LocalProvider>) -> Vec<LocalServerStatus> {
    match provider {
        Some(provider) => vec![local_server::probe(provider).await],
        None => local_server::probe_all().await,
    }
}

fn render_result(s: &mut Session<'_>, result: Result<String>) -> Result<()> {
    match result {
        Ok(message) => s.renderer.line(MessageStyle::Info, &message),
        Err(error) => s.renderer.line(MessageStyle::Error, &error.to_string()),
    }
}

/// Surface the user can continue local-model setup in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocalGuideTarget {
    Cli,
    Desktop,
}

/// Check the local configuration, explain what is missing, and ask which
/// surface to continue in. The two routes share one setup source so neither
/// surface can drift from the other.
async fn execute_guide(s: &mut Session<'_>, provider: Option<LocalProvider>) -> Result<Option<LocalGuideTarget>> {
    if !ensure_selection_ui_available(s, "local model setup guide")? {
        return Ok(None);
    }

    let statuses = probe(provider).await;

    let mut lines = vec!["Local model configuration:".to_string()];
    for status in &statuses {
        let state = if status.running {
            format!("running at {} with {} model(s)", status.endpoint, status.available_models.len())
        } else {
            format!("not running at {} ({})", status.endpoint, status.error.as_deref().unwrap_or("no server"))
        };
        lines.push(format!("  {} — {state}", status.provider.display_name()));
    }
    lines.push(String::new());
    lines.push("Setup steps are available in both surfaces:".to_string());
    lines.push("  CLI:     /local configure [provider]".to_string());
    lines.push("  Desktop: Settings → Local Models".to_string());
    lines.push(String::new());
    lines.push("Where do you want to continue?".to_string());

    // Non-inline terminals cannot answer a list modal; mirror the /local
    // manager's text fallback instead of waiting on an overlay that can
    // never receive a submission.
    if !s.renderer.supports_inline_ui() {
        for line in &lines {
            s.renderer.line(MessageStyle::Info, line)?;
        }
        s.renderer.line(
            MessageStyle::Info,
            "This terminal cannot prompt interactively. Continue with /local configure <provider> here, or open VT Code Desktop → Settings → Local Models.",
        )?;
        return Ok(None);
    }

    let items = vec![
        ui_list::action(
            "Configure in this CLI",
            "Open the interactive /local manager here".to_string(),
            None,
            Tone::Accent,
            Some(InlineListSelection::ConfigAction("local.guide.cli".to_string())),
        )
        .with_search_value("cli terminal interactive local manager".to_string()),
        ui_list::action(
            "Open Desktop settings",
            "Open VT Code Desktop at Settings → Local Models".to_string(),
            None,
            Tone::Neutral,
            Some(InlineListSelection::ConfigAction("local.guide.desktop".to_string())),
        )
        .with_search_value("desktop settings app gui local models".to_string()),
    ];
    s.renderer.show_list_modal("Local Model Setup", lines, items, None, None);

    let target = match wait_for_list_modal_selection(s).await {
        Some(InlineListSelection::ConfigAction(action)) => match action.as_str() {
            "local.guide.cli" => Some(LocalGuideTarget::Cli),
            "local.guide.desktop" => Some(LocalGuideTarget::Desktop),
            _ => None,
        },
        _ => None,
    };
    if let Some(target) = target {
        let label = match target {
            LocalGuideTarget::Cli => "CLI local manager".to_string(),
            LocalGuideTarget::Desktop => "Desktop → Settings → Local Models".to_string(),
        };
        s.renderer.line(MessageStyle::Info, &format!("Opening {label}"))?;
    }
    Ok(target)
}

// ---------------------------------------------------------------------------
// Text rendering helpers
// ---------------------------------------------------------------------------

fn render_provider_status_text(s: &mut Session<'_>, status: &LocalServerStatus) -> Result<()> {
    let name = status.provider.display_name();
    if status.running {
        let ver = status.version.as_deref().map(|v| format!(" v{v}")).unwrap_or_default();
        s.renderer.line(
            MessageStyle::Info,
            &format!(
                "{} ({}{}) - Running, {} model(s) available",
                name,
                status.endpoint,
                ver,
                status.available_models.len()
            ),
        )?;
        if !status.running_models.is_empty() {
            s.renderer
                .line(MessageStyle::Info, &format!("  Running: {}", status.running_models.join(", ")))?;
        }
    } else {
        s.renderer.line(
            MessageStyle::Info,
            &format!("{} ({}) - {}", name, status.endpoint, status.error.as_deref().unwrap_or("Not running")),
        )?;
    }
    Ok(())
}

fn render_provider_config_text(s: &mut Session<'_>, provider: LocalProvider) -> Result<()> {
    s.renderer.line(MessageStyle::Info, &format!("{}:", provider.display_name()))?;
    for line in format_provider_config(provider) {
        s.renderer.line(MessageStyle::Info, &format!("  {line}"))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Formatting helpers (for detail modals)
// ---------------------------------------------------------------------------

fn format_provider_status(status: &LocalServerStatus) -> Vec<String> {
    let mut lines = Vec::new();

    if status.running {
        lines.push(format!("Endpoint:  {}", status.endpoint));
        if let Some(ver) = &status.version {
            lines.push(format!("Version:   {ver}"));
        }
        lines.push(format!(
            "Models:    {}",
            if status.available_models.is_empty() {
                "(none)".to_string()
            } else {
                status.available_models.join(", ")
            }
        ));
        if !status.running_models.is_empty() {
            lines.push(format!("Running:   {}", status.running_models.join(", ")));
        }
    } else {
        lines.push("Status:    Not running".to_string());
        if let Some(err) = &status.error {
            lines.push(format!("Reason:    {err}"));
        }
        lines.push(String::new());
        lines.push(format!("Run /local troubleshoot {} for help.", status.provider.key()));
    }

    lines
}

fn format_result(label: &str, result: &Result<String>) -> Vec<String> {
    match result {
        Ok(msg) => vec![format!("{}: {}", label, msg)],
        Err(err) => vec![format!("{}: Failed", label), String::new(), format!("Error: {}", err)],
    }
}

fn format_provider_config(provider: LocalProvider) -> Vec<String> {
    local_server::setup_guide(provider)
}
