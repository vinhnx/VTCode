# Quick Reference

## Install

```bash
# macOS & Linux
curl -fsSL https://raw.githubusercontent.com/vinhnx/vtcode/main/scripts/install.sh | bash

# Windows (PowerShell)
irm https://raw.githubusercontent.com/vinhnx/vtcode/main/scripts/install.ps1 | iex

# Homebrew
brew install vinhnx/tap/vtcode

# Homebrew cask (desktop app, macOS 15+, Apple Silicon)
brew install --cask vinhnx/tap/vtcode-desktop

# Cargo
cargo install vtcode

```

## Desktop App (macOS 15+)

```bash
brew install --cask vinhnx/tap/vtcode-desktop   # Apple Silicon
vtcode desktop --install   # download + install from the prebuilt release asset
vtcode desktop             # open the app
```

> [!WARNING]
> **First launch needs a one-time macOS security approval** — release builds are not notarized. Open the app once so
> macOS records the block, then click **Open Anyway** in **System Settings › Privacy & Security** and open it again.
> The button only shows for about an hour after a blocked launch. macOS 15+ has no right-click › Open shortcut.

## Quick Start

```bash
export OPENAI_API_KEY="sk-..."
vtcode
```

## Uninstall

```bash
# Shell installer
rm /usr/local/bin/vtcode

# Homebrew
brew uninstall vinhnx/tap/vtcode

# Homebrew cask (desktop app)
brew uninstall --cask vinhnx/tap/vtcode-desktop

# Cargo
cargo uninstall vtcode

# Desktop app (macOS)
rm -rf ~/Applications/VT\ Code.app

```

## Verify

```bash
vtcode --version
```

## Post-quantum TLS

The default `[security] post_quantum_tls = "prefer"` prefers hybrid ML-KEM key exchange and retains classical
fallback for compatibility. To require hybrid X25519MLKEM768 with TLS 1.3 AES-256-GCM, add this to your user-level
`vtcode.toml` (typically `~/.config/vtcode/vtcode.toml` on Linux) or an explicitly selected config file, not a
workspace/project config:

```toml
[security]
post_quantum_tls = "require"
```

Incompatible peers will fail to connect. The process-wide Rustls policy is fixed at startup; changing it requires a
restart. This setting does not require ML-DSA certificate signatures. See the [security guide](../guides/security.md#transport-cryptography).

## Troubleshooting

```bash
# If install fails with "No such file or directory", use the GitHub API endpoint
curl -fsSL "https://api.github.com/repos/vinhnx/vtcode/contents/scripts/install.sh?ref=main" | jq -r '.content' | base64 -d | bash
```

## API Keys

```bash
export OPENAI_API_KEY="..."       # OpenAI
export ANTHROPIC_API_KEY="..."    # Anthropic
export GEMINI_API_KEY="..."       # Google Gemini
export MODEL_API_KEY="..."        # Meta AI (official, documented name)
# Or: export META_API_KEY="..."
export XAI_API_KEY="..."          # xAI
export DEEPSEEK_API_KEY="..."     # DeepSeek
export OPENROUTER_API_KEY="..."   # OpenRouter
export AI_GATEWAY_API_KEY="..."   # Vercel AI Gateway
export MERGE_GATEWAY_API_KEY="..." # Merge Gateway
```

## Authentication (OpenAI and ChatGPT Plans)

### OpenAI API key

```bash
export OPENAI_API_KEY="sk-..."   # or: vtcode secret add openai
```

### ChatGPT plan (official Codex sidecar)

Install the Codex CLI, then:

```bash
vtcode login openai   # signs in through Codex and saves provider = "codex"
vtcode auth           # show auth status for all providers
```

In the TUI, `/login openai` prints the same instructions. VT Code has no built-in ChatGPT login: the in-process PKCE
flow, `--unofficial`, `--from-codex`, and `[auth.openai]` were removed. A session stored by an older release is never
used; `vtcode logout openai` deletes it. See [OAuth Authentication Guide](../guides/oauth-authentication.md).

### Managing API-key secrets

```text
/secret         # interactive secret manager (list, add, delete)
/secret list    # show which provider keys are stored (no values printed)
/secret add openai OPENAI_API_KEY
/secret delete openai OPENAI_API_KEY
```

Secrets are stored in the system keyring or AES-256-GCM encrypted files whose random key is held in the system
keyring (see `agent.credential_storage_mode` in config). File storage fails closed when that key is unavailable.
OAuth sessions and API-key secrets are separate — `/secret` manages API keys; `/login` manages OAuth.

## Resources

- Docs: <https://github.com/vinhnx/vtcode/docs>
- Issues: <https://github.com/vinhnx/vtcode/issues>
- [Full Installation Guide](./README.md)
- [Technical Details](./native_installers.md)

## Conversation and file history

| In-chat command | Action                                                                             |
| --------------- | ---------------------------------------------------------------------------------- |
| `/rewind`       | Pick a saved prompt and confirm restoring files and conversation together.         |
| `/redo`         | Reverse the last rewind, including conversation.                                   |
| `/rewind`       | Rewind to a checkpoint; an interrupted rewind auto-recovers on the next `/rewind`. |

New prompts are checkpointed automatically. See [checkpoint details](../development/filesnap-checkpoints.md).
