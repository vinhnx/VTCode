use anyhow::Context;
use vtcode_agent_plugins::{install_plugin, user_plugin_root};

pub(super) async fn handle_add(source: String, name: Option<String>) -> anyhow::Result<()> {
    // `install` runs `git clone` (a blocking subprocess) and recursive
    // filesystem copies; run it off the async executor. See `# Blocking`
    // docs in `src/agent/runloop/git.rs`.
    let installed = tokio::task::spawn_blocking(move || install_plugin(&user_plugin_root()?, &source, name))
        .await
        .context("plugin install task panicked")?
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    println!("Installed plugin {} to {}", installed.name, installed.path.display());
    println!(
        "Validated: {} skill(s), {} MCP server(s)",
        installed.loaded.skills.len(),
        installed.loaded.mcp.as_ref().map(|m| m.servers.len()).unwrap_or(0)
    );
    Ok(())
}
