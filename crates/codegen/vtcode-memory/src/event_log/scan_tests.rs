use super::{SessionManifest, TurnIndex, TurnIndexEntry, infer_scan_turn_base};
use crate::manifest::PendingCapRewrite;
use std::collections::VecDeque;

/// Deterministic LCG so the sweep is reproducible without a new dependency.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 11
    }

    fn below(&mut self, bound: u64) -> u64 {
        if bound == 0 { 0 } else { self.next() % bound }
    }
}

fn entry(turn_number: u64, start_offset: u64, end_offset: u64) -> TurnIndexEntry {
    TurnIndexEntry {
        turn_number,
        start_offset,
        end_offset,
        event_count: 1,
        ts: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn manifest(persisted_file_len: Option<u64>, retained_turn_base: Option<u64>, turn_count: u64) -> SessionManifest {
    let mut m = SessionManifest::new("scan-test");
    m.persisted_file_len = persisted_file_len;
    m.retained_turn_base = retained_turn_base;
    m.turn_count = turn_count;
    m
}

fn index(entries: Vec<TurnIndexEntry>) -> TurnIndex {
    TurnIndex {
        entries: entries.into_iter().collect::<VecDeque<_>>(),
    }
}

/// The recovery base must never be 0 (turn ordinals are 1-based), must honor
/// a matching pending-rewrite marker above every other source, and must
/// resolve a shortened file to the first retained indexed turn.
#[test]
fn scan_turn_base_invariants_hold_for_generated_states() {
    let mut rng = Lcg(0x5ca1ab1e);
    for case in 0..256 {
        // Valid, non-overlapping index over `previous_len` bytes.
        let turns = 1 + rng.below(5);
        let mut entries = Vec::new();
        let mut offset = 0u64;
        for turn in 1..=turns {
            let len = 1 + rng.below(20);
            entries.push(entry(turn, offset, offset + len));
            offset += len;
        }
        let previous_len = offset;
        let idx = index(entries.clone());

        let file_len = rng.below(previous_len + 40);
        let retained_base = 1 + rng.below(turns + 2);
        let man = manifest(Some(previous_len), Some(retained_base), turns);
        let pending = (rng.below(2) == 0).then(|| PendingCapRewrite {
            previous_file_len: previous_len + rng.below(10),
            new_file_len: if rng.below(2) == 0 { file_len } else { file_len + 1 },
            retained_turn_base: 1 + rng.below(turns + 3),
        });

        let base = infer_scan_turn_base(Some(&man), Some(&idx), pending.as_ref(), file_len);
        assert!(base >= 1, "case {case}: turn base must stay 1-based");

        let marker_matches = pending
            .as_ref()
            .is_some_and(|p| p.new_file_len == file_len && p.new_file_len < p.previous_file_len);
        if marker_matches {
            let p = pending.as_ref().expect("marker present");
            assert_eq!(base, p.retained_turn_base.max(1), "case {case}: marker must win");
            continue;
        }

        if previous_len > file_len {
            // Shortened file: the removed prefix is previous_len - file_len.
            let removed_prefix = previous_len - file_len;
            let first_retained = entries
                .iter()
                .find(|e| e.start_offset >= removed_prefix && e.end_offset <= previous_len)
                .map(|e| e.turn_number);
            match first_retained {
                Some(expected) => {
                    assert_eq!(base, expected, "case {case}: shortened file resolves to first retained turn");
                }
                None if removed_prefix >= previous_len => {
                    assert_eq!(base, turns + 1, "case {case}: all-evicted preserves next ordinal");
                }
                None => assert_eq!(base, retained_base, "case {case}: falls back to manifest base"),
            }
        } else {
            assert_eq!(base, retained_base, "case {case}: unshortened file uses manifest base");
        }
    }
}

#[test]
fn scan_turn_base_defaults_to_one_without_metadata() {
    assert_eq!(infer_scan_turn_base(None, None, None, 0), 1);
    assert_eq!(infer_scan_turn_base(None, None, None, 4096), 1);
    let man = manifest(None, None, 0);
    assert_eq!(infer_scan_turn_base(Some(&man), None, None, 10), 1);
}
