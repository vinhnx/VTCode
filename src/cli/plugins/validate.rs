use vtcode_agent_plugins::LoadedPlugin;

pub(super) async fn handle_validate(path: &std::path::Path) -> anyhow::Result<()> {
    let loaded = LoadedPlugin::load_from_dir(path)?;
    println!("Valid plugin: {}", loaded.manifest.name);
    println!("Skills: {}", loaded.skills.len());
    if let Some(mcp) = &loaded.mcp {
        println!("MCP servers: {}", mcp.servers.len());
    }
    Ok(())
}
