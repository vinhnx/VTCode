use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Result, anyhow};

use crate::config::PtyConfig;

use super::PtyManager;

/// RAII guard to automatically decrement session count when dropped
#[derive(Debug)]
pub struct PtySessionGuard {
    active_sessions: Arc<AtomicUsize>,
}

impl Drop for PtySessionGuard {
    fn drop(&mut self) {
        decrement_active_sessions(&self.active_sessions);
    }
}

fn decrement_active_sessions(active_sessions: &AtomicUsize) {
    let _ = active_sessions.try_update(Ordering::Relaxed, Ordering::Relaxed, |current| current.checked_sub(1));
}

#[derive(Clone)]
pub struct PtySessionManager {
    config: PtyConfig,
    manager: PtyManager,
    active_sessions: Arc<AtomicUsize>,
}

impl PtySessionManager {
    pub fn new(workspace_root: PathBuf, config: PtyConfig) -> Self {
        let manager = PtyManager::new(workspace_root, config.clone());

        Self {
            config,
            manager,
            active_sessions: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub(crate) fn config(&self) -> &PtyConfig {
        &self.config
    }

    pub fn manager(&self) -> &PtyManager {
        &self.manager
    }

    /// Start a PTY session and return an RAII guard that will automatically decrement
    /// the session count when dropped, even if an error occurs during execution.
    pub fn start_session(&self) -> Result<PtySessionGuard> {
        if !self.config.enabled {
            return Err(anyhow!(
                "Maximum PTY sessions ({}) exceeded. Current active sessions: {}",
                self.config.max_sessions,
                self.active_sessions.load(Ordering::Relaxed)
            ));
        }

        loop {
            let current = self.active_sessions.load(Ordering::Relaxed);
            if current >= self.config.max_sessions {
                return Err(anyhow!(
                    "Maximum PTY sessions ({}) exceeded. Current active sessions: {}",
                    self.config.max_sessions,
                    current
                ));
            }

            if self
                .active_sessions
                .compare_exchange_weak(current, current + 1, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
            {
                return Ok(PtySessionGuard { active_sessions: Arc::clone(&self.active_sessions) });
            }
        }
    }

    pub fn active_sessions(&self) -> usize {
        self.active_sessions.load(Ordering::Relaxed)
    }
}
