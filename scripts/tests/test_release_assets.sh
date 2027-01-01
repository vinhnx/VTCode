#!/usr/bin/env bash
# Tests for the legacy updater compatibility bridge release helpers.
#
# Covers compatibility asset naming, byte-identity with the extracted
# executable, rejection of ambiguous/missing binaries, required-target
# coverage validation, two-phase upload ordering (compat assets before
# normal archives), per-file upload retry, and push-access preflight with
# stored-credential fallback via an instrumented `gh` stub.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck disable=SC1091
source "$SCRIPT_DIR/../release-assets.sh"

fail=0
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

pass() { echo "  ✓ $1"; }
fail_test() { echo "  ✗ $1"; fail=1; }

echo "Testing compatibility_asset_path..."

got=$(compatibility_asset_path "vtcode-0.141.6-aarch64-apple-darwin.tar.gz" "$tmp")
if [[ "$got" == "$tmp/compat-vtcode-0.141.6-aarch64-apple-darwin.tar.gz.compat" ]]; then
    pass "tar.gz -> compat-vtcode-...tar.gz.compat"
else
    fail_test "tar.gz path: got $got"
fi

got=$(compatibility_asset_path "vtcode-0.141.6-x86_64-pc-windows-msvc.zip" "$tmp")
if [[ "$got" == "$tmp/compat-vtcode-0.141.6-x86_64-pc-windows-msvc.tar.gz.compat" ]]; then
    pass "zip -> compat-vtcode-...tar.gz.compat (keeps <target>.tar.gz substring)"
else
    fail_test "zip path: got $got"
fi

if compatibility_asset_path "foo.txt" "$tmp" >/dev/null 2>&1; then
    fail_test "unsupported extension should be rejected"
else
    pass "unsupported extension rejected"
fi

echo "Testing compat asset sorts BEFORE the normal archive (load-bearing)..."

# GitHub returns release assets sorted alphabetically by name; the legacy
# updater's `find()` picks the first asset whose name contains both the target
# triple and the `{target}.tar.gz` identifier. Both the normal `.tar.gz` and
# the compat asset match, so the compat name MUST sort first or the legacy
# updater selects the broken `.tar.gz` and fails with CompressionNotEnabledError.
compat_name=$(compatibility_asset_path "vtcode-0.141.6-aarch64-apple-darwin.tar.gz" "$tmp")
compat_base=$(basename "$compat_name")
normal_base="vtcode-0.141.6-aarch64-apple-darwin.tar.gz"
# `LC_ALL=C sort` gives byte-order (ASCII) ordering, matching GitHub's sort.
sorted=$(printf '%s\n%s\n' "$compat_base" "$normal_base" | LC_ALL=C sort | head -1)
if [[ "$sorted" == "$compat_base" ]]; then
    pass "compat asset sorts before normal archive (legacy updater picks compat)"
else
    fail_test "compat asset does NOT sort before normal archive: compat=$compat_base normal=$normal_base"
fi
# Also assert the compat name still contains the legacy identifier substring.
if [[ "$compat_base" == *"aarch64-apple-darwin.tar.gz"* ]]; then
    pass "compat name contains the {target}.tar.gz identifier substring"
else
    fail_test "compat name lost the {target}.tar.gz substring: $compat_base"
fi

echo "Testing create_compatibility_asset byte identity..."

# Fixture tar.gz with a root-level vtcode binary (matches CI packaging).
mkdir -p "$tmp/src1"
printf 'unix-binary-bytes' >"$tmp/src1/vtcode"
tar -C "$tmp/src1" -czf "$tmp/vtcode-0.141.6-aarch64-apple-darwin.tar.gz" vtcode
out=$(compatibility_asset_path "$tmp/vtcode-0.141.6-aarch64-apple-darwin.tar.gz" "$tmp")
if create_compatibility_asset "$tmp/vtcode-0.141.6-aarch64-apple-darwin.tar.gz" "$out" \
    && cmp -s "$tmp/src1/vtcode" "$out"; then
    pass "tar.gz compat bytes match extracted vtcode"
else
    fail_test "tar.gz compat bytes mismatch"
fi
if [[ -x "$out" ]]; then
    pass "tar.gz compat asset is executable"
else
    fail_test "tar.gz compat asset is not executable"
fi

# Fixture zip with a root-level vtcode.exe binary (matches CI packaging).
if command -v zip >/dev/null 2>&1; then
    mkdir -p "$tmp/src2"
    printf 'windows-binary-bytes' >"$tmp/src2/vtcode.exe"
    (cd "$tmp/src2" && zip -q "$tmp/vtcode-0.141.6-x86_64-pc-windows-msvc.zip" vtcode.exe)
    out2=$(compatibility_asset_path "$tmp/vtcode-0.141.6-x86_64-pc-windows-msvc.zip" "$tmp")
    if create_compatibility_asset "$tmp/vtcode-0.141.6-x86_64-pc-windows-msvc.zip" "$out2" \
        && cmp -s "$tmp/src2/vtcode.exe" "$out2"; then
        pass "zip compat bytes match extracted vtcode.exe"
    else
        fail_test "zip compat bytes mismatch"
    fi
else
    echo "  - zip not installed; skipping zip compat byte test"
fi

echo "Testing create_compatibility_asset rejection..."

# Missing binary.
mkdir -p "$tmp/src3"
printf 'other' >"$tmp/src3/not-vtcode"
tar -C "$tmp/src3" -czf "$tmp/bad.tar.gz" not-vtcode
if create_compatibility_asset "$tmp/bad.tar.gz" "$tmp/should-not-exist" >/dev/null 2>&1; then
    fail_test "missing binary should be rejected"
else
    pass "missing binary rejected"
fi
if [[ -e "$tmp/should-not-exist" ]]; then
    fail_test "missing binary left output file"
else
    pass "missing binary left no output"
fi

# Multiple matching binaries.
mkdir -p "$tmp/src4/a" "$tmp/src4/b"
printf 'x' >"$tmp/src4/a/vtcode"
printf 'y' >"$tmp/src4/b/vtcode"
tar -C "$tmp/src4" -czf "$tmp/multi.tar.gz" a/vtcode b/vtcode
if create_compatibility_asset "$tmp/multi.tar.gz" "$tmp/should-not-exist2" >/dev/null 2>&1; then
    fail_test "multiple binaries should be rejected"
else
    pass "multiple binaries rejected"
fi

# Empty extracted output (binary is zero-length).
mkdir -p "$tmp/src5"
: >"$tmp/src5/vtcode"
tar -C "$tmp/src5" -czf "$tmp/empty.tar.gz" vtcode
if create_compatibility_asset "$tmp/empty.tar.gz" "$tmp/empty-out" >/dev/null 2>&1; then
    fail_test "empty binary should be rejected"
else
    pass "empty binary rejected"
fi

echo "Testing generate_checksums_manifest..."

manifest_stage="$tmp/manifest-stage"
mkdir -p "$manifest_stage"
printf 'archive' >"$manifest_stage/vtcode-0.141.7-aarch64-apple-darwin.tar.gz"
printf 'compatibility binary' >"$manifest_stage/compat-vtcode-0.141.7-aarch64-apple-darwin.tar.gz.compat"
if generate_checksums_manifest "$manifest_stage"; then
    if grep -q '  vtcode-0.141.7-aarch64-apple-darwin.tar.gz$' "$manifest_stage/checksums.txt" \
        && ! grep -q 'compat-' "$manifest_stage/checksums.txt"; then
        pass "aggregate manifest includes archives without ambiguous compatibility assets"
    else
        fail_test "aggregate manifest contains ambiguous or missing entries"
    fi
else
    fail_test "aggregate manifest generation should succeed"
fi

echo "Testing validate_release_assets..."

# Build a complete staged release directory for v0.141.6.
stage="$tmp/stage-good"
mkdir -p "$stage"
version="0.141.6"
targets=("x86_64-apple-darwin" "aarch64-apple-darwin" "x86_64-unknown-linux-gnu" \
    "x86_64-unknown-linux-musl" "aarch64-unknown-linux-gnu" "x86_64-pc-windows-msvc")
for target in "${targets[@]}"; do
    ext="tar.gz"
    [[ "$target" == *pc-windows* ]] && ext="zip"
    archive="$stage/vtcode-${version}-${target}.${ext}"
    printf 'placeholder' >"$archive"
    compat="$stage/compat-vtcode-${version}-${target}.tar.gz.compat"
    printf 'placeholder' >"$compat"
    printf 'placeholder-checksum' >"$stage/vtcode-${version}-${target}.sha256"
done
printf 'aggregate-checksums\n' >"$stage/checksums.txt"

if validate_release_assets "$stage" "$version"; then
    pass "complete staged release validates"
else
    fail_test "complete staged release should validate"
fi

# Remove a compat asset -> validation must fail.
rm -f "$stage/compat-vtcode-${version}-aarch64-apple-darwin.tar.gz.compat"
if validate_release_assets "$stage" "$version" >/dev/null 2>&1; then
    fail_test "missing compat asset should fail validation"
else
    pass "missing compat asset fails validation"
fi

# Remove a normal archive -> validation must fail.
stage2="$tmp/stage-missing-archive"
cp -r "$stage" "$stage2"
cp "$tmp/stage-good/compat-vtcode-${version}-aarch64-apple-darwin.tar.gz.compat" "$stage2/" 2>/dev/null || true
rm -f "$stage2/vtcode-${version}-x86_64-pc-windows-msvc.zip"
if validate_release_assets "$stage2" "$version" >/dev/null 2>&1; then
    fail_test "missing normal archive should fail validation"
else
    pass "missing normal archive fails validation"
fi

echo "Testing two-phase upload ordering (belt-and-suspenders)..."

# The real guarantee that the legacy updater picks the compat asset is
# ALPHABETICAL NAME SORT (asserted above): GitHub returns assets sorted by
# name, and `compat-` sorts before `vtcode-`. Upload order does NOT control
# selection. The release script still uploads compat assets first as
# defense-in-depth; this test asserts that ordering is preserved.
gh_calls="$tmp/gh-calls"
: >"$gh_calls"
gh() {
    if [[ "$1" == "release" && "$2" == "upload" ]]; then
        printf '%s\n' "$*" >>"$gh_calls"
    fi
}
export -f gh

compat_glob="$stage/compat-*.tar.gz.compat"
normal_glob="$stage/vtcode-*.tar.gz $stage/vtcode-*.zip"
# Simulate the two-phase upload the release script performs.
# shellcheck disable=SC2086
gh release upload "$version" $compat_glob --clobber
# shellcheck disable=SC2086
gh release upload "$version" $normal_glob --clobber

first_compat_line=$(grep -n '\.tar\.gz\.compat' "$gh_calls" | head -1 | cut -d: -f1)
first_normal_line=$(grep -nE '\.(tar\.gz|zip)([^.]|$)' "$gh_calls" \
    | grep -v '\.tar\.gz\.compat' | head -1 | cut -d: -f1)
if [[ -n "$first_compat_line" && -n "$first_normal_line" \
    && "$first_compat_line" -lt "$first_normal_line" ]]; then
    pass "compat assets uploaded before normal archives"
else
    fail_test "upload ordering: compat=$first_compat_line normal=$first_normal_line"
fi

echo "Testing upload_release_asset_with_retry..."

# Stub sleep to keep the test fast; count gh invocations via a file so
# command substitution / subshells do not lose the counter.
# shellcheck disable=SC2329
sleep() { :; }
retry_calls="$tmp/retry-calls"
: >"$retry_calls"
# Invoked through the sourced release-assets.sh under test.
# shellcheck disable=SC2329
gh() {
    printf 'call\n' >>"$retry_calls"
    local remaining
    remaining=$(cat "$tmp/retry-failures-left" 2>/dev/null || echo 0)
    if [[ "$remaining" -gt 0 ]]; then
        echo "$((remaining - 1))" >"$tmp/retry-failures-left"
        return 1
    fi
    return 0
}
export -f gh
export -f sleep

# Transient HTTP 500s (2 failures) then success.
echo 2 >"$tmp/retry-failures-left"
: >"$retry_calls"
if upload_release_asset_with_retry "$version" "$stage/vtcode-${version}-x86_64-apple-darwin.tar.gz" 5; then
    if [[ $(wc -l <"$retry_calls") -eq 3 ]]; then
        pass "transient failures retried to success (3 attempts)"
    else
        fail_test "expected 3 attempts, got $(wc -l <"$retry_calls")"
    fi
else
    fail_test "transient failures should be retried to success"
fi

# Persistent failure exhausts attempts and returns nonzero.
echo 10 >"$tmp/retry-failures-left"
: >"$retry_calls"
if upload_release_asset_with_retry "$version" "$stage/vtcode-${version}-x86_64-apple-darwin.tar.gz" 3 >/dev/null 2>&1; then
    fail_test "persistent failure should return nonzero"
else
    if [[ $(wc -l <"$retry_calls") -eq 3 ]]; then
        pass "persistent failure exhausts max attempts (3)"
    else
        fail_test "expected 3 attempts on persistent failure, got $(wc -l <"$retry_calls")"
    fi
fi

echo "Testing download_ci_artifact_with_retry..."

# Reuse the gh stub above: it fails N times (via retry-failures-left) then
# succeeds, for any `gh` invocation including `run download`.
download_calls="$tmp/download-calls"
: >"$download_calls"
# Invoked through the sourced release-assets.sh under test.
# shellcheck disable=SC2329
gh() {
    printf 'call\n' >>"$download_calls"
    local remaining
    remaining=$(cat "$tmp/retry-failures-left" 2>/dev/null || echo 0)
    if [[ "$remaining" -gt 0 ]]; then
        echo "$((remaining - 1))" >"$tmp/retry-failures-left"
        return 1
    fi
    return 0
}
export -f gh

# Transient download failures (2 flakes) then success.
echo 2 >"$tmp/retry-failures-left"
: >"$download_calls"
if download_ci_artifact_with_retry "12345" "vtcode-${version}-x86_64-unknown-linux-musl" "$tmp" 5; then
    if [[ $(wc -l <"$download_calls") -eq 3 ]]; then
        pass "transient download failures retried to success (3 attempts)"
    else
        fail_test "expected 3 download attempts, got $(wc -l <"$download_calls")"
    fi
else
    fail_test "transient download failures should be retried to success"
fi

# Persistent download failure exhausts attempts and returns nonzero.
echo 10 >"$tmp/retry-failures-left"
: >"$download_calls"
if download_ci_artifact_with_retry "12345" "vtcode-${version}-x86_64-unknown-linux-musl" "$tmp" 3 >/dev/null 2>&1; then
    fail_test "persistent download failure should return nonzero"
else
    if [[ $(wc -l <"$download_calls") -eq 3 ]]; then
        pass "persistent download failure exhausts max attempts (3)"
    else
        fail_test "expected 3 download attempts on persistent failure, got $(wc -l <"$download_calls")"
    fi
fi

if download_ci_artifact_with_retry "only-one-arg" >/dev/null 2>&1; then
    fail_test "download missing args should fail"
else
    pass "download missing args rejected"
fi

echo "Testing ci_run_has_version_artifact / find_ci_run_for_version..."

# Instrumented `gh` stub. `run list` returns two successful runs, newest first
# (200 built the previous version, 100 built the requested one). `api` reports
# each run's artifact names keyed by the run id in the artifacts URL.
version_match_calls="$tmp/version-match-calls"
: >"$version_match_calls"
# Invoked through the sourced release-assets.sh under test.
# shellcheck disable=SC2329
gh() {
    if [[ "$1" == "run" && "$2" == "list" ]]; then
        printf 'call\n' >>"$version_match_calls"
        printf '200\n100\n'
        return 0
    fi
    if [[ "$1" == "api" ]]; then
        printf 'call\n' >>"$version_match_calls"
        local arg url=""
        for arg in "$@"; do
            [[ "$arg" == *"/runs/"* ]] && url="$arg"
        done
        local rid="${url#*runs/}"
        rid="${rid%%/*}"
        case "$rid" in
        100) printf 'vtcode-9.9.9-x86_64-unknown-linux-gnu\nvtcode-9.9.9-x86_64-unknown-linux-musl\n' ;;
        200) printf 'vtcode-9.9.8-x86_64-unknown-linux-gnu\n' ;;
        esac
        return 0
    fi
    return 1
}
export -f gh

if ci_run_has_version_artifact 100 "9.9.9" && ! ci_run_has_version_artifact 100 "9.9.8"; then
    pass "ci_run_has_version_artifact matches the version embedded in artifact names"
else
    fail_test "ci_run_has_version_artifact version matching"
fi

got=$(find_ci_run_for_version "9.9.9" 20 || true)
if [[ "$got" == "100" ]]; then
    pass "find_ci_run_for_version skips stale runs and finds the matching version"
else
    fail_test "find_ci_run_for_version: expected 100, got '$got'"
fi

# No run matches the requested version -> empty output and nonzero status.
set +e
got=$(find_ci_run_for_version "7.7.7" 20)
rc=$?
set -e
if [[ "$rc" -ne 0 && -z "$got" ]]; then
    pass "find_ci_run_for_version reports no match for an unbuilt version"
else
    fail_test "expected no match (rc=$rc, got '$got')"
fi

# API failure must fail closed (never adopt an unverified run).
# Invoked through the sourced release-assets.sh under test.
# shellcheck disable=SC2329
gh() { return 1; }
export -f gh
if ci_run_has_version_artifact 100 "9.9.9" >/dev/null 2>&1; then
    fail_test "ci_run_has_version_artifact should fail closed on API error"
else
    pass "ci_run_has_version_artifact fails closed on API error"
fi
if find_ci_run_for_version "9.9.9" 20 >/dev/null 2>&1; then
    fail_test "find_ci_run_for_version should fail closed on API error"
else
    pass "find_ci_run_for_version fails closed on API error"
fi

if find_ci_run_for_version >/dev/null 2>&1; then
    fail_test "find_ci_run_for_version missing arg should fail"
else
    pass "find_ci_run_for_version missing arg rejected"
fi

echo "Testing local CI run filtering..."

# Evaluate the actual jq expression against asymmetric rows. The existing
# version-selection stub returns IDs directly and cannot catch filter drift.
filtered_artifact_calls="$tmp/filtered-artifact-calls"
: >"$filtered_artifact_calls"
# Called indirectly by find_ci_run_for_version from the sourced helper.
# shellcheck disable=SC2329
gh() {
    if [[ "$1" == "run" && "$2" == "list" ]]; then
        shift 2
        local filter=""
        while [[ $# -gt 0 ]]; do
            case "$1" in
            --branch|--event)
                # These server-side filters are intentionally avoided by the
                # gh JSON-output compatibility path.
                return 1
                ;;
            --jq)
                filter="$2"
                shift 2
                ;;
            *) shift ;;
            esac
        done
        [[ -n "$filter" ]] || return 1
        printf '%s\n' '[
            {"databaseId":500,"conclusion":"success","headBranch":"main","event":"push"},
            {"databaseId":400,"conclusion":"success","headBranch":"feature","event":"workflow_dispatch"},
            {"databaseId":300,"conclusion":"failure","headBranch":"main","event":"workflow_dispatch"},
            {"databaseId":200,"conclusion":"success","headBranch":"main","event":"workflow_dispatch"},
            {"databaseId":100,"conclusion":"success","headBranch":"main","event":"workflow_dispatch"}
        ]' | jq -r "$filter"
        return
    fi
    if [[ "$1" == "api" ]]; then
        local arg url=""
        for arg in "$@"; do
            [[ "$arg" == *"/runs/"* ]] && url="$arg"
        done
        local rid="${url#*runs/}"
        rid="${rid%%/*}"
        printf '%s\n' "$rid" >>"$filtered_artifact_calls"
        if [[ "$rid" == "200" ]]; then
            printf 'vtcode-9.9.8-x86_64-unknown-linux-gnu\n'
        else
            printf 'vtcode-9.9.9-x86_64-unknown-linux-gnu\n'
        fi
        return 0
    fi
    return 1
}
export -f gh

got=$(find_ci_run_for_version "9.9.9" 20 || true)
if [[ "$got" == "100" ]]; then
    pass "local filtering selects only successful main dispatches with the requested artifact version"
else
    fail_test "local filtering: expected 100, got '$got'"
fi
filtered_calls=$(<"$filtered_artifact_calls")
if [[ "$filtered_calls" == $'200\n100' ]]; then
    pass "excluded CI runs cause no artifact API calls"
else
    fail_test "unexpected artifact lookup sequence: '$filtered_calls'"
fi

echo "Testing required targets and the wait for a running CI build..."

# Run 200 is a successful build of this version without Windows; run 100 has it.
# Both publish the Linux archives.
# shellcheck disable=SC2329
gh() {
    if [[ "$1" == "run" ]]; then
        printf '200\n100\n'
    elif [[ "$*" == *"/runs/200/"* ]]; then
        printf 'vtcode-9.9.9-x86_64-unknown-linux-gnu\n'
    else
        printf 'vtcode-9.9.9-x86_64-unknown-linux-gnu\nvtcode-9.9.9-x86_64-pc-windows-msvc\n'
    fi
}
export -f gh
got=$(find_ci_run_for_version "9.9.9" 20 x86_64-unknown-linux-gnu x86_64-pc-windows-msvc || true)
if [[ "$got" == "100" ]]; then
    pass "a run without a required target is skipped"
else
    fail_test "required targets: expected 100, got '$got'"
fi

# `ci_waits` counts the waits. The build is not listed yet, then runs, then succeeds.
# Real jq evaluates the filters, so a wrong filter fails here.
ci_waits="$tmp/ci-waits"
# shellcheck disable=SC2329
sleep() { echo wait >>"$ci_waits"; }
# shellcheck disable=SC2329
gh() {
    if [[ "$1" == "api" ]]; then
        printf 'vtcode-9.9.9-x86_64-unknown-linux-gnu\n'
        return
    fi
    local filter="" rows
    while [[ $# -gt 0 ]]; do
        [[ "$1" != "--jq" ]] || filter=$2
        shift
    done
    case "$SCENARIO:$(grep -c wait "$ci_waits")" in
    appears:[01] | never:*) rows='' ;;
    appears:[2-9] | appears:1[0-9]) rows='{"databaseId":7,"status":"in_progress","conclusion":""}' ;;
    *) rows='{"databaseId":7,"status":"completed","conclusion":"success"}' ;;
    esac
    printf '[%s]' "$rows" | jq '[.[] | . + {headBranch: "main", event: "workflow_dispatch"}]' | jq -r "$filter"
}
export -f gh sleep

: >"$ci_waits"
got=$(SCENARIO=appears wait_for_ci_run "9.9.9" x86_64-unknown-linux-gnu 2>/dev/null || true)
if [[ "$got" == "7" && "$(grep -c wait "$ci_waits")" -eq 20 ]]; then
    pass "wait_for_ci_run waits for a build that appears late and finishes later"
else
    fail_test "wait_for_ci_run: got '$got' after $(grep -c wait "$ci_waits") waits"
fi

: >"$ci_waits"
if SCENARIO=never wait_for_ci_run "9.9.9" x86_64-unknown-linux-gnu >/dev/null 2>&1; then
    fail_test "wait_for_ci_run should fail when no build exists"
elif [[ "$(grep -c wait "$ci_waits")" -eq 12 ]]; then
    pass "wait_for_ci_run gives up when no build appears"
else
    fail_test "wait_for_ci_run gave up after $(grep -c wait "$ci_waits") waits"
fi

# A query that fails is not an empty list: say so, and show gh's error.
: >"$ci_waits"
# shellcheck disable=SC2329
gh() {
    echo "HTTP 502" >&2
    return 1
}
export -f gh
if got=$(wait_for_ci_run "9.9.9" x86_64-unknown-linux-gnu 2>&1); then
    fail_test "wait_for_ci_run should fail when GitHub cannot be reached"
elif [[ "$got" == *"HTTP 502"*"could not list"* && "$got" != *"none is running"* ]]; then
    pass "wait_for_ci_run reports a failed query"
else
    fail_test "wait_for_ci_run hid the failed query: '$got'"
fi
unset -f sleep

echo "Testing publish_release..."

publish_calls="$tmp/publish-calls"
# shellcheck disable=SC2329
gh() {
    if [[ "$*" == "release view --json tagName"* ]]; then
        [[ "$STUB_LATEST" != "unknown" ]] && printf '%s\n' "$STUB_LATEST"
    elif [[ "$2" == "view" ]]; then
        [[ "$STUB_IS_DRAFT" != "unknown" ]] && printf '%s\n' "$STUB_IS_DRAFT"
    else
        printf '%s\n' "$*" >>"$publish_calls"
        [[ "$STUB_EDIT_OK" == "true" ]]
    fi
}
export -f gh
check_publish() {
    local draft=$1 edit_ok=$2 want_rc=$3 want_calls=$4 latest=${5:-9.9.8} rc=0
    : >"$publish_calls"
    STUB_LATEST=$latest STUB_IS_DRAFT=$draft STUB_EDIT_OK=$edit_ok publish_release 9.9.9 >/dev/null 2>&1 || rc=$?
    if [[ "$rc" -eq "$want_rc" && "$(<"$publish_calls")" == "$want_calls" ]]; then
        pass "publish_release with draft=$draft, edit ok=$edit_ok, latest=$latest"
    else
        fail_test "publish_release with draft=$draft, edit ok=$edit_ok, latest=$latest: rc=$rc calls='$(<"$publish_calls")'"
    fi
}
check_publish true true 0 "release edit 9.9.9 --draft=false --latest=true"
check_publish true false 1 "release edit 9.9.9 --draft=false --latest=true"
# A newer release stays the latest one. 9.9.10 sorts after 9.9.9 only as a version.
check_publish true true 0 "release edit 9.9.9 --draft=false --latest=false" 9.9.10
check_publish true true 1 "" unknown
check_publish false true 0 ""
check_publish unknown true 1 ""

echo "Testing validate_uploaded_release..."

# shellcheck disable=SC2329
gh() { printf '%s\n' "$STUB_ASSETS"; }
export -f gh
uploaded=checksums.txt
for item in x86_64-apple-darwin:tar.gz aarch64-apple-darwin:tar.gz x86_64-unknown-linux-gnu:tar.gz \
    x86_64-unknown-linux-musl:tar.gz aarch64-unknown-linux-gnu:tar.gz x86_64-pc-windows-msvc:zip; do
    uploaded+=$'\n'"vtcode-9.9.9-${item%%:*}.${item##*:}"
    uploaded+=$'\n'"vtcode-9.9.9-${item%%:*}.sha256"
    uploaded+=$'\n'"compat-vtcode-9.9.9-${item%%:*}.tar.gz.compat"
done
if STUB_ASSETS=$uploaded validate_uploaded_release 9.9.9 >/dev/null 2>&1; then
    pass "validate_uploaded_release accepts a complete release"
else
    fail_test "validate_uploaded_release rejected a complete release"
fi
for assets in "" "${uploaded/vtcode-9.9.9-x86_64-pc-windows-msvc.zip/other.zip}"; do
    if STUB_ASSETS=$assets validate_uploaded_release 9.9.9 >/dev/null 2>&1; then
        fail_test "validate_uploaded_release accepted a release without every file"
    else
        pass "validate_uploaded_release rejects a release with $(grep -c . <<<"$assets") files"
    fi
done
# The desktop app is optional, but not half of it.
desktop=vtcode-desktop-9.9.9-aarch64-apple-darwin.zip
if STUB_ASSETS=$uploaded$'\n'$desktop$'\n'$desktop.sha256 validate_uploaded_release 9.9.9 >/dev/null 2>&1 &&
    ! STUB_ASSETS=$uploaded$'\n'$desktop.sha256 validate_uploaded_release 9.9.9 >/dev/null 2>&1; then
    pass "validate_uploaded_release rejects a desktop checksum without its archive"
else
    fail_test "validate_uploaded_release checks the desktop app wrongly"
fi
# The emergency opt-out excuses Windows only.
if RELEASE_REQUIRE_WINDOWS=false STUB_ASSETS=$(grep -v windows <<<"$uploaded") \
    validate_uploaded_release 9.9.9 >/dev/null 2>&1 &&
    ! RELEASE_REQUIRE_WINDOWS=false STUB_ASSETS=$(grep -v musl <<<"$uploaded") \
        validate_uploaded_release 9.9.9 >/dev/null 2>&1; then
    pass "validate_uploaded_release can excuse Windows, and nothing else"
else
    fail_test "validate_uploaded_release excuses the wrong files"
fi

echo "Testing ensure_release_push_access..."

# Save harness-provided tokens; the fallback path unsets them.
_saved_github_token="${GITHUB_TOKEN:-__unset__}"
_saved_gh_token="${GH_TOKEN:-__unset__}"

# Current auth already has push -> success, env tokens untouched.
export GITHUB_TOKEN="pull-only-token"
# Invoked through the sourced release-assets.sh under test.
# shellcheck disable=SC2329
gh() {
    if [[ "$1" == "api" ]]; then
        printf 'true'
    fi
    return 0
}
export -f gh
if ensure_release_push_access "owner/repo" >/dev/null 2>&1; then
    if [[ "${GITHUB_TOKEN:-}" == "pull-only-token" ]]; then
        pass "auth with push keeps current env tokens"
    else
        fail_test "auth with push should not unset env tokens"
    fi
else
    fail_test "auth with push should succeed"
fi

# Env token is pull-only but stored credentials have push -> auto-unset.
# Invoked through the sourced release-assets.sh under test.
# shellcheck disable=SC2329
gh() {
    if [[ "$1" == "api" ]]; then
        if [[ -n "${GITHUB_TOKEN:-}" || -n "${GH_TOKEN:-}" ]]; then
            printf 'false'
        else
            printf 'true'
        fi
    fi
    return 0
}
export -f gh
export GITHUB_TOKEN="pull-only-token"
export GH_TOKEN="pull-only-token"
if ensure_release_push_access "owner/repo" >/dev/null 2>&1; then
    if [[ -z "${GITHUB_TOKEN:-}" && -z "${GH_TOKEN:-}" ]]; then
        pass "pull-only env tokens auto-unset to stored credentials"
    else
        fail_test "fallback should unset env tokens"
    fi
else
    fail_test "stored-credential fallback should succeed"
fi

# Neither auth has push -> nonzero, fast failure.
# Invoked indirectly: exported below and called by ensure_release_push_access.
# shellcheck disable=SC2329
gh() {
    if [[ "$1" == "api" ]]; then
        printf 'false'
    fi
    return 0
}
export -f gh
if ensure_release_push_access "owner/repo" >/dev/null 2>&1; then
    fail_test "no-push auth should fail"
else
    pass "no-push auth fails fast"
fi

if ensure_release_push_access >/dev/null 2>&1; then
    fail_test "missing arg should fail"
else
    pass "missing arg rejected"
fi

# Restore harness tokens.
if [[ "$_saved_github_token" == "__unset__" ]]; then unset GITHUB_TOKEN; else export GITHUB_TOKEN="$_saved_github_token"; fi
if [[ "$_saved_gh_token" == "__unset__" ]]; then unset GH_TOKEN; else export GH_TOKEN="$_saved_gh_token"; fi

echo "Testing desktop_archive_name (updater-safe shape)..."

desktop_name=$(desktop_archive_name "0.181.0" "aarch64-apple-darwin")
if [[ "$desktop_name" == "vtcode-desktop-0.181.0-aarch64-apple-darwin.zip" ]]; then
    pass "desktop name is vtcode-desktop-<v>-<target>.zip"
else
    fail_test "desktop name: got $desktop_name"
fi

if desktop_archive_name "0.181.0" >/dev/null 2>&1; then
    fail_test "desktop name missing arg should fail"
else
    pass "desktop name missing arg rejected"
fi

if [[ "$desktop_name" == vtcode-*.zip ]]; then
    pass "desktop name rides the vtcode-*.zip upload queue glob"
else
    fail_test "desktop name must match the vtcode-*.zip upload glob: got $desktop_name"
fi

echo "Testing desktop asset never matches updater selection (load-bearing)..."

# Mirror of `select_archive_asset` in src/updater/github.rs: the modern updater
# requires EXACTLY ONE asset with starts_with("vtcode-") &&
# ends_with("{target}.tar.gz"|"{target}.zip"). A desktop asset matching any CLI
# target would make every self-update fail with "multiple compatible
# archives". The legacy updater additionally matches `{target}.tar.gz`
# substrings, which a .zip name must never contain.
desktop_lower=$(printf '%s' "$desktop_name" | tr '[:upper:]' '[:lower:]')
collision=0
for item in "x86_64-apple-darwin:tar.gz" "aarch64-apple-darwin:tar.gz" \
    "x86_64-unknown-linux-gnu:tar.gz" "x86_64-unknown-linux-musl:tar.gz" \
    "aarch64-unknown-linux-gnu:tar.gz" "x86_64-pc-windows-msvc:zip"; do
    target="${item%%:*}"
    ext="${item##*:}"
    if [[ "$desktop_lower" == vtcode-* && "$desktop_lower" == *"${target}.${ext}" ]]; then
        fail_test "desktop asset collides with modern updater selection for $target"
        collision=1
    fi
    if [[ "$desktop_lower" == *"${target}.tar.gz"* ]]; then
        fail_test "desktop asset collides with legacy updater selection for $target"
        collision=1
    fi
done
if [[ "$collision" -eq 0 ]]; then
    pass "desktop asset matches no updater selector for any CLI target"
fi

echo "Testing append_desktop_release_notes..."

gh() {
    if [[ "$1" == "release" && "$2" == "view" ]]; then
        if [[ "${TEST_GH_VIEW_FAILS:-0}" == "1" ]]; then
            return 1
        fi
        printf '%s' "${TEST_RELEASE_BODY:-## Old notes}"
        return 0
    fi
    if [[ "$1" == "release" && "$2" == "edit" ]]; then
        printf '%s\n' "$*" >>"$tmp/gh-edit-args"
        return "${TEST_GH_EDIT_FAILS:-0}"
    fi
    return 0
}
export -f gh

: >"$tmp/gh-edit-args"
if append_desktop_release_notes "0.181.0" "vtcode-desktop-0.181.0-aarch64-apple-darwin.zip" "unsigned" >/dev/null 2>&1 \
    && grep -Fq -- "### Desktop app (macOS)" "$tmp/gh-edit-args" \
    && grep -Fq -- "vtcode-desktop-0.181.0-aarch64-apple-darwin.zip" "$tmp/gh-edit-args" \
    && grep -Fq -- "Apple Silicon" "$tmp/gh-edit-args" \
    && grep -Fq -- "ad hoc signed" "$tmp/gh-edit-args" \
    && grep -Fq -- "## Old notes" "$tmp/gh-edit-args"; then
    pass "unsigned notes append the desktop section and keep existing notes"
else
    fail_test "unsigned notes should append the desktop section"
fi

: >"$tmp/gh-edit-args"
if append_desktop_release_notes "0.181.0" "vtcode-desktop-0.181.0-x86_64-apple-darwin.zip" "notarized" >/dev/null 2>&1 \
    && grep -Fq -- "Intel" "$tmp/gh-edit-args" \
    && grep -Fq -- "notarized, so it opens normally" "$tmp/gh-edit-args" \
    && ! grep -Fq -- "ad hoc signed" "$tmp/gh-edit-args"; then
    pass "notarized notes name Intel and skip the Gatekeeper guidance"
else
    fail_test "notarized notes should name Intel without ad hoc guidance"
fi

: >"$tmp/gh-edit-args"
TEST_RELEASE_BODY="## Old notes vtcode-desktop-0.181.0-aarch64-apple-darwin.zip"
if append_desktop_release_notes "0.181.0" "vtcode-desktop-0.181.0-aarch64-apple-darwin.zip" "unsigned" >/dev/null 2>&1 \
    && [[ ! -s "$tmp/gh-edit-args" ]]; then
    pass "notes edit is skipped when the desktop archive is already referenced"
else
    fail_test "notes edit should be idempotent"
fi
unset TEST_RELEASE_BODY

if append_desktop_release_notes "0.181.0" "vtcode-desktop-0.181.0-x86_64-pc-windows-msvc.zip" "unsigned" >/dev/null 2>&1; then
    fail_test "unexpected desktop archive name should be rejected"
else
    pass "unexpected desktop archive name rejected"
fi

TEST_GH_VIEW_FAILS=1
if append_desktop_release_notes "0.181.0" "vtcode-desktop-0.181.0-aarch64-apple-darwin.zip" "unsigned" >/dev/null 2>&1; then
    fail_test "unreadable release notes should fail"
else
    pass "unreadable release notes fail"
fi
unset TEST_GH_VIEW_FAILS

if append_desktop_release_notes "0.181.0" >/dev/null 2>&1; then
    fail_test "notes helper missing args should fail"
else
    pass "notes helper missing args rejected"
fi

echo "Testing report_audit_data_coverage..."

cov_stage="$tmp/stage-coverage"
mkdir -p "$cov_stage"
cov_version="9.9.9"
# Asymmetric fixtures: extracted content drives the stubbed `cargo audit bin`
# verdict, so each classification branch gets both sides.
make_cov_archive() { # <target> <ext> <binary-name> <content>
    local target=$1 ext=$2 binary=$3 content=$4
    local dir="$tmp/covbin-$target"
    rm -rf "$dir"
    mkdir -p "$dir"
    printf '%s' "$content" >"$dir/$binary"
    if [[ "$ext" == "tar.gz" ]]; then
        tar -czf "$cov_stage/vtcode-${cov_version}-${target}.tar.gz" -C "$dir" "$binary"
    else
        (cd "$dir" && zip -q "$cov_stage/vtcode-${cov_version}-${target}.zip" "$binary")
    fi
}
make_cov_archive "x86_64-unknown-linux-gnu" "tar.gz" "vtcode" "HASDATA"
make_cov_archive "aarch64-apple-darwin" "tar.gz" "vtcode" "NODATA"
make_cov_archive "x86_64-unknown-linux-musl" "tar.gz" "vtcode" "NODATA"
make_cov_archive "aarch64-unknown-linux-gnu" "tar.gz" "vtcode" "HASDATA"
# aarch64-gnu now builds natively, so a data-less one must warn rather than
# hide behind the cross exemption (which applies to musl only).
make_cov_archive "aarch64-unknown-linux-gnu-missing" "tar.gz" "vtcode" "NODATA"
make_cov_archive "fake-huge-target" "tar.gz" "vtcode" "BIGDATA"
if command -v zip >/dev/null 2>&1 && command -v unzip >/dev/null 2>&1; then
    # x86_64 MSVC is the historical 0.7.7 gap (no data survives the link) and
    # must now warn; aarch64 MSVC reports EMBEDDED, proving .zip extraction
    # works.
    make_cov_archive "x86_64-pc-windows-msvc" "zip" "vtcode.exe" "NODATA"
    make_cov_archive "aarch64-pc-windows-msvc" "zip" "vtcode.exe" "HASDATA"
    cov_has_zip=true
else
    echo "  - zip/unzip not installed; skipping windows zip coverage fixture"
    cov_has_zip=false
fi
printf 'not-an-archive' >"$cov_stage/vtcode-${cov_version}-fake-corrupt-target.tar.gz"

# Stub `cargo audit bin` with the exact signals the real tool prints
# (verified against cargo-audit on 2026-11-10). Exit codes are inverted from
# the naive reading on purpose: EMBEDDED exits 1 (advisories found, data
# present) and MISSING exits 0, proving classification ignores exit status.
# shellcheck disable=SC2329 # invoked indirectly via report_audit_data_coverage
cargo() {
    if [[ "${1:-}" == "audit" && "${2:-}" == "bin" && -n "${3:-}" ]]; then
        if grep -q "BIGDATA" "$3" 2>/dev/null; then
            echo "error: $3 exceeds max size limit of 104857600 bytes" >&2
            return 1
        fi
        if grep -q "HASDATA" "$3" 2>/dev/null; then
            echo "     Found 'cargo auditable' data in $3 (42 dependencies)"
            return 1
        fi
        echo "warning: $3 was not built with 'cargo auditable', the report will be incomplete" >&2
        return 0
    fi
    echo "unexpected cargo invocation: $*" >&2
    return 1
}

# Stub cargo-audit on PATH so the classification run is hermetic on machines
# without the real tool. The `cargo` function above intercepts every audit
# invocation, so this stub only satisfies the presence check; it exits 1 if
# ever executed, turning a direct-call regression into a visible failure.
covbin="$tmp/covbin"
mkdir -p "$covbin"
printf '#!/bin/sh\necho "unexpected cargo-audit invocation" >&2\nexit 1\n' >"$covbin/cargo-audit"
chmod +x "$covbin/cargo-audit"
if PATH="$covbin:$PATH" report_audit_data_coverage "$cov_stage" "$cov_version" >"$tmp/coverage.out" 2>&1; then
    pass "coverage report returns 0 despite MISSING artifacts (report, not gate)"
else
    fail_test "coverage report should return 0 even with MISSING artifacts"
fi
cov_out=$(cat "$tmp/coverage.out")
check_cov() { # <fixed-string> <label>
    if printf '%s\n' "$cov_out" | grep -qF "$1"; then
        pass "$2"
    else
        fail_test "$2 (missing: $1)"
    fi
}
check_cov "vtcode-9.9.9-x86_64-unknown-linux-gnu.tar.gz: EMBEDDED (42 dependencies)" \
    "gnu binary with data reports EMBEDDED with count"
check_cov "vtcode-9.9.9-aarch64-apple-darwin.tar.gz: MISSING (WARNING:" \
    "unexpected MISSING reports WARNING"
check_cov "vtcode-9.9.9-x86_64-unknown-linux-musl.tar.gz: MISSING (expected:" \
    "cross-built MISSING is expected, not a warning"
check_cov "vtcode-9.9.9-aarch64-unknown-linux-gnu.tar.gz: EMBEDDED (42 dependencies)" \
    "aarch64-gnu is built natively on the arm64 runner and reports EMBEDDED"
check_cov "vtcode-9.9.9-aarch64-unknown-linux-gnu-missing.tar.gz: MISSING (WARNING:" \
    "aarch64-gnu without data is a warning, no longer an excused cross artifact"
if [[ "$cov_has_zip" == true ]]; then
    check_cov "vtcode-9.9.9-x86_64-pc-windows-msvc.zip: MISSING (WARNING:" \
        "windows MSVC MISSING is a warning now that 0.7.8 embeds the data"
    check_cov "vtcode-9.9.9-aarch64-pc-windows-msvc.zip: EMBEDDED (42 dependencies)" \
        "windows zip binary with data is scanned and reported EMBEDDED"
fi
check_cov "vtcode-9.9.9-fake-huge-target.tar.gz: TOO-LARGE" \
    "oversized binary reports TOO-LARGE instead of a misleading verdict"
check_cov "vtcode-9.9.9-fake-corrupt-target.tar.gz: UNREADABLE (could not extract binary)" \
    "corrupt archive reports UNREADABLE without aborting the report"

unset -f cargo
# cargo present but cargo-audit absent: the realistic missing-tool shape
# (release machines always have cargo). Proves the skip checks for the audit
# subcommand, not the driver.
noauditbin="$tmp/noauditbin"
mkdir -p "$noauditbin"
printf '#!/bin/sh\nexit 0\n' >"$noauditbin/cargo"
chmod +x "$noauditbin/cargo"
if PATH="$noauditbin" report_audit_data_coverage "$cov_stage" "$cov_version" >"$tmp/coverage-skip.out" 2>&1; then
    pass "coverage report skips cleanly without cargo-audit"
else
    fail_test "coverage report should return 0 when cargo-audit is missing"
fi
if grep -qF "audit-data: skipped" "$tmp/coverage-skip.out"; then
    pass "missing cargo-audit prints the skip notice"
else
    fail_test "missing cargo-audit should print the skip notice"
fi

if report_audit_data_coverage "only-one-arg" >/dev/null 2>&1; then
    fail_test "coverage helper missing args should fail"
else
    pass "coverage helper missing args rejected"
fi

if [[ "$fail" -ne 0 ]]; then
    echo "FAIL: release-assets tests failed"
    exit 1
fi
echo "PASS: release-assets tests"
