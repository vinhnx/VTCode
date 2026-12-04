use super::*;

pub(super) async fn read(context: &ServiceContext, request: &Request) -> Result<(Value, bool)> {
    let params: protocol::SessionOutputReadParams = parse_params(&request.params)?;
    if params.request_id.is_empty() || params.request_id.len() > 128 {
        bail!("invalid session output request identity");
    }
    if params.item_id.is_empty() || params.item_id.len() > 512 {
        bail!("invalid session output item identity");
    }
    let (spool_path, generation) = {
        let state = context.state.lock().await;
        if state.session_id.as_deref() != Some(params.session_id.as_str()) {
            bail!("session is not selected");
        }
        let live_path = state.live_output_spools.get(&params.item_id).filter(|spool| {
            spool.session_id == params.session_id && Some(spool.generation) == state.runtime_generation
        });
        let path = live_path
            .map(|spool| &spool.path)
            .or_else(|| state.restored_output_spools.get(&params.item_id))
            .cloned()
            .ok_or_else(|| anyhow!("no more captured output is available"))?;
        (path, state.runtime_generation)
    };
    let workspace = context.workspace.clone();
    let offset = params.offset;
    let text_page = tokio::task::spawn_blocking(move || read_restored_spool_page(&workspace, &spool_path, offset))
        .await
        .context("tool output page task failed")??;
    {
        let state = context.state.lock().await;
        if state.session_id.as_deref() != Some(params.session_id.as_str()) || state.runtime_generation != generation {
            bail!("session or runtime changed while reading captured output");
        }
    }
    let page = protocol::SessionOutputPage {
        session_id: params.session_id,
        request_id: params.request_id,
        item_id: params.item_id,
        offset,
        next_offset: text_page.next_offset,
        total_bytes: text_page.total_bytes,
        text: text_page.text,
        has_more: text_page.next_offset < text_page.total_bytes,
    };
    Ok((serde_json::to_value(page)?, false))
}
