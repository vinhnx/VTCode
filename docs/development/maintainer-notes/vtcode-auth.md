<!-- markdownlint-disable MD013 -->

# vtcode-auth maintainer notes

Detailed contracts and gotchas for `crates/codegen/vtcode-auth/`, moved verbatim from its [AGENTS.md](../../../crates/codegen/vtcode-auth/AGENTS.md). Read the section for the subsystem you are changing.

[Root AGENTS.md](../../../AGENTS.md) | OAuth PKCE flows and credential storage for LLM providers.

## Modules

`openrouter_oauth/` OpenRouter OAuth | `openrouter_token_storage/` typed token persistence | `mcp_oauth/` MCP server OAuth | `oauth_server/` local callback server | `pkce/` PKCE challenge generation | `credentials/` credential storage (keyring + file) | `config/` AuthConfig types | `storage_paths/` path resolution | `openai_legacy_session.rs` detection and deletion of retired ChatGPT sessions

## Rules

- All OAuth flows use PKCE — `generate_pkce_challenge()` is the entry point. `credentials::CredentialStorage` supports keyring and file-based backends. `oauth_server::run_auth_code_callback_server` starts a local HTTP server for OAuth callbacks.
- Re-exported from `vtcode-config::auth` for backward compat — canonical code is here.
- VT Code has no ChatGPT subscription login (removed 2026-12-07, [invariant 28](../../harness/architectural_invariants.md)). ChatGPT plans run through the official Codex sidecar; `vtcode login openai` routes there (`src/cli/auth/openai_route.rs`). `openai_legacy_session.rs` only detects and deletes the session an older release stored (file `auth/openai_chatgpt.json` and the keyring entry); it never returns a credential. Startup turns a detected session into a migration error. Do not add another vendor's subscription OAuth reuse.

## Gotchas

- `clear_oauth_token_with_mode()` accepts a storage mode — use the `_with_mode` variants for explicit control. `AuthCredentialsStoreMode::effective_mode()` returns `ResolvedStoreMode` (crate-private, no `Auto` variant) so backend matches are exhaustive without `unreachable!`; `_exact_with_mode` methods take the resolved mode.
- MCP OAuth is separate from provider OAuth — `mcp_oauth::McpOAuthService` binds stored tokens to the provider, OAuth configuration, and protected resource; unbound legacy tokens require reauthorization.
- MCP OAuth sends the bound resource as the RFC 8707 `resource` parameter on the authorization, code-exchange, and refresh requests, so a conforming authorization server can restrict the token audience to that one endpoint. The resource is always the bound endpoint: `extra_auth_params`/`extra_token_params` reject the parameters VT Code sets itself (`state`, `resource`, PKCE, grant/client fields) so the request cannot drift from the stored binding. A token response must carry a non-empty access token and, when `token_type` is present, `Bearer`; any other scheme is rejected instead of being sent as a bearer credential, and a stored token that names another scheme is treated as signed out.
- MCP OAuth login is always bound to a resource — there is no unbound `prepare_login`; `McpOAuthPreparedLogin` carries the binding and `complete_login` rejects a configuration change between prepare and callback.
- `McpOAuthService::status_for_resource` is the only status API: it compares the stored binding with the configured provider and resource, so a token minted for another endpoint never reports as authenticated. It reports `NotAuthenticated` for an expired token with no usable refresh token (blank counts as absent); a refreshable expired token stays authenticated because resolution refreshes it first.
- OAuth callback `state` is required for any callback that yields a code (login CSRF): `start_auth_code_callback_server` takes the expected state as a required argument, so a flow cannot opt out of the check. Provider error callbacks are surfaced even without `state` because OpenRouter omits it when the user denies access and no credential can be bound from an error; a state mismatch ends the flow immediately instead of waiting out the browser timeout.
- `credentials::keyring_entry` short-circuits when `keyring_disabled()` is true (`cfg!(debug_assertions)`, `cfg!(test)`, `VTCODE_DISABLE_KEYRING`, or `CI`), so debug builds and tests avoid macOS Keychain prompts. Debug file writes use a process-local key and do not persist across runs; re-enable the OS keyring with `VTCODE_DISABLE_KEYRING=0` for persistent debug credentials. `is_keyring_functional()` caches its result to avoid repeated Keychain round trips.
- API-key writes verify a secure-storage read-back; keep the configured `AuthCredentialsStoreMode` consistent between writes and runtime resolution. Encrypted auth directories are private (`0700`) and credential files are private (`0600`).
- New encrypted credential files use an AES-256-GCM key held in the OS keyring; keep legacy v1 identity-derived decryption read-only for migration, and fail closed in production when no persistent keyring key is available.
- The Linux/FreeBSD Secret Service backend currently uses upstream finite-field DH/AES-128 with `fastrand`; the latest compatible release inspected did not fix its session randomness. Do not describe this transport as post-quantum or CSPRNG-secure.
- API-key storage is scoped by normalized `(provider, key_name)`; `key_name` is normally the resolved environment variable. Provider-only entries are legacy fallbacks and may be migrated only for the provider default key, never for an ambiguous non-default profile.
- `read_private_file` is strict about regular files and Unix `0600`-compatible permissions; compatibility lookup uses `read_legacy_compatible_file` so canonical auth paths stay strict while true legacy rollback candidates remain readable until copied.
- `OpenRouterToken` has a redacted `Debug` implementation, and token-exchange errors must not include response bodies that could echo secrets.
