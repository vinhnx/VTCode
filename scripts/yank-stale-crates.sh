#!/usr/bin/env bash
set -euo pipefail

# yank-stale-crates.sh — Yanks all published versions of vtcode-tui,
# vtcode-design, and vtcode-theme from crates.io. These crates have been
# consolidated into vtcode-ui and should no longer be resolvable by new
# consumers.
#
# Version lists come from the sparse index (one NDJSON file per crate with
# per-version yanked status) instead of the crates.io API: the index has no
# rate limits and no pagination to follow. See
# https://blog.rust-lang.org/2026/12/18/crates-io-api-crate-versions/
#
# Prerequisites:
#   - Authenticated with crates.io: run `cargo login` first
#   - curl and python3 available
#
# Usage:
#   ./scripts/yank-stale-crates.sh [--dry-run]

UA="vtcode-release-script (+https://github.com/vinhnx/vtcode)"
CRATES=(vtcode-design vtcode-theme vtcode-tui)
TOTAL_YANKED=0
TOTAL_FAILED=0

# Sparse-index path for a crate name (names are matched case-insensitively):
# 1 char: "1/<name>", 2: "2/<name>", 3: "3/<c0>/<name>", 4+: "<c0c1>/<c2c3>/<name>".
sparse_index_path() {
    local crate
    crate=$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]')
    case "${#crate}" in
        1) printf '1/%s' "$crate" ;;
        2) printf '2/%s' "$crate" ;;
        3) printf '3/%s/%s' "${crate:0:1}" "$crate" ;;
        *) printf '%s/%s/%s' "${crate:0:2}" "${crate:2:2}" "$crate" ;;
    esac
}

# Print the unyanked version of each NDJSON index entry read from stdin.
unyanked_versions() {
    python3 -c "
import sys, json
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    entry = json.loads(line)
    if not entry.get('yanked'):
        print(entry['vers'])
"
}

# BASH_SOURCE is unset under stdin execution (bash -s); treat that as executed
# and keep the expansion set -u-safe, mirroring install.sh.
if [[ -z "${BASH_SOURCE[0]:-}" || "${BASH_SOURCE[0]:-}" == "${0}" ]]; then
    DRY_RUN=0
    if [[ "${1:-}" == "--dry-run" ]]; then
        DRY_RUN=1
        echo "DRY RUN — will print commands without executing them"
    fi

    for crate in "${CRATES[@]}"; do
        echo "=== Processing $crate ==="
        crate_yanked=0

        url="https://index.crates.io/$(sparse_index_path "$crate")"
        # --fail: an HTTP error must abort loudly, never masquerade as "no versions".
        resp=$(curl --fail --silent --show-error -H "User-Agent: $UA" "$url")
        versions=$(printf '%s\n' "$resp" | unyanked_versions)

        if [[ -z "$versions" ]]; then
            echo "  $crate: no unyanked versions"
            continue
        fi

        while IFS= read -r ver; do
            if [[ "$DRY_RUN" -eq 1 ]]; then
                echo "  [dry-run] would yank ${crate}@${ver}"
            else
                echo "  yanking ${crate}@${ver}..."
                if cargo yank --version "$ver" --crate "$crate" 2>&1; then
                    crate_yanked=$((crate_yanked + 1))
                else
                    echo "  FAILED: ${crate}@${ver}"
                    TOTAL_FAILED=$((TOTAL_FAILED + 1))
                fi
                # Rate-limit to avoid overwhelming crates.io
                sleep 0.5
            fi
        done <<< "$versions"

        echo "  $crate: yanked $crate_yanked versions"
        TOTAL_YANKED=$((TOTAL_YANKED + crate_yanked))
    done

    echo ""
    echo "=== Summary ==="
    echo "Total yanked: $TOTAL_YANKED"
    echo "Total failed: $TOTAL_FAILED"

    if [[ "$DRY_RUN" -eq 0 && "$TOTAL_FAILED" -gt 0 ]]; then
        echo "WARNING: Some yanks failed. Check output above and retry if needed."
        exit 1
    fi
fi
