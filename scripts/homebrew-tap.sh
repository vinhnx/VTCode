#!/usr/bin/env bash
# Homebrew tap publication for the CLI formula.
#
# This file is sourced by `scripts/release.sh`; it intentionally does not set
# shell options so the caller controls `set -euo pipefail`. Formula byte
# transformations live in `scripts/homebrew-formula.sh`; this module owns only
# checksum lookups, local commits, and tap publication.

publish_homebrew_tap() {
	local version=$1
	local x86_64_macos_sha=${2:-}
	local aarch64_macos_sha=${3:-}
	local aarch64_linux_sha=${4:-}
	local x86_64_linux_sha=${5:-}
	local formula_path="homebrew/vtcode.rb"

	# If checksums were not passed as arguments, try dist/ then GitHub release
	if [[ -z "$x86_64_macos_sha" ]]; then
		x86_64_macos_sha=$(cat "dist/vtcode-$version-x86_64-apple-darwin.sha256" 2>/dev/null | awk '{print $1}' || echo "")
	fi
	if [[ -z "$aarch64_macos_sha" ]]; then
		aarch64_macos_sha=$(cat "dist/vtcode-$version-aarch64-apple-darwin.sha256" 2>/dev/null | awk '{print $1}' || echo "")
	fi
	if [[ -z "$aarch64_linux_sha" ]]; then
		aarch64_linux_sha=$(cat "dist/vtcode-$version-aarch64-unknown-linux-gnu.sha256" 2>/dev/null | awk '{print $1}' || echo "")
	fi
	if [[ -z "$x86_64_linux_sha" ]]; then
		x86_64_linux_sha=$(cat "dist/vtcode-$version-x86_64-unknown-linux-gnu.sha256" 2>/dev/null | awk '{print $1}' || echo "")
	fi

	# Last resort: download .sha256 files from the GitHub release.
	if [[ -z "$x86_64_macos_sha" || -z "$aarch64_macos_sha" || -z "$aarch64_linux_sha" || -z "$x86_64_linux_sha" ]]; then
		print_info "Fetching checksums from GitHub release $version..."
		local sha_tmp
		sha_tmp=$(mktemp -d)
		if gh release download "$version" --dir "$sha_tmp" --pattern "*.sha256" 2>/dev/null; then
			if [[ -z "$x86_64_macos_sha" ]]; then
				x86_64_macos_sha=$(cat "$sha_tmp/vtcode-$version-x86_64-apple-darwin.sha256" 2>/dev/null | awk '{print $1}' || echo "")
			fi
			if [[ -z "$aarch64_macos_sha" ]]; then
				aarch64_macos_sha=$(cat "$sha_tmp/vtcode-$version-aarch64-apple-darwin.sha256" 2>/dev/null | awk '{print $1}' || echo "")
			fi
			if [[ -z "$aarch64_linux_sha" ]]; then
				aarch64_linux_sha=$(cat "$sha_tmp/vtcode-$version-aarch64-unknown-linux-gnu.sha256" 2>/dev/null | awk '{print $1}' || echo "")
			fi
			if [[ -z "$x86_64_linux_sha" ]]; then
				x86_64_linux_sha=$(cat "$sha_tmp/vtcode-$version-x86_64-unknown-linux-gnu.sha256" 2>/dev/null | awk '{print $1}' || echo "")
			fi
		fi
		rm -rf "$sha_tmp"
	fi

	if [[ -z "$x86_64_macos_sha" || -z "$aarch64_macos_sha" || -z "$aarch64_linux_sha" || -z "$x86_64_linux_sha" ]]; then
		print_error "Missing Homebrew target checksums, cannot publish Homebrew tap"
		return 1
	fi

	print_info "Updating local Homebrew formula at $formula_path..."
	if ! update_homebrew_formula_file "$formula_path" "$version" "$x86_64_macos_sha" "$aarch64_macos_sha" "$aarch64_linux_sha" "$x86_64_linux_sha"; then
		print_error "Failed to update local Homebrew formula"
		return 1
	fi

	if git diff --quiet -- "$formula_path"; then
		print_info "Local Homebrew formula is already up to date"
	else
		git add "$formula_path"
		if GIT_AUTHOR_NAME="vtcode-release-bot" \
			GIT_AUTHOR_EMAIL="noreply@vtcode.com" \
			GIT_COMMITTER_NAME="vtcode-release-bot" \
			GIT_COMMITTER_EMAIL="noreply@vtcode.com" \
			git commit -m "chore: update homebrew formula to $version [skip ci]"; then
			print_success "Local Homebrew formula updated and committed"
			if git push origin main --no-verify; then
				print_success "Homebrew formula commit pushed to origin"
			else
				print_warning "Failed to push Homebrew formula commit to origin"
			fi
		else
			print_warning "Failed to commit local Homebrew formula update"
		fi
	fi

	print_info "Publishing Homebrew formula to vinhnx/homebrew-tap..."

	local temp_dir
	temp_dir=$(mktemp -d 2>/dev/null || mktemp -d -t 'vtcode-homebrew')

	if ! (
		# Bash cannot read a function-local from an EXIT trap when the
		# subshell exits early, so hand the path to a plain shell variable.
		_homebrew_cleanup_dir="$temp_dir"
		trap 'rm -rf "$_homebrew_cleanup_dir"' EXIT

		local tap_token="${HOMEBREW_TAP_TOKEN:-${GITHUB_TOKEN:-}}"
		if [[ -z "$tap_token" ]]; then
			print_error "No token available for homebrew-tap. Set HOMEBREW_TAP_TOKEN or GITHUB_TOKEN."
			exit 1
		fi

		local tap_repo_url="https://x-access-token:${tap_token}@github.com/vinhnx/homebrew-tap.git"

		if ! git clone "$tap_repo_url" "$temp_dir" >/dev/null 2>&1; then
			print_error "Failed to clone vinhnx/homebrew-tap"
			exit 1
		fi

		cp "$formula_path" "$temp_dir/vtcode.rb"
		git -C "$temp_dir" add -- vtcode.rb

		if git -C "$temp_dir" diff --cached --quiet; then
			print_info "Homebrew tap formula is already up to date"
			exit 0
		fi

		if ! GIT_AUTHOR_NAME="vtcode-release-bot" \
			GIT_AUTHOR_EMAIL="noreply@vtcode.com" \
			GIT_COMMITTER_NAME="vtcode-release-bot" \
			GIT_COMMITTER_EMAIL="noreply@vtcode.com" \
			git -C "$temp_dir" commit -m "Update vtcode Homebrew packages to v$version"; then
			print_error "Failed to commit Homebrew tap update"
			exit 1
		fi

		if ! git -C "$temp_dir" push "$tap_repo_url" HEAD:main; then
			print_error "Failed to push Homebrew tap update"
			exit 1
		fi

		print_success "Published vtcode formula to vinhnx/homebrew-tap"
	); then
		return 1
	fi
}
