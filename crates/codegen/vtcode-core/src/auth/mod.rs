//! Authentication module for VT Code.
//!
//! This module provides:
//! - OAuth flows for OpenRouter and other providers
//! - ACP authentication method handling
//! - Authentication configuration management

// Re-export config auth types for convenience
pub use vtcode_config::auth::{
    AuthStatus, OpenRouterOAuthConfig, OpenRouterToken, PkceChallenge, clear_oauth_token, exchange_code_for_token,
    generate_pkce_challenge, get_auth_status, get_auth_url, load_oauth_token, save_oauth_token,
};
