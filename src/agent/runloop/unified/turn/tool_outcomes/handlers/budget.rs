use crate::agent::runloop::unified::turn::context::TurnContext;

pub(crate) fn record_tool_call_usage(ctx: &mut TurnContext<'_>) {
    ctx.harness_state.record_admitted_tool_call();
    ctx.harness_state.record_tool_call();
}
