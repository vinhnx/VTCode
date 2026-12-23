use super::*;

use crate::agent::runloop::unified::turn::load_recent_prompts;

pub(super) async fn handle_recent_prompts_request(
    context: &ServiceContext,
    request: &Request,
) -> Result<(Value, bool)> {
    let params: protocol::RecentPromptsParams = parse_params(&request.params)?;
    let prompts: Vec<protocol::RecentPrompt> =
        load_recent_prompts(params.scope, &context.workspace, protocol::MAX_RECENT_PROMPTS)
            .await?
            .into_iter()
            .map(|prompt| protocol::RecentPrompt {
                content: prompt.content,
                session_id: prompt.session_id,
            })
            .collect();
    let result = protocol::RecentPromptsResult { scope: params.scope, prompts };
    Ok((serde_json::to_value(result)?, false))
}
