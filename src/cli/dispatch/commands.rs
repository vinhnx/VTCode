use crate::startup::StartupContext;
use anyhow::{Context, Result};
use vtcode_core::cli::args::{Cli, Commands, ExecSubcommand};
use vtcode_core::mcp::cli::handle_mcp_command;

use super::run::{
    handle_analyze_command, handle_ask_single_command, handle_chat_command, handle_resume_session_command,
};
use super::skills::dispatch_skills_command;
use crate::cli::acp::handle_acp_command;
use crate::cli::adapters::{ask_options, skills_options};
use crate::cli::anthropic_api::handle_anthropic_api_command;
use crate::cli::app_server::handle_app_server_command;
use crate::cli::bench_allocator::handle_bench_allocator_command;
use crate::cli::desktop_server::handle_desktop_server_command;
use crate::cli::plugins::dispatch_plugins_command;
use crate::cli::sandbox_debug::handle_sandbox_debug_command;
use crate::cli::session_store::handle_session_store_command;
use crate::cli::webmcp;
use crate::cli::{
    analyze, benchmark, config, create_project, desktop, exec, init, init_project, man, notify, revert, review,
    schedule, schema, secret, setup, skills, snapshots, trajectory, update,
};

pub(crate) async fn dispatch_command(args: &Cli, startup: &StartupContext, command: Commands) -> Result<()> {
    let cfg = &startup.config;
    let core_cfg = &startup.agent_config;
    let skip_confirmations = startup.skip_confirmations;
    let full_auto_requested = startup.full_auto_requested;

    // Register OpenAI-compatible custom providers for non-interactive CLI flows
    // such as `ask`, `review`, and `benchmark` before any provider is resolved.
    vtcode_core::llm::factory::register_custom_providers(&cfg.custom_providers);

    match command {
        Commands::Companion { command } => {
            crate::cli::companion_config::handle_companion_command(startup, command)?;
        }
        Commands::AgentClientProtocol { target } => {
            handle_acp_command(core_cfg, cfg, target).await?;
        }
        Commands::ToolPolicy { command } => {
            vtcode_core::cli::tool_policy_commands::handle_tool_policy_command(command).await?;
        }
        Commands::Mcp { command } => {
            handle_mcp_command(command, &startup.workspace).await?;
        }
        Commands::A2a { command } => {
            vtcode_core::cli::a2a::execute_a2a_command(command).await?;
        }
        Commands::Webmcp { command } => {
            webmcp::handle_webmcp_command(startup, args, command).await?;
        }
        Commands::AppServer { listen } => {
            handle_app_server_command(core_cfg, cfg, &listen).await?;
        }
        Commands::DesktopServer => {
            handle_desktop_server_command(startup).await?;
        }
        Commands::Desktop { app_path, install } => {
            desktop::handle_desktop_command(app_path, install).await?;
        }
        Commands::Models { command } => {
            vtcode_core::cli::models_commands::handle_models_command(args, &command).await?;
        }
        Commands::Pods { command } => {
            vtcode_core::cli::pods_commands::handle_pods_command(command).await?;
        }
        Commands::Continue => {
            // `continue` is normally intercepted in `resolve_action` and turned
            // into a resume-latest action. Handle it defensively here too so the
            // subcommand keeps working if the resolution path changes.
            let mode = if startup.custom_session_id.is_some() {
                crate::startup::SessionResumeMode::Fork("__latest__".to_string())
            } else {
                crate::startup::SessionResumeMode::Latest
            };
            handle_resume_session_command(
                core_cfg,
                mode,
                startup.resume_show_all,
                startup.custom_session_id.clone(),
                startup.summarize_fork,
                skip_confirmations,
            )
            .await?;
        }
        Commands::Chat | Commands::ChatVerbose => {
            handle_chat_command(
                core_cfg.clone(),
                startup.config.clone(),
                skip_confirmations,
                full_auto_requested,
                startup.primary_agent_explicitly_configured,
                startup.planning_entry_source,
            )
            .await?;
        }
        Commands::Ask { prompt, output_format } => {
            handle_ask_single_command(
                core_cfg.clone(),
                Some(cfg.clone()),
                prompt,
                ask_options(args, output_format, skip_confirmations),
            )
            .await?;
        }
        Commands::Exec {
            json,
            dry_run,
            events,
            last_message_file,
            command,
            prompt,
        } => {
            let command = exec::resolve_exec_command(command, prompt)?;
            let options = exec::ExecCommandOptions {
                json,
                dry_run,
                events_path: events,
                last_message_file,
                command,
                primary_agent_explicitly_configured: startup.primary_agent_explicitly_configured,
            };
            exec::handle_exec_command(core_cfg, cfg, options).await?;
        }
        Commands::Eval(args) => {
            let command = exec::resolve_exec_command(Some(ExecSubcommand::Eval(args)), None)?;
            let options = exec::ExecCommandOptions {
                json: false,
                dry_run: false,
                events_path: None,
                last_message_file: None,
                command,
                primary_agent_explicitly_configured: startup.primary_agent_explicitly_configured,
            };
            exec::handle_exec_command(core_cfg, cfg, options).await?;
        }
        Commands::Schedule { command } => {
            schedule::handle_schedule_command(startup, command).await?;
        }
        Commands::BackgroundSubagent(args) => {
            crate::cli::background_subagent::handle_background_subagent_command(startup, args).await?;
        }
        Commands::Review(review) => {
            let files = review.files.iter().map(|path| path.display().to_string()).collect::<Vec<_>>();
            let instructions = if review.instructions.is_empty() {
                None
            } else {
                Some(review.instructions.join(" "))
            };
            let spec = vtcode_core::review::build_review_spec_with_instructions(
                review.last_diff,
                review.target.clone(),
                files,
                review.style.clone(),
                instructions,
            )?;
            let options = review::ReviewCommandOptions {
                json: review.json,
                events_path: review.events.clone(),
                last_message_file: review.last_message_file.clone(),
                spec,
                primary_agent_explicitly_configured: startup.primary_agent_explicitly_configured,
            };
            review::handle_review_command(core_cfg, cfg, options).await?;
        }
        Commands::Schema { command } => {
            print!("{}", dispatch_schema_command(command, cfg).await?);
        }
        Commands::Analyze { analysis_type } => {
            handle_analyze_command(
                core_cfg.clone(),
                Some(cfg.clone()),
                analyze::AnalysisType::from_cli_arg(&analysis_type),
            )
            .await?;
        }
        Commands::Trajectory { file, top } => {
            trajectory::handle_trajectory_command(core_cfg, file, top).await?;
        }
        Commands::Debug { command } => {
            handle_sandbox_debug_command(startup, command).await?;
        }
        Commands::SessionStore { command } => {
            handle_session_store_command(command).await?;
        }
        Commands::Notify { title, message } => {
            notify::handle_notify_command(startup, title, message).await?;
        }
        Commands::CreateProject { name, features } => {
            create_project::handle_create_project_command(core_cfg, &name, &features).await?;
        }
        Commands::Revert { turn, partial, session } => {
            revert::handle_revert_command(core_cfg, turn, partial, session).await?;
        }
        Commands::Snapshots => {
            snapshots::handle_snapshots_command(core_cfg).await?;
        }
        Commands::CleanupSnapshots { max } => {
            snapshots::handle_cleanup_snapshots_command(core_cfg, Some(max)).await?;
        }
        Commands::Setup => {
            setup::handle_setup_command(&startup.workspace, &startup.config).await?;
        }
        Commands::Init { force } => {
            init::handle_init_command(&startup.workspace, force, false).await?;
        }
        Commands::Config { command, output, global } => {
            config::handle_config_command(output.as_deref(), global, command, &startup.workspace).await?;
        }
        Commands::Login { provider, device_code, from_codex, unofficial } => {
            let flags = crate::cli::auth::LoginFlags { device_code, from_codex, unofficial };
            crate::cli::auth::handle_login_command(Some(cfg), &startup.workspace, &provider, flags).await?;
        }
        Commands::Logout { provider } => {
            crate::cli::auth::handle_logout_command(Some(cfg), &provider).await?;
        }
        Commands::Auth { provider } => {
            crate::cli::auth::handle_show_auth_command(Some(cfg), provider.as_deref()).await?;
        }
        Commands::InitProject { name, force, migrate } => {
            init_project::handle_init_project_command(name, force, migrate).await?;
        }
        Commands::Benchmark { task_file, task, output, max_tasks } => {
            let options = benchmark::BenchmarkCommandOptions { task_file, inline_task: task, output, max_tasks };
            benchmark::handle_benchmark_command(core_cfg, cfg, options, full_auto_requested).await?;
        }
        Commands::Man { command, output, all_pages } => {
            if all_pages {
                let directory = output.context("--all-pages requires an output directory")?;
                man::handle_all_man_pages(&directory)?;
            } else {
                man::handle_man_command(command, output).await?;
            }
        }
        Commands::BenchAllocator(args) => {
            handle_bench_allocator_command(args).await?;
        }
        Commands::ListSkills {} => {
            let skills_options = skills_options(startup);
            skills::handle_skills_list(&skills_options).await?;
        }
        Commands::Secret(args) => {
            let command = args.command.unwrap_or(vtcode_core::cli::args::SecretSubcommand::List);
            secret::handle_secret_command(
                command,
                cfg,
                &startup.workspace,
                startup.config.agent.credential_storage_mode,
            )
            .await?;
        }
        Commands::Skills(skills_cmd) => {
            dispatch_skills_command(startup, skills_cmd).await?;
        }
        Commands::Plugins(plugins_cmd) => {
            dispatch_plugins_command(startup, plugins_cmd).await?;
        }
        Commands::AnthropicApi { port, host } => {
            handle_anthropic_api_command(core_cfg.clone(), port, host).await?;
        }
        Commands::Update {
            check,
            force,
            list,
            limit,
            pin,
            unpin,
            channel,
            show_config,
            with_desktop,
            without_desktop,
        } => {
            let options = update::UpdateCommandOptions {
                check_only: check,
                force,
                list,
                limit,
                pin,
                unpin,
                channel,
                show_config,
                desktop: desktop_choice_from_flags(with_desktop, without_desktop),
            };
            update::handle_update_command(options).await?;
        }
    }

    Ok(())
}

/// Map desktop flags to a choice. clap `conflicts_with` excludes both flags;
/// without-desktop wins defensively.
fn desktop_choice_from_flags(with_desktop: bool, without_desktop: bool) -> update::DesktopChoice {
    if without_desktop {
        update::DesktopChoice::Skip
    } else if with_desktop {
        update::DesktopChoice::Install
    } else {
        update::DesktopChoice::Prompt
    }
}

async fn dispatch_schema_command(
    command: vtcode_core::cli::args::SchemaCommands,
    config: &vtcode_core::config::VTCodeConfig,
) -> Result<String> {
    schema::handle_schema_command(command, config).await
}

#[cfg(test)]
mod tests {
    use super::{desktop_choice_from_flags, dispatch_schema_command};
    use crate::cli::update::DesktopChoice;
    use crate::startup::StartupContext;
    use clap::Parser;
    use std::fs;
    use tempfile::TempDir;
    use vtcode_commons::env_lock;
    use vtcode_core::cli::args::{Cli, Commands};
    use vtcode_core::config::ToolProfile;

    #[tokio::test]
    async fn schema_dispatch_receives_generic_profile_override_from_startup() {
        let env_guard = env_lock::lock();
        let temp = TempDir::new().expect("temp dir");
        fs::write(temp.path().join("vtcode.toml"), "[workspace]\nuse_root_config = true\n")
            .expect("write isolated workspace config");
        env_guard.set_var("OPENAI_API_KEY", "test");
        // The default provider resolved from the built-in config is OpenRouter,
        // so the startup context needs its key to initialize even though this
        // test only exercises the offline schema dispatch path.
        env_guard.set_var("OPENROUTER_API_KEY", "test");
        let args = Cli::parse_from([
            "vtcode",
            "--workspace",
            temp.path().to_str().expect("workspace path"),
            "-c",
            "tools.profile=advanced_vtcode",
            "schema",
            "tools",
            "--format",
            "ndjson",
            "--name",
            vtcode_core::config::constants::tools::CODE_SEARCH,
        ]);
        let startup = StartupContext::from_cli_args(&args).await.expect("startup context");
        let command = args.command.clone().expect("schema command");

        assert_eq!(startup.config.tools.profile, ToolProfile::AdvancedVtCode);
        let Commands::Schema { command } = command else {
            panic!("expected schema command");
        };
        let output = dispatch_schema_command(command, &startup.config)
            .await
            .expect("schema dispatch");

        assert!(output.contains("\"name\":\"code_search\""), "{output}");
    }

    #[test]
    fn desktop_flag_mapping_prefers_skip_then_install() {
        use DesktopChoice::{Install, Prompt, Skip};
        assert_eq!(desktop_choice_from_flags(false, false), Prompt);
        assert_eq!(desktop_choice_from_flags(true, false), Install);
        assert_eq!(desktop_choice_from_flags(false, true), Skip);
        // clap excludes this combination; without-desktop wins defensively.
        assert_eq!(desktop_choice_from_flags(true, true), Skip);
    }

    #[test]
    fn desktop_install_flag_parses_and_conflicts_with_path() {
        let args = Cli::parse_from(["vtcode", "desktop", "--install"]);
        let Commands::Desktop { app_path, install } = args.command.expect("desktop command") else {
            panic!("expected desktop command");
        };
        assert!(app_path.is_none());
        assert!(install);

        let conflict = Cli::try_parse_from(["vtcode", "desktop", "/tmp/VT Code.app", "--install"]);
        assert!(conflict.is_err(), "--install must conflict with an explicit path");
    }
}
