use anyhow::Result;
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::{InlineListItem, InlineListSelection};

use crate::agent::runloop::unified::webmcp::ActiveWebmcpBridge;

use super::{Session, SlashCommandControl};

const BROWSER_PAIRING_INSTRUCTION: &str =
    "In the WebMCP editor, open Connect to a local VT Code bridge and paste the WebSocket URL and pairing code above.";
const CONFIRM_WEBMCP_ACTION: &str = "webmcp:confirm";
const CANCEL_WEBMCP_ACTION: &str = "webmcp:cancel";
const WEBMCP_COMMAND_GUIDE: &[&str] = &[
    "WebMCP commands:",
    "  /webmcp or /webmcp status                 Show listener and pairing details.",
    "  /webmcp help                              Show this command guide.",
    "  /webmcp connect <exact-browser-origin>    Start the active-session bridge (pair alias).",
    "  /webmcp connect --replace <origin>        Confirm and issue a fresh pairing.",
    "  /webmcp tools                             List available browser tools.",
    "  /webmcp roots                             Show configured workspace-root guidance.",
    "  /webmcp unpair                            Confirm and disconnect the bridge.",
    "Active agent turns require pairing from this same VT Code TUI session.",
    "The browser origin must exactly match the origin entered in the pair command.",
    "Pairing another configured origin keeps existing authenticated sessions active.",
];

pub(crate) async fn handle_start_webmcp(
    s: &mut Session<'_>,
    origin: String,
    replace: bool,
) -> Result<SlashCommandControl> {
    if let Some((endpoint, pairing_origin, pairing_code, expires_in_secs)) =
        s.webmcp_bridge.as_ref().map(bridge_details)
    {
        s.renderer
            .line(MessageStyle::Info, "WebMCP is already listening in this VT Code session.")?;

        if !replace && pairing_origin != origin {
            let Some(bridge) = s.webmcp_bridge.as_mut() else {
                return Ok(SlashCommandControl::Continue);
            };
            bridge.begin_pairing_for_origin(&origin)?;
            let (new_endpoint, new_pairing_origin, new_pairing_code, new_expires_in_secs) = bridge_details(bridge);
            s.renderer.line(
                MessageStyle::Info,
                &format!("WebMCP pairing issued for {new_pairing_origin}; existing browser sessions remain active."),
            )?;
            render_bridge_details(s, &new_endpoint, &new_pairing_origin, &new_pairing_code, new_expires_in_secs)?;
            s.renderer.line(MessageStyle::Info, BROWSER_PAIRING_INSTRUCTION)?;
            return Ok(SlashCommandControl::Continue);
        }

        s.renderer
            .line(MessageStyle::Info, "WebMCP is listening in the active VT Code session.")?;
        render_bridge_details(s, &endpoint, &pairing_origin, &pairing_code, expires_in_secs)?;

        if !replace {
            s.renderer.line(
                MessageStyle::Info,
                &format!(
                "The current pairing for {origin} remains active. To revoke its sessions and issue a new code, run `/webmcp connect --replace {origin}`."
                ),
            )?;
            return Ok(SlashCommandControl::Continue);
        }

        if !s.renderer.supports_inline_ui() {
            s.renderer.line(
                MessageStyle::Error,
                "Replacing the WebMCP bridge requires an interactive terminal confirmation.",
            )?;
            return Ok(SlashCommandControl::Continue);
        }
        if !super::ui::ensure_selection_ui_available(s, "confirming WebMCP replacement")? {
            return Ok(SlashCommandControl::Continue);
        }

        let confirmed = confirm_webmcp_action(
            s,
            "Replace WebMCP bridge",
            vec![
                format!("A browser is connected to {endpoint}."),
                format!("Disconnect it and issue a new pairing for {origin}?"),
                "The current browser connection will close and its pairing will be revoked.".to_string(),
            ],
            "Disconnect and re-pair",
            "Issue a new one-time pairing code on the active listener",
        )
        .await?;
        if !confirmed {
            s.renderer.line(MessageStyle::Info, "WebMCP replacement cancelled.")?;
            return Ok(SlashCommandControl::Continue);
        }

        let Some(bridge) = s.webmcp_bridge.as_mut() else {
            return Ok(SlashCommandControl::Continue);
        };
        bridge.replace_pairing(&origin)?;
        let (new_endpoint, new_pairing_origin, new_pairing_code, new_expires_in_secs) = bridge_details(bridge);
        s.renderer
            .line(MessageStyle::Info, "WebMCP pairing replaced; previous browser sessions were revoked.")?;
        render_bridge_details(s, &new_endpoint, &new_pairing_origin, &new_pairing_code, new_expires_in_secs)?;
        s.renderer.line(MessageStyle::Info, BROWSER_PAIRING_INSTRUCTION)?;
        return Ok(SlashCommandControl::Continue);
    }

    let bridge = ActiveWebmcpBridge::start(
        &s.config.workspace,
        s.vt_cfg.as_ref(),
        &origin,
        s.webmcp_prompt_sender.clone(),
        s.harness_emitter.as_ref().map(|e| (e.clone(), s.handle.clone())),
    )
    .await?;
    let endpoint = bridge.endpoint().to_string();
    let pairing_code = bridge.pairing_code().to_string();
    let expires_in_secs = bridge.pairing_expires_in_secs();
    if let Some(emitter) = s.harness_emitter.as_ref() {
        emitter.attach_webmcp_event_hub(bridge.event_hub())?;
    }
    let previous_bridge = s.webmcp_bridge.replace(bridge);
    drop(previous_bridge);

    s.renderer.line(MessageStyle::Info, "Active WebMCP bridge started.")?;
    render_bridge_details(s, &endpoint, &origin, &pairing_code, expires_in_secs)?;
    s.renderer.line(MessageStyle::Info, BROWSER_PAIRING_INSTRUCTION)?;
    s.renderer.line(
        MessageStyle::Info,
        "Browser writes remain proposals; VT Code's terminal permission flow is authoritative.",
    )?;
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_show_webmcp_status(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    if let Some((endpoint, pairing_origin, pairing_code, expires_in_secs)) =
        s.webmcp_bridge.as_ref().map(bridge_details)
    {
        s.renderer
            .line(MessageStyle::Info, "WebMCP is listening in the active VT Code session.")?;
        render_bridge_details(s, &endpoint, &pairing_origin, &pairing_code, expires_in_secs)?;
        s.renderer.line(MessageStyle::Info, BROWSER_PAIRING_INSTRUCTION)?;
        s.renderer.line(
            MessageStyle::Info,
                "To issue a pairing for another configured origin, run `/webmcp connect <exact-browser-origin>`; use `--replace` to revoke current sessions.",
        )?;
    } else {
        s.renderer.line(
            MessageStyle::Info,
            "WebMCP is not listening. Use `/webmcp connect http://localhost:5173` to attach the browser editor.",
        )?;
    }
    render_webmcp_command_guide(s)?;
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_show_webmcp_help(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    render_webmcp_command_guide(s)?;
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_stop_webmcp(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    let Some((endpoint, pairing_origin, pairing_code, expires_in_secs)) = s.webmcp_bridge.as_ref().map(bridge_details)
    else {
        s.renderer
            .line(MessageStyle::Info, "WebMCP was not listening in this session.")?;
        return Ok(SlashCommandControl::Continue);
    };

    s.renderer
        .line(MessageStyle::Info, "WebMCP is listening in the active VT Code session.")?;
    render_bridge_details(s, &endpoint, &pairing_origin, &pairing_code, expires_in_secs)?;

    if !s.renderer.supports_inline_ui() {
        s.renderer.line(
            MessageStyle::Error,
            "Disconnecting the WebMCP bridge requires an interactive terminal confirmation.",
        )?;
        return Ok(SlashCommandControl::Continue);
    }
    if !super::ui::ensure_selection_ui_available(s, "confirming WebMCP disconnect")? {
        return Ok(SlashCommandControl::Continue);
    }

    let confirmed = confirm_webmcp_action(
        s,
        "Disconnect WebMCP bridge",
        vec![
            format!("Disconnect the bridge at {endpoint}?"),
            "All browser connections will close and their pairing sessions will be revoked.".to_string(),
            "This does not change workspace files.".to_string(),
        ],
        "Disconnect bridge",
        "Stop the listener and revoke browser sessions",
    )
    .await?;
    if !confirmed {
        s.renderer.line(MessageStyle::Info, "WebMCP disconnect cancelled.")?;
        return Ok(SlashCommandControl::Continue);
    }

    if s.webmcp_bridge.take().is_some() {
        s.renderer
            .line(MessageStyle::Info, "WebMCP stopped; browser pairings were revoked.")?;
    }
    Ok(SlashCommandControl::Continue)
}

fn bridge_details(bridge: &ActiveWebmcpBridge) -> (String, String, String, u64) {
    (
        bridge.endpoint().to_string(),
        bridge.pairing_origin().to_string(),
        bridge.pairing_code().to_string(),
        bridge.pairing_expires_in_secs(),
    )
}

fn render_bridge_details(
    s: &mut Session<'_>,
    endpoint: &str,
    origin: &str,
    pairing_code: &str,
    expires_in_secs: u64,
) -> Result<()> {
    s.renderer.line(MessageStyle::Info, &format!("WebSocket: {endpoint}"))?;
    s.renderer.line(MessageStyle::Info, &format!("Browser origin: {origin}"))?;
    s.renderer.line(
        MessageStyle::Info,
        &format!("Pairing code: {pairing_code} (expires in {expires_in_secs} seconds; one-time)"),
    )?;
    Ok(())
}

fn render_webmcp_command_guide(s: &mut Session<'_>) -> Result<()> {
    for line in WEBMCP_COMMAND_GUIDE {
        s.renderer.line(MessageStyle::Info, line)?;
    }
    Ok(())
}

async fn confirm_webmcp_action(
    s: &mut Session<'_>,
    title: &str,
    lines: Vec<String>,
    confirm_title: &str,
    confirm_subtitle: &str,
) -> Result<bool> {
    s.handle.show_list_modal(
        title.to_string(),
        lines,
        vec![
            InlineListItem {
                title: confirm_title.to_string(),
                subtitle: Some(confirm_subtitle.to_string()),
                badge: Some("Confirm".to_string()),
                selection: Some(InlineListSelection::ConfigAction(CONFIRM_WEBMCP_ACTION.to_string())),
                search_value: Some("confirm proceed yes".to_string()),
                ..Default::default()
            },
            InlineListItem {
                title: "Cancel".to_string(),
                subtitle: Some("Leave the current WebMCP bridge unchanged".to_string()),
                selection: Some(InlineListSelection::ConfigAction(CANCEL_WEBMCP_ACTION.to_string())),
                search_value: Some("cancel keep current no".to_string()),
                ..Default::default()
            },
        ],
        Some(InlineListSelection::ConfigAction(CANCEL_WEBMCP_ACTION.to_string())),
        None,
    );

    let Some(selection) = super::ui::wait_for_list_modal_selection(s).await else {
        return Ok(false);
    };
    Ok(matches!(
        selection,
        InlineListSelection::ConfigAction(action) if action == CONFIRM_WEBMCP_ACTION
    ))
}
