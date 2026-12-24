//! The single definition of work a session still owns. The quit guard, the
//! status line, and turn completion all read it, so they cannot disagree
//! about whether an agent is running.

use super::*;

/// Agents and managed subprocesses that have not finished.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LiveWork {
    /// Delegated agents, foreground and background, at every depth.
    pub delegated_agents: usize,
    /// Exec session id of each active managed subprocess. Empty until the
    /// subprocess has a session, so callers can skip sessions that they
    /// already count elsewhere.
    pub managed_exec_sessions: Vec<String>,
}

impl SubagentController {
    /// Snapshot the unfinished work owned by this controller and by the
    /// controllers of its children.
    pub async fn live_work(&self) -> LiveWork {
        let mut work = self.own_live_work().await;
        let mut pending = self.nested_controllers().await;
        while let Some(controller) = pending.pop() {
            let nested = controller.own_live_work().await;
            work.delegated_agents += nested.delegated_agents;
            work.managed_exec_sessions.extend(nested.managed_exec_sessions);
            pending.extend(controller.nested_controllers().await);
        }
        work
    }

    async fn own_live_work(&self) -> LiveWork {
        // A terminal agent still owns its task while stop hooks and worktree
        // reconciliation run, and its result is not published before that.
        let delegated_agents = {
            let state = self.state.read().await;
            let unfinished = |record: &&ChildRecord| {
                !record.status.is_terminal() || record.handle.as_ref().is_some_and(|handle| !handle.is_finished())
            };
            state.children.values().filter(unfinished).count()
        };
        let managed_exec_sessions = self
            .background_status_entries()
            .await
            .into_iter()
            .filter(|entry| entry.status.is_active())
            .map(|entry| entry.exec_session_id)
            .collect();
        LiveWork { delegated_agents, managed_exec_sessions }
    }

    async fn nested_controllers(&self) -> Vec<Arc<SubagentController>> {
        let state = self.state.read().await;
        state
            .children
            .values()
            .filter_map(|record| record.child_controller.clone())
            .collect()
    }
}
