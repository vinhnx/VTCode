use std::{hint::black_box, time::Duration};

use criterion::{BenchmarkId, Criterion, Throughput};
use tokio::runtime::Runtime;
use vtcode_bash_runner::pipe::{PipeSpawnOptions, spawn_process_with_options};
use vtcode_core::{
    config::PtyConfig,
    tools::pty::{PtyCommandRequest, PtyManager, PtySize},
};

pub(super) fn benchmarks(c: &mut Criterion) {
    let runtime = Runtime::new().expect("runner runtime");
    let workspace = tempfile::tempdir().expect("runner workspace");
    let workspace_root = vtcode_commons::paths::canonicalize(workspace.path()).expect("canonical runner workspace");
    let mut group = c.benchmark_group("runner_output");
    for bytes in [1_024, 65_536, 1_048_576] {
        let fixture = workspace_root.join(format!("output-{bytes}.txt"));
        let payload = "line with output\n".repeat(bytes / 17);
        std::fs::write(&fixture, &payload).expect("runner fixture");
        let _ = group.throughput(Throughput::Bytes(payload.len() as u64));
        for slow in [false, true] {
            let _ =
                group.bench_function(BenchmarkId::new(if slow { "pipe_slow_consumer" } else { "pipe" }, bytes), |b| {
                    b.iter(|| {
                        runtime.block_on(async {
                            let mut process = spawn_process_with_options(
                                PipeSpawnOptions::new("/bin/cat", &workspace_root)
                                    .args([fixture.to_string_lossy().into_owned()])
                                    .lossless_output(true),
                            )
                            .await
                            .expect("spawn pipe");
                            let mut output = Vec::new();
                            while let Some(chunk) = process.reliable_output_rx.recv().await {
                                output.extend_from_slice(&chunk);
                                if slow {
                                    tokio::time::sleep(Duration::from_millis(1)).await;
                                }
                            }
                            assert_eq!(process.exit_rx.await.expect("exit"), 0);
                            assert_eq!(output, payload.as_bytes());
                            black_box(output)
                        })
                    })
                });
        }
        let manager = PtyManager::new(workspace_root.clone(), PtyConfig::default());
        let _ = group.bench_function(BenchmarkId::new("pty_bounded_preview", bytes), |b| {
            b.iter(|| {
                runtime.block_on(async {
                    let result = manager
                        .run_command(PtyCommandRequest {
                            command: vec![
                                "/bin/sh".to_string(),
                                "-c".to_string(),
                                "cat \"$1\"; printf 'END-MARKER\\n'".to_string(),
                                "fixture".to_string(),
                                fixture.to_string_lossy().into_owned(),
                            ],
                            working_dir: workspace_root.clone(),
                            timeout: Duration::from_secs(10),
                            size: PtySize::default(),
                            max_tokens: Some(1_024),
                            output_callback: None,
                        })
                        .await
                        .expect("PTY burst");
                    assert_eq!(result.exit_code, 0);
                    assert!(!result.output.is_empty());
                    assert!(result.output.len() <= 4_096 + "\n[... truncated by max_tokens ...]".len());
                    black_box(result)
                })
            })
        });
    }
    group.finish();

    let _ = c.bench_function("runner_cancellation/spawn_terminate_reap", |b| {
        b.iter(|| {
            runtime.block_on(async {
                let mut process = spawn_process_with_options(
                    PipeSpawnOptions::new("/bin/sleep", &workspace_root)
                        .args(["30"])
                        .lossless_output(true),
                )
                .await
                .expect("spawn cancellation fixture");
                // Keep the wait task alive so termination includes the actual
                // exit notification; terminate() also aborts that task.
                process.session.terminate_process();
                let code = tokio::time::timeout(Duration::from_secs(3), async {
                    while let Some(chunk) = process.reliable_output_rx.recv().await {
                        assert!(chunk.is_empty());
                    }
                    process.exit_rx.await.expect("cancelled child exit notification")
                })
                .await
                .expect("reap cancelled child");
                assert_ne!(code, 0);
                black_box(code)
            })
        })
    });

    spawn_cost_by_parent_memory(c, &runtime, &workspace_root);
}

/// Launch latency as the parent's heap grows. `fork` + `exec` (forced here by
/// changing the child's PATH with a bare program name, a real std fallback
/// trigger) copies address-space bookkeeping, so it scales with parent memory;
/// `posix_spawn` and the native pipe launcher should stay flat.
fn spawn_cost_by_parent_memory(c: &mut Criterion, runtime: &Runtime, workspace_root: &std::path::Path) {
    let mut group = c.benchmark_group("runner_spawn_parent_memory");
    let _ = group.sample_size(20);
    let mut heap: Vec<Vec<u8>> = Vec::new();
    for gib in [0_usize, 1] {
        grow_fragmented_heap(&mut heap, gib << 30);
        let _ = group.bench_function(BenchmarkId::new("std_posix_spawn", gib), |b| {
            b.iter(|| black_box(std::process::Command::new("/usr/bin/true").status().expect("posix_spawn")))
        });
        let _ = group.bench_function(BenchmarkId::new("std_fork_exec", gib), |b| {
            b.iter(|| {
                black_box(
                    std::process::Command::new("true")
                        .env("PATH", "/usr/bin:/bin")
                        .status()
                        .expect("fork+exec"),
                )
            })
        });
        let _ = group.bench_function(BenchmarkId::new("pipe_session", gib), |b| {
            b.iter(|| {
                runtime.block_on(async {
                    let process = spawn_process_with_options(PipeSpawnOptions::new("/usr/bin/true", workspace_root))
                        .await
                        .expect("spawn pipe");
                    black_box(process.exit_rx.await.expect("exit"))
                })
            })
        });
    }
    group.finish();
    drop(black_box(heap));
}

/// Touch `target` bytes spread over many mid-sized allocations, like a long
/// agent session, rather than one region that is cheap to duplicate.
fn grow_fragmented_heap(heap: &mut Vec<Vec<u8>>, target: usize) {
    let mut total: usize = heap.iter().map(Vec::len).sum();
    let mut size_class = 0_u32;
    while total < target {
        let len = (64 << 10) << (size_class % 5);
        let mut block = vec![0_u8; len];
        for byte in block.iter_mut().step_by(4_096) {
            *byte = 1;
        }
        total += len;
        size_class += 1;
        heap.push(block);
    }
}
