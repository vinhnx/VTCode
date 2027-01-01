//! Tests for the `chat.ask_questions` configuration section.

#[cfg(test)]
mod config_verification {
    use vtcode_config::VTCodeConfig;

    /// Test: Ask Questions config defaults to enabled
    #[test]
    fn test_ask_questions_default_enabled() {
        let config = VTCodeConfig::default();
        assert!(config.chat.ask_questions.enabled, "Ask Questions should be enabled by default");
    }

    /// Test: Ask Questions config parses camelCase and snake_case
    #[test]
    fn test_ask_questions_alias_parsing() {
        let cfg: VTCodeConfig = toml::from_str(
            r#"
[chat.askQuestions]
enabled = false
"#,
        )
        .expect("Failed to parse chat.askQuestions");
        assert!(!cfg.chat.ask_questions.enabled);

        let cfg: VTCodeConfig = toml::from_str(
            r#"
[chat.ask_questions]
enabled = false
"#,
        )
        .expect("Failed to parse chat.ask_questions");
        assert!(!cfg.chat.ask_questions.enabled);
    }
}
