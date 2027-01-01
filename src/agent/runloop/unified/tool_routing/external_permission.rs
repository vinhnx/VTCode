//! Permission prompts for tools that an external agent runs.

use super::*;

pub(crate) async fn prompt_external_tool_permission<S: UiSession + ?Sized>(
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    session: &mut S,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    default_placeholder: Option<String>,
    tool_name: &str,
    tool_args: Option<&Value>,
    display_name: &str,
    approval_learning_key: &str,
    approval_learning_label: &str,
    approval_reason: Option<&str>,
    approval_recorder: Option<&vtcode_core::tools::ApprovalRecorder>,
) -> Result<HitlDecision> {
    let learning_target = shell_approval::ApprovalLearningTarget::new(
        approval_learning_key.to_owned(),
        approval_learning_label.to_owned(),
    );
    prompt_tool_permission(
        display_name,
        tool_name,
        tool_args,
        &learning_target,
        renderer,
        handle,
        session,
        ctrl_c_state,
        ctrl_c_notify,
        default_placeholder,
        approval_reason,
        None,
        approval_recorder,
        None,
        false,
    )
    .await
}
