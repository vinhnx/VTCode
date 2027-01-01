# Native Installers

## macOS & Linux (Shell)

### Install

```bash
# Latest version
curl -fsSL https://raw.githubusercontent.com/vinhnx/vtcode/main/scripts/install.sh | bash

# With installer options
curl -fsSL https://raw.githubusercontent.com/vinhnx/vtcode/main/scripts/install.sh | bash -s -- --with-completions
```

### Options

- **Flags**: pass installer flags after `--` (see `./install.sh --help` for all flags)
- **Version**: the installer always resolves the latest compatible release; pinned-version installs are not supported
- **Install dir**: `INSTALL_DIR=/usr/local/bin bash install.sh`

### How It Works

1. Detects OS (macOS/Linux) and architecture
2. Fetches the latest compatible release from the GitHub API
3. Downloads release tarball from GitHub Releases
4. Extracts and installs to `$INSTALL_DIR/vtcode`
5. Prints the `export PATH` line to add when the install dir is not on PATH

### Supported Platforms

- macOS 10.15+ (Intel & Apple Silicon)
- Linux x86_64
- WSL (use install.ps1 for native Windows)

Linux `aarch64` hosts are detected by the installer, but native `aarch64` release artifacts are not published by default
in current release workflow.

---

## Windows (PowerShell)

```powershell
# Latest version
irm https://raw.githubusercontent.com/vinhnx/vtcode/main/scripts/install.ps1 | iex
```

See `install.ps1` for details.

Windows release builds are currently not guaranteed on every release. They build natively with MSVC on GitHub
`windows-latest` runners, whose minutes are costlier than the Linux path.

The Windows installer currently ships only the VT Code binary.
