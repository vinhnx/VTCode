use super::*;
use std::time::Duration;

#[test]
fn update_throttle_first_update_is_eager() {
    let mut throttle = UpdateThrottle::new();
    let now = Instant::now();
    assert!(throttle.is_first());
    // No new bytes, but eager (first update) should still emit.
    assert!(throttle.should_emit(0, throttle.is_first(), 1024, None, now));
    throttle.record_at(0, now, true);
    assert!(!throttle.is_first());
}

#[test]
fn update_throttle_requires_min_bytes_after_first() {
    let mut throttle = UpdateThrottle::new();
    let now = Instant::now();
    throttle.record_at(0, now, true);
    // 500 bytes is below the 1024 threshold and not eager -> no emit.
    assert!(!throttle.should_emit(500, false, 1024, None, now));
    // 1024 bytes meets the absolute threshold.
    assert!(throttle.should_emit(1024, false, 1024, None, now));
}

#[test]
fn update_throttle_requires_proportional_growth_after_large_snapshots() {
    let mut throttle = UpdateThrottle::new();
    let now = Instant::now();
    throttle.record_at(80_000, now, true);
    // A fixed 1 KiB threshold would emit a nearly complete 80 KiB body again
    // for almost every small delta.
    assert!(!throttle.should_emit(80_999, false, 1024, None, now));
    assert!(throttle.should_emit(90_000, false, 1024, None, now));
}

#[test]
fn update_throttle_heartbeat_keeps_slow_content_moving_without_duplicate_snapshots() {
    let mut throttle = UpdateThrottle::new();
    let start = Instant::now();
    throttle.record_at(10_000, start, true);

    assert!(!throttle.should_emit(11_024, false, 1024, None, start + Duration::from_millis(499)));
    assert!(throttle.should_emit(11_024, false, 1024, None, start + Duration::from_millis(500)));
    throttle.record_at(11_024, start + Duration::from_millis(500), false);

    // Once the heartbeat snapshot is recorded, an unchanged body must not emit
    // again just because another interval elapsed.
    assert!(!throttle.should_emit(11_024, false, 1024, None, start + Duration::from_secs(1)));
    assert!(throttle.should_emit(12_048, false, 1024, None, start + Duration::from_secs(1)));
}

#[test]
fn update_throttle_heartbeat_has_a_per_turn_budget() {
    let mut throttle = UpdateThrottle::new();
    let start = Instant::now();
    throttle.record_at(10_000, start, true);
    let mut now = start;
    let mut len = 10_000usize;
    for _ in 0..16 {
        now += Duration::from_millis(500);
        len += 1024;
        assert!(throttle.should_emit(len, false, 1024, None, now));
        throttle.record_at(len, now, false);
    }

    now += Duration::from_millis(500);
    len += 1024;
    assert!(!throttle.should_emit(len, false, 1024, None, now), "heartbeats must stop at the per-turn budget");
    // Proportional growth still advances after the heartbeat budget is gone.
    len += 8 * 1024;
    assert!(throttle.should_emit(len, false, 1024, None, now));
}

#[test]
fn update_throttle_sparse_large_deltas_keep_snapshot_bytes_bounded() {
    let mut throttle = UpdateThrottle::new();
    let start = Instant::now();
    throttle.record_at(0, start, true);

    let final_len = 1024 * 1024;
    let mut now = start;
    let mut last_emitted_len = 0usize;
    let mut snapshot_bytes = 0usize;
    for index in 1..=1024 {
        now += Duration::from_millis(2100);
        let len = index * 1024;
        if throttle.should_emit(len, false, 1024, None, now) {
            throttle.record_at(len, now, false);
            last_emitted_len = len;
            snapshot_bytes += len;
        }
    }

    assert!(
        last_emitted_len >= final_len * 95 / 100,
        "sparse output must keep advancing near completion: last={last_emitted_len}"
    );
    assert!(
        final_len - last_emitted_len <= final_len / 8 + 1024,
        "sparse output must bound the un-emitted backlog: tail={}",
        final_len - last_emitted_len
    );
    assert!(
        snapshot_bytes <= final_len * 16,
        "sparse full snapshots must stay near body scale: bytes={snapshot_bytes}, body={final_len}"
    );
}

#[test]
fn update_throttle_slow_stream_stays_live_without_snapshot_blowup() {
    let mut throttle = UpdateThrottle::new();
    let start = Instant::now();
    throttle.record_at(0, start, true);

    let step = Duration::from_millis(100);
    let final_len = 320_000usize;
    let mut now = start;
    let mut last_emit_at = start;
    let mut last_emit_len = 0usize;
    let mut snapshot_bytes = 0usize;
    let mut max_gap = Duration::ZERO;
    let mut emitted = 0usize;

    for step_index in 1..=400 {
        now += step;
        let len = step_index * 800;
        if throttle.should_emit(len, false, 1024, None, now) {
            max_gap = max_gap.max(now.saturating_duration_since(last_emit_at));
            throttle.record_at(len, now, false);
            snapshot_bytes += len;
            last_emit_len = len;
            last_emit_at = now;
            emitted += 1;
        }
    }

    assert!(
        last_emit_len >= final_len * 85 / 100,
        "updates must continue near the end of the response; completion flushes the final tail: last={last_emit_len}"
    );
    assert!(emitted >= 20, "a 40-second response must visibly advance: {emitted} updates");
    assert!(
        max_gap <= Duration::from_secs(5) + step,
        "large slow content must advance well inside the old multi-second freeze: {max_gap:?}"
    );
    assert!(
        snapshot_bytes <= final_len * 16,
        "slow full snapshots must stay near body scale: bytes={snapshot_bytes}, body={final_len}"
    );
}

#[test]
fn update_throttle_stops_at_max_events() {
    let mut throttle = UpdateThrottle::new();
    let now = Instant::now();
    for _ in 0..2 {
        assert!(throttle.should_emit(0, true, 256, Some(2), now));
        throttle.record_at(0, now, true);
    }
    // Cap reached; even an eager signal cannot emit.
    assert!(!throttle.should_emit(0, true, 256, Some(2), now));
}

#[test]
fn update_throttle_without_budget_keeps_emitting_after_64kb_with_bounded_snapshot_bytes() {
    let mut throttle = UpdateThrottle::new();
    let mut now = Instant::now();
    assert!(throttle.should_emit(0, true, 1024, None, now));
    throttle.record_at(0, now, true);

    let final_len = 128 * 1024;
    let mut emitted = 1;
    let mut last_emitted_len = 0usize;
    let mut snapshot_bytes = 0usize;
    let mut len = 0usize;
    while len < final_len {
        len += 1024;
        now += Duration::from_millis(50);
        if throttle.should_emit(len, false, 1024, None, now) {
            throttle.record_at(len, now, false);
            emitted += 1;
            last_emitted_len = len;
            snapshot_bytes += len;
        }
    }

    assert!(
        last_emitted_len >= 120 * 1024,
        "updates must continue near the end of the response, not freeze at 64 KB: last={last_emitted_len}"
    );
    assert!(
        snapshot_bytes <= final_len * 10,
        "full snapshots must not amplify the body quadratically: bytes={snapshot_bytes}, body={final_len}"
    );
    assert!(emitted >= 20, "the response should visibly advance more than a handful of times: {emitted}");
}

#[test]
fn update_throttle_advance_to_does_not_count_event() {
    let mut throttle = UpdateThrottle::new();
    let now = Instant::now();
    throttle.advance_to(100);
    assert!(throttle.is_first());
    // last_emit_len is now 100; 100 new bytes is below 256 threshold.
    assert!(!throttle.should_emit(200, false, 256, Some(2), now));
    // 256 new bytes past 100 meets the threshold.
    assert!(throttle.should_emit(356, false, 256, Some(2), now));
}

#[test]
fn update_throttle_reset_restores_initial_state() {
    let mut throttle = UpdateThrottle::new();
    throttle.record_at(500, Instant::now(), true);
    assert!(!throttle.is_first());
    throttle.reset();
    assert!(throttle.is_first());
    assert!(throttle.should_emit(0, true, 1024, None, Instant::now()));
}

/// Snapshots stay throttled, so the deltas between them must rebuild the
/// message exactly: each one starts where the text before it ended.
#[test]
fn text_deltas_fill_the_gaps_between_snapshots() {
    use crate::core::agent::events::event_sink;
    use crate::exec::events::ThreadItemDetails;
    use std::sync::{Arc, Mutex};

    let shown = Arc::new(Mutex::new((String::new(), 0_usize)));
    let snapshot_view = Arc::clone(&shown);
    let delta_view = Arc::clone(&shown);
    let sink = event_sink(move |event| {
        if let ThreadEvent::ItemStarted(crate::exec::events::ItemStartedEvent { item })
        | ThreadEvent::ItemUpdated(crate::exec::events::ItemUpdatedEvent { item }) = event
            && let ThreadItemDetails::AgentMessage(message) = &item.details
        {
            let mut shown = snapshot_view.lock().unwrap();
            shown.0.clone_from(&message.text);
            shown.1 += 1;
        }
    });
    let mut bridge = StreamingLifecycleBridge::new(Some(sink), "turn", 1, 1).with_text_delta_sink(Some(Box::new(
        move |item_id, offset, delta| {
            assert_eq!(item_id, "turn-step-1-assistant-stream-1");
            let mut shown = delta_view.lock().unwrap();
            assert_eq!(offset, shown.0.len(), "offsets count bytes");
            shown.0.push_str(delta);
        },
    )));

    let mut sent = String::new();
    for index in 0..400 {
        let delta = format!("caf\u{e9} {index} ");
        sent.push_str(&delta);
        bridge.on_progress(RuntimeModelProgress::OutputDelta(delta));
        assert_eq!(shown.lock().unwrap().0, sent, "the view never lags the provider");
    }
    let snapshots = shown.lock().unwrap().1;
    assert!((2..40).contains(&snapshots), "snapshots stay throttled, got {snapshots}");
}
