use super::*;

/// Forward a plan collected from the stream into the completed response so
/// response processing can validate and persist it through the normal planning
/// workflow. Streaming removes plan markup before rendering, while providers
/// may omit the same text from their completion payload; the semantic handoff
/// must therefore happen before any rendering-suppressed return.
pub(super) fn merge_streamed_plan_into_response(
    response: &mut uni::LLMResponse,
    streamed_plan_text: Option<String>,
    streamed_visible_content: &str,
) {
    let Some(plan_text) = streamed_plan_text.filter(|text| !text.trim().is_empty()) else {
        return;
    };

    let mut content = response
        .content
        .take()
        .filter(|text| !text.trim().is_empty())
        .or_else(|| (!streamed_visible_content.trim().is_empty()).then(|| streamed_visible_content.to_string()))
        .unwrap_or_default();

    if extract_any_plan(&content).plan_text.is_some() {
        response.content = Some(content);
        return;
    }

    if !content.trim().is_empty() {
        content.push_str("\n\n");
    }
    content.push_str("<proposed_plan>\n");
    content.push_str(plan_text.trim());
    content.push_str("\n</proposed_plan>");
    response.content = Some(content);
}
