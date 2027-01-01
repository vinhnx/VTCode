use std::fmt;

/// MCP Error codes for better error identification and debugging
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    /// MCP_E001: Tool not found
    ToolNotFound = 1,
    /// MCP_E002: Tool invocation failed
    ToolInvocationFailed = 2,
    /// MCP_E011: Provider not found
    ProviderNotFound = 11,
    /// MCP_E012: Provider unavailable
    ProviderUnavailable = 12,
    /// MCP_E021: Schema validation failed
    SchemaInvalid = 21,
    /// MCP_E031: Configuration error
    ConfigurationError = 31,
    /// MCP_E032: Initialization timeout
    InitializationTimeout = 32,
}

impl ErrorCode {
    /// Get error code string (e.g., "MCP_E001")
    fn code(&self) -> String {
        format!("MCP_E{:03}", *self as u32)
    }

    /// Get human-readable error name
    #[cfg(test)]
    fn name(&self) -> &'static str {
        match self {
            Self::ToolNotFound => "ToolNotFound",
            Self::ToolInvocationFailed => "ToolInvocationFailed",
            Self::ProviderNotFound => "ProviderNotFound",
            Self::ProviderUnavailable => "ProviderUnavailable",
            Self::SchemaInvalid => "SchemaInvalid",
            Self::ConfigurationError => "ConfigurationError",
            Self::InitializationTimeout => "InitializationTimeout",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.code())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_error_codes_format() {
        assert_eq!(ErrorCode::ToolNotFound.code(), "MCP_E001");
        assert_eq!(ErrorCode::ToolInvocationFailed.code(), "MCP_E002");
        assert_eq!(ErrorCode::ProviderNotFound.code(), "MCP_E011");
        assert_eq!(ErrorCode::ProviderUnavailable.code(), "MCP_E012");
        assert_eq!(ErrorCode::SchemaInvalid.code(), "MCP_E021");
        assert_eq!(ErrorCode::ConfigurationError.code(), "MCP_E031");
        assert_eq!(ErrorCode::InitializationTimeout.code(), "MCP_E032");
    }

    #[test]
    fn test_error_names() {
        assert_eq!(ErrorCode::ToolNotFound.name(), "ToolNotFound");
        assert_eq!(ErrorCode::ProviderNotFound.name(), "ProviderNotFound");
        assert_eq!(ErrorCode::InitializationTimeout.name(), "InitializationTimeout");
    }

    #[test]
    fn test_error_code_display() {
        assert_eq!(ErrorCode::ToolNotFound.to_string(), "MCP_E001");
        assert_eq!(ErrorCode::ProviderUnavailable.to_string(), "MCP_E012");
    }
}
