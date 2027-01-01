#!/usr/bin/env bash

# VT Code Native Installer
# Downloads and installs the latest VT Code binary from GitHub Releases
# Supports: macOS (Intel/Apple Silicon), Linux, Windows (WSL/Git Bash)

set -euo pipefail

# Check for curl existence
if ! command -v curl >/dev/null 2>&1; then
    printf '✗ curl is required for installation\n' >&2
    exit 1
fi

# Colors for output
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
NC='\033[0m'

# Configuration
REPO="vinhnx/vtcode"
INSTALL_DIR="${INSTALL_DIR:-$HOME/.local/bin}"
BIN_NAME="vtcode"
GITHUB_API="https://api.github.com/repos/$REPO/releases?per_page=10"
GITHUB_RELEASES="https://github.com/$REPO/releases/download"
WITH_COMPLETIONS=0
# Bound checksum metadata like the native updater (src/updater/download.rs).
MAX_CHECKSUM_BYTES=65536
# Set by main() before the EXIT trap is installed. The trap handler cannot use
# main()'s locals: they are unset by the time EXIT fires.
VTCODE_WORK_DIR=""

# Ensure INSTALL_DIR exists
mkdir -p "$INSTALL_DIR"

# Hide/show cursor
show_cursor() { printf "\033[?25h"; }
hide_cursor() { printf "\033[?25l"; }
trap show_cursor EXIT INT TERM

# Logging functions (all output to stderr to avoid interfering with command output)
log_info() {
    printf '%b\n' "${BLUE}INFO:${NC} $1" >&2
}

log_success() {
    printf '%b\n' "${GREEN}✓${NC} $1" >&2
}

log_error() {
    printf '%b\n' "${RED}✗${NC} $1" >&2
}

log_warning() {
    printf '%b\n' "${YELLOW}⚠${NC} $1" >&2
}

# Spinner for long running tasks
show_spinner() {
    local pid=$1
    local msg=$2
    local frames='⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏'
    local n=10
    local i=0
    
    # Don't show spinner if not in a TTY
    if [[ ! -t 2 ]]; then
        return 0
    fi

    hide_cursor
    while kill -0 "$pid" 2>/dev/null; do
        local frame="${frames:i:1}"
        printf "\r${BLUE}%s${NC} %s" "$frame" "$msg" >&2
        i=$(( (i + 1) % n ))
        sleep 0.1
    done
    printf "\r\033[K" >&2 # Clear line
    show_cursor
}

# Detect OS and architecture
detect_platform() {
    local os
    local arch
    local uname_s
    local uname_m
    
    uname_s=$(uname -s)
    uname_m=$(uname -m)
    
    case "$uname_s" in
        Darwin)
            os="apple-darwin"
            if [[ "$uname_m" == "arm64" ]]; then
                arch="aarch64"
            else
                arch="x86_64"
            fi
            ;;
        Linux)
            os="unknown-linux-musl"
            if [[ "$uname_m" == "x86_64" ]]; then
                arch="x86_64"
            elif [[ "$uname_m" == "aarch64" || "$uname_m" == "arm64" ]]; then
                arch="aarch64"
            else
                log_error "Unsupported Linux architecture: $uname_m"
                exit 1
            fi
            ;;
        MINGW*|MSYS*)
            log_error "Windows native is not supported. Please use WSL or Git Bash."
            exit 1
            ;;
        *)
            log_error "Unsupported OS: $uname_s"
            exit 1
            ;;
    esac
    
    echo "${arch}-${os}"
}

# Candidate platforms by preference for current host
get_candidate_platforms() {
    local uname_s
    local uname_m
    uname_s=$(uname -s)
    uname_m=$(uname -m)

    case "$uname_s-$uname_m" in
        Linux-x86_64)
            # Prefer musl for broad compatibility; fall back to gnu for older releases.
            echo "x86_64-unknown-linux-musl x86_64-unknown-linux-gnu"
            ;;
        Linux-aarch64|Linux-arm64)
            echo "aarch64-unknown-linux-musl aarch64-unknown-linux-gnu"
            ;;
        Darwin-arm64)
            echo "aarch64-apple-darwin x86_64-apple-darwin"
            ;;
        Darwin-x86_64)
            echo "x86_64-apple-darwin"
            ;;
        *)
            detect_platform
            ;;
    esac
}

# Fetch recent releases info from GitHub API
fetch_recent_releases() {
    local response_file
    response_file=$(mktemp)
    
    # Try to fetch releases with a 10s timeout
    (curl -fsSL --connect-timeout 10 "$GITHUB_API" > "$response_file" 2>/dev/null) &
    local pid=$!
    show_spinner "$pid" "Fetching recent releases..."
    wait "$pid" || true

    local response
    response=$(cat "$response_file")
    rm -f "$response_file"

    if [[ -n "$response" && "$response" != "[]" ]]; then
        echo "$response"
        return 0
    fi

    return 1
}

fetch_latest_release_tag_fallback() {
    local location
    location=$(curl -fsSIL --connect-timeout 10 "https://github.com/$REPO/releases/latest" \
        | tr -d '\r' \
        | awk '/^location:/ {print $2}' \
        | tail -n1)

    if [[ -z "$location" ]]; then
        return 1
    fi

    local tag
    tag=$(echo "$location" | sed -nE 's|.*/tag/([^/]+)$|\1|p')
    if [[ -z "$tag" ]]; then
        return 1
    fi

    echo "$tag"
}

# Extract download URL for the detected platform
get_download_url() {
    local release_tag="$1"
    local platform="$2"

    # Determine file extension based on platform
    local file_ext
    if [[ "$platform" == *"darwin"* ]] || [[ "$platform" == *"linux"* ]]; then
        file_ext="tar.gz"
    else
        file_ext="zip"
    fi

    # Strip 'v' prefix from tag for filename only
    local version_tag="${release_tag#v}"
    local filename="vtcode-${version_tag}-${platform}.${file_ext}"
    echo "${GITHUB_RELEASES}/${release_tag}/${filename}"
}

# Check if a specific version is available for the platform
check_version_available() {
    local version="$1"
    local platform="$2"

    local download_url
    download_url=$(get_download_url "$version" "$platform")

    # Use HEAD request to check availability with a timeout
    if curl -fIsL --connect-timeout 5 "$download_url" > /dev/null 2>&1; then
        return 0
    else
        return 1
    fi
}

# Find and download the most recent release with assets for the given platform
find_latest_release_tag() {
    local all_releases="$1"
    local platform="$2"

    # Extract all tag names using a more robust pattern
    local tags
    tags=$(echo "$all_releases" | grep -oE '"tag_name":\s*"[^"]+"' | cut -d'"' -f4)

    if [[ -z "$tags" ]]; then
        return 1
    fi

    # Iterate through tags to find one with assets
    for tag in $tags; do
        if [[ -n "$tag" ]]; then
            if check_version_available "$tag" "$platform"; then
                echo "$tag"
                return 0
            fi
        fi
    done

    return 1
}

# Download binary with progress
download_binary() {
    local url="$1"
    local output_file="$2"
    
    log_info "Downloading binary..."
    
    # Use curl -# for a simple progress bar
    if ! curl -fSL -# -o "$output_file" "$url"; then
        log_error "Failed to download binary from $url"
        exit 1
    fi
}

# Extract the expected SHA-256 digest of `archive_name` from a downloaded
# checksum file. Mirrors src/updater/download.rs::parse_checksum_metadata:
# a per-archive sidecar may hold one bare digest, named records must match the
# exact archive filename, and conflicting or malformed records make the file
# unusable. Prints the lower-case digest on success; fails closed otherwise.
checksum_digest_from_metadata() {
    local metadata_file="$1" archive_name="$2" sidecar="$3"
    awk -v want="$archive_name" -v sidecar="$sidecar" '
    NF == 0 { next }
    {
        lines++; digest = $1
        if (length(digest) != 64 || digest !~ /^[0-9a-fA-F]+$/) { bad = 1; next }
        if (NF == 1) { if (!sidecar || lines != 1) bad = 1; bare = tolower(digest); next }
        if (NF != 2) { bad = 1; next }
        name = $NF; sub(/^\*/, "", name)
        if (name != want) { other++; next }
        if (found && tolower(digest) != expected) bad = 1
        expected = tolower(digest); found = 1
    }
    END {
        if (bad || lines == 0) exit 1
        if (bare != "") { if (lines != 1 || found) exit 1; print bare; exit }
        if ((sidecar && other > 0) || !found) exit 1
        print expected
    }
    ' "$metadata_file"
}

# Fail-closed archive verification; see docs/SECURITY.md ("Self-update verification").
verify_checksum() {
    local binary_file="$1" release_tag="$2"
    local archive_name="${3:-$(basename "$binary_file")}"
    log_info "Verifying binary integrity..."

    # Preference order matches the native updater: per-archive sidecar, the
    # legacy extension-stripped sidecar, then the aggregate manifest.
    local legacy_name="${archive_name%.tar.gz}"
    [[ "$legacy_name" == "$archive_name" ]] && legacy_name="${archive_name%.zip}"
    local -a candidates=("${archive_name}.sha256")
    [[ "$legacy_name" == "$archive_name" ]] || candidates+=("${legacy_name}.sha256")
    candidates+=("checksums.txt")

    local temp_checksums expected_checksum="" asset sidecar size checksum_url
    temp_checksums=$(mktemp)
    for asset in "${candidates[@]}"; do
        sidecar=1; [[ "$asset" == "checksums.txt" ]] && sidecar=0
        expected_checksum=""
        checksum_url="${GITHUB_RELEASES}/${release_tag}/${asset}"
        if curl -fsSL --max-filesize "$MAX_CHECKSUM_BYTES" -o "$temp_checksums" "$checksum_url" 2>/dev/null; then
            size=$(wc -c <"$temp_checksums" | tr -d '[:space:]')
            if ((size <= MAX_CHECKSUM_BYTES)); then
                expected_checksum=$(checksum_digest_from_metadata "$temp_checksums" "$archive_name" "$sidecar") || expected_checksum=""
            fi
        fi
        [[ -z "$expected_checksum" ]] || break
    done
    rm -f "$temp_checksums"

    if [[ -z "$expected_checksum" ]]; then
        log_error "Checksum not found for $archive_name; refusing to install it unverified"
        return 1
    fi

    local actual_checksum=""
    if command -v sha256sum &> /dev/null; then
        actual_checksum=$(sha256sum "$binary_file" | awk '{print $1}')
    elif command -v shasum &> /dev/null; then
        actual_checksum=$(shasum -a 256 "$binary_file" | awk '{print $1}')
    elif command -v sha256 &> /dev/null; then
        actual_checksum=$(sha256 -q "$binary_file")
    else
        log_error "No checksum tool (sha256sum/shasum/sha256) found; refusing to install unverified"
        return 1
    fi
    # PowerShell's Get-FileHash emits upper case; normalize like the native updater.
    actual_checksum=$(printf '%s' "$actual_checksum" | tr '[:upper:]' '[:lower:]')

    if [[ "$actual_checksum" != "$expected_checksum" ]]; then
        log_error "Checksum mismatch for $archive_name!"
        log_error "Expected: $expected_checksum"
        log_error "Got:      $actual_checksum"
        return 1
    fi
    log_success "Checksum verified: $expected_checksum"
}

# Extract binary from archive.
# Sets EXTRACTED_BINARY_PATH and EXTRACTED_TEMP_DIR as global variables.
extract_binary() {
    local archive="$1"
    local platform="$2"
    local temp_dir
    temp_dir=$(mktemp -d)
    
    log_info "Extracting binary..."
    
    if [[ "$platform" == *"darwin"* ]] || [[ "$platform" == *"linux"* ]]; then
        tar -xzf "$archive" -C "$temp_dir"
    else
        # Windows/MSVC - requires 7z or unzip
        if command -v 7z &> /dev/null; then
            7z x "$archive" -o"$temp_dir" > /dev/null
        elif command -v unzip &> /dev/null; then
            unzip -q "$archive" -d "$temp_dir"
        else
            log_error "Neither 7z nor unzip found. Cannot extract Windows binary."
            exit 1
        fi
    fi
    
    # Find the binary
    local binary_path
    binary_path=$(find "$temp_dir" -type f \( -name "$BIN_NAME" -o -name "$BIN_NAME.exe" \) | head -1)
    
    if [[ -z "$binary_path" ]]; then
        log_error "Binary not found in archive"
        exit 1
    fi
    
    EXTRACTED_BINARY_PATH="$binary_path"
    EXTRACTED_TEMP_DIR="$temp_dir"
}

# Install binary to target directory
install_binary() {
    local source="$1"
    local target="$2"
    
    log_info "Installing to $target..."
    
    # Make source executable
    chmod +x "$source"
    
    # Copy to installation directory
    if ! cp "$source" "$target"; then
        log_error "Failed to install binary to $target"
        log_info "You may need to use: sudo cp $source $target"
        exit 1
    fi
    
    chmod +x "$target"
    log_success "Binary installed to $target"
}

install_man_and_completions() {
    local archive_source="$1"
    local install_dir="$2"

    local man_source_dir="$archive_source/man/man1"
    local completions_source="$archive_source/completions"

    if [[ ! -d "$man_source_dir" && ! -d "$completions_source" ]]; then
        log_warning "Archive does not include man page or shell completions"
        return 0
    fi

    local share_dir
    share_dir="$(dirname "$install_dir")/share"

    if [[ -d "$man_source_dir" ]]; then
        local man_dir="$share_dir/man/man1"
        mkdir -p "$man_dir"
        local man_page
        local man_count=0
        for man_page in "$man_source_dir"/*.1; do
            [[ -f "$man_page" ]] || continue
            cp "$man_page" "$man_dir/"
            man_count=$((man_count + 1))
        done
        log_success "Installed $man_count man pages to $man_dir"
    fi

    if [[ -d "$completions_source" ]]; then
        local spec label src_rel dest_rel dest_name src_file dest_dir
        for spec in "Bash|bash/vtcode|bash-completion/completions|vtcode" \
            "Zsh|zsh/_vtcode|zsh/site-functions|_vtcode" \
            "Fish|fish/vtcode.fish|fish/vendor_completions.d|vtcode.fish"; do
            IFS='|' read -r label src_rel dest_rel dest_name <<<"$spec"
            src_file="$completions_source/$src_rel"
            [[ -f "$src_file" ]] || continue
            dest_dir="$share_dir/$dest_rel"
            mkdir -p "$dest_dir"
            cp "$src_file" "$dest_dir/$dest_name"
            log_success "$label completions installed to $dest_dir/$dest_name"
        done
    fi

    echo ""
    log_info "To enable completions, add to your shell config:"
    log_info "  Bash:  source $share_dir/bash-completion/completions/vtcode"
    log_info "  Zsh:   fpath=($share_dir/zsh/site-functions \$fpath)"
    log_info "  Fish:  fish_add_path $share_dir/fish/vendor_completions.d"
}

# Check if install directory is in PATH
check_path() {
    local install_path="$1"
    
    if [[ ":$PATH:" == *":$install_path:"* ]]; then
        return 0
    fi
    
    return 1
}

# Add install directory to PATH (for common shells)
add_to_path() {
    local install_path="$1"
    local shell_name
    shell_name=$(basename "$SHELL")
    
    log_warning "Installation directory is not in PATH"
    log_info "Add the following to your shell configuration file:"
    echo ""
    echo "  export PATH=\"$install_path:\$PATH\""
    echo ""
    
    case "$shell_name" in
        bash) echo "Add to: ~/.bashrc or ~/.bash_profile" ;;
        zsh) echo "Add to: ~/.zshrc" ;;
        fish) echo "Add to: ~/.config/fish/config.fish (using: set -gx PATH $install_path \$PATH)" ;;
        *) echo "Add to: ~/.${shell_name}rc or equivalent" ;;
    esac
}

# Cleanup temporary files (EXIT/INT/TERM handler; registered by name so the work
# dir is quoted at cleanup time instead of expanded into the trap command).
# Only the recorded work dir is removed: /tmp/vtcode-* also matches live temp
# dirs owned by other sessions, so it must never be glob-deleted here.
cleanup() {
    if [[ -n "${VTCODE_WORK_DIR:-}" ]]; then
        rm -rf -- "${VTCODE_WORK_DIR:?}" || true
    fi
    show_cursor
}

# Main installation flow
main() {
    log_info "VT Code Native Installer"
    echo ""

    # Detect preferred platform
    local current_platform
    current_platform=$(detect_platform)
    log_info "Detected platform: $current_platform"

    # Create temporary directory for downloads
    local temp_dir
    temp_dir=$(mktemp -d 2>/dev/null || mktemp -d -t 'vtcode')
    VTCODE_WORK_DIR="$temp_dir"
    trap cleanup EXIT INT TERM

    # Fetch recent releases
    local all_releases
    if all_releases=$(fetch_recent_releases); then
        log_info "Fetched release metadata from GitHub API"
    else
        log_warning "Failed to fetch release metadata from GitHub API"
        log_info "Falling back to the latest release redirect endpoint"
        local fallback_tag=""
        fallback_tag=$(fetch_latest_release_tag_fallback || true)
        if [[ -z "$fallback_tag" ]]; then
            log_error "Could not resolve a release tag from GitHub"
            log_info "Ensure github.com is reachable, or install via: cargo install vtcode"
            exit 1
        fi
        all_releases="[{\"tag_name\":\"$fallback_tag\"}]"
    fi

    # Find the most recent release with assets for this platform
    local release_tag=""
    local selected_platform=""
    local candidate_platforms
    candidate_platforms=$(get_candidate_platforms)

    for candidate in $candidate_platforms; do
        local tag_file
        tag_file="$temp_dir/tag_$candidate"
        (find_latest_release_tag "$all_releases" "$candidate" > "$tag_file" 2>/dev/null) &
        local pid=$!
        show_spinner "$pid" "Checking for compatible binaries for $candidate..."
        wait "$pid" || true

        local candidate_tag
        candidate_tag=$(cat "$tag_file" 2>/dev/null || true)
        if [[ -n "$candidate_tag" ]]; then
            release_tag="$candidate_tag"
            selected_platform="$candidate"
            break
        fi
    done

    if [[ -z "$release_tag" || -z "$selected_platform" ]]; then
        log_error "No releases with compatible binaries found for platform: $current_platform"
        log_info "Available platforms for this host were: $candidate_platforms"
        exit 1
    fi

    platform="$selected_platform"
    log_success "Found compatible version: $release_tag ($platform)"

    # Download binary
    local archive_file="$temp_dir/vtcode-binary.tar.gz"
    local download_url
    download_url=$(get_download_url "$release_tag" "$platform")
    
    download_binary "$download_url" "$archive_file"
    log_success "Downloaded successfully"

    # Verify checksum (fail closed: missing metadata or no hashing tool aborts).
    verify_checksum "$archive_file" "$release_tag" "$(basename "$download_url")" || exit 1

    # Extract binary
    extract_binary "$archive_file" "$platform"
    local binary_path="$EXTRACTED_BINARY_PATH"
    local extract_dir="$EXTRACTED_TEMP_DIR"

    # Install binary
    local target_path="$INSTALL_DIR/$BIN_NAME"
    install_binary "$binary_path" "$target_path"

    if [[ "$WITH_COMPLETIONS" -eq 1 ]]; then
        install_man_and_completions "$extract_dir" "$INSTALL_DIR"
    fi

    # Check if in PATH
    if ! check_path "$INSTALL_DIR"; then
        add_to_path "$INSTALL_DIR"
    fi

    echo ""
    log_success "Installation complete!"
    log_info "VT Code is ready to use"
    echo ""

    # Test installation
    if "$target_path" --version &>/dev/null; then
        log_success "Version check passed: $($target_path --version)"
    else
        log_warning "Could not verify installation, but binary appears to be installed"
    fi

    echo ""
    log_success "Next steps:"
    log_info "  vtcode init          # scaffold project config and AGENTS.md"
    log_info "  vtcode               # launch interactive TUI"
    log_info "  vtcode --help        # see all commands"
    echo ""
    log_info "Docs: https://vtcode.dev/docs"
}

# Show usage
show_usage() {
    cat <<'USAGE'
VT Code Native Installer

Usage: ./install.sh [options]

Options:
  -d, --dir DIR      Installation directory (default: ~/.local/bin)
  --with-completions Install man page and shell completions (bash/zsh/fish)
  -h, --help         Show this help message

Examples:
  ./install.sh                           # Install VT Code
  ./install.sh --with-completions        # Install with man page and shell completions
  ./install.sh --dir /usr/local/bin    # Install to /usr/local/bin (may need sudo)

Environment variables:
  INSTALL_DIR        Set installation directory
USAGE
}

# Parse arguments
while [[ $# -gt 0 ]]; do
    case $1 in
        -d|--dir)
            if [[ $# -lt 2 ]]; then
                log_error "-d/--dir requires a directory argument"
                show_usage
                exit 1
            fi
            INSTALL_DIR="$2"
            shift 2
            ;;
        -h|--help)
            show_usage
            exit 0
            ;;
        --with-completions)
            WITH_COMPLETIONS=1
            shift
            ;;
        *)
            log_error "Unknown option: $1"
            show_usage
            exit 1
            ;;
    esac
done

# Allow tests to source this file for its helper functions without installing.
# BASH_SOURCE is unset when run via `curl ... | bash` (stdin); that is a real
# install, not a source, so main must still run. The `:-` default keeps this
# safe under `set -u`.
if [[ -z "${BASH_SOURCE[0]:-}" || "${BASH_SOURCE[0]:-}" == "$0" ]]; then
    main
fi
