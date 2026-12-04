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
        // Only a live spool belongs to one runtime generation; restored spools
        // are carried across config restarts and stay valid after one.
        let (path, generation) = match live_path {
            Some(spool) => (spool.path.clone(), Some(state.runtime_generation)),
            None => (
                state
                    .restored_output_spools
                    .get(&params.item_id)
                    .cloned()
                    .ok_or_else(|| anyhow!("no more captured output is available"))?,
                None,
            ),
        };
        (path, generation)
    };
    let workspace = context.workspace.clone();
    let offset = params.offset;
    let text_page = tokio::task::spawn_blocking(move || read_restored_spool_page(&workspace, &spool_path, offset))
        .await
        .context("tool output page task failed")??;
    {
        let state = context.state.lock().await;
        if !read_still_valid(state.session_id.as_deref(), state.runtime_generation, &params.session_id, generation) {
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

/// Whether a finished page read still belongs to the selected session. A live
/// spool (`live_generation` is `Some`) is also tied to the runtime that wrote
/// it; a restored spool survives config restarts, so only the session counts.
fn read_still_valid(
    current_session: Option<&str>,
    current_generation: Option<uuid::Uuid>,
    session: &str,
    live_generation: Option<Option<uuid::Uuid>>,
) -> bool {
    current_session == Some(session) && live_generation.is_none_or(|generation| generation == current_generation)
}

#[cfg(test)]
mod tests {
    use super::read_still_valid;

    #[test]
    fn restored_reads_survive_a_runtime_restart_but_live_reads_do_not() {
        let before = Some(uuid::Uuid::new_v4());
        let after = Some(uuid::Uuid::new_v4());
        assert!(read_still_valid(Some("s"), after, "s", None), "restored spool after restart");
        assert!(read_still_valid(Some("s"), before, "s", Some(before)), "live spool, same runtime");
        assert!(!read_still_valid(Some("s"), after, "s", Some(before)), "live spool, runtime restarted");
        assert!(!read_still_valid(Some("other"), before, "s", None), "session switched");
        assert!(!read_still_valid(None, before, "s", Some(before)), "session closed");
    }
}
