use hashbrown::HashMap;

/// Learning data for improving completion suggestions
#[derive(Debug, Clone, Default)]
pub struct CompletionLearningData {
    /// Pattern acceptance rates by context
    pub pattern_acceptance: HashMap<String, f64>,
    /// Frequently used symbols by context
    pub symbol_frequency: HashMap<String, usize>,
    /// User preferences and patterns
    pub user_preferences: HashMap<String, f64>,
    /// Context-specific insights
    pub context_insights: HashMap<String, HashMap<String, f64>>,
}
