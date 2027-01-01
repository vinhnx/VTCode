# Installation Guide

VT Code supports multiple installation methods. Choose the one that works best for you.

## Quick Install

VT Code is self-contained: it ships its own search engine and needs no external search binaries.

### macOS & Linux

```bash
curl -fsSL https://raw.githubusercontent.com/vinhnx/vtcode/main/scripts/install.sh | bash
```

On Linux the installer prefers the musl build for broad glibc compatibility. A manually downloaded gnu build needs
a glibc at least as new as GitHub's `ubuntu-latest` image provides, because releases build on those runners.

### Windows (PowerShell)

```powershell
irm https://raw.githubusercontent.com/vinhnx/vtcode/main/scripts/install.ps1 | iex
```

Windows release builds are currently best-effort and may lag behind macOS/Linux. Supported and tested runtime is
Windows 10 and Windows 11, 64-bit. Releases build natively with MSVC on GitHub `windows-latest` runners, and
Windows artifacts may not appear in every release because those build minutes can be costly.

### Homebrew (macOS & Linux)

```bash
brew install vinhnx/tap/vtcode

# Optional after brew install
vtcode dependencies install search-tools
```

Installing with the fully-qualified `vinhnx/tap/...` name automatically trusts just that formula, so no
separate `brew trust` step is needed.

### Cargo (Rust)

```bash
cargo install vtcode

# Optional after any install method
vtcode dependencies install search-tools
```

## Installation Methods

| Method               | Platforms         | Command                                                   | Notes                                 |
| -------------------- | ----------------- | --------------------------------------------------------- | ------------------------------------- |
| **Native Installer** | macOS, Linux, WSL | See Quick Install above                                   | Recommended, auto-detects platform    |
| **Homebrew**         | macOS, Linux      | `brew install vinhnx/tap/vtcode`                          | Package manager, easy updates         |
| **Cargo**            | All               | `cargo install vtcode`                                    | Build from source, latest dev version |

Windows release artifacts may lag behind macOS/Linux while the native MSVC pipeline is being finalized.

## After Installation

### 1. Verify it works

```bash
vtcode --version
```

### 2. Set your API key

```bash
export OPENAI_API_KEY="sk-..."
```

### 3. Initialize your project

```bash
cd your-project
vtcode init    # scaffolds vtcode.toml, .vtcode/, and AGENTS.md
```

### 4. Launch VT Code

```bash
vtcode
```

## Supported AI Providers

- **GitHub Copilot** (requires `copilot` CLI; see
  [GitHub Copilot Auth](../guides/oauth-authentication.md#github-copilot-managed-auth))
- **OpenAI** (OPENAI_API_KEY)
- **Anthropic** (ANTHROPIC_API_KEY)
- **Google Gemini** (GEMINI_API_KEY)
- **Meta AI** (MODEL_API_KEY or META_API_KEY; see [Meta AI Provider](../providers/meta.md))
- **NVIDIA NIM** (NVIDIA_API_KEY; see [NVIDIA NIM Provider](../providers/nvidia.md))
- **Merge Gateway** (MERGE_GATEWAY_API_KEY; see [Merge Gateway Provider](../providers/merge-gateway.md))
- **xAI** (XAI_API_KEY)
- **DeepSeek** (DEEPSEEK_API_KEY)
- **OpenRouter** (OPENROUTER_API_KEY)
- **Vercel AI Gateway** (AI_GATEWAY_API_KEY; see [Vercel AI Gateway Provider](../providers/vercel-ai-gateway.md))
- **Ollama** (local, no API key)
- **LM Studio** (local, no API key by default)

Set the corresponding environment variable for your chosen provider. For GitHub Copilot, install the `copilot` CLI and
authenticate using `copilot login`.

## Troubleshooting

### Command not found after installation

**macOS/Linux:**

```bash
# Refresh your shell
source ~/.bashrc    # bash
source ~/.zshrc     # zsh
```

**Windows:** Restart PowerShell or Command Prompt.

### Installation fails with "No such file or directory"

This typically indicates a network or CDN caching issue. Try one of:

```bash
# Force fresh download
curl -fsSL https://raw.githubusercontent.com/vinhnx/vtcode/main/scripts/install.sh | bash

# Or use GitHub API (always fresh)
curl -fsSL "https://api.github.com/repos/vinhnx/vtcode/contents/scripts/install.sh?ref=main" | jq -r '.content' | base64 -d | bash
```

### Permission denied

**macOS/Linux:**

```bash
chmod +x /usr/local/bin/vtcode
```

**Windows:** Run PowerShell as Administrator.

### Download failed

1. Check internet connection: `curl https://api.github.com`
2. Verify GitHub is accessible
3. Try again in a fresh terminal
4. Check [GitHub status](https://www.githubstatus.com/)

### Still stuck?

- Open an issue: <https://github.com/vinhnx/vtcode/issues>
- Check docs: <https://github.com/vinhnx/vtcode/docs>
- See [detailed guide](./native_installers.md)

## Uninstall

### Native Installer (Shell)

```bash
rm /usr/local/bin/vtcode
# or
rm ~/.local/bin/vtcode
```

### Homebrew

```bash
brew uninstall vinhnx/tap/vtcode
```

### Cargo

```bash
cargo uninstall vtcode
```

### Windows (Uninstall)

```powershell
Remove-Item "$env:LOCALAPPDATA\VT Code\vtcode.exe"
# or (if in Program Files)
Remove-Item "C:\Program Files\VT Code\vtcode.exe"
```

## Installation Paths

### macOS & Linux Paths

- `/usr/local/bin/vtcode` (standard)
- `/opt/homebrew/bin/vtcode` (Homebrew formula, Apple Silicon)
- `/opt/local/bin/vtcode` (Homebrew ARM64)
- `~/.local/bin/vtcode` (user fallback)

### Windows Paths

- `C:\Program Files\VT Code\vtcode.exe` (system-wide, requires admin)
- `%LOCALAPPDATA%\VT Code\vtcode.exe` (user-scoped)

The native installers automatically select the best location and add it to PATH.

## Additional Resources

- **[Detailed Native Installers Guide](./native_installers.md)** - Technical details and advanced options
- **[Quick Reference](./quick_reference.md)** - One-liner commands
- **[GitHub Releases](https://github.com/vinhnx/vtcode/releases)** - Download binaries manually
- **[Documentation](https://github.com/vinhnx/vtcode/docs)** - Full documentation
