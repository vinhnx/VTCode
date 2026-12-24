# Pull Request

## Description

Please include a summary of the changes and the issue that this PR addresses. Include relevant motivation and context.
List any dependencies that are required for this change.

Fixes # (issue number)

## Type of Change

Please delete options that are not relevant.

- [ ] Bug fix (non-breaking change which fixes an issue)
- [ ] New feature (non-breaking change which adds functionality)
- [ ] Breaking change (fix or feature that would cause existing functionality to not work as expected)
- [ ] This change requires a documentation update

## Scope Check

New third-party provider documentation and example configurations are **out of scope**: the project no longer accepts
per-vendor MCP setup guides, `docs/examples/*-mcp.toml` files, docs-map entries for third-party MCP servers, or
docs-only LLM/custom-provider guides under `docs/providers/`. Vendor-authored documentation is treated as promotional
and is closed without merge. See the
[out of scope contributions](https://github.com/vinhnx/VTCode/blob/main/docs/CONTRIBUTING.md#out-of-scope-contributions)
policy for details and for the existing provider docs that remain maintained.

- [ ] This PR does not add documentation or example config for a new third-party MCP or LLM/custom provider
- [ ] I ran `./scripts/check-dev.sh` and the provider-docs gate (`scripts/check_mcp_provider_docs.py`) passes
- [ ] I have read the [contributing guidelines](https://github.com/vinhnx/VTCode/blob/main/docs/CONTRIBUTING.md)

## How Has This Been Tested?

Please describe the tests that you ran to verify your changes. Provide instructions so others can reproduce. Include any
relevant details for your test configuration.

- [ ] Rust tests: `cargo test`
- [ ] Linting: `cargo clippy`
- [ ] Formatting: `cargo fmt`
- [ ] Build: `cargo build`
- [ ] Dependency audit: `./scripts/check.sh deny` (required when `Cargo.toml`/`Cargo.lock` changed)

**Test Configuration**:

- Rust version:
- Operating system:
- Toolchain:

## Checklist

- [ ] My code follows the style guidelines of this project (Rust conventions, naming, etc.)
- [ ] I have performed a self-review of my code
- [ ] I have commented my code, particularly in hard-to-understand areas
- [ ] I have made corresponding changes to the documentation
- [ ] My changes generate no new warnings
- [ ] I have added tests that prove my fix is effective or that my feature works
- [ ] New and existing unit tests pass locally with my changes (`cargo test`)
- [ ] I have run `cargo clippy` and addressed any issues
- [ ] I have run `cargo fmt` to ensure proper formatting
- [ ] Any dependent changes have been merged and published in downstream modules
- [ ] I have updated the `CHANGELOG.md` if this change affects the user-facing behavior
- [ ] I have checked my code and corrected any misspellings

## Additional Context

Add any other context or screenshots about the pull request here.
