# Allocator & Memory Behavior

VT Code runs a bursty, sparse workload: `Semaphore`-capped concurrency with `JoinSet` fans-out of many short-lived Tokio
tasks, then workers go idle between bursts (tool batches, LLM streaming, subagents, periodic health/metrics). This
pattern interacts badly with how some allocators return memory to the OS.

## The problem

For this workload, `mimalloc` (the default) and `glibc` hold RSS **flat near peak** after a burst instead of returning
memory. The mechanism: tasks allocated on one worker thread are often stolen and dropped on another. In mimalloc v3,
cross-thread frees land on the owning page's `xthread_free` list and are only reconciled by _future allocation
activity_. When Tokio workers park between bursts, that activity never arrives, so the freed chunks stay stranded and
RSS does not drop. See <https://pranitha.dev/posts/rust-and-memory-allocators/>.

`jemalloc` avoids this only when its `background_thread` is active: it purges dirty pages on a decay timer
(`dirty_decay_ms`/`muzzy_decay_ms`) independent of allocation activity.

## Allocator selection

The default allocator is `mimalloc`. `tikv-jemalloc` is opt-in via the `allocator-jemalloc` feature:

```bash
# default: mimalloc
cargo run --release --bin vtcode -- bench-allocator

# jemalloc (background-thread purging)
cargo run --release --bin vtcode --features allocator-jemalloc -- bench-allocator
```

- **Linux (containers / long-lived servers):** build with `--features allocator-jemalloc`. `background_thread` is
  supported there, so memory returns to the OS between bursts. Tune via `MALLOC_CONF`
  (`background_thread:true, dirty_decay_ms:10000, muzzy_decay_ms:0`) before the first allocation.
- **macOS (dev):** keep the `mimalloc` default — it is lower-latency, and jemalloc's `background_thread` is unsupported
  on this platform (it prints `background_thread currently supports pthread only` and pins like mimalloc).

### musl release build

The `x86_64-unknown-linux-musl` release artifact is built with `cross` and keeps the default allocator selection
(mimalloc). musl's stock allocator serializes allocation behind a shared lock: a real workload was 7x slower than glibc
and a 48-thread synthetic benchmark was nearly 700x slower, with futex context-switch thrashing; mallocng did not
change the result
([Nick Babcock, 2025-02-02](https://nickb.dev/blog/default-musl-allocator-considered-harmful-to-performance/)).
VT Code therefore installs mimalloc on **every** target instead of gating it on `target_env = "musl"`: a new target
cannot silently fall back to its system allocator, and the musl cross build deliberately does not pass
`--features allocator-jemalloc` (that feature is reserved for the gnu release). Verify the resolved graph with
`cargo tree --locked --target x86_64-unknown-linux-musl -p vtcode -i mimalloc`;
`scripts/tests/test_ci_load.py`: the fast governance gate guards the source cfg, the dependency, and the musl build
command without invoking Cargo; `./scripts/check.sh contracts` additionally verifies the resolved musl graph.

## Desktop app

`vtcode-desktop` (macOS GPUI app) installs `mimalloc::MiMalloc` as its global allocator in
`crates/codegen/vtcode-desktop/src/main.rs`, matching the `vtcode` default. GPUI rendering, text layout, and transcript
projections make many small allocations across threads, where macOS system malloc is slower. The desktop app has no
jemalloc option: `background_thread` is unsupported on macOS, so jemalloc would pin memory like mimalloc anyway.

The mimalloc `override` feature (replace C-level `malloc` for Objective-C and C dependencies) stays off. On macOS it
interposes malloc zones, and Cocoa/CoreFoundation can free memory through a different zone than the one that allocated
it. Only Rust allocations go through mimalloc.

Measured on Apple silicon with the `vtcode-desktop` test binary (dev profile) and the app itself (`ps` RSS samples,
`VTCODE_STARTUP_TRACE=1`), 2026-12-08. Each figure is system malloc, then mimalloc:

| Run | Wall time | Peak RSS |
| --- | --- | --- |
| Full suite, 2218 tests, default parallelism, 15 interleaved runs | median 10.07 s, 9.64 s | 321 MiB, 459 MiB |
| 31 transcript GUI tests, `--test-threads=1`, 5 runs | mean 1.03 s, 1.00 s | 77.8 MiB, 82.3 MiB |
| App idle 30 s on this repo (dev build) | ~200 ms warm startup, both | 141-144 MiB, 148-149 MiB |

On the full suite mimalloc is 4.3% faster by median (one-sided permutation test, p = 0.002). The single-thread run
differs by less than its run-to-run noise. App startup is unchanged, and the idle app uses about 6 MiB more. Extra peak
RSS grows with the number of allocating threads, because each thread gets its own heap. With one thread the cost is
about 4.5 MiB. Re-measure before you tune `MIMALLOC_ARENA_RESERVE` or purge options. In the parallel suite, a 16 MiB
arena reserve cut peak RSS by about 10%, and `MIMALLOC_PURGE_DELAY=0` changed nothing.

## Cross-thread allocation cost

[If you use Tokio, you should override the default allocator](https://dial9-rs.github.io/blog/allocator-contention-in-a-tokio-service/)
(2026-12-03) describes a failure mode that same-thread allocation loops cannot expose: a producer allocates a
payload on one worker, Tokio moves it to another worker, and the consumer frees it there. Cross-thread frees can require
allocator synchronization and cache-line transfers even when total CPU utilization is low. The article's Linux service
measured substantial latency reductions after switching from glibc to jemalloc; that is not a universal result for every
allocator or platform.

VT Code already overrides the system allocator, so the actionable gap was measurement coverage rather than another
allocator switch. `allocator_throughput` now includes `alloc_thread_topology` with a same-thread control and 1x1 and 4x4
producer/consumer cases. Each case allocates and frees the same 16 KiB payloads; dedicated workers run outside timed
iterations and bounded channels provide backpressure. Consumers acknowledge each payload only after dropping it, so the
cross-thread free is inside the timed region. This isolates allocator/locality behavior from Tokio work stealing. It is
a topology model, not a whole-agent or Tokio scheduler latency benchmark.

```bash
cargo bench --locked --bench allocator_throughput -- alloc_thread_topology
cargo bench --locked --bench allocator_throughput --features allocator-jemalloc -- alloc_thread_topology
```

Compare allocators within each topology, keep the same-thread case as a control, and repeat on the target platform.
Channel synchronization is included in the cross-thread timings. Do not infer production request latency or RSS
behavior from these microbenchmarks. Request-scoped arenas remain a possible future optimization only after profiling
identifies a specific allocation-heavy boundary with safe request-lifetime ownership.

## Memory-bounding caveats

Lessons from [Memory-bounded systems and backpressure in Rust](https://totodore.github.io/memory-backpressure/)
(2026-11-22), mapped to this codebase:

- **THP.** On Linux hosts with transparent hugepages set to `always`, small allocations get promoted to 2 MiB pages
  that jemalloc does not report as resident: RSS climbs and never falls after a burst, and no allocator metric
  correlates. The jemalloc build therefore exports `thp:never` in its `malloc_conf` (Linux only — jemalloc rejects the
  option where `MADV_HUGEPAGE`/`memcntl` are unavailable). `MALLOC_CONF` still overrides the compiled-in string.
- **What is counted.** VT Code builds jemalloc with prefixed symbols, so allocations from C dependencies (e.g. bundled
  SQLite when the optional `sqlite` feature is on) bypass jemalloc. Enabling
  `unprefixed_malloc_on_supported_platforms` would cover them, but it also interposes unprefixed `malloc` for the whole
  process and changes the exported config symbol name, so it is not enabled here. Revisit if memory accounting starts
  driving admission decisions.
- **Arenas.** jemalloc sizes its arena pool from CPU affinity, not cgroup quota: a 64-core host with a 1-CPU limit can
  create 256 arenas. Check `narenas` before attributing container memory overhead to the workload; tune via
  `MALLOC_CONF` only with benchmark data (fewer arenas mean more lock contention).
- **RSS is a lagging, lossy signal.** Freed memory lingers in dirty pages and only a fresh sample sees new peaks, so
  any reactive limiter needs a margin and a concurrency cap behind it; it is not a hard bound. VT Code's count-based
  concurrency limits are that backstop. Pressure classification lives in `vtcode-core::memory`, and peak sampling
  happens in `vtcode-commons::memory` (`spawn_blocking` in `bench-allocator` — never on a Tokio worker).

## Allocation throughput trade-off (measured)

`jemalloc` trades allocation speed for better memory behavior. Measured on macOS
arm64 (`cargo bench --profile release-fast --bench allocator_throughput`, 2026-11-10):

| Benchmark                     | mimalloc | jemalloc | Delta                 |
| ----------------------------- | -------- | -------- | --------------------- |
| `alloc_free_64B` (200k iters) | 1.21 ms  | 5.07 ms  | jemalloc ~4.2x slower |
| `alloc_free_4KB` (20k iters)  | 19.77 ms | 20.65 ms | jemalloc ~4.5% slower |
| `event_burst` 200x1000        | 26.05 ms | 35.68 ms | jemalloc ~37% slower  |

Absolute times vary by machine; the ratios match the earlier macOS run
(~4.7x / ~17% / ~30%), so the trade-off conclusion below still holds.

So on macOS, switching to jemalloc would _hurt_ allocation latency with no memory benefit (background_thread
unsupported) — which is why `mimalloc` stays the default there. On Linux, jemalloc's memory reclamation is the win; the
latency cost is the accepted trade for long-lived servers.

## Measuring it

Two tools, no provider/API key needed:

- **RSS / memory pinning** — `vtcode bench-allocator` prints the active allocator and a per-burst RSS trajectory
  (`peak_rss_mb`, `post_burst_mb`, `post_idle_mb`, `retained_after_idle_mb`). The diagnostic signature is `post_idle_mb`
  staying near `peak_rss_mb` (allocator not returning memory).
- **Allocation throughput** — `cargo bench --bench allocator_throughput` (optionally `--features allocator-jemalloc`)
  compares allocation speed of the two allocators for small, large, mixed event-shaped, and cross-thread allocations.

Measured on macOS arm64, default workload (3 bursts x 30 events x 200 tokens, 2s idle, 2026-11-10):

| Allocator          | Baseline MB | Final MB | Retained | Note               |
| ------------------ | ----------- | -------- | -------- | ------------------ |
| mimalloc (default) | 46.5        | 80.1     | +72%     | pins               |
| jemalloc           | 38.7        | 61.8     | +60%     | pins on macOS only |

The jemalloc row was measured on macOS where `background_thread` is unsupported; on Linux the same build returns memory
between bursts (per the article's container findings).

## Implementation

- Allocator selection lives in `src/allocator.rs` (a `mod allocator;` in `src/main.rs`). `mimalloc` is the default;
  `allocator-jemalloc` swaps in `tikv_jemallocator` (with the `background_threads` feature). The throughput benchmark
  (`benches/allocator_throughput.rs`) uses the same selection so it compares the active allocator, not the system
  default.
- **Rust 1.93.0**: global allocators written in Rust can now safely use `thread_local!` and `std::thread::current`
  without re-entrancy concerns. This removes a previous limitation that could cause issues with Rust-based allocators
  using thread-local storage.
- RSS sampling lives in `vtcode-commons::memory` (real values on macOS via `mach_task_basic_info`, on Linux via
  `/proc/self/statm`) — unlike `performance_profiler::get_memory_usage_mb`, which is Linux-only with a fake macOS
  fallback.
- The `bench-allocator` command is implemented in `src/cli/bench_allocator.rs` and wired through
  `vtcode_core::cli::args::BenchAllocatorArgs`.

## In-process accounting for eviction decisions

RSS is a lagging, process-wide signal. For cache admission/eviction, VT Code also keeps a precise
per-cache byte ledger — the accounting pattern described in
[The State of Allocators in 2026](https://cetra3.github.io/blog/state-of-allocators-2026-finally-stabilised/)
(24 Nov 2026). Rust 1.100 (this repo's pinned toolchain) stabilised the `Allocator` MVP, but a global
accounting wrapper would put an atomic on every process-wide allocation, so the lesson is applied at
the collection level instead:

- `vtcode_core::cache::UnifiedCache` subtracts `size_bytes` on replacement, expiry, explicit removal,
  and policy eviction; `ToolResultCache::check_pressure_and_evict` uses that ledger for its 50 MiB trigger.
- `vtcode_core::tools::cache::FileCache` uses `quick_cache` 0.7. Its `SizeAccountingLifecycle` reports
  bytes of capacity-evicted and same-key-replaced entries via `insert_with_lifecycle`; expired `get`s
  are reconciled explicitly. Before this, those paths only added bytes and never subtracted
  them (expired `get` also left stale entry counts), so the turn-boundary pressure check could clear
  the entire file/directory cache prematurely. Five regression tests cover replacement, capacity
  eviction (expected sum derived independently from cache contents), expiry, bucket independence, and
  tiered eviction driven by the corrected ledger.
- Apply the same rule to any new byte-accounted cache: **every** removal path must subtract exactly
  once. Do not add a second global allocator for accounting — it would conflict with the
  mimalloc/jemalloc selection above and tax every allocation.
