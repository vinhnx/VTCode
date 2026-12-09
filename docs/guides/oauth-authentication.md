# OAuth Authentication Guide

VT Code supports secure OAuth 2.0 authentication for multiple AI providers, enabling seamless account-based access
without managing API keys directly.

## Overview

OAuth integration in VT Code provides:

- **PKCE-Secured Flows**: RFC 7636 Proof Key for Code Exchange for client-only applications
- **Secure Token Storage**: OS-native credential storage (Keychain, Credential Manager, Secret Service)
- **Automatic Token Refresh**: Seamless token renewal without user intervention
- **Multi-Provider Support**: GitHub Copilot and OpenRouter
- **Managed Auth Delegation**: GitHub Copilot authentication delegated to the official `copilot` CLI, and ChatGPT
  plans to the official Codex sidecar
- **Encrypted File Storage**: AES-256-GCM files with a random encryption key held in the OS keyring

API-key credentials remain independent from OAuth sessions. Secure API-key entries use the normalized
`(provider, environment-variable name)` identity, so an OAuth session or one API-key profile is never reused as another
profile. For example, MiMo pay-as-you-go and Token Plan keys can be stored separately:

```bash
vtcode secret add mimo --key-name MIMO_API_KEY
vtcode secret add mimo --key-name MIMO_TOKEN_PLAN_KEY
```

Environment variables and workspace `.env` values take precedence over secure storage. A legacy provider-only API-key
entry is migrated only when the default provider key is requested; non-default identities must be named explicitly.

## Supported Providers

### GitHub Copilot Managed Auth

VT Code uses the official `copilot` CLI for GitHub Copilot authentication. No separate OAuth flow is implemented —
instead, authentication is delegated to the official `copilot` binary.

#### Setup

```bash
# Install GitHub Copilot CLI
# See: https://docs.github.com/en/copilot/how-tos/copilot-cli/install-copilot-cli

# Authenticate via the official copilot CLI
copilot login

# Or use VT Code's TUI
vtcode
# Then use: /login copilot
```

**How it Works**:

- VT Code shells out to `copilot` binary for device-flow authentication
- `copilot login` launches browser-based device flow (GitHub handles auth)
- Credentials stored securely by the `copilot` CLI (platform-native keyring)
- VT Code probes auth status and launches ACP session without managing tokens

#### Requirements

- **Required**: `copilot` CLI on `PATH` (install via
  [GitHub's official guide](https://docs.github.com/en/copilot/how-tos/copilot-cli/install-copilot-cli))
- **Optional**: `gh` (GitHub CLI) — only used as fallback if already authenticated
- Active GitHub Copilot subscription

#### Configuration

In a system, user, or explicitly selected `vtcode.toml`:

```toml
[auth.copilot]
# Optional: Point to custom copilot binary if not on PATH
command = "/path/to/copilot"
```

Or via environment variable:

```bash
export VTCODE_COPILOT_COMMAND="/path/to/copilot"
```

#### Device Flow Authentication

When you run `/login copilot`:

1. VT Code invokes `copilot login`
2. `copilot` outputs a user code (e.g., `ABCD-EFGH`)
3. Browser opens to `github.com/login/device`
4. You enter the code and authorize
5. `copilot` stores credentials in OS keyring
6. VT Code detects auth status and activates Copilot provider

#### Token Management

Tokens are managed entirely by the `copilot` CLI:

```bash
# Check authentication status
vtcode auth status copilot

# Logout
vtcode logout copilot
# Or: /logout copilot
```

#### Troubleshooting

**`copilot` command not found**:

```bash
# Install copilot CLI
# macOS:
brew install gh-copilot

# Or download from GitHub:
# https://github.com/github/copilot-cli/releases
```

**VT Code doesn't detect auth**:

```bash
# Manually authenticate via copilot CLI first
copilot login

# Then check VT Code's detection
vtcode auth status copilot
```

**`gh` not found (optional)**:

- This is only a fallback; it's not required
- `copilot` works independently for auth
- VT Code only uses `gh` to detect existing auth sessions

### OpenAI ChatGPT Plans (Codex Sidecar)

VT Code does not sign in to ChatGPT itself. ChatGPT plans use the official Codex sidecar (`provider = "codex"`): VT Code
runs `codex app-server`, and Codex owns login, tokens, and requests. VT Code never calls
`chatgpt.com/backend-api/codex` and never reuses the Codex OAuth client identity.

#### Setup

```bash
# Install the Codex CLI first, then:
vtcode login openai     # signs in through the Codex sidecar and saves provider = "codex"
vtcode login codex      # same sign-in, without changing the saved provider
```

`vtcode login openai` fails when `codex` is not on `$PATH` (or `[agent.codex_app_server].command`), and leaves the
saved provider unchanged. Without Codex, use an OpenAI API key instead: set `OPENAI_API_KEY` or run
`vtcode secret add openai`. In the TUI, `/login openai` prints the same instructions; it does not start a browser flow.

#### Sessions From Older Releases

Earlier releases had a built-in ChatGPT PKCE login (and `--unofficial` / `--from-codex` flags). That path was removed
on 2026-12-07. A session it stored is never used again:

- With `provider = "openai"` and no API key, startup fails with a migration message that points to
  `vtcode login openai` and `OPENAI_API_KEY`.
- `vtcode auth openai` and `/auth openai` report the stored session as unused.
- `vtcode logout openai` (or `/logout openai`) deletes it from the keyring and the auth directory.
- An `[auth.openai]` table in `vtcode.toml` is ignored and removed on the next save.

### External ACP Agents (Vendor Sign-In)

External ACP presets such as `antigravity` and `copilot-cli` run the vendor's own agent binary, which signs in with the
vendor's own command (`agy acp --login`, `copilot login`). VT Code has no OAuth flow for them: it never reads the
vendor's credential store, never stores their tokens, and never runs a login command the agent advertises. When the
agent reports `authentication required`, VT Code prints the vendor login command. See
[External ACP agents](../acp/external-agents.md).

### OpenRouter OAuth

Authenticate with OpenRouter for access to multiple model providers.

#### Setup

```bash
# Launch VT Code with OpenRouter OAuth
vtcode

# Enable OAuth in the provider selection flow
```

**PKCE Flow**:

- Secure authorization without client secrets
- Callback server runs on `localhost:8484` (configurable)
- Browser-based authentication

#### Configuration

In `vtcode.toml`:

```toml
[llm.openrouter]
use_oauth = true               # Enable OAuth flow
auto_refresh = true            # Automatically refresh tokens
flow_timeout_secs = 300        # Browser flow timeout

[auth.openrouter]
callback_port = 8484           # Local OAuth callback server port
credentials_store_mode = "keyring"
```

#### Token Storage

Shared OAuth credential storage:

- **Keyring**: Platform-native credential store when selected
- **Encrypted file**: the canonical user config directory's `auth/credential_<derived-name>.json`
- Existing `openrouter.json` files are migrated automatically when loaded

#### Refresh Tokens

OpenRouter tokens are automatically refreshed based on expiration:

```rust
// Automatic in production; refresh happens transparently
refresh_token_if_needed(&mut token_storage)?;
```

## Security Model

### Authentication Architecture

```text
User Request
    ↓
[Check Stored Token] ← Keyring (primary)
    ↓                   ← Encrypted File (fallback)
[Token Valid?]
    ├─ Yes → Use Token
    └─ No  → [PKCE OAuth Flow]
               ↓
            [Browser Auth]
               ↓
            [Callback Server]
               ↓
            [Token Exchange]
               ↓
            [Secure Storage]
```

### Key Management

**Machine-Derived Encryption Key** (file storage fallback):

- Based on: hostname + user ID + static salt
- Algorithm: SHA-256 (unkeyed hash of machine identity material)
- Cipher: AES-256-GCM (AEAD)

**No Plain Text**:

- Tokens never stored unencrypted
- Keyring data encrypted at OS level
- Encrypted files use authenticated encryption

### PKCE Security

Implements [RFC 7636](https://tools.ietf.org/html/rfc7636) requirements:

- **Code Challenge**: SHA-256 hash of 64-character random verifier
- **No Client Secret**: Suitable for public/native clients
- **Protected from CSRF**: State parameter included in flow

## CLI Usage

### Interactive Mode

```bash
vtcode
```

Follow the provider selection flow; OAuth authentication triggers automatically when enabled.

### Token Management

```bash
# View current auth status
vtcode auth status <provider>

# Clear authentication
vtcode auth clear <provider>

# Re-authenticate
vtcode auth refresh <provider>
```

**Supported providers**: `copilot`, `openrouter` (`openai` only removes a session left by an older release)

**GitHub Copilot note**: Tokens are managed by the `copilot` CLI and stored in the OS keyring. VT Code probes status but
does not store credentials directly.

## Token Lifecycle

### Acquisition

1. User selects OAuth provider
2. PKCE challenge generated (64-character random verifier)
3. Browser opens to provider authorization page
4. User grants permission
5. Code exchanged for token
6. Token stored securely

### Refresh

1. Token checked before use
2. If expired, automatic refresh attempted
3. New token stored, old token discarded
4. If refresh fails, user prompted for re-authentication

### Expiration

- OpenRouter: Provider-dependent

## Troubleshooting

### "Keyring not available"

**Linux**: Install and start a keyring daemon:

```bash
sudo apt-get install gnome-keyring
# Or use KDE Wallet, pass, etc.
```

**All Platforms**: Use file storage:

```toml
[agent]
credential_storage_mode = "file"
```

### "Token exchange failed"

1. Check internet connection
2. Verify provider's OAuth service is operational
3. Ensure callback port (8080/8484) is not blocked by firewall
4. Try clearing session and re-authenticating:

   ```bash
   vtcode logout openrouter
   vtcode
   ```

### "Browser didn't open"

**Manual callback flow**:

1. Copy the authorization URL
2. Open manually in browser
3. Paste the authorization code back into VT Code

## Environment Variables

Control OAuth behavior via env vars:

```bash
# OpenRouter OAuth
export OPENROUTER_USE_OAUTH="true"
export OPENROUTER_CALLBACK_PORT="8484"

# Token storage
export VTCODE_AUTH_STORE_MODE="keyring"  # or "file"
```

## Development

### Testing OAuth Flows

```rust
// Example: Testing OpenRouter OAuth
use vtcode_auth::{
    get_auth_url,
    exchange_code_for_token,
    AuthCredentialsStoreMode,
};

// Get authorization URL
let (auth_url, verifier) = get_auth_url()?;
println!("Visit: {}", auth_url);

// Exchange authorization code for token
let token = exchange_code_for_token(
    code,
    &verifier,
    AuthCredentialsStoreMode::Keyring
)?;
```

### Adding a New OAuth Provider

1. **Create provider module**: `src/oauth_<provider>.rs`
2. **Implement PKCE flow**: Use `generate_pkce_challenge()`
3. **Token exchange**: Implement code ↔ token exchange
4. **Storage**: Use `CredentialStorage` for secure storage
5. **Configuration**: Add provider config to `AuthConfig`

See `crates/codegen/vtcode-auth/src/openrouter_oauth.rs` for a reference implementation.

## See Also

- [Authentication Overview](../security/security_model.md#authentication)
- [Configuration Guide](../config/configuration_precedence.md)
- [Provider Setup](../providers/provider_guides.md)
- [PKCE RFC 7636](https://tools.ietf.org/html/rfc7636)
