use super::{LogState, TurnIndexEntry};

/// Build a `LogState` with `turns` fake turns, each having `events_per_turn`
/// events, starting at byte offset 0.
fn state_with_turns(turns: usize, events_per_turn: u64) -> LogState {
    let mut st = LogState::new("cap-test");
    st.manifest.event_count = (turns as u64) * events_per_turn;
    let mut offset = 0u64;
    for n in 1..=turns {
        st.index.entries.push_back(TurnIndexEntry {
            turn_number: n as u64,
            start_offset: offset,
            end_offset: offset + events_per_turn * 10,
            event_count: events_per_turn,
            ts: "2026-01-01T00:00:00Z".to_string(),
        });
        offset += events_per_turn * 10;
    }
    st
}

#[test]
fn no_eviction_when_under_cap() {
    let st = state_with_turns(3, 2); // 6 events
    assert!(st.plan_cap_eviction(10).is_none());
    assert_eq!(st.index.entries.len(), 3, "no turns should be evicted");
}

#[test]
fn no_eviction_when_cap_disabled() {
    let st = state_with_turns(5, 2); // 10 events
    assert!(st.plan_cap_eviction(0).is_none());
    assert_eq!(st.index.entries.len(), 5);
}

#[test]
fn evicts_oldest_turns_to_meet_cap() {
    // 5 turns × 2 events = 10 events; cap = 6 → need to evict 2 turns (4 events).
    let st = state_with_turns(5, 2);
    let plan = st.plan_cap_eviction(6).expect("eviction planned");
    assert_eq!(plan.evicted_event_count, 4, "should evict 4 events (2 turns)");
    assert_eq!(st.index.entries.len(), 5, "planning must not mutate state");
    // Truncate offset is the end of the last evicted turn.
    assert_eq!(plan.truncate_offset, 40); // 2 turns × 20 bytes each

    // Applying the plan leaves turns 3, 4, 5.
    let mut st = st;
    st.apply_cap_eviction(plan, 60);
    assert_eq!(st.index.entries.len(), 3, "should keep 3 turns");
    assert_eq!(st.index.entries[0].turn_number, 3);
    assert_eq!(st.index.entries[2].turn_number, 5);
}

#[test]
fn evicts_all_turns_when_cap_smaller_than_one_turn() {
    // 3 turns × 5 events = 15 events; cap = 3 → evict turns until ≤ 3 remain.
    // Each turn has 5 events, so evicting 2 turns leaves 5 (>3), evicting
    // 3 turns leaves 0.
    let st = state_with_turns(3, 5);
    let plan = st.plan_cap_eviction(3).expect("eviction planned");
    assert_eq!(plan.evicted_event_count, 15, "all events evicted");
    let mut st = st;
    st.apply_cap_eviction(plan, 0);
    assert_eq!(st.index.entries.len(), 0);
}

/// Deterministic pseudo-random sweep (no new dependency): an LCG drives
/// turn counts, per-turn event counts, caps, and the active-turn flag.
/// Invariants must hold for every generated state: planning never mutates,
/// eviction removes a strict oldest-first prefix, offsets rebase exactly by
/// the truncate offset, counts reconcile, the active turn is never evicted,
/// and the retained-turn base points at the first surviving turn.
#[test]
fn cap_eviction_invariants_hold_for_generated_states() {
    let mut state: u64 = 0xd1b5_4a32_d192_ed03;
    let mut next = move || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 33) as usize
    };

    for case in 0..256 {
        let turns = next() % 13;
        let events_per_turn = (next() % 7 + 1) as u64;
        let cap = (next() % 40) as u64;
        let in_turn = next() % 2 == 0;
        let mut st = state_with_turns(turns, events_per_turn);
        st.in_turn = in_turn;
        st.manifest.turn_count = turns as u64;

        let total_events = st.manifest.event_count;
        let last_end = st.index.entries.back().map(|entry| entry.end_offset).unwrap_or(0);
        let plan = st.plan_cap_eviction(cap as usize);

        // Planning is pure: state must be byte-identical afterwards.
        assert_eq!(st.manifest.event_count, total_events, "case {case}: planning mutated event_count");
        assert_eq!(st.index.entries.len(), turns, "case {case}: planning mutated the index");

        if cap == 0 || total_events <= cap {
            assert!(plan.is_none(), "case {case}: no eviction expected at cap {cap}");
            continue;
        }
        let Some(plan) = plan else {
            // Nothing evictable: only the active turn remains, or the index
            // is empty. Either way the plan must stay None.
            assert!(
                turns == 0 || (in_turn && turns == 1),
                "case {case}: expected an eviction plan for {turns} turns at cap {cap}"
            );
            continue;
        };

        let evicted = plan.evicted_turn_count;
        assert!(evicted >= 1 && evicted <= turns, "case {case}: evicted count out of range");
        assert_eq!(plan.evicted_event_count, (evicted as u64) * events_per_turn, "case {case}: evicted events");
        assert_eq!(plan.truncate_offset, (evicted as u64) * events_per_turn * 10, "case {case}: truncate offset");
        if in_turn {
            assert!(evicted < turns, "case {case}: the active turn must never be evicted");
        }
        // The planner guarantees within-cap only when no active turn is
        // retained: with `in_turn` set, the active turn stays even if it
        // alone exceeds the cap (state.rs:203-208).
        if evicted < turns && !in_turn {
            assert!(
                total_events - plan.evicted_event_count <= cap,
                "case {case}: eviction must bring the log within the cap"
            );
        }

        let first_survivor = st.index.entries.get(evicted).map(|entry| entry.turn_number);
        let expected_base = st.retained_turn_base_after_eviction(evicted);
        st.apply_cap_eviction(plan, last_end - plan.truncate_offset);

        assert_eq!(st.index.entries.len(), turns - evicted, "case {case}: surviving turn count");
        assert_eq!(
            st.manifest.event_count,
            total_events - plan.evicted_event_count,
            "case {case}: event count reconciles"
        );
        assert_eq!(st.next_offset, last_end - plan.truncate_offset, "case {case}: next_offset rebased");
        assert_eq!(st.manifest.retained_turn_base, Some(expected_base), "case {case}: retained base");
        if let Some(first) = st.index.entries.front() {
            assert_eq!(Some(first.turn_number), first_survivor, "case {case}: oldest-first eviction");
            assert_eq!(first.start_offset, 0, "case {case}: offsets rebase to zero");
            assert!(st.index.is_valid_for_file(st.next_offset), "case {case}: rebased index must validate");
        }
        let mut previous_end = 0u64;
        for entry in &st.index.entries {
            assert_eq!(entry.start_offset, previous_end, "case {case}: turns stay contiguous after rebase");
            previous_end = entry.end_offset;
        }
        assert_eq!(previous_end, st.next_offset, "case {case}: last turn ends at next_offset");
    }
}
