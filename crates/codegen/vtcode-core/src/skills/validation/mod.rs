//! Skill Validation System
//!
//! Validates skill definitions, configurations, and executions to ensure:
//! - Proper SKILL.md format and metadata
//! - Valid JSON schemas for tool arguments
//! - Executable scripts and tools
//! - Security and safety checks
//! - Performance and resource usage validation

use hashbrown::HashMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Validation result with detailed report
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationReport {
    /// Overall validation status
    pub(crate) status: ValidationStatus,

    /// Skill name
    pub(crate) skill_name: String,

    /// Validation timestamp
    pub(crate) timestamp: chrono::DateTime<chrono::Utc>,

    /// Individual check results
    pub(crate) checks: HashMap<String, CheckResult>,

    /// Performance metrics
    pub(crate) performance: PerformanceMetrics,

    /// Security assessment
    pub(crate) security: SecurityAssessment,

    /// Recommendations for improvement
    pub(crate) recommendations: Vec<String>,
}

/// Validation status
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ValidationStatus {
    /// All checks passed
    Valid,
    /// Some warnings, but skill is usable
    Warning,
    /// Critical issues, skill should not be used
    Invalid,
}

/// Individual check result
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckResult {
    /// Check name
    pub(crate) name: String,

    /// Check status
    pub(crate) status: CheckStatus,

    /// Detailed message
    pub(crate) message: String,

    /// Additional details
    pub(crate) details: Option<Value>,

    /// Execution time
    pub(crate) execution_time_ms: u64,
}

/// Check status
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum CheckStatus {
    /// Check passed
    Passed,
    /// Check passed with warnings
    Warning,
    /// Check failed
    Failed,
    /// Check was skipped
    Skipped,
}

/// Performance metrics
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PerformanceMetrics {
    /// Total validation time
    pub(crate) total_time_ms: u64,

    /// Skill loading time
    pub(crate) loading_time_ms: u64,

    /// Schema validation time
    pub(crate) schema_validation_time_ms: u64,

    /// Script validation time
    pub(crate) script_validation_time_ms: u64,

    /// Memory usage estimate (bytes)
    pub(crate) memory_usage_bytes: usize,

    /// Token usage estimate
    pub(crate) token_usage_estimate: usize,
}

/// Security assessment
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SecurityAssessment {
    /// Overall security level
    pub(crate) security_level: SecurityLevel,

    /// Security warnings
    pub(crate) warnings: Vec<SecurityWarning>,

    /// Blocked content found
    pub(crate) blocked_content: Vec<String>,

    /// Safe to execute
    pub(crate) safe_to_execute: bool,
}

/// Security level
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub enum SecurityLevel {
    /// No security concerns
    #[default]
    Safe,
    /// Minor concerns, generally safe
    LowRisk,
    /// Moderate concerns, review recommended
    MediumRisk,
    /// High concerns, not recommended
    HighRisk,
}

/// Security warning
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecurityWarning {
    /// Warning type
    pub(crate) warning_type: String,

    /// Warning message
    pub(crate) message: String,

    /// Severity level
    pub(crate) severity: SecurityLevel,

    /// Suggested remediation
    pub(crate) suggestion: Option<String>,
}
