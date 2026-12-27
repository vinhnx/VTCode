#!/usr/bin/env bash
# ---------------------------------------------------------------------------
# fuzz-test.sh — Weekly fuzz testing routine for vtcode
#
# Runs proptest-based fuzz tests (fast, stable) and, if nightly toolchain is
# available, also runs cargo-fuzz targets (slow, LLVM coverage).
#
# Exits non-zero when any step fails, or when a unit filter matches no tests.
#
# Usage:
#   ./scripts/fuzz-test.sh            # proptest fuzz only (fast ~1min)
#   ./scripts/fuzz-test.sh --all      # proptest + cargo-fuzz
#   ./scripts/fuzz-test.sh --cargo-fuzz  # cargo-fuzz only
#
# Environment:
#   FUZZ_TOOLCHAIN  nightly to use (default: nightly). It must be at least as new
#                   as the pinned stable toolchain; see docs/development/fuzzing.md.
#   FUZZ_SECONDS    time per cargo-fuzz target (default: 30). Targets run in parallel.
#
# Schedule: Run weekly (CRON: 0 9 * * 1  cd /repo && ./scripts/fuzz-test.sh)
# ---------------------------------------------------------------------------
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
NC='\033[0m' # No Color
PASS=0
FAIL=0
FUZZ_TOOLCHAIN="${FUZZ_TOOLCHAIN:-nightly}"
FUZZ_SECONDS="${FUZZ_SECONDS:-30}"

FUZZ_PIDS=()
FUZZ_LOGS=''

cleanup() {
    exit_code=$?
    # Background jobs ignore Ctrl-C, so an interrupted run must stop them itself.
    if [ "${#FUZZ_PIDS[@]}" -gt 0 ]; then
        kill "${FUZZ_PIDS[@]}" 2>/dev/null || true
    fi
    if [ -n "$FUZZ_LOGS" ]; then
        rm -rf "$FUZZ_LOGS"
    fi
    echo ""
    echo "=============================="
    echo -e "${GREEN}Passed:${NC} $PASS"
    echo -e "${RED}Failed:${NC} $FAIL"
    echo "=============================="
    if [ "$exit_code" -eq 0 ] && [ "$FAIL" -gt 0 ]; then
        exit_code=1
    fi
    exit "$exit_code"
}

MODE="${1:-}"
case "$MODE" in
    "" | --all | --cargo-fuzz) ;;
    *)
        echo "Usage: $0 [--all | --cargo-fuzz]" >&2
        exit 2
        ;;
esac
trap cleanup EXIT

run_test() {
    local desc="$1"
    shift
    echo ""
    echo "──────────────────────────────"
    echo -e "${YELLOW}[fuzz]${NC} $desc"
    echo "──────────────────────────────"
    if "$@" 2>&1; then
        echo -e "${GREEN}  ✓ PASS${NC}"
        PASS=$((PASS + 1))
    else
        echo -e "${RED}  ✗ FAIL${NC}"
        FAIL=$((FAIL + 1))
    fi
}

# ─── Phase 1: proptest-based fuzz tests (fast, works on stable) ────

# One nextest run per suite: nextest fails when a filter matches nothing, so a
# moved module cannot turn a step into a silent no-op.
if [ "$MODE" != "--cargo-fuzz" ]; then
    run_test "proptest: core_fuzz_props (dangerous_commands, policy, paths, parser)" \
        cargo nextest run --locked -p vtcode-core --test core_fuzz_props

    run_test "proptest: loop_detector_props" \
        cargo nextest run --locked -p vtcode-core --test loop_detector_props

    run_test "unit: dangerous_commands" \
        cargo nextest run --locked -p vtcode-safety -E 'test(/^command_safety::dangerous_commands::tests::/)'

    run_test "unit: shell_parser" \
        cargo nextest run --locked -p vtcode-safety -E 'test(/^command_safety::shell_parser::tests::/)'

    run_test "unit: exec_policy::policy" \
        cargo nextest run --locked -p vtcode-safety -E 'test(/^exec_policy::policy::tests::/)'

    run_test "unit: exec_policy::parser" \
        cargo nextest run --locked -p vtcode-safety -E 'test(/^exec_policy::parser::tests::/)'

    run_test "unit: tools::validation::paths" \
        cargo nextest run --locked -p vtcode-core --lib -E 'test(/^tools::validation::paths::tests::/)'
fi

# ─── Phase 2: cargo-fuzz (slow, nightly-only, LLVM coverage) ────

# The targets are built once and then run side by side, one core each.
run_fuzz_targets() {
    # The fuzzers are started by path below, so the build must land there.
    export CARGO_TARGET_DIR="$ROOT_DIR/fuzz/target"
    export RUSTC_WRAPPER='' CARGO_BUILD_RUSTC_WRAPPER='' CARGO_INCREMENTAL=1
    local failed_before=$FAIL
    run_test "cargo-fuzz: build all targets" cargo "+$FUZZ_TOOLCHAIN" fuzz build
    if [ "$FAIL" -gt "$failed_before" ]; then
        return
    fi

    local host target i
    host="$(rustc "+$FUZZ_TOOLCHAIN" -vV | sed -n 's/^host: //p')"
    FUZZ_LOGS="$(mktemp -d)"
    local targets=()
    while IFS= read -r target; do
        targets+=("$target")
    done < <(cargo "+$FUZZ_TOOLCHAIN" fuzz list)
    if [ "${#targets[@]}" -eq 0 ]; then
        echo -e "${RED}  ✗ FAIL${NC} cargo-fuzz: no targets found"
        FAIL=$((FAIL + 1))
        return
    fi

    for target in "${targets[@]}"; do
        mkdir -p "fuzz/corpus/$target" "fuzz/artifacts/$target" "$FUZZ_LOGS/$target"
        # New inputs go to the first directory, so the tracked seeds stay unchanged.
        "fuzz/target/$host/release/$target" "-max_total_time=$FUZZ_SECONDS" \
            "-artifact_prefix=fuzz/artifacts/$target/" \
            "$FUZZ_LOGS/$target" "fuzz/corpus/$target" >"$FUZZ_LOGS/$target.log" 2>&1 &
        FUZZ_PIDS+=("$!")
    done
    for i in "${!targets[@]}"; do
        if wait "${FUZZ_PIDS[$i]}"; then
            echo -e "${GREEN}  ✓ PASS${NC} cargo-fuzz: ${targets[$i]}"
            PASS=$((PASS + 1))
        else
            echo -e "${RED}  ✗ FAIL${NC} cargo-fuzz: ${targets[$i]}"
            tail -n 40 "$FUZZ_LOGS/${targets[$i]}.log"
            FAIL=$((FAIL + 1))
        fi
    done
    FUZZ_PIDS=()
}

if [ -n "$MODE" ]; then
    if command -v cargo-fuzz &>/dev/null && rustc "+$FUZZ_TOOLCHAIN" --version &>/dev/null; then
        run_fuzz_targets
    else
        echo -e "${RED}cargo-fuzz or the $FUZZ_TOOLCHAIN toolchain is not installed${NC}" >&2
        FAIL=$((FAIL + 1))
    fi
fi
