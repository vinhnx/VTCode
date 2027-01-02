/// Default maximum number of turns in full-auto execution. This is a backstop
/// for unattended runs, not a work budget: long software tasks legitimately use
/// several hundred model calls, and a run cut off here loses uncommitted work.
pub(crate) const DEFAULT_FULL_AUTO_MAX_TURNS: usize = 500;
/// Default conversation-turn retention limit. This is a context-retention
/// limit, not a tool-execution budget.
pub const DEFAULT_MAX_CONVERSATION_TURNS: usize = 150;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_automation_and_retention_budgets_are_moderate_and_bounded() {
        assert_eq!(DEFAULT_FULL_AUTO_MAX_TURNS, 500);
        assert_eq!(DEFAULT_MAX_CONVERSATION_TURNS, 150);
    }
}
