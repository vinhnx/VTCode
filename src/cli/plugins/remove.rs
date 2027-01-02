use anyhow::Context;
use vtcode_agent_plugins::{remove_plugin, user_plugin_root};

pub(super) async fn handle_remove(name: &str) -> anyhow::Result<()> {
    let name = name.to_string();
    // `remove` does a blocking recursive `remove_dir_all`; run it off the
    // async executor. See `# Blocking` docs in `src/agent/runloop/git.rs`.
    tokio::task::spawn_blocking({
        let name = name.clone();
        move || remove_plugin(&user_plugin_root()?, &name)
    })
    .await
    .context("plugin remove task panicked")?
    .map_err(|e| anyhow::anyhow!("{e}"))?;

    println!("Removed plugin {}", name);
    Ok(())
}
