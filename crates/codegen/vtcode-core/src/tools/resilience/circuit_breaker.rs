//! Circuit breaker keyed by tool name.
//!
//! Each key has its own circuit, so one failing tool never disables another.

use std::time::{Duration, Instant};

use hashbrown::HashMap;
use parking_lot::Mutex;
use vtcode_commons::ErrorCategory;

use crate::types::CompactStr;

#[derive(Debug, Clone, Copy)]
pub struct CircuitBreakerConfig {
    /// Consecutive failures that open the circuit.
    pub failure_threshold: u32,
    /// Wait after the first opening. Doubles each time a probe fails.
    pub min_backoff: Duration,
    pub max_backoff: Duration,
    /// Successful probes needed to close a half-open circuit.
    pub half_open_probes: u32,
}

impl Default for CircuitBreakerConfig {
    fn default() -> Self {
        Self {
            failure_threshold: 7,
            min_backoff: Duration::from_secs(5),
            max_backoff: Duration::from_secs(120),
            half_open_probes: 1,
        }
    }
}

/// A circuit that rejects calls until `backoff` has passed since `last_failure`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenCircuit {
    pub(crate) failures: u32,
    pub(crate) last_failure: Instant,
    pub(crate) backoff: Duration,
}

impl OpenCircuit {
    pub(crate) fn remaining_backoff(&self) -> Duration {
        self.backoff.saturating_sub(self.last_failure.elapsed())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Circuit {
    Closed {
        failures: u32,
    },
    Open(OpenCircuit),
    /// The backoff passed, so calls probe whether the tool has recovered.
    HalfOpen {
        failures: u32,
        backoff: Duration,
        successes: u32,
    },
}

const HEALTHY: Circuit = Circuit::Closed { failures: 0 };

pub struct CircuitBreaker {
    circuits: Mutex<HashMap<CompactStr, Circuit>>,
    config: CircuitBreakerConfig,
}

impl CircuitBreaker {
    pub fn new(config: CircuitBreakerConfig) -> Self {
        Self { circuits: Mutex::default(), config }
    }

    /// Admit a call, or return the open circuit that rejects it.
    pub fn admit(&self, key: &str) -> Result<(), OpenCircuit> {
        let mut circuits = self.circuits.lock();
        let Some(circuit) = circuits.get_mut(key) else {
            return Ok(());
        };
        let Circuit::Open(open) = *circuit else {
            return Ok(());
        };
        if !open.remaining_backoff().is_zero() {
            return Err(open);
        }
        *circuit = Circuit::HalfOpen {
            failures: open.failures,
            backoff: open.backoff,
            successes: 0,
        };
        Ok(())
    }

    pub(crate) fn record_success(&self, key: &str) {
        let mut circuits = self.circuits.lock();
        let Some(circuit) = circuits.get_mut(key) else {
            return;
        };
        *circuit = match *circuit {
            Circuit::HalfOpen { failures, backoff, successes } if successes + 1 < self.config.half_open_probes => {
                Circuit::HalfOpen { failures, backoff, successes: successes + 1 }
            }
            Circuit::HalfOpen { .. } | Circuit::Closed { .. } | Circuit::Open(_) => HEALTHY,
        };
    }

    /// Count a failure. Validation, policy, and permission failures say nothing
    /// about the tool's health and are ignored.
    pub fn record_failure(&self, key: &str, category: ErrorCategory) {
        if !category.should_trip_circuit_breaker() {
            return;
        }
        let mut circuits = self.circuits.lock();
        let circuit = circuits.entry(CompactStr::from(key)).or_insert(HEALTHY);
        let (failures, backoff) = match *circuit {
            Circuit::Closed { failures } if failures + 1 < self.config.failure_threshold => {
                *circuit = Circuit::Closed { failures: failures + 1 };
                return;
            }
            Circuit::Closed { failures } => (failures, self.config.min_backoff),
            Circuit::HalfOpen { failures, backoff, .. } => {
                (failures, backoff.saturating_mul(2).min(self.config.max_backoff))
            }
            Circuit::Open(open) => (open.failures, open.backoff),
        };
        let was_open = matches!(circuit, Circuit::Open(_));
        *circuit = Circuit::Open(OpenCircuit {
            failures: failures + 1,
            last_failure: Instant::now(),
            backoff,
        });
        if !was_open {
            tracing::warn!(
                key,
                failures = failures + 1,
                backoff_ms = backoff.as_millis() as u64,
                "Circuit breaker opened"
            );
        }
    }

    #[cfg(test)]
    pub(crate) fn circuit(&self, key: &str) -> Circuit {
        self.circuits.lock().get(key).copied().unwrap_or(HEALTHY)
    }

    /// Names of the open circuits, sorted.
    pub fn open_circuits(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .circuits
            .lock()
            .iter()
            .filter(|(_, circuit)| matches!(circuit, Circuit::Open(_)))
            .map(|(name, _)| name.to_string())
            .collect();
        names.sort_unstable();
        names
    }

    pub fn reset_all(&self) {
        self.circuits.lock().clear();
    }
}

impl Default for CircuitBreaker {
    fn default() -> Self {
        Self::new(CircuitBreakerConfig::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAILURE: ErrorCategory = ErrorCategory::ExecutionError;

    fn breaker(config: CircuitBreakerConfig) -> CircuitBreaker {
        CircuitBreaker::new(config)
    }

    #[test]
    fn opens_at_the_threshold_and_only_for_the_failing_key() {
        let breaker = breaker(CircuitBreakerConfig { failure_threshold: 3, ..Default::default() });
        breaker.record_failure("shell", FAILURE);
        breaker.record_failure("shell", FAILURE);
        assert_eq!(breaker.circuit("shell"), Circuit::Closed { failures: 2 });
        assert_eq!(breaker.admit("shell"), Ok(()));

        breaker.record_failure("shell", FAILURE);
        let denied = breaker.admit("shell").unwrap_err();
        assert_eq!((denied.failures, denied.backoff), (3, Duration::from_secs(5)));
        assert!(denied.remaining_backoff() > Duration::from_secs(4));
        assert_eq!(breaker.admit("read_file"), Ok(()));
        assert_eq!(breaker.open_circuits(), ["shell"]);

        breaker.reset_all();
        assert_eq!(breaker.admit("shell"), Ok(()));
    }

    #[test]
    fn success_restarts_the_failure_count() {
        let breaker = breaker(CircuitBreakerConfig { failure_threshold: 2, ..Default::default() });
        breaker.record_failure("shell", FAILURE);
        breaker.record_success("shell");
        breaker.record_failure("shell", FAILURE);
        assert_eq!(breaker.circuit("shell"), Circuit::Closed { failures: 1 });
    }

    #[test]
    fn caller_mistakes_do_not_count_as_failures() {
        let breaker = breaker(CircuitBreakerConfig { failure_threshold: 1, ..Default::default() });
        breaker.record_failure("read_file", ErrorCategory::InvalidParameters);
        assert_eq!(breaker.circuit("read_file"), Circuit::Closed { failures: 0 });
    }

    #[test]
    fn closes_only_after_every_probe_succeeds() {
        let breaker = breaker(CircuitBreakerConfig {
            failure_threshold: 1,
            min_backoff: Duration::ZERO,
            half_open_probes: 2,
            ..Default::default()
        });
        breaker.record_failure("mcp", FAILURE);
        assert_eq!(breaker.admit("mcp"), Ok(()));
        breaker.record_success("mcp");
        assert!(matches!(breaker.circuit("mcp"), Circuit::HalfOpen { successes: 1, .. }));
        breaker.record_success("mcp");
        assert_eq!(breaker.circuit("mcp"), Circuit::Closed { failures: 0 });
    }

    #[test]
    fn failed_probes_double_the_backoff_up_to_the_cap() {
        let breaker = CircuitBreaker::new(CircuitBreakerConfig {
            failure_threshold: 1,
            min_backoff: Duration::from_millis(20),
            max_backoff: Duration::from_millis(50),
            ..Default::default()
        });
        breaker.record_failure("shell", FAILURE);
        let mut backoff = breaker.admit("shell").unwrap_err().backoff;
        assert_eq!(backoff, Duration::from_millis(20));
        for expected in [40, 50] {
            std::thread::sleep(backoff);
            assert_eq!(breaker.admit("shell"), Ok(()));
            breaker.record_failure("shell", FAILURE);
            backoff = breaker.admit("shell").unwrap_err().backoff;
            assert_eq!(backoff, Duration::from_millis(expected));
        }
    }
}
