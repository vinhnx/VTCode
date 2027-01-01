//! Native GPUI desktop client for the VT Code local service.

// GPUI's derive macros emit `::gpui` paths; the Kit re-exports them.
#[cfg(target_os = "macos")]
extern crate gpui_kit as gpui;

#[cfg(target_os = "macos")]
rust_i18n::i18n!("locales", fallback = "en");

#[cfg(target_os = "macos")]
mod desktop;

// macOS system malloc contends under GPUI's many small, cross-thread
// allocations; mimalloc matches the `vtcode` binary (src/allocator.rs). See
// docs/development/allocator_memory.md#desktop-app.
#[cfg(target_os = "macos")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(target_os = "macos")]
fn main() {
    vtcode_commons::startup_trace::initialize();
    // `args_os`: the CLI passes its workspace as an OS string, and `args()`
    // would panic on non-UTF8 paths instead of showing invalid-folder.
    let argv: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    desktop::run(desktop::parse_startup_link(&argv));
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("VT Code Desktop currently requires macOS 15 or later.");
    std::process::exit(1);
}
