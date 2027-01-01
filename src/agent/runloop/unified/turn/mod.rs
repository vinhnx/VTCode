#[path = "session_loop_runner/background_completion.rs"]
pub(crate) mod background_completion;
pub(crate) mod compaction;
pub(crate) mod context;
mod finalization;
pub(crate) mod guards;
pub(crate) mod harmony;
pub(crate) mod primary_agent_display;
pub(crate) mod primary_agent_runtime;
pub(crate) mod primary_agent_switch;
pub(crate) mod provider_noise;
mod recovery_flow;
pub(crate) mod session;
mod session_loop;
pub(crate) mod tool_outcomes;
pub(crate) mod turn_helpers;
mod turn_loop;
mod turn_loop_helpers;
pub(in crate::agent::runloop::unified) mod turn_processing;
pub(crate) mod utils;
pub(crate) mod workspace;

pub(crate) use context::TurnOutcomeContext;
pub(crate) use session_loop::{
    Session, exec_task_description, is_harness_authored_prompt, load_recent_prompts, run_single_agent_loop_unified,
    run_single_agent_loop_unified_with_host,
};
pub(crate) use tool_outcomes::apply_turn_outcome;
pub(crate) use turn_loop::run_turn_loop;
pub(crate) use turn_loop_helpers::{SteeredImageInput, is_background_wake_up, is_internal_harness_follow_up};
