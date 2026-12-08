//! `vtcode bench-allocator` — measure allocator RSS behavior under a bursty,
//! sparse Tokio workload.
//!
//! Reproduces the pattern from the mimalloc-vs-jemalloc analysis: bursts of many
//! short-lived tasks (each allocating a payload `Bytes` + a `Vec<String>` of
//! tokens) executed across a work-stealing Tokio runtime, with idle gaps
//! between bursts. The diagnostic signature is whether RSS returns toward the
//! baseline after the burst settles and workers go idle (jemalloc) or stays
//! pinned near peak (mimalloc/glibc).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::allocator::{AllocatorKind, active_allocator};
use anyhow::Result;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use vtcode_commons::memory::{sample_peak_rss_mb_while, sample_rss_mb};

use vtcode_core::cli::args::BenchAllocatorArgs;

/// A single short-lived leaf task: a tiny clone plus an I/O wait. The bulk
/// allocations (payload + token vector) live in the parent event, mirroring the
/// article's workload where each event owns a 4KB payload and up to 1000 tokens.
async fn leaf_task(data: Vec<u8>, token: String) {
    // Simulate outbound I/O latency.
    tokio::time::sleep(Duration::from_millis(1)).await;
    let _ = data.len() + token.len();
}

fn make_payload(n: usize) -> Vec<u8> {
    // Use a large-ish buffer to defeat small-allocation caching and exercise
    // real heap regions.
    std::iter::repeat_n(0x5Au8, n).collect()
}

/// Run one burst: spawn `events` events behind a `Semaphore` cap. Each event
/// allocates a payload + a vector of `tokens_per_task` tokens, then fans out
/// one short-lived leaf task per token across the work-stealing runtime.
async fn run_burst(events: usize, tokens_per_task: usize, payload_bytes: usize) -> Result<()> {
    let semaphore = Arc::new(Semaphore::new(events));
    let mut events_set: JoinSet<()> = JoinSet::new();

    for _ in 0..events {
        let permit = semaphore.clone().acquire_owned().await?;
        events_set.spawn(async move {
            let _permit = permit;
            let payload = make_payload(payload_bytes);
            let tokens: Vec<String> = (0..tokens_per_task).map(|i| format!("token-{i}-{:064}", i)).collect();
            let mut tasks: JoinSet<()> = JoinSet::new();
            for token in &tokens {
                let token = token.clone();
                let data = payload.clone();
                tasks.spawn(async move {
                    leaf_task(data, token).await;
                });
            }
            while let Some(res) = tasks.join_next().await {
                let _ = res;
            }
        });
    }

    while let Some(res) = events_set.join_next().await {
        res?;
    }
    Ok(())
}

pub async fn handle_bench_allocator_command(args: BenchAllocatorArgs) -> Result<()> {
    let BenchAllocatorArgs {
        bursts,
        concurrency,
        tokens_per_task,
        idle_seconds,
        payload_bytes,
    } = args;

    eprintln!(
        "bench-allocator: bursts={bursts} concurrency={concurrency} tokens/task={tokens_per_task} \
         payload={payload_bytes}B idle={idle_seconds}s",
    );
    eprintln!("allocator: {}", active_allocator().name());

    // Warm up so the runtime and any one-time allocations settle.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let baseline = sample_rss_mb();
    eprintln!("baseline RSS: {baseline:.1} MB\n");

    println!("burst | peak_rss_mb | post_burst_mb | post_idle_mb | retained_after_idle_mb");
    println!("------+-------------+---------------+--------------+------------------------");

    for b in 1..=bursts {
        // Sample peak RSS concurrently while the burst runs. The sampler is
        // blocking (syscall + sleep), so it belongs on a blocking thread: running
        // it inside `tokio::spawn` parks a worker for the whole burst and skews
        // both the workload and the peak it measures. The stop flag releases it
        // as soon as the burst ends instead of waiting out the 60 s safety cap.
        let stop = Arc::new(AtomicBool::new(false));
        let sampler_stop = Arc::clone(&stop);
        let poll_handle = tokio::task::spawn_blocking(move || {
            sample_peak_rss_mb_while(Duration::from_secs(60), Duration::from_millis(25), || {
                !sampler_stop.load(Ordering::Relaxed)
            })
        });
        let burst_result = run_burst(concurrency, tokens_per_task, payload_bytes).await;
        // Always release and join the sampler, even when the burst failed, and
        // fold in a guaranteed post-burst sample: a burst shorter than the poll
        // interval (or a sampler that had not started yet) could otherwise
        // report a 0.0 MB peak instead of the real RSS.
        stop.store(true, Ordering::Relaxed);
        let peak = poll_handle.await?.max(sample_rss_mb());
        burst_result?;
        let post_burst = sample_rss_mb();

        // Let Tokio workers go idle between bursts — this is the condition that
        // triggers allocator RSS pinning for mimalloc/glibc.
        tokio::time::sleep(Duration::from_secs(idle_seconds)).await;
        let post_idle = sample_rss_mb();
        let retained = post_idle - baseline;

        println!("{b:>5} | {peak:>11.1} | {post_burst:>13.1} | {post_idle:>12.1} | {retained:>22.1}",);
    }

    let final_rss = sample_rss_mb();
    println!("\nfinal RSS: {final_rss:.1} MB (baseline {baseline:.1} MB)");
    let pct = (final_rss / baseline - 1.0) * 100.0;
    if final_rss > baseline * 1.5 {
        eprintln!("{}", pinned_rss_verdict(active_allocator(), cfg!(target_os = "linux"), pct));
    } else {
        eprintln!("VERDICT: RSS returned near baseline after idle — allocator reclaims memory.");
    }
    Ok(())
}

/// Explain a pinned-RSS result using the allocator that is actually linked.
/// `active_allocator()` mirrors the `#[global_allocator]` cfg in `allocator.rs`;
/// feature flags alone would claim jemalloc on non-Unix builds and mimalloc
/// while `profiling` installs its counting allocator.
fn pinned_rss_verdict(allocator: AllocatorKind, linux: bool, pct: f64) -> String {
    match (allocator, linux) {
        (AllocatorKind::Jemalloc, true) => format!(
            "VERDICT: RSS stayed pinned ~{pct:.0}% above baseline after idle — jemalloc is \
             active but not reclaiming. Tune MALLOC_CONF (background_thread:true, \
             dirty_decay_ms:10000, muzzy_decay_ms:0)."
        ),
        (AllocatorKind::Jemalloc, false) => format!(
            "VERDICT: RSS stayed pinned ~{pct:.0}% above baseline after idle — expected with \
             jemalloc on this platform: background_thread is unsupported, so switching \
             allocators would not help."
        ),
        (AllocatorKind::Mimalloc, _) => format!(
            "VERDICT: RSS stayed pinned ~{pct:.0}% above baseline after idle — expected with \
             mimalloc: freed pages are not returned while workers are parked. On Linux, \
             rebuild with --features allocator-jemalloc to test background purging."
        ),
        (AllocatorKind::Profiling, _) => format!(
            "VERDICT: RSS stayed pinned ~{pct:.0}% above baseline after idle — the profiling \
             allocator is active, so this RSS comparison is not meaningful. Rebuild without \
             --features profiling to measure the production allocator."
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{AllocatorKind, pinned_rss_verdict};

    #[test]
    fn pinned_rss_verdict_names_the_linked_allocator() {
        let mimalloc = pinned_rss_verdict(AllocatorKind::Mimalloc, true, 72.4);
        assert!(mimalloc.contains("~72%"), "{mimalloc}");
        assert!(mimalloc.contains("--features allocator-jemalloc"), "{mimalloc}");
        assert!(!mimalloc.contains("jemalloc is active"), "{mimalloc}");

        let jemalloc = pinned_rss_verdict(AllocatorKind::Jemalloc, true, 60.2);
        assert!(jemalloc.contains("MALLOC_CONF"), "{jemalloc}");
        assert!(jemalloc.contains("jemalloc is active"), "{jemalloc}");

        let unsupported = pinned_rss_verdict(AllocatorKind::Jemalloc, false, 60.2);
        assert!(unsupported.contains("background_thread is unsupported"), "{unsupported}");
        assert!(!unsupported.contains("MALLOC_CONF"), "{unsupported}");

        // Non-Unix `allocator-jemalloc` builds also select mimalloc, so the
        // verdict must not claim jemalloc is active there.
        assert_eq!(pinned_rss_verdict(AllocatorKind::Mimalloc, false, 72.4), mimalloc);

        let profiling = pinned_rss_verdict(AllocatorKind::Profiling, true, 72.4);
        assert!(profiling.contains("--features profiling"), "{profiling}");
        assert!(!profiling.contains("mimalloc"), "{profiling}");
        assert!(!profiling.contains("jemalloc"), "{profiling}");
    }
}
