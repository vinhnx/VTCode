//! Storage backend selection for credentials.

/// Preferred storage backend for credentials.
///
/// - `Keyring`: Use OS-specific secure storage (macOS Keychain, Windows Credential Manager,
///   Linux Secret Service). This is the default as it's the most secure option.
/// - `File`: Use an AES-256-GCM encrypted file whose key is stored in the OS keyring.
/// - `Auto`: Try keyring first, then file storage; both require an accessible
///   OS keyring key, so storage fails closed when the keyring is unavailable.
#[derive(Debug, Copy, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum AuthCredentialsStoreMode {
    /// Use OS-specific keyring service.
    /// This is the most secure option as credentials are managed by the OS
    /// and are not accessible to other users or applications.
    Keyring,
    /// Persist credentials in an encrypted file.
    /// The AES-256-GCM key is stored separately in the OS keyring.
    File,
    /// Try keyring first, then encrypted-file storage using a key held by the
    /// OS keyring.
    Auto,
}

impl Default for AuthCredentialsStoreMode {
    /// Platform-aware default:
    ///
    /// - **macOS**: `File` — AES-256-GCM encrypted file with its key held in
    ///   Keychain. Users can opt into storing credentials directly in Keychain
    ///   via `credential_storage_mode` in `vtcode.toml`.
    ///
    /// - **Linux / Windows / others**: `Auto` — try OS keyring (Secret Service
    ///   / Windows Credential Manager), then an encrypted file. Both modes
    ///   require an accessible OS keyring key and fail closed when unavailable.
    fn default() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::File
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self::Auto
        }
    }
}

impl AuthCredentialsStoreMode {
    /// Resolve `Auto` to the best available concrete backend.
    ///
    /// Follows the "parse, don't validate" pattern: the return type is
    /// [`ResolvedStoreMode`], which has no `Auto` variant, so downstream
    /// code matches exhaustively and never needs an `unreachable!` arm.
    pub(crate) fn effective_mode(self) -> ResolvedStoreMode {
        match self {
            Self::Auto => {
                if super::keyring::is_functional() {
                    ResolvedStoreMode::Keyring
                } else {
                    tracing::debug!(
                        "Keyring not available; selecting encrypted-file storage, which still requires a keyring key"
                    );
                    ResolvedStoreMode::File
                }
            }
            Self::Keyring => ResolvedStoreMode::Keyring,
            Self::File => ResolvedStoreMode::File,
        }
    }
}

/// A concrete credential backend, with [`AuthCredentialsStoreMode::Auto`] resolved.
///
/// [`AuthCredentialsStoreMode::effective_mode`] parses the possibly-`Auto`
/// configuration into this type once; every consumer then handles both
/// backends exhaustively without a runtime `unreachable!` guard.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) enum ResolvedStoreMode {
    /// Use the OS-specific keyring service.
    Keyring,
    /// Persist credentials in an encrypted file using a key held by the OS keyring.
    File,
}

#[cfg(test)]
mod tests {
    use super::{AuthCredentialsStoreMode, ResolvedStoreMode};

    #[test]
    fn explicit_modes_pass_through_unchanged() {
        assert_eq!(AuthCredentialsStoreMode::Keyring.effective_mode(), ResolvedStoreMode::Keyring);
        assert_eq!(AuthCredentialsStoreMode::File.effective_mode(), ResolvedStoreMode::File);
    }

    #[test]
    fn auto_resolves_to_a_concrete_backend() {
        // `Auto` must never survive resolution: the match is exhaustive over
        // the concrete variants, so there is no `Auto` case to assert against.
        match AuthCredentialsStoreMode::Auto.effective_mode() {
            ResolvedStoreMode::Keyring | ResolvedStoreMode::File => {}
        }
    }
}
