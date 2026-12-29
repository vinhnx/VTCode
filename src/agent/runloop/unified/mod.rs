pub(crate) mod async_mcp_manager;
pub(crate) mod auto_permission;

mod config_section_headings;
pub(crate) mod context_manager;

mod diagnostics;
pub(crate) mod display;
pub(crate) mod external_editor;
pub(crate) mod external_url_guard;
pub(crate) mod fast_mode;
pub(crate) mod goal_claim;
mod goal_tracker_view;
mod incremental_system_prompt;
mod inline_events;
pub(crate) mod instruction_audit;
mod task_tracker_view;
pub(crate) use inline_events::QueuedInput;
pub(crate) use inline_events::harness::{HarnessEventEmitter, resolve_event_log_path};
mod intent_extractor;
pub(crate) mod interactive_features;
pub(crate) mod overlay_prompt;
pub(crate) mod quit_guard;
pub(crate) mod url_guard;

mod mcp_support;
mod mcp_tool_manager;
mod model_selection;
pub(crate) use model_selection::{best_effort_reasoning, highest_supported_reasoning};
mod model_switch_compaction;
pub(crate) mod palettes;
pub(crate) mod plan_blocks;
pub(crate) mod planning_workflow;
mod planning_workflow_state;
mod postamble;
pub(crate) mod program_resume;
mod progress;
mod prompts;
mod request_user_input;
pub(crate) mod run_loop_context;
mod session_runtime;
mod session_settings;
pub(crate) mod session_setup;
pub(crate) mod settings_interactive;
pub(crate) mod setup_repairs;
mod shell;
pub(crate) mod state;
mod status_line;
mod status_line_command;
pub(crate) mod stop_requests;
pub(crate) mod stream_sanitization;
mod text_editor;
pub(crate) mod tool_catalog;
pub(crate) mod tool_output_handler;
mod tool_pipeline;
mod tool_reads;
mod tool_routing;
mod tool_summary;
mod tool_summary_helpers;
#[cfg(test)]
mod tool_summary_tests;
pub(crate) mod turn;
mod ui_interaction;
mod ui_interaction_stream;
mod ui_interaction_stream_helpers;
#[cfg(test)]
mod ui_interaction_tests;
mod wait_feedback;
pub(crate) mod webmcp;
pub(crate) mod wizard_modal;
mod workspace_links;

// Reasoning utilities (centralized)
pub(crate) mod reasoning;

// Optimization and safety modules
pub(crate) mod tool_call_safety;

pub(crate) use intent_extractor::extract_action_from_messages;
pub(crate) use session_runtime::UnifiedSessionRuntime;
/// Restated so the tool-output renderer can share the exec-session predicate
/// without exposing the whole pipeline module.
pub(crate) use tool_pipeline::is_exec_session_tool_name;
