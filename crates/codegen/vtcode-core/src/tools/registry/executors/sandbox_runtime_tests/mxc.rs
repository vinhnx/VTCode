use super::*;

/// MXC setup must wait for the only blocking thread, which is busy. It then
/// refuses the command, because this test's executable is in the working folder.
#[test]
fn mxc_is_set_up_on_a_blocking_thread_and_fails_closed() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .build()
        .expect("runtime");
    runtime.block_on(async {
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let busy = tokio::task::spawn_blocking(move || wait.recv().is_err());

        let executable = std::env::current_exe().expect("test executable");
        let folder = executable.parent().expect("folder");
        let manager = SandboxManager::new().with_windows_mxc(true);
        let command = vec!["cmd".to_string()];
        let transform = super::super::sandbox_runtime::transform_command(
            command,
            SandboxPolicy::read_only(),
            folder,
            None,
            &manager,
        );
        let mut transform = std::pin::pin!(transform);
        assert!(futures::poll!(transform.as_mut()).is_pending(), "ran on the async thread");

        drop(release);
        assert!(busy.await.expect("busy thread"));
        let error = transform.await.expect_err("unsafe launcher");
        assert!(error.to_string().contains("not safe to start"), "{error:#}");
    });
}
