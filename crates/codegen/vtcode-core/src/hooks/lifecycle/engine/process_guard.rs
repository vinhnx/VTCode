//! Best-effort process-group cleanup for spawned lifecycle hooks.
//!
/// Best-effort cleanup for a hook's process group on abort.
///
/// `kill_on_drop(true)` only kills the direct `sh` child, which leaves shell
/// grandchildren alive and holding the captured pipes open. When the owning
/// future is cancelled, this guard kills the whole group; it is disarmed once
/// the hook finishes normally so a deliberately detached descendant is not
/// retroactively killed. Mirrors `crate::exec::async_command`.
#[cfg(unix)]
pub(super) struct HookProcessGroupGuard(Option<vtcode_commons::owned_processes::OwnedProcessGroup>);

#[cfg(unix)]
impl HookProcessGroupGuard {
    pub(super) fn new(pid: Option<u32>) -> Self {
        Self(pid.and_then(vtcode_commons::owned_processes::OwnedProcessGroup::register))
    }

    /// Kill at most once: once the child has been reaped its PID can be
    /// recycled, so a second best-effort kill could hit an unrelated group.
    pub(super) fn kill(&mut self) {
        drop(self.0.take());
    }

    pub(super) fn disarm(&mut self) {
        if let Some(group) = self.0.take() {
            group.reaped();
        }
    }
}
