//! Links from an explanation to the recorded evidence behind it.

use anyhow::{Context, Result};
use vtcode_memory::explanation::ExplanationScope;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::InlineHandle;

use super::harness::HarnessEventEmitter;

/// Scheme of an evidence link. The rest is `session:offset:digest`.
pub(crate) const EVIDENCE_LINK_PREFIX: &str = "vtcode-evidence:";

/// Show the evidence behind `reference`. A malformed reference shows nothing.
pub(crate) async fn review_evidence(
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    emitter: Option<&HarnessEventEmitter>,
    reference: &str,
) -> Result<()> {
    let mut fields = reference.split(':');
    let session = fields.next();
    let offset = fields.next().and_then(|field| field.parse::<u64>().ok());
    let digest = fields.next();
    let (Some(emitter), Some(session), Some(offset), Some(digest), None) =
        (emitter, session, offset, digest, fields.next())
    else {
        return Ok(());
    };
    let evidence = async {
        let model = emitter.explanation(ExplanationScope::Session).await?;
        let reference = model
            .evidence_references()
            .into_iter()
            .find(|entry| entry.session_id == session && entry.offset == offset && entry.digest == digest)
            .context("evidence expired")?;
        emitter.evidence(reference, 0).await
    }
    .await;
    match evidence {
        Ok(page) => {
            handle.review_evidence(page.text.lines().map(str::to_owned).collect());
            Ok(())
        }
        Err(_) => renderer.line(MessageStyle::Warning, "Evidence is unavailable or expired."),
    }
}
