use super::*;
use vtcode_config::SubagentSource;
use vtcode_config::core::permissions::AgentPermissionsConfig;

#[test]
fn next_agent_name_starts_with_first_sorted_agent() {
    let specs = vec![test_subagent_spec("beta"), test_subagent_spec("alpha")];

    assert_eq!(next_agent_name(&default_active_primary_agent(), &specs), Some("alpha".to_string()));
}

#[test]
fn next_agent_name_cycles_to_next_sorted_agent() {
    let specs = vec![test_subagent_spec("beta"), test_subagent_spec("alpha")];
    let active = ActivePrimaryAgent::from_spec(&specs[1]);

    assert_eq!(next_agent_name(&active, &specs), Some("beta".to_string()));
}

#[test]
fn next_agent_name_cycles_last_agent_to_first() {
    let specs = vec![test_subagent_spec("build"), test_subagent_spec("duck")];
    let active = ActivePrimaryAgent::from_spec(&specs[1]);

    assert_eq!(next_agent_name(&active, &specs), Some("build".to_string()));
}

#[test]
fn cycle_names_put_builtin_auto_last_before_custom_agents() {
    let specs = vec![
        test_subagent_spec("zeta"),
        test_subagent_spec("auto"),
        test_subagent_spec("plan"),
        test_subagent_spec("build"),
        test_subagent_spec("duck"),
        test_subagent_spec("alpha"),
    ];

    assert_eq!(
        cycle_names(&specs),
        vec![
            "build".to_string(),
            "duck".to_string(),
            "plan".to_string(),
            "auto".to_string(),
            "alpha".to_string(),
            "zeta".to_string(),
        ]
    );
}

#[test]
fn next_agent_name_skips_non_primary_subagents() {
    let mut worker = test_subagent_spec("worker");
    worker.mode = vtcode_config::AgentMode::Subagent;
    let specs = vec![worker, test_subagent_spec("duck")];

    assert_eq!(next_agent_name(&default_active_primary_agent(), &specs), Some("duck".to_string()));
}

#[test]
fn auto_and_plan_remain_reachable_when_cycling_agents() {
    let mut auto = test_subagent_spec("auto");
    auto.permissions = AgentPermissionsConfig::new(PermissionDefault::Auto);
    let specs = vec![test_subagent_spec("build"), test_subagent_spec("plan"), auto];

    let build = ActivePrimaryAgent::from_spec(&specs[0]);
    let plan = ActivePrimaryAgent::from_spec(&specs[1]);

    assert_eq!(next_agent_name(&build, &specs), Some("plan".to_string()));
    assert_eq!(next_agent_name(&plan, &specs), Some("auto".to_string()));
    assert!(needs_trust(&specs, "auto"));
}

fn default_active_primary_agent() -> ActivePrimaryAgent {
    vtcode_core::primary_agent::ActivePrimaryAgentState::default().active().clone()
}

fn test_subagent_spec(name: &str) -> SubagentSpec {
    SubagentSpec {
        name: name.to_string(),
        permissions: AgentPermissionsConfig::new(PermissionDefault::Ask),
        mode: vtcode_config::AgentMode::Primary,
        source: SubagentSource::ProjectVtcode,
        ..Default::default()
    }
}
