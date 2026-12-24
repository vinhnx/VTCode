//! Process groups that VT Code started and has not yet reaped.
//!
//! Graceful teardown is bounded, and emergency exits run no destructors, so a
//! command can outlive the session that started it. Spawn sites register the
//! group they created; every process exit then kills what is left. Only a
//! group whose leader this process spawned may be registered, and its owner must
//! call [`OwnedProcessGroup::reaped`] as soon as the leader is reaped: after
//! that the kernel may give the same id to an unrelated process.
//!
//! A guard dropped without that call lost its owner, for example when the async
//! runtime drops an unfinished wait task. Nobody else will end the group then,
//! so the drop kills it.

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard, PoisonError};

#[derive(Default)]
struct Registry {
    groups: BTreeSet<u32>,
    exiting: bool,
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry { groups: BTreeSet::new(), exiting: false });

fn registry() -> MutexGuard<'static, Registry> {
    REGISTRY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Registration of one live process group; dropping it kills the group.
///
/// Hold it so that it drops before the child handle: dropping a child first can
/// reap it and free the id.
#[derive(Debug)]
#[must_use = "dropping the guard kills the process group"]
pub struct OwnedProcessGroup(u32);

impl OwnedProcessGroup {
    /// Track the group led by `leader`, a child this process just spawned in
    /// its own group. A child that races process exit is killed at once.
    ///
    /// Returns `None` for ids that cannot name such a group (0 and 1 address
    /// the caller's own group and init).
    pub fn register(leader: u32) -> Option<Self> {
        if leader <= 1 || i32::try_from(leader).is_err() {
            return None;
        }
        let mut registry = registry();
        if registry.exiting {
            kill_groups(&[leader]);
        }
        let _ = registry.groups.insert(leader);
        Some(Self(leader))
    }

    /// The leader was reaped: stop tracking the group and leave it alone.
    /// Descendants it detached on purpose keep running.
    pub fn reaped(self) {
        let _ = registry().groups.remove(&self.0);
    }
}

impl Drop for OwnedProcessGroup {
    fn drop(&mut self) {
        // Absent after `reaped`, whose id may already name another group.
        if registry().groups.remove(&self.0) {
            kill_groups(&[self.0]);
        }
    }
}

/// Kill every tracked group, and any that is registered later. Call only when
/// this process is about to exit: a host may own several sessions.
pub fn kill_all_for_exit() {
    let mut registry = registry();
    registry.exiting = true;
    let groups = registry.groups.iter().copied().collect::<Vec<_>>();
    kill_groups(&groups);
}

/// Kill each group twice. The first signal can miss a child that a member is
/// forking at that moment; afterwards no signalled member can fork again.
#[cfg(unix)]
fn kill_groups(leaders: &[u32]) {
    if leaders.is_empty() {
        return;
    }
    for leader in leaders {
        kill_group(*leader);
    }
    std::thread::sleep(FORK_IN_FLIGHT);
    for leader in leaders {
        kill_group(*leader);
    }
}

/// Longer than one `fork`, far shorter than any reuse of a process id.
#[cfg(unix)]
const FORK_IN_FLIGHT: std::time::Duration = std::time::Duration::from_millis(5);

#[cfg(unix)]
#[expect(unsafe_code, reason = "killpg has no safe std equivalent")]
fn kill_group(leader: u32) {
    let Ok(group) = libc::pid_t::try_from(leader) else {
        return;
    };
    // SAFETY: `killpg` takes two integers and touches no Rust memory. `group`
    // is above 1 and named an unreaped child of this process at most
    // `FORK_IN_FLIGHT` ago, so the id has not been reused. A group that already exited returns ESRCH.
    let _ = unsafe { libc::killpg(group, libc::SIGKILL) };
}

/// Windows ends a session's process trees in graceful teardown only.
#[cfg(not(unix))]
fn kill_groups(_leaders: &[u32]) {}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::{Child, Command, Stdio};

    const CHILD_ENV: &str = "VTCODE_TEST_OWNED_PROCESSES";

    fn stubborn_child() -> Child {
        Command::new("sh")
            .args(["-c", "trap '' TERM INT; echo ready; while :; do sleep 1; done"])
            .process_group(0)
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn")
    }

    #[test]
    fn rejects_ids_that_do_not_name_an_owned_group() {
        for id in [0, 1, u32::MAX] {
            assert!(OwnedProcessGroup::register(id).is_none(), "{id}");
        }
    }

    #[test]
    fn a_guard_that_lost_its_owner_kills_the_group() {
        let mut child = stubborn_child();
        drop(OwnedProcessGroup::register(child.id()).expect("registered"));
        assert_eq!(child.wait().expect("wait").signal(), Some(libc::SIGKILL));
    }

    /// Runs in its own process because `kill_all_for_exit` is one-way.
    #[test]
    fn exit_kills_tracked_and_late_groups_but_not_released_ones() {
        if std::env::var_os(CHILD_ENV).is_none() {
            let status = Command::new(std::env::current_exe().expect("test binary"))
                .args([
                    "--exact",
                    "owned_processes::tests::exit_kills_tracked_and_late_groups_but_not_released_ones",
                ])
                .env(CHILD_ENV, "1")
                .stdout(Stdio::null())
                .status()
                .expect("rerun");
            assert!(status.success());
            return;
        }
        let mut tracked = stubborn_child();
        let mut released = stubborn_child();
        let _tracked = OwnedProcessGroup::register(tracked.id()).expect("tracked");
        OwnedProcessGroup::register(released.id()).expect("released").reaped();

        kill_all_for_exit();
        assert_eq!(tracked.wait().expect("wait").signal(), Some(libc::SIGKILL));
        assert!(released.try_wait().expect("poll").is_none(), "a released group is not ours to kill");

        let _late = OwnedProcessGroup::register(released.id()).expect("late");
        assert_eq!(released.wait().expect("wait").signal(), Some(libc::SIGKILL));
    }
}
