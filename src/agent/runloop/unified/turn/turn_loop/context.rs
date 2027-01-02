use super::*;

pub(crate) struct TurnLoopOutcome {
    pub result: TurnLoopResult,
    pub turn_modified_files: BTreeSet<PathBuf>,
    pub turn_diagnostics: vtcode_core::core::agent::snapshots::SnapshotTurnDiagnostics,
    /// When set, the interaction loop should switch the active primary agent
    /// to this name after the turn completes.
    pub pending_primary_agent: Option<String>,
    /// Typed destination and policy selected at the plan approval boundary.
    pub pending_plan_execution_target: Option<crate::agent::runloop::unified::planning_workflow::PlanExecutionTarget>,
    /// When true, the plan was approved via the inline confirmation overlay
    /// inside the turn loop and the session loop must push an execution
    /// directive before starting the next turn so the model begins
    /// implementation immediately.
    pub plan_approved_execution_pending: bool,
    /// Whether the turn's final response came from deterministic recovery
    /// fallback rather than a confirmed model synthesis.
    pub final_response_was_fallback: bool,
    /// Final model response from this turn, when available.
    pub final_model_response: Option<String>,
    /// Reply kept when the text cap ended the turn. It is commentary, never
    /// evidence that a goal finished, but it shows where the work stands.
    pub capped_model_response: Option<String>,
    /// Whether the provider refused this turn's request. The session loop
    /// rolls a refused turn out of model-visible history and skips every
    /// auto-continue and recovery path for it.
    pub refused: bool,
}

impl TurnLoopOutcome {
    /// A turn that ended with `result` and nothing else to report.
    pub(crate) fn new(result: TurnLoopResult) -> Self {
        Self {
            result,
            turn_modified_files: BTreeSet::new(),
            turn_diagnostics: Default::default(),
            pending_primary_agent: None,
            pending_plan_execution_target: None,
            plan_approved_execution_pending: false,
            final_response_was_fallback: false,
            final_model_response: None,
            capped_model_response: None,
            refused: false,
        }
    }
}

pub(crate) struct ActiveSettingsContext<'a> {
    pub receiver: &'a mut UnboundedReceiver<SessionSettingsControl>,
    pub header_context: &'a mut InlineHeaderContext,
    pub session_bootstrap: &'a SessionBootstrap,
    pub thread_handle: &'a vtcode_core::core::threads::ThreadRuntimeHandle,
}
