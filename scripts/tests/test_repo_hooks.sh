#!/bin/bash
# Exercise the tracked Git hooks against a disposable index.
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
fixture=$(mktemp -d)
trap 'rm -rf -- "$fixture"' EXIT
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
git -C "$fixture" init -q
cd "$fixture"

mkdir -p scripts/hooks 'src/with spaces'
cp "$repo_root/scripts/hooks/pre-commit" "$repo_root/scripts/hooks/pre-push" scripts/hooks/
cp "$repo_root/scripts/install-hooks.sh" scripts/
printf 'run_repo_governance_gates() { :; }\n' > scripts/common.sh

git config --local core.hooksPath outside-hooks
if bash scripts/install-hooks.sh > install.log 2>&1; then
	echo "installer unexpectedly replaced an existing hook path" >&2
	exit 1
fi
test "$(git config --get core.hooksPath)" = outside-hooks
git config --local --unset core.hooksPath
bash scripts/install-hooks.sh
bash scripts/install-hooks.sh
test "$(git config --get core.hooksPath)" = scripts/hooks

printf 'max_width = 35\n' > rustfmt.toml
printf 'max_width = 120\n' > 'src/with spaces/rustfmt.toml'
printf 'mod child;\n\nfn example() {\n    eprintln!("a deliberately long line that fits the staged configuration");\n}\n' > 'src/with spaces/mod.rs'
printf 'fn child() {}\n' > 'src/with spaces/child.rs'
git add rustfmt.toml 'src/with spaces/child.rs' 'src/with spaces/rustfmt.toml'
git -c user.name=Fixture -c user.email=fixture@example.invalid -c core.hooksPath=/dev/null commit -qm baseline
# Only the parent is staged as a change; its child already exists in HEAD.
printf 'fn numbered() {}\n' > '0:root.rs'
git add 'src/with spaces/mod.rs' '0:root.rs'

printf 'max_width = 35\n' > 'src/with spaces/rustfmt.toml'
printf 'this is an unstaged edit, not Rust\n' > 'src/with spaces/mod.rs'
bash scripts/hooks/pre-commit

printf 'fn  unformatted(){}\n' > 'src/with spaces/mod.rs'
git add 'src/with spaces/mod.rs'
printf 'fn unformatted() {}\n' > 'src/with spaces/mod.rs'
if bash scripts/hooks/pre-commit > format.log 2>&1; then
	echo "hook accepted the unformatted staged blob" >&2
	exit 1
fi
grep -q 'staged formatting check failed' format.log

# The pre-push hook runs the Mac checks only on a Mac, and only for pushed commits that need them. The real scope
# scripts decide, so these cases fail if the hook asks about the wrong commit.
export CALLS="$fixture/calls"
mkdir -p "$fixture/bin" "$fixture/push/scripts/hooks"
# shellcheck disable=SC2016
printf '#!/bin/bash\necho "$FAKE_OS"\n' > "$fixture/bin/uname"
chmod +x "$fixture/bin/uname"
cd "$fixture/push"
git init -q
cp "$repo_root/scripts/hooks/pre-push" scripts/hooks/
cp "$repo_root/scripts/ci_scope.py" "$repo_root/scripts/select_tests.py" scripts/
# shellcheck disable=SC2016
printf '#!/bin/bash\necho "dev $*" >> "$CALLS"\n' > scripts/check-dev.sh
# shellcheck disable=SC2016
printf '#!/bin/bash\necho "check $*" >> "$CALLS"\n' > scripts/check.sh
chmod +x scripts/check-dev.sh scripts/check.sh
echo __pycache__ > .gitignore

# Usage: commit_file <branch> <path>. Commits a change to <path> on a new branch from main.
commit_file() {
	git checkout -q -B "$1" main
	mkdir -p "$(dirname "$2")"
	echo change >> "$2"
	git add .
	git -c user.name=Fixture -c user.email=fixture@example.invalid commit -qm "$1"
}
zero=0000000000000000000000000000000000000000
# Usage: expect_push <os> <pushed commit, or ""> <expected calls>. An "exit 1" call means a refused push.
expect_push() {
	local os=$1 pushed=$2 expected=$3
	: > "$CALLS"
	if [ -n "$pushed" ]; then
		[ "$pushed" = "$zero" ] || pushed=$(git rev-parse "$pushed")
		echo "refs/heads/x $pushed refs/heads/x $zero"
	fi | FAKE_OS=$os PATH="$fixture/bin:$PATH" bash scripts/hooks/pre-push > "$fixture/push.log" 2>&1 || echo "exit $?" >> "$CALLS"
	if [ "$(paste -sd, "$CALLS")" != "$expected" ]; then
		echo "pre-push of '$2' on $os ran: $(paste -sd, "$CALLS")" >&2
		cat "$fixture/push.log" >&2
		exit 1
	fi
}
dev='dev --quiet --workspace'
mac_file=crates/codegen/vtcode-safety/src/lib.rs
git checkout -q -b main
git add .
git -c user.name=Fixture -c user.email=fixture@example.invalid commit -qm base
expect_push Darwin main "$dev,check macos" # no origin/main to compare with
git update-ref refs/remotes/origin/main main
expect_push Darwin main "$dev" # nothing new to push
commit_file notes docs/notes.md
commit_file sandbox "$mac_file"
expect_push Darwin sandbox "$dev,check macos"
expect_push Linux sandbox "$dev"
expect_push Darwin "$zero" "$dev" # deletes a remote branch
expect_push Darwin "" "$dev" # everything is up to date

# Each pushed commit counts, not the checkout. The checks cannot test one that is not checked out.
expect_push Darwin notes "$dev"
expect_push Darwin main "$dev"
git checkout -q notes
expect_push Darwin notes "$dev"
expect_push Darwin sandbox "exit 1"
grep -q 'not checked out' "$fixture/push.log"
expect_push Linux sandbox "$dev"

# The checks would test an uncommitted fix that the push does not contain.
git checkout -q sandbox
echo fix >> "$mac_file"
expect_push Darwin sandbox "exit 1"
grep -q 'uncommitted changes' "$fixture/push.log"
expect_push Darwin notes "$dev"
git checkout -q -f sandbox
echo fix > "${mac_file%/*}/new.rs"
expect_push Darwin sandbox "exit 1"
rm "${mac_file%/*}/new.rs"
echo unrelated > notes.txt
expect_push Darwin sandbox "$dev,check macos"

# A scope script that fails must not skip the checks.
commit_file broken docs/notes.md
printf 'raise SystemExit(1)\n' > scripts/ci_scope.py
git -c user.name=Fixture -c user.email=fixture@example.invalid commit -qam broken
expect_push Darwin broken "$dev,check macos"
echo "Repository hook tests passed."
