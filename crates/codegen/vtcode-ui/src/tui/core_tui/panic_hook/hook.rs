use std::any::Any;
use std::backtrace::Backtrace;
use std::panic;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use better_panic::{Settings as BetterPanicSettings, Verbosity as BetterPanicVerbosity};
use human_panic::{Metadata as HumanPanicMetadata, print_msg};
use serde::Serialize;
use vtcode_commons::VtCodePaths;

use super::restore::restore_tui;
use super::state::{self, AppMetadata};

static PANIC_HOOK_ONCE: std::sync::Once = std::sync::Once::new();
static PANIC_COUNT: AtomicU64 = AtomicU64::new(0);

/// Panic payloads are `&'static str` or `String` in practice. Mirror the
/// standard hook's downcast order so the recorded message stays faithful.
fn panic_message(payload: &(dyn Any + Send)) -> &str {
    if let Some(message) = payload.downcast_ref::<&'static str>() {
        message
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.as_str()
    } else {
        "Box<dyn Any>"
    }
}

fn location_label(location: &panic::Location<'_>) -> String {
    format!("{}:{}:{}", location.file(), location.line(), location.column())
}

/// Semantic context extracted once from a real panic and shared by every
/// sink: the structured tracing event and the crash report's TOML comment.
struct PanicContext {
    thread: String,
    message: String,
    location: String,
    count: u64,
}

impl PanicContext {
    fn capture(info: &panic::PanicHookInfo<'_>) -> Self {
        let thread = std::thread::current();
        Self {
            thread: thread.name().unwrap_or("<unnamed>").to_string(),
            message: panic_message(info.payload()).to_string(),
            location: info.location().map(location_label).unwrap_or_else(|| "<unknown>".to_string()),
            count: PANIC_COUNT.fetch_add(1, Ordering::Relaxed) + 1,
        }
    }
}

/// Emit one structured ERROR event for a panic, before the mode-specific
/// rendering. The message repeats thread and location because the session
/// error collector stores only the `message` field; the typed fields feed the
/// debug log.
fn record_panic(ctx: &PanicContext) {
    let backtrace = Backtrace::capture();
    let thread = redact_crash_text(&ctx.thread);
    let location = redact_crash_text(&ctx.location);
    let message = redact_crash_text(&ctx.message);
    let backtrace = redact_crash_text(&backtrace.to_string());
    tracing::error!(
        target: "vtcode.panic",
        thread = %thread,
        location = %location,
        panic_count = ctx.count,
        backtrace = %backtrace,
        "panic on thread '{}' at {}: {}",
        thread,
        location,
        message
    );
}

/// The default tracing setup (no `RUST_LOG`, no `debug.enable_tracing`) has no
/// file layer, so the structured event lives only in the in-memory error
/// collector, which is drained at graceful session finalization — a release
/// panic raw-exits before that. Write a VT Code-owned, private report instead
/// of letting a third-party formatter persist the raw panic payload.
#[derive(Serialize)]
struct CrashReport<'a> {
    name: &'a str,
    version: &'a str,
    operating_system: &'static str,
    architecture: &'static str,
    thread: String,
    location: String,
    panic_count: u64,
    cause: String,
    backtrace: String,
}

fn redact_crash_text(text: &str) -> String {
    let mut redacted = vtcode_commons::sanitizer::redact_secrets(text.to_string());
    for key in ["HOME", "USERPROFILE"] {
        if let Some(home) = std::env::var_os(key)
            && !home.is_empty()
        {
            redacted = redacted.replace(home.to_string_lossy().as_ref(), "~");
        }
    }
    redacted
        .chars()
        .map(|character| if character.is_control() { ' ' } else { character })
        .collect()
}

fn write_crash_report(path: &Path, metadata: &AppMetadata, ctx: &PanicContext, backtrace: &Backtrace) {
    let report = CrashReport {
        name: metadata.name,
        version: metadata.version,
        operating_system: std::env::consts::OS,
        architecture: std::env::consts::ARCH,
        thread: redact_crash_text(&ctx.thread),
        location: redact_crash_text(&ctx.location),
        panic_count: ctx.count,
        cause: redact_crash_text(&ctx.message),
        backtrace: redact_crash_text(&backtrace.to_string()),
    };
    let Ok(serialized) = toml::to_string_pretty(&report) else {
        return;
    };
    if VtCodePaths::write_private_file_atomic(path, serialized.as_bytes()).is_ok() {
        prune_old_crash_reports(path.parent().unwrap_or_else(|| Path::new(".")));
    }
}

fn prune_old_crash_reports(directory: &Path) {
    const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.starts_with("crash-") || !name.ends_with(".toml") {
            continue;
        }
        let expired = entry
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > MAX_AGE);
        if expired {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn crash_report_path(ctx: &PanicContext) -> Option<PathBuf> {
    let paths = VtCodePaths::resolve().ok()?;
    let directory = paths.state_path("crash-reports").ok()?;
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    Some(directory.join(format!("crash-{timestamp}-{}-{}.toml", std::process::id(), ctx.count)))
}

/// This hook is the only place that sees every panic, including those on worker
/// threads that never reach the CLI's `Result` error path.
fn log_panic(info: &panic::PanicHookInfo<'_>) -> PanicContext {
    let ctx = PanicContext::capture(info);
    record_panic(&ctx);
    ctx
}

/// Initialize the panic hook to restore terminal state on panic and provide better formatting.
pub fn init_panic_hook() {
    PANIC_HOOK_ONCE.call_once(|| {
        if let Ok(paths) = VtCodePaths::resolve()
            && let Ok(directory) = paths.state_path("crash-reports")
        {
            prune_old_crash_reports(&directory);
        }
        let original_hook = panic::take_hook();

        let better_panic_hook = BetterPanicSettings::new()
            .verbosity(BetterPanicVerbosity::Full)
            .most_recent_first(false)
            .lineno_suffix(true)
            .create_panic_handler();

        panic::set_hook(Box::new(move |panic_info| {
            let ctx = log_panic(panic_info);

            let is_debug = state::is_debug_mode();

            if state::is_tui_initialized() {
                let _ = restore_tui();
            }

            if cfg!(debug_assertions) && is_debug {
                if state::is_color_eyre_enabled() {
                    state::maybe_prepare_color_eyre_hooks();
                    if let Some(panic_hook) = state::COLOR_EYRE_PANIC_HOOK.get() {
                        vtcode_commons::diagnostics::stderr(format_args!("{}", panic_hook.panic_report(panic_info)));
                        return;
                    }
                }

                better_panic_hook(panic_info);
                return;
            }

            // Release mode: private VT Code report + user-facing message.
            let metadata = state::app_metadata();
            let mut report_metadata = HumanPanicMetadata::new(metadata.name, metadata.version)
                .authors(format!("authored by {}", metadata.authors));

            if let Some(repository) = metadata.repository {
                report_metadata = report_metadata.support(format!("Open a support request at {repository}"));
            }

            let backtrace = Backtrace::capture();
            let file_path = crash_report_path(&ctx);
            if let Some(path) = file_path.as_deref() {
                write_crash_report(path, &metadata, &ctx, &backtrace);
            }
            if let Err(error) = print_msg(file_path, &report_metadata) {
                vtcode_commons::diagnostics::stderr(format_args!(
                    "\nVT Code encountered a critical error and needs to shut down."
                ));
                vtcode_commons::diagnostics::stderr(format_args!("Failed to print crash report details: {error}"));
                original_hook(panic_info);
            } else {
                vtcode_commons::diagnostics::stderr(format_args!(
                    "\nReview the crash report for personal or workspace data before sharing it."
                ));
            }

            // A panic can arrive on any worker thread. Use the raw-exit helper
            // so libc `exit` handlers and thread-local destructors cannot run
            // while the rest of the process is still unwinding. The crash
            // report is already written to disk and printed above, so flush
            // the buffered streams explicitly before skipping their cleanup.
            // `restore_tui()` and the panic rendering above can emit tracing
            // events after the initial panic event. `_exit` skips `BufWriter`
            // destructors, so flush every buffered log line now.
            vtcode_commons::trace_flush::flush_trace_log();
            let _ = std::io::Write::flush(&mut std::io::stdout());
            let _ = std::io::Write::flush(&mut std::io::stderr());
            vtcode_commons::process_exit::emergency_exit(1);
        }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt;
    use std::sync::{Arc, Mutex};
    use tracing::field::{Field, Visit};
    use tracing_subscriber::Layer;
    use tracing_subscriber::layer::Context;
    use tracing_subscriber::prelude::*;

    #[derive(Default, Debug)]
    struct CapturedEvent {
        target: String,
        thread: String,
        location: String,
        count: u64,
        message: String,
        backtrace: String,
    }

    #[derive(Default)]
    struct CaptureVisitor(CapturedEvent);

    impl Visit for CaptureVisitor {
        fn record_str(&mut self, field: &Field, value: &str) {
            match field.name() {
                "thread" => self.0.thread = value.to_string(),
                "message" => self.0.message = value.to_string(),
                _ => {}
            }
        }

        fn record_u64(&mut self, field: &Field, value: u64) {
            if field.name() == "panic_count" {
                self.0.count = value;
            }
        }

        fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
            match field.name() {
                "thread" => self.0.thread = format!("{value:?}"),
                "location" => self.0.location = format!("{value:?}"),
                "message" => self.0.message = format!("{value:?}"),
                "backtrace" => self.0.backtrace = format!("{value:?}"),
                _ => {}
            }
        }
    }

    struct CaptureLayer(Arc<Mutex<Option<CapturedEvent>>>);

    impl<S: tracing::Subscriber> Layer<S> for CaptureLayer {
        fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
            let mut visitor = CaptureVisitor::default();
            event.record(&mut visitor);
            let mut captured = visitor.0;
            captured.target = event.metadata().target().to_string();
            *self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(captured);
        }
    }

    #[test]
    fn panic_message_matches_standard_hook_downcasts() {
        assert_eq!(panic_message(&"literal"), "literal");
        assert_eq!(panic_message(&String::from("owned")), "owned");
        struct Opaque;
        assert_eq!(panic_message(&Opaque), "Box<dyn Any>");
    }

    #[test]
    fn location_label_includes_file_line_and_column() {
        let location = panic::Location::caller();
        let label = location_label(location);
        assert!(label.contains("hook.rs"), "{label}");
        assert!(label.contains(&location.line().to_string()), "{label}");
        assert!(label.contains(&location.column().to_string()), "{label}");
    }

    #[test]
    fn panic_event_carries_thread_location_count_and_message() {
        let captured = Arc::new(Mutex::new(None));
        let subscriber = tracing_subscriber::registry().with(CaptureLayer(captured.clone()));

        let ctx = PanicContext {
            thread: "vtcode-rt-worker".to_string(),
            message: "boom".to_string(),
            location: "/src/main.rs:42:9".to_string(),
            count: 7,
        };
        assert_eq!(redact_crash_text(&ctx.thread), "vtcode-rt-worker");
        tracing::subscriber::with_default(subscriber, || record_panic(&ctx));

        let event = captured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
            .expect("the panic event must reach the subscriber");
        assert_eq!(event.target, "vtcode.panic");
        assert_eq!(event.thread, "vtcode-rt-worker");
        assert_eq!(event.location, "/src/main.rs:42:9");
        assert_eq!(event.count, 7);
        assert!(event.message.contains("vtcode-rt-worker"), "{}", event.message);
        assert!(event.message.contains("/src/main.rs:42:9"), "{}", event.message);
        assert!(event.message.contains("boom"), "{}", event.message);
    }

    #[test]
    #[serial_test::serial]
    fn real_panic_hook_info_reaches_the_event() {
        let captured = Arc::new(Mutex::new(None));
        let subscriber = tracing_subscriber::registry().with(CaptureLayer(captured.clone()));

        let result = tracing::subscriber::with_default(subscriber, || {
            let original_hook = panic::take_hook();
            panic::set_hook(Box::new(|info| {
                let _ = log_panic(info);
            }));
            let result = panic::catch_unwind(|| panic!("integration boom"));
            panic::set_hook(original_hook);
            result
        });

        assert!(result.is_err(), "the closure must actually panic");
        let event = captured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
            .expect("the installed hook must record a real panic");
        assert_eq!(event.target, "vtcode.panic");
        assert!(event.message.contains("integration boom"), "{}", event.message);
        assert!(event.location.contains("hook.rs"), "{}", event.location);
        assert!(!event.thread.is_empty(), "the hook must record the current thread name");
        assert!(event.count > 0, "the hook must increment the panic counter");
    }

    #[test]
    fn crash_report_contains_semantic_context() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("crash-test.toml");
        let ctx = PanicContext {
            thread: "vtcode-rt-worker".to_string(),
            message: "line one\nline\u{7}two".to_string(),
            location: "/src/hook.rs:42:9".to_string(),
            count: 3,
        };

        write_crash_report(&path, &AppMetadata::default_for_tui_crate(), &ctx, &Backtrace::capture());
        let report = std::fs::read_to_string(&path).unwrap();
        let parsed = toml::from_str::<toml::Value>(&report).expect("valid crash report");

        assert_eq!(parsed["thread"].as_str(), Some("vtcode-rt-worker"));
        assert_eq!(parsed["location"].as_str(), Some("/src/hook.rs:42:9"));
        assert_eq!(parsed["panic_count"].as_integer(), Some(3));
        assert_eq!(parsed["cause"].as_str(), Some("line one line two"));
    }

    #[test]
    fn panic_event_redacts_secrets_in_message() {
        let captured = Arc::new(Mutex::new(None));
        let subscriber = tracing_subscriber::registry().with(CaptureLayer(captured.clone()));
        let secret = format!("{}-{}", "sk-test1234567890abcdef", "panic");

        let ctx = PanicContext {
            thread: format!("worker-{secret}"),
            message: format!("failed with key {secret}"),
            location: format!("/src/token={secret}/main.rs:42:9"),
            count: 1,
        };
        tracing::subscriber::with_default(subscriber, || record_panic(&ctx));

        let event = captured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
            .expect("the panic event must reach the subscriber");
        for field in [&event.thread, &event.location, &event.message, &event.backtrace] {
            assert!(!field.contains(&secret), "secret must not reach panic logs: {field}");
        }
        assert!(event.message.contains("[REDACTED_SECRET]"), "{}", event.message);
        assert!(event.location.contains("[REDACTED_SECRET]"), "{}", event.location);
        assert!(!event.backtrace.is_empty(), "panic logs must retain backtrace context");
    }

    #[test]
    fn crash_report_prune_removes_only_expired_reports() {
        let dir = tempfile::tempdir().unwrap();
        let expired = dir.path().join("crash-old.toml");
        let retained = dir.path().join("crash-current.toml");
        let unrelated = dir.path().join("other.toml");
        std::fs::write(&expired, b"old").unwrap();
        std::fs::write(&retained, b"keep").unwrap();
        std::fs::write(&unrelated, b"keep").unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&expired).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(UNIX_EPOCH)).unwrap();

        prune_old_crash_reports(dir.path());
        assert!(!expired.exists());
        assert!(retained.exists());
        assert!(unrelated.exists());
    }

    #[test]
    fn crash_report_redacts_secrets_and_uses_private_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("crash-redaction.toml");
        let secret = format!("{}-{}", "sk-test1234567890abcdef", "crash");
        let ctx = PanicContext {
            thread: "vtcode-rt-worker".to_string(),
            message: format!("failed with key {secret}"),
            location: "/src/hook.rs:42:9".to_string(),
            count: 1,
        };

        write_crash_report(&path, &AppMetadata::default_for_tui_crate(), &ctx, &Backtrace::capture());
        let report = std::fs::read_to_string(&path).unwrap();
        assert!(!report.contains(&secret), "secret must not reach crash report: {report}");
        assert!(report.contains("[REDACTED_SECRET]"), "{report}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).expect("report metadata").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "crash report must be owner-only");
        }
    }
}
