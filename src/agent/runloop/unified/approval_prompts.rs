use vtcode_core::config::loader::VTCodeConfig;

/// What happens when a call needs the user's approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ApprovalPrompts {
    /// Ask the user.
    Ask,
    /// Deny without asking, because `security.human_in_the_loop` is off.
    Refuse,
}

impl ApprovalPrompts {
    pub(crate) fn from_config(config: Option<&VTCodeConfig>) -> Self {
        if config.is_none_or(|config| config.security.human_in_the_loop) {
            Self::Ask
        } else {
            Self::Refuse
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_disabled_human_in_the_loop_setting_refuses() {
        let mut config = VTCodeConfig::default();
        config.security.human_in_the_loop = false;
        assert_eq!(ApprovalPrompts::from_config(Some(&config)), ApprovalPrompts::Refuse);
        config.security.human_in_the_loop = true;
        assert_eq!(ApprovalPrompts::from_config(Some(&config)), ApprovalPrompts::Ask);
        assert_eq!(ApprovalPrompts::from_config(None), ApprovalPrompts::Ask);
    }
}
