//! Sealed request prefix: messages already sent to the provider replay exactly
//! as they were sent.

use sha2::{Digest, Sha256};
use vtcode_core::llm::provider::Message;

/// The projected request history last sent to the provider, keyed by a digest
/// of the canonical (pre-projection) messages it was built from.
///
/// Preserved thinking binds each replayed thinking block to the exact message
/// prefix before it, and the prompt cache keys on the same bytes. Request
/// projections rewrite history (verifier-wait compaction, handoff dedup), so
/// re-projecting the whole history on every request can edit messages the
/// model already answered. Reusing the sent projection for an unchanged
/// canonical prefix and projecting only the appended tail keeps every sent
/// message byte-identical. When the canonical prefix no longer matches
/// (compaction, rewind, history repair, a route change that rescopes
/// messages), the prefix is dropped and the whole history is projected again.
#[derive(Debug, Default)]
pub(crate) struct SealedRequestPrefix {
    canonical_len: usize,
    canonical_digest: [u8; 32],
    projected: Vec<Message>,
}

impl SealedRequestPrefix {
    /// Builds the request view of `canonical`.
    ///
    /// `project_tail(tail, sealed_canonical)` projects the messages appended
    /// since the sealed prefix, reading the sealed canonical messages for
    /// context only. `finish` then runs over the whole request view for
    /// expiries the provider cannot apply itself. The result is sealed for the
    /// next request.
    pub(crate) fn project(
        &mut self,
        mut canonical: Vec<Message>,
        project_tail: impl FnOnce(&mut Vec<Message>, &[Message]),
        finish: impl FnOnce(&mut Vec<Message>),
    ) -> Vec<Message> {
        let sealed_len = if canonical.len() >= self.canonical_len {
            self.canonical_len
        } else {
            0
        };
        let mut hasher = Sha256::new();
        let mut hashed = canonical
            .get(..sealed_len)
            .unwrap_or_default()
            .iter()
            .all(|message| absorb(&mut hasher, message));
        let reuse = hashed && sealed_len > 0 && hasher.clone().finalize().as_slice() == self.canonical_digest;
        hashed &= canonical
            .get(sealed_len..)
            .unwrap_or_default()
            .iter()
            .all(|message| absorb(&mut hasher, message));

        let canonical_len = canonical.len();
        let (mut projected, tail_start) = if reuse {
            (std::mem::take(&mut self.projected), sealed_len)
        } else {
            (Vec::new(), 0)
        };
        let mut tail = canonical.split_off(tail_start);
        project_tail(&mut tail, &canonical);
        projected.append(&mut tail);
        finish(&mut projected);

        if hashed {
            self.canonical_len = canonical_len;
            self.canonical_digest = hasher.finalize().into();
            self.projected = projected.clone();
        } else {
            // Unhashable history cannot be proven unchanged next time.
            *self = Self::default();
        }
        projected
    }
}

/// Feeds one length-delimited message into the digest. Returns false when the
/// message cannot be serialized.
fn absorb(hasher: &mut Sha256, message: &Message) -> bool {
    match serde_json::to_vec(message) {
        Ok(bytes) => {
            hasher.update((bytes.len() as u64).to_le_bytes());
            hasher.update(&bytes);
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag_tail(tail: &mut [Message], _: &[Message]) {
        for message in tail.iter_mut() {
            message.content = format!("projected:{}", message.content.as_text()).into();
        }
    }

    fn user(text: &str) -> Message {
        Message::user(text.to_owned())
    }

    #[test]
    fn appended_history_reuses_the_sent_projection_byte_for_byte() {
        let mut sealed = SealedRequestPrefix::default();
        let first = sealed.project(vec![user("a"), user("b")], |tail, sealed| tag_tail(tail, sealed), |_| {});
        let second = sealed.project(
            vec![user("a"), user("b"), user("c")],
            |tail, sealed_canonical| {
                assert_eq!(sealed_canonical, [user("a"), user("b")]);
                assert_eq!(tail, &vec![user("c")]);
                tag_tail(tail, sealed_canonical);
            },
            |_| {},
        );
        assert_eq!(second[..first.len()], first[..]);
        assert_eq!(second[2].content.as_text(), "projected:c");
    }

    #[test]
    fn a_changed_or_shorter_prefix_projects_everything_again() {
        let mut sealed = SealedRequestPrefix::default();
        sealed.project(vec![user("a"), user("b")], |tail, sealed| tag_tail(tail, sealed), |_| {});
        let rewritten = sealed.project(
            vec![user("summary"), user("b"), user("c")],
            |tail, sealed_canonical| {
                assert!(sealed_canonical.is_empty(), "a compacted prefix must not reuse the old projection");
                assert_eq!(tail.len(), 3);
                tag_tail(tail, sealed_canonical);
            },
            |_| {},
        );
        assert_eq!(rewritten[0].content.as_text(), "projected:summary");

        let shorter = sealed.project(
            vec![user("summary")],
            |tail, sealed_canonical| {
                assert!(sealed_canonical.is_empty());
                assert_eq!(tail.len(), 1);
            },
            |_| {},
        );
        assert_eq!(shorter.len(), 1);
    }

    #[test]
    fn finish_runs_over_the_whole_view_and_its_output_is_what_gets_sealed() {
        let mut sealed = SealedRequestPrefix::default();
        let first = sealed.project(
            vec![user("a"), user("drop")],
            |tail, sealed| tag_tail(tail, sealed),
            |view| {
                view.retain(|message| message.content.as_text() != "projected:drop");
            },
        );
        assert_eq!(first, [user("projected:a")]);
        let second =
            sealed.project(vec![user("a"), user("drop"), user("c")], |tail, sealed| tag_tail(tail, sealed), |_| {});
        assert_eq!(second, [user("projected:a"), user("projected:c")]);
    }
}
