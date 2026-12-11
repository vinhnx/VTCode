use hashbrown::HashMap;
use std::time::SystemTime;

use anyhow::Result;
use parking_lot::Mutex;

use crate::config::TelemetryConfig;

/// Single telemetry observation.
#[derive(Debug, Clone)]
pub struct TelemetryEvent {
    pub name: String,
    pub value: f64,
    pub timestamp: SystemTime,
    pub tags: HashMap<String, String>,
}

impl TelemetryEvent {
    pub fn new(name: impl Into<String>, value: f64) -> Self {
        Self {
            name: name.into(),
            value,
            timestamp: SystemTime::now(),
            tags: HashMap::new(),
        }
    }
}

/// In-memory telemetry pipeline suitable for dashboards.
///
/// Uses a `parking_lot::Mutex` rather than `tokio::sync::Mutex`: the
/// critical sections are a single `push` / `mem::take`, never held across
/// an `.await`, so a sync lock is cheaper. The `!Send` guard additionally
/// makes hold-across-`.await` a compile error in any `Send` future.
#[derive(Debug)]
pub struct TelemetryPipeline {
    config: TelemetryConfig,
    events: Mutex<Vec<TelemetryEvent>>,
}

impl TelemetryPipeline {
    pub fn new(config: TelemetryConfig) -> Self {
        Self { config, events: Mutex::new(Vec::new()) }
    }

    pub fn record(&self, event: TelemetryEvent) -> Result<()> {
        if !self.config.dashboards_enabled {
            return Ok(());
        }

        self.events.lock().push(event);
        Ok(())
    }

    pub fn snapshot(&self) -> Vec<TelemetryEvent> {
        // Use take instead of clone to avoid allocation
        std::mem::take(&mut *self.events.lock())
    }
}
