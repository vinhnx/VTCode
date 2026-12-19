#!/usr/bin/env bash
# Contract tests for scripts/yank-stale-crates.sh.
#
# Version lists must come from the sparse index (one NDJSON file per crate),
# not the paginated crates.io API: following `meta.next_page` is exactly the
# step clients silently skip (blog.rust-lang.org 2026-12-18). These stay
# hermetic: curl and cargo are stubbed from a fixtures directory and no
# network is touched.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/../.." && pwd)"
SCRIPT="${ROOT_DIR}/scripts/yank-stale-crates.sh"

fail() {
    printf 'FAIL: %s\n' "$1" >&2
    exit 1
}
pass() {
    printf 'PASS: %s\n' "$1"
}

TEST_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/vtcode-yank-stale-test.XXXXXX")"
trap 'rm -rf -- "${TEST_ROOT}"' EXIT

# Source helpers without running main (guarded by the BASH_SOURCE check).
# shellcheck disable=SC1090,SC1091
source "${SCRIPT}"

# Sparse-index path derivation for every name-length branch, incl. case folding.
[[ "$(sparse_index_path a)" == "1/a" ]] || fail "1-char path: $(sparse_index_path a)"
[[ "$(sparse_index_path ab)" == "2/ab" ]] || fail "2-char path: $(sparse_index_path ab)"
[[ "$(sparse_index_path abc)" == "3/a/abc" ]] || fail "3-char path: $(sparse_index_path abc)"
[[ "$(sparse_index_path abcd)" == "ab/cd/abcd" ]] || fail "4-char path: $(sparse_index_path abcd)"
[[ "$(sparse_index_path VtCode-Design)" == "vt/co/vtcode-design" ]] \
    || fail "long mixed-case path: $(sparse_index_path VtCode-Design)"
pass "sparse_index_path prefixes"

# NDJSON parser: only unyanked versions print, blank lines are skipped.
fixture="${TEST_ROOT}/index.ndjson"
cat >"$fixture" <<'NDJSON'
{"name":"vtcode-design","vers":"0.1.0","deps":[],"cksum":"aa","features":{},"yanked":false}

{"name":"vtcode-design","vers":"0.2.0","deps":[],"cksum":"bb","features":{},"yanked":true}
{"name":"vtcode-design","vers":"0.3.0","deps":[],"cksum":"cc","features":{},"yanked":false}
NDJSON
parsed="$(unyanked_versions <"$fixture")"
[[ "$parsed" == $'0.1.0\n0.3.0' ]] || fail "unyanked_versions: got [$parsed]"
pass "unyanked_versions parser"

# End-to-end with stubbed curl/cargo: dry-run touches no cargo; a real run
# yanks exactly the unyanked versions from the sparse index.
STUB_BIN="${TEST_ROOT}/stub-bin"
mkdir -p "${STUB_BIN}"
cat >"${STUB_BIN}/curl" <<'STUB'
#!/bin/bash
set -u
url="${!#}"
echo "$url" >>"${CURL_LOG:?}"
cat "${INDEX_FIXTURE:?}"
STUB
cat >"${STUB_BIN}/cargo" <<'STUB'
#!/bin/bash
set -u
echo "$@" >>"${CARGO_LOG:?}"
STUB
chmod +x "${STUB_BIN}/curl" "${STUB_BIN}/cargo"

export CURL_LOG="${TEST_ROOT}/curl.log"
export CARGO_LOG="${TEST_ROOT}/cargo.log"
export INDEX_FIXTURE="$fixture"
export PATH="${STUB_BIN}:${PATH}"
: >"$CURL_LOG"
: >"$CARGO_LOG"

dry_out="$(bash "${SCRIPT}" --dry-run)"
grep -Fq "would yank vtcode-design@0.1.0" <<<"$dry_out" || fail "dry-run missing 0.1.0"
grep -Fq "would yank vtcode-tui@0.3.0" <<<"$dry_out" || fail "dry-run missing 0.3.0"
if grep -Fq "0.2.0" <<<"$dry_out"; then
    fail "dry-run listed yanked version 0.2.0"
fi
[[ ! -s "$CARGO_LOG" ]] || fail "dry-run invoked cargo: $(cat "$CARGO_LOG")"
grep -Fq "https://index.crates.io/vt/co/vtcode-design" "$CURL_LOG" \
    || fail "curl did not fetch sparse index: $(cat "$CURL_LOG")"
grep -Fq "https://index.crates.io/vt/co/vtcode-tui" "$CURL_LOG" \
    || fail "curl did not fetch sparse index for vtcode-tui: $(cat "$CURL_LOG")"
pass "dry-run via sparse index"

bash "${SCRIPT}" >/dev/null
[[ "$(grep -c 'yank --version 0.1.0' "$CARGO_LOG")" == "3" ]] \
    || fail "expected 3 yanks of 0.1.0: $(cat "$CARGO_LOG")"
[[ "$(grep -c 'yank --version 0.3.0' "$CARGO_LOG")" == "3" ]] \
    || fail "expected 3 yanks of 0.3.0: $(cat "$CARGO_LOG")"
if grep -Fq "0.2.0" "$CARGO_LOG"; then
    fail "yanked already-yanked version 0.2.0: $(cat "$CARGO_LOG")"
fi
pass "real run yanks only unyanked versions"

# Stdin execution (BASH_SOURCE unset) must run main, not crash the guard.
stdin_out="$(bash -s -- --dry-run <"${SCRIPT}")"
grep -Fq "would yank vtcode-theme@0.3.0" <<<"$stdin_out" \
    || fail "stdin execution did not run main"
pass "stdin execution runs main"

# A failed index fetch (curl --fail) must abort before any yank, never
# masquerade as "no versions".
cargo_before="$(wc -l <"$CARGO_LOG")"
if INDEX_FIXTURE="${TEST_ROOT}/missing.ndjson" bash "${SCRIPT}" --dry-run >/dev/null 2>&1; then
    fail "curl failure did not abort script"
fi
[[ "$(wc -l <"$CARGO_LOG")" == "$cargo_before" ]] \
    || fail "curl failure fallthrough invoked cargo"
pass "curl failure aborts before yanking"

echo "ALL PASS"
