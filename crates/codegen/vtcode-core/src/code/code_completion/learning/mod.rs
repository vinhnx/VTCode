pub mod data;
pub mod feedback;

pub use data::CompletionLearningData;
pub use feedback::FeedbackProcessor;

/// Learning system for improving completion suggestions
pub struct LearningSystem {}

impl Default for LearningSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl LearningSystem {
    pub fn new() -> Self {
        Self {}
    }
}
