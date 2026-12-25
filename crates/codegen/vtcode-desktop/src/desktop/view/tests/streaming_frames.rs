use super::*;
use std::time::{Duration, Instant};

/// Paragraphs, a list and inline styles, like a long assistant answer.
fn answer(bytes: usize) -> String {
    let block = "## Step\n\nThe **runtime** reads `Cargo.toml` and then checks each crate in turn.\n\n\
                 - first item with *emphasis*\n- second item with a [link](https://example.com)\n\n\
                 A longer paragraph that wraps over several rows so that layout has real work to do in the column.\n\n";
    block.chars().cycle().take(bytes).collect()
}

/// Perf probe (ignored by default): UI-thread time of one frame while a long
/// answer streams, at the pace the service releases text deltas. Run with
/// `cargo nextest run --release -p vtcode-desktop --run-ignored only --no-capture perf_probe_streaming_frames`.
#[gpui_kit::test]
#[ignore = "perf probe: run explicitly in release with --no-capture"]
fn perf_probe_streaming_frames(cx: &mut TestAppContext) {
    const DELTA: &str = "more **streamed** words for the reader, about one interval of them. ";
    let (window, view) = open_desktop(cx);
    for bytes in [2_000, 8_000, 32_000, 128_000] {
        let mut text = answer(bytes);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.selected_session_id = Some("session".into());
                view.turn_lifecycle.active_turn_id = Some("turn".into());
                view.running = true;
                view.event_tx
                    .send(agent_message_update_event("session", "turn", &format!("message-{bytes}"), &text))
                    .unwrap();
                assert!(!view.drain_events(window, cx));
            });
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.run_until_parked();

        let mut frames = Vec::new();
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(40));
            let started = Instant::now();
            cx.update_window(window, |_, window, cx| {
                view.update(cx, |view, cx| {
                    view.event_tx
                        .send(BackendEvent::TextDelta(vtcode_desktop_protocol::ItemTextDelta {
                            session_id: "session".into(),
                            turn_id: Some("turn".into()),
                            item_id: format!("message-{bytes}"),
                            offset: text.len(),
                            delta: DELTA.into(),
                        }))
                        .unwrap();
                    assert!(!view.drain_events(window, cx));
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            })
            .unwrap();
            frames.push(started.elapsed());
            text.push_str(DELTA);
            // The Markdown view parses on a background thread in the app.
            cx.run_until_parked();
        }
        view.read_with(cx, |view, _| {
            assert_eq!(view.transcript.items().last().unwrap().text, text);
        });
        frames.sort_unstable();
        eprintln!("PERF frame at {bytes} bytes: p50 {:?} | p95 {:?} | max {:?}", frames[24], frames[47], frames[49]);
    }
}
