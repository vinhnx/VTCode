//! Allocation throughput benchmark comparing the active global allocator
//! (`mimalloc` vs `jemalloc`) for vtcode's allocation patterns.
//!
//! Run with the default allocator (mimalloc on every target):
//!
//! ```bash
//! cargo bench --bench allocator_throughput
//! ```
//!
//! Run with jemalloc (any platform, via feature):
//!
//! ```bash
//! cargo bench --bench allocator_throughput --features allocator-jemalloc
//! ```
//!
//! Lower times = faster allocator. This measures allocation latency/throughput
//! only — it does NOT measure RSS reclamation (see `vtcode bench-allocator`).
//! The thread-topology group models the producer/consumer pattern from
//! <https://dial9-rs.github.io/blog/allocator-contention-in-a-tokio-service/>:
//! payloads are allocated by producer threads and dropped by consumer threads.
//!
//! Build with the default allocator (mimalloc):
//!   cargo bench --bench allocator_throughput
//! Build with jemalloc:
//!   cargo bench --bench allocator_throughput --features allocator-jemalloc

// Mirror the binary's production global allocator selection so the benchmark
// measures the shipped allocator, not the system default. Under `profiling`
// the binary installs hotpath's counting allocator and this benchmark falls
// back to the system allocator; use `vtcode bench-allocator` for that build.
#[cfg(all(feature = "allocator-jemalloc", not(feature = "profiling"), unix))]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

#[cfg(all(not(feature = "profiling"), any(not(unix), not(feature = "allocator-jemalloc")),))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};

fn make_payload(n: usize) -> Vec<u8> {
    std::iter::repeat_n(0x5Au8, n).collect()
}

fn bench_small_churn(c: &mut Criterion) {
    let mut group = c.benchmark_group("alloc_small_churn");
    let count = 200_000usize;
    let _throughput = group.throughput(Throughput::Elements(count as u64));
    let _benchmark = group.bench_function("alloc_free_64B", |b| {
        b.iter(|| {
            for _ in 0..count {
                let v: Vec<u8> = Vec::with_capacity(64);
                let _black_boxed = std::hint::black_box(&v);
            }
        });
    });
    group.finish();
}

fn bench_large_churn(c: &mut Criterion) {
    let mut group = c.benchmark_group("alloc_large_churn");
    let count = 20_000usize;
    let _throughput = group.throughput(Throughput::Bytes((count * 4096) as u64));
    let _benchmark = group.bench_function("alloc_free_4KB", |b| {
        b.iter(|| {
            for _ in 0..count {
                let v = make_payload(4096);
                let _black_boxed = std::hint::black_box(&v);
            }
        });
    });
    group.finish();
}

/// Mirrors the bursty event workload: per event a 4KB payload plus a vector of
/// ~1KB token strings, all allocated and dropped together.
fn bench_event_burst(c: &mut Criterion) {
    let mut group = c.benchmark_group("alloc_event_burst");
    let events = 200usize;
    let tokens = 1000usize;
    let _throughput = group.throughput(Throughput::Elements((events * tokens) as u64));
    let _benchmark = group.bench_function(BenchmarkId::new("payload_and_tokens", format!("{events}x{tokens}")), |b| {
        b.iter(|| {
            for _ in 0..events {
                let payload = make_payload(4096);
                let tokens_vec: Vec<String> = (0..tokens).map(|i| format!("token-{i}-{i:064}")).collect();
                let _black_boxed = std::hint::black_box((&payload, &tokens_vec));
            }
        });
    });
    group.finish();
}

/// Compare allocation/free locality without modeling a particular scheduler.
/// Dedicated workers keep channel overhead constant and avoid attributing Tokio
/// work stealing to the allocator. The same-thread case is the direct control.
fn bench_thread_topology(c: &mut Criterion) {
    const PAYLOAD_BYTES: usize = 16 * 1024;
    const PAYLOADS_PER_ITERATION: usize = 256;

    let mut group = c.benchmark_group("alloc_thread_topology");
    let _throughput = group.throughput(Throughput::Bytes((PAYLOAD_BYTES * PAYLOADS_PER_ITERATION) as u64));

    let _benchmark = group.bench_function("same_thread", |b| {
        b.iter(|| {
            for _ in 0..PAYLOADS_PER_ITERATION {
                let payload = make_payload(PAYLOAD_BYTES);
                let _black_boxed = std::hint::black_box(payload.len());
            }
        });
    });

    const _: () = assert!(PAYLOADS_PER_ITERATION.is_multiple_of(4));

    for workers in [1usize, 4] {
        let _benchmark = group.bench_function(BenchmarkId::new("producer_consumer", workers), |b| {
            use std::sync::mpsc;

            std::thread::scope(|scope| {
                let mut channels = Vec::with_capacity(workers);
                for _ in 0..workers {
                    let (work_tx, work_rx) = mpsc::sync_channel(PAYLOADS_PER_ITERATION / workers);
                    let (payload_tx, payload_rx) = mpsc::sync_channel::<Vec<u8>>(2);
                    let (done_tx, done_rx) = mpsc::sync_channel(PAYLOADS_PER_ITERATION / workers);

                    let _producer = scope.spawn(move || {
                        while work_rx.recv().is_ok() {
                            let payload = make_payload(PAYLOAD_BYTES);
                            if payload_tx.send(payload).is_err() {
                                break;
                            }
                        }
                    });
                    let _consumer = scope.spawn(move || {
                        for payload in payload_rx {
                            let _black_boxed = std::hint::black_box(payload.len());
                            // Acknowledge only after the cross-thread free is complete.
                            drop(payload);
                            if done_tx.send(()).is_err() {
                                break;
                            }
                        }
                    });
                    channels.push((work_tx, done_rx));
                }

                b.iter(|| {
                    // Dispatch every pair before waiting so all workers can run
                    // concurrently instead of degenerating into sequential pairs.
                    for (work_tx, _) in &channels {
                        for _ in 0..PAYLOADS_PER_ITERATION / workers {
                            if work_tx.send(()).is_err() {
                                break;
                            }
                        }
                    }
                    for (_, done_rx) in &channels {
                        for _ in 0..PAYLOADS_PER_ITERATION / workers {
                            if done_rx.recv().is_err() {
                                break;
                            }
                        }
                    }
                });

                // Unblock producers before scoped thread joins.
                for (work_tx, _) in channels {
                    drop(work_tx);
                }
            });
        });
    }
    group.finish();
}

criterion_group!(benches, bench_small_churn, bench_large_churn, bench_event_burst, bench_thread_topology);
criterion_main!(benches);
