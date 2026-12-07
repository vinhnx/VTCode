//! Cleanup for ChatGPT subscription sessions stored by older VT Code releases.
//!
//! VT Code no longer signs in to ChatGPT itself: subscription access goes
//! through the official Codex sidecar (`provider = "codex"`). Releases before
//! that change stored ChatGPT OAuth tokens under the `vtcode` /
//! `openai_chatgpt_session` credential entry and in the legacy
//! `openai_chatgpt.json` file. This module only detects and deletes those
//! leftovers; it never decodes or uses the tokens.

use anyhow::{Result, anyhow};
use std::fs;

use crate::credentials::{CredentialStorage, ResolvedStoreMode};
use crate::storage_paths::legacy_auth_file_paths;

const STORAGE_SERVICE: &str = "vtcode";
const STORAGE_USER: &str = "openai_chatgpt_session";
const LEGACY_SESSION_FILE: &str = "openai_chatgpt.json";

fn storage() -> CredentialStorage {
    CredentialStorage::new(STORAGE_SERVICE, STORAGE_USER)
}

/// Whether an older release left a ChatGPT session in any storage backend.
///
/// Lookup failures (for example an unavailable keyring) count as "not
/// present" so this never blocks startup; the payload is read as opaque JSON.
#[must_use]
pub fn legacy_openai_chatgpt_session_present() -> bool {
    let storage = storage();
    let in_backend = [ResolvedStoreMode::File, ResolvedStoreMode::Keyring].into_iter().any(|mode| {
        match storage.load_json_exact_with_mode::<serde_json::Value>(mode) {
            Ok(value) => value.is_some(),
            Err(error) => {
                tracing::debug!(%error, ?mode, "legacy openai session lookup unavailable");
                false
            }
        }
    });
    in_backend
        || legacy_auth_file_paths(LEGACY_SESSION_FILE)
            .map(|paths| paths.iter().any(|path| path.exists()))
            .unwrap_or(false)
}

/// Delete ChatGPT sessions left by older releases from every backend and the
/// legacy file. Missing entries are not an error.
pub fn clear_legacy_openai_chatgpt_session() -> Result<()> {
    let storage = storage();
    let mut errors = Vec::new();
    if let Err(err) = storage.clear_keyring_if_available() {
        errors.push(err.to_string());
    }
    if let Err(err) = storage.clear_exact_with_mode(ResolvedStoreMode::File) {
        errors.push(err.to_string());
    }
    match legacy_auth_file_paths(LEGACY_SESSION_FILE) {
        Ok(paths) => {
            for path in paths {
                match fs::remove_file(&path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => errors.push(format!("{}: {error}", path.display())),
                }
            }
        }
        Err(error) => errors.push(error.to_string()),
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(anyhow!("failed to clear legacy OpenAI ChatGPT session: {}", errors.join("; ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;
    use std::path::PathBuf;
    use tempfile::TempDir;

    struct AuthDirGuard {
        temp_dir: TempDir,
        previous: Option<PathBuf>,
    }

    impl AuthDirGuard {
        fn new() -> Self {
            let temp_dir = TempDir::new().expect("create temp auth dir");
            let previous = crate::storage_paths::auth_storage_dir_override_for_tests().expect("read auth dir override");
            crate::storage_paths::set_auth_storage_dir_override_for_tests(Some(temp_dir.path().to_path_buf()))
                .expect("set temp auth dir override");
            Self { temp_dir, previous }
        }
    }

    impl Drop for AuthDirGuard {
        fn drop(&mut self) {
            crate::storage_paths::set_auth_storage_dir_override_for_tests(self.previous.clone())
                .expect("restore auth dir override");
        }
    }

    #[test]
    #[serial]
    fn absent_when_nothing_was_stored() {
        let _guard = AuthDirGuard::new();
        assert!(!legacy_openai_chatgpt_session_present());
        clear_legacy_openai_chatgpt_session().expect("clearing nothing succeeds");
    }

    #[test]
    #[serial]
    fn backend_session_is_detected_and_cleared() {
        let _guard = AuthDirGuard::new();
        storage()
            .store_json_exact_with_mode(&serde_json::json!({ "refresh_token": "stale" }), ResolvedStoreMode::File)
            .expect("store legacy session");

        assert!(legacy_openai_chatgpt_session_present());
        clear_legacy_openai_chatgpt_session().expect("clear legacy session");
        assert!(!legacy_openai_chatgpt_session_present());
    }

    #[test]
    #[serial]
    fn legacy_file_is_detected_and_removed() {
        let guard = AuthDirGuard::new();
        let legacy_file = guard.temp_dir.path().join(LEGACY_SESSION_FILE);
        fs::write(&legacy_file, b"{\"nonce\":\"x\",\"ciphertext\":\"y\"}").expect("write legacy file");

        assert!(legacy_openai_chatgpt_session_present());
        clear_legacy_openai_chatgpt_session().expect("clear legacy file");
        assert!(!legacy_file.exists());
        assert!(!legacy_openai_chatgpt_session_present());
    }
}
