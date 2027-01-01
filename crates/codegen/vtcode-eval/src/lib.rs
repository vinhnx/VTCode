pub mod environment;
pub mod executor;
pub(crate) mod grade;
pub mod metric;
pub mod report;
pub mod suite;
pub mod task;
pub mod trace_analyzer;

pub use environment::EnvironmentProbe;
pub use executor::{EvalExecutor, EvalRunOptions, run_suite_with_options};
pub use metric::EvalMetric;
pub(crate) use metric::aggregate_metrics;
pub(crate) use metric::compute_metric_with_k;
pub(crate) use report::build_task_report;
pub use report::{EvalReport, SuiteReport, TaskReport};
pub use suite::EvalSuite;
pub use task::{EvalCategory, EvalRunResult, EvalTask, RunOutcome};
pub use trace_analyzer::{HarnessTraceSummary, LatencyStatistics, TokenUsage, analyze_jsonl};
