//! Credential resolution shared by every provider transport.
//!
//! Providers resolve a configured key first and fall back to the environment
//! only when the caller supplied none. The runloop normally resolves
//! credentials centrally (`vtcode_config::api_keys::resolve_credential_with_mode`)
//! and errors before a provider is built; this fallback exists so library and
//! test callers that construct a provider directly still behave the way the
//! `API_KEY_ENV` constants and the authentication error hints claim.

/// Applies the shared credential rule: a non-blank explicit key wins,
/// otherwise the first non-blank value among `envs` is used, otherwise the key
/// is empty. The chosen key is returned trimmed.
///
/// A blank explicit key counts as unset, matching the central config path
/// (`vtcode-config`'s `non_empty`), so whitespace never reaches the wire as a
/// credential. Providers that accept alternate variables list them in order of
/// preference, matching `vtcode-config`'s `alternate_env_var`.
pub(crate) fn resolve_env_api_key(api_key: Option<String>, envs: &[&str]) -> String {
    let trimmed_non_blank = |key: String| {
        let trimmed = key.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    };

    api_key
        .and_then(trimmed_non_blank)
        .or_else(|| {
            envs.iter()
                .find_map(|name| std::env::var(name).ok().and_then(trimmed_non_blank))
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::resolve_env_api_key;

    #[test]
    fn explicit_key_wins_and_blank_values_count_as_unset() {
        let env = vtcode_commons::env_lock::lock();
        let name = "VTCODE_TEST_COMPAT_API_KEY";
        let alternate = "VTCODE_TEST_COMPAT_ALT_KEY";
        let previous = std::env::var_os(name);
        let previous_alt = std::env::var_os(alternate);
        env.set_var(name, "from-env");
        env.set_var(alternate, "from-alt");

        assert_eq!(resolve_env_api_key(Some("explicit".into()), &[name]), "explicit");
        assert_eq!(resolve_env_api_key(Some("  padded  ".into()), &[name]), "padded");
        assert_eq!(resolve_env_api_key(Some("  ".into()), &[name]), "from-env");
        assert_eq!(resolve_env_api_key(None, &[name]), "from-env");

        // Variables are tried in the declared order.
        assert_eq!(resolve_env_api_key(None, &[alternate, name]), "from-alt");
        assert_eq!(resolve_env_api_key(None, &[name, alternate]), "from-env");

        // A blank value counts as unset, so it neither becomes whitespace on the
        // wire nor masks an unset key.
        env.set_var(name, "   ");
        env.remove_var(alternate);
        assert_eq!(resolve_env_api_key(None, &[name]), "");
        assert_eq!(resolve_env_api_key(None, &[name, alternate]), "");

        env.remove_var(name);
        assert_eq!(resolve_env_api_key(None, &[name]), "");
        env.restore_var(alternate, previous_alt);
        env.restore_var(name, previous);
    }
}
