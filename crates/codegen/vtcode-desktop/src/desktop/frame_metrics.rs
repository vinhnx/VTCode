//! Opt-in GPUI frame and input-latency metrics for native responsiveness runs.
//!
//! Enabled only by building with `frame-metrics` and setting
//! `VTCODE_DESKTOP_FRAME_METRICS=1`. GPUI owns the histograms and the
//! input-to-present timestamp; this module only enables collection and logs
//! cumulative and per-second delta snapshots.

use std::time::Duration;

use gpui_kit::profiler::{FrameDurationSnapshot, InputLatencySnapshot};
use gpui_kit::{AnyWindowHandle, App};

const ENV_FLAG: &str = "VTCODE_DESKTOP_FRAME_METRICS";
const SNAPSHOT_INTERVAL: Duration = Duration::from_secs(1);

struct Snapshots {
    frames: FrameDurationSnapshot,
    input: InputLatencySnapshot,
}

impl Snapshots {
    fn delta_from(&self, previous: Option<&Self>) -> Self {
        macro_rules! histogram_delta {
            ($current:expr, $previous:expr) => {{
                let mut delta = $current.clone();
                if let Some(previous) = $previous
                    && let Err(error) = delta.subtract(previous)
                {
                    eprintln!("desktop frame metrics histogram subtraction failed: {error}");
                }
                delta
            }};
        }

        let frames = FrameDurationSnapshot {
            dirty_to_present_histogram: histogram_delta!(
                self.frames.dirty_to_present_histogram,
                previous.map(|snapshots| &snapshots.frames.dirty_to_present_histogram)
            ),
            draw_duration_histogram: histogram_delta!(
                self.frames.draw_duration_histogram,
                previous.map(|snapshots| &snapshots.frames.draw_duration_histogram)
            ),
            present_interval_histogram: histogram_delta!(
                self.frames.present_interval_histogram,
                previous.map(|snapshots| &snapshots.frames.present_interval_histogram)
            ),
            by_refresh_interval: self
                .frames
                .by_refresh_interval
                .iter()
                .map(|group| {
                    let earlier = previous.and_then(|snapshots| {
                        snapshots
                            .frames
                            .by_refresh_interval
                            .iter()
                            .find(|candidate| candidate.refresh_interval == group.refresh_interval)
                    });
                    earlier.map_or_else(|| group.clone(), |earlier| group.since(earlier))
                })
                .collect(),
        };
        let input = InputLatencySnapshot {
            latency_histogram: histogram_delta!(
                self.input.latency_histogram,
                previous.map(|snapshots| &snapshots.input.latency_histogram)
            ),
            events_per_frame_histogram: histogram_delta!(
                self.input.events_per_frame_histogram,
                previous.map(|snapshots| &snapshots.input.events_per_frame_histogram)
            ),
            mid_draw_events_dropped: self
                .input
                .mid_draw_events_dropped
                .saturating_sub(previous.map_or(0, |snapshots| snapshots.input.mid_draw_events_dropped)),
        };
        Self { frames, input }
    }
}

pub(crate) fn initialize() {
    if enabled() {
        let _ = gpui_kit::set_trace_enabled(true);
    }
}

pub(crate) fn start_window_logger(window: AnyWindowHandle, cx: &mut App) {
    if !enabled() {
        return;
    }
    cx.spawn(async move |cx| {
        let mut previous = None;
        loop {
            cx.background_executor().timer(SNAPSHOT_INTERVAL).await;
            let Ok(current) = window.update(cx, |_, window, _| Snapshots {
                frames: window.frame_duration_snapshot(),
                input: window.input_latency_snapshot(),
            }) else {
                break;
            };
            let interval = current.delta_from(previous.as_ref());
            eprintln!("{}", format_snapshot("interval", &interval));
            eprintln!("{}", format_snapshot("cumulative", &current));
            previous = Some(current);
        }
    })
    .detach();
}

fn enabled() -> bool {
    std::env::var(ENV_FLAG).as_deref() == Ok("1")
}

fn format_snapshot(window_kind: &str, snapshots: &Snapshots) -> String {
    let frames = &snapshots.frames;
    let input = &snapshots.input;
    let mut output = format!("desktop frame metrics window window_kind={window_kind}");

    macro_rules! append_histogram {
        ($histogram:expr, $name:literal) => {{
            let histogram = &$histogram;
            output.push_str(&format!(
                " {}_count={} {}_p50_us={} {}_p95_us={} {}_p99_us={} {}_max_us={}",
                $name,
                histogram.len(),
                $name,
                histogram.value_at_percentile(50.0) / 1_000,
                $name,
                histogram.value_at_percentile(95.0) / 1_000,
                $name,
                histogram.value_at_percentile(99.0) / 1_000,
                $name,
                histogram.max() / 1_000,
            ));
        }};
    }

    append_histogram!(frames.draw_duration_histogram, "draw");
    append_histogram!(frames.dirty_to_present_histogram, "dirty_to_present");
    append_histogram!(frames.present_interval_histogram, "present_interval");
    append_histogram!(input.latency_histogram, "input_to_present");
    output.push_str(&format!(
        " input_events_per_frame_p50={} input_events_per_frame_p95={} input_events_per_frame_max={} mid_draw_events_dropped={}",
        input.events_per_frame_histogram.value_at_percentile(50.0),
        input.events_per_frame_histogram.value_at_percentile(95.0),
        input.events_per_frame_histogram.max(),
        input.mid_draw_events_dropped,
    ));

    let frames_drawn: u64 = frames.by_refresh_interval.iter().map(|group| group.frames_drawn).sum();
    let frames_on_time: u64 = frames.by_refresh_interval.iter().map(|group| group.frames_on_time).sum();
    let frames_late: u64 = frames.by_refresh_interval.iter().map(|group| group.frames_late).sum();
    let missed_refreshes: u64 = frames.by_refresh_interval.iter().map(|group| group.missed_refreshes).sum();
    let input_frames_on_time: u64 = frames.by_refresh_interval.iter().map(|group| group.input_frames_on_time).sum();
    let input_frames_late: u64 = frames.by_refresh_interval.iter().map(|group| group.input_frames_late).sum();
    output.push_str(&format!(
        " frames_drawn={frames_drawn} frames_on_time={frames_on_time} frames_late={frames_late} \
         missed_refreshes={missed_refreshes} input_frames_on_time={input_frames_on_time} \
         input_frames_late={input_frames_late}"
    ));
    output
}
