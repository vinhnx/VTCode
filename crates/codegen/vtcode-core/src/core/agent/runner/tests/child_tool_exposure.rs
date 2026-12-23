//! Delegated children: every tool a child is offered must also be callable.

use super::*;
use crate::subagents::{build_child_config, filter_child_tools};

/// Build a runner the way the child loop does, up to the toolset override.
async fn child_runner(workspace: &TempDir, agent: &str, profile: ToolProfile) -> (AgentRunner, Vec<String>) {
    let spec = vtcode_config::builtin_subagents()
        .into_iter()
        .find(|spec| spec.name == agent)
        .expect("builtin subagent");
    let model = ModelId::default();
    let mut parent = VTCodeConfig::default();
    parent.tools.profile = profile;
    // The provider runs its hosted tool search itself; it never reaches dispatch.
    parent.provider.anthropic.tool_search.enabled = false;
    let config = build_child_config(&parent, &spec, &model.as_str(), None, false);
    let mut runner = Box::pin(AgentRunner::new_with_bootstrap(
        crate::subagents::agent_type_for_spec(&spec),
        model,
        "test-key".to_string(),
        workspace.path().to_path_buf(),
        format!("thread-child-{agent}"),
        RunnerSettings { reasoning_effort: None, verbosity: None },
        None,
        ThreadBootstrap::new(None),
        Some(config),
    ))
    .await
    .expect("runner");
    runner.set_quiet(true);
    runner.set_subagent_mode(true);
    if spec.is_read_only() {
        runner.set_read_only_child();
    }
    runner.set_active_primary_agent(ActivePrimaryAgent::from_spec(&spec));
    let definitions = filter_child_tools(
        &spec,
        runner.build_universal_tools().await.expect("child tools"),
        spec.is_read_only(),
        false,
    );
    let names: Vec<String> = definitions.iter().map(|tool| tool.function_name().to_string()).collect();
    runner.set_tool_definitions_override(definitions);
    runner.enable_full_auto(&names).await;
    (runner, names)
}

const PROFILES: [ToolProfile; 2] = [ToolProfile::VtCode, ToolProfile::AdvancedVtCode];

#[tokio::test]
async fn every_tool_offered_to_a_builtin_child_is_callable() {
    for profile in PROFILES {
        for agent in ["explorer", "worker"] {
            let workspace = TempDir::new().expect("workspace");
            let (runner, names) = child_runner(&workspace, agent, profile).await;
            assert!(!names.is_empty(), "{agent} has no tools in {profile:?}");
            for name in &names {
                assert!(
                    runner.is_valid_tool(name).await,
                    "{agent} is offered `{name}` in {profile:?} but calling it is denied: {names:?}"
                );
            }
        }
    }
}

#[tokio::test]
async fn explorer_reads_a_line_range_and_cannot_write() {
    for profile in PROFILES {
        let workspace = TempDir::new().expect("workspace");
        fs::write(workspace.path().join("notes.txt"), "alpha\nbeta\ngamma\n").expect("fixture");
        let (runner, mut names) = child_runner(&workspace, "explorer", profile).await;
        names.sort();
        assert_eq!(names, [tools::CODE_SEARCH, tools::LIST_FILES, tools::READ_FILE], "{profile:?}");

        let mut state = AgentSessionState::new("thread-child-read".to_string(), 1, 8_000);
        // Models quote numbers; the published schema must not start rejecting them.
        for offset in [json!(2), json!("2")] {
            let prepared = runner
                .admit_tool_call(tools::READ_FILE, json!({"path": "notes.txt", "offset": offset}), &mut state)
                .expect("read is admitted");
            let output = runner
                .execute_prepared_tool_internal(&prepared)
                .await
                .result
                .expect("read succeeds");
            let content = output["content"].as_str().expect("content");
            assert!(content.contains("beta") && !content.contains("alpha"), "{content}");
        }

        for denied in [
            tools::WRITE_FILE,
            tools::EDIT_FILE,
            tools::APPLY_PATCH,
            tools::EXEC_COMMAND,
        ] {
            assert!(!runner.is_valid_tool(denied).await, "explorer must not call `{denied}` in {profile:?}");
        }
    }
}

#[tokio::test]
async fn writable_child_reads_through_exec_command_only() {
    let workspace = TempDir::new().expect("workspace");
    let (runner, names) = child_runner(&workspace, "worker", ToolProfile::VtCode).await;
    assert!(names.iter().any(|name| name == tools::EXEC_COMMAND));
    for tool in [tools::READ_FILE, tools::LIST_FILES] {
        assert!(!names.iter().any(|name| name == tool), "worker is offered `{tool}`");
        assert!(!runner.is_valid_tool(tool).await, "worker may call `{tool}`");
    }
}

#[tokio::test]
async fn read_deny_rule_blocks_a_namespaced_read_call() {
    // The deny must be judged against the canonical name, not the spelling.
    let workspace = TempDir::new().expect("workspace");
    let (mut runner, _) = child_runner(&workspace, "explorer", ToolProfile::VtCode).await;
    let mut state = AgentSessionState::new("thread-child-deny".to_string(), 1, 8_000);
    let call = json!({"path": "notes.txt"});
    assert!(runner.admit_tool_call("functions.read_file", call.clone(), &mut state).is_ok());

    let mut spec = vtcode_config::builtin_subagents()
        .into_iter()
        .find(|spec| spec.name == "explorer")
        .expect("explorer");
    spec.permissions.deny.push("Read".to_string());
    runner.set_active_primary_agent(ActivePrimaryAgent::from_spec(&spec));
    for name in [tools::READ_FILE, "functions.read_file"] {
        assert!(runner.admit_tool_call(name, call.clone(), &mut state).is_err(), "`{name}` escaped the deny rule");
    }
}

#[tokio::test]
async fn explorer_file_tools_stay_inside_the_workspace() {
    const SECRET: &str = "outside-secret-content";
    let root = TempDir::new().expect("root");
    let outside = root.path().join("outside");
    fs::create_dir(&outside).expect("outside directory");
    fs::write(outside.join("secret.txt"), SECRET).expect("outside file");
    let workspace = TempDir::new_in(root.path()).expect("workspace");
    fs::write(workspace.path().join("inside.txt"), "inside").expect("inside file");
    let mut escapes = vec!["../outside".to_string(), outside.display().to_string()];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, workspace.path().join("link")).expect("symlink");
        escapes.push("link".to_string());
    }

    let (runner, _) = child_runner(&workspace, "explorer", ToolProfile::VtCode).await;
    let mut state = AgentSessionState::new("thread-child-escape".to_string(), 1, 8_000);
    let inside = runner
        .admit_tool_call(tools::READ_FILE, json!({"path": "inside.txt"}), &mut state)
        .expect("inside read is admitted");
    assert!(runner.execute_prepared_tool_internal(&inside).await.result.is_ok());

    for directory in escapes {
        for (tool, path, leak) in [
            (tools::READ_FILE, format!("{directory}/secret.txt"), SECRET),
            (tools::LIST_FILES, directory.clone(), "secret.txt"),
        ] {
            // Refusing the call at admission is as good as failing it.
            let Ok(prepared) = runner.admit_tool_call(tool, json!({"path": path}), &mut state) else {
                continue;
            };
            let outcome = runner.execute_prepared_tool_internal(&prepared).await.result;
            assert!(outcome.is_err(), "`{tool}` followed `{path}` out of the workspace: {outcome:?}");
            assert!(!format!("{outcome:?}").contains(leak), "`{tool}` leaked through its error: {outcome:?}");
        }
    }
}
