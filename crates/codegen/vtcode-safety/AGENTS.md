<!-- markdownlint-disable MD013 -->
# vtcode-safety

[Root AGENTS.md](../../../AGENTS.md) | Command safety detection, execution policies, and sandboxing (Layer 1, depends on vtcode-commons).

## Rules

- `SandboxPermissions::resolve_request` is the canonical mode/additional/justification validation boundary; `derive_mcp_sandbox_policy` rejects overrides it cannot safely represent. MCP's command-only wrapper rejects workspace-write policies because it cannot enforce their timeout.
- Keep the vtcode-core re-export facades (`command_safety/mod.rs`, `exec_policy/mod.rs`, `sandboxing/mod.rs`) in sync with this crate.
- Parsing must fail closed: malformed or unresolved scripts, `find` expansion, and cache hits in `parse_bash_tree` (which must recompute `has_error`) all reject or require approval rather than pass.
- Keep hard rejection (`command_might_be_dangerous`) separate from inline-code admission (`command_requires_approval`), and let interpreter `-c`/`-e` forms run only under enforceable sandbox policy or explicit approval.
- Any check that reads command words by position must also hold for `without_vanishing_words` (`git ${X} push` can run `git push`); dangerous-command checks use `other_readings`, which also drops quotes (`'rm' -rf`).
- `shell_parser` must extract nested commands from loops/conditionals, stay quote-aware, and never blind-skip a heredoc opener line, because the suffix after the delimiter is live shell. Keep every non-redirection child as a word: a dropped node kind (a bare number) shifts operands and hides the wrapped program.
- Sandboxed pipe/PTY and MCP stdio launches rebuild allowlisted env vars after overrides, and macOS unenforceable hostname policies and Windows restrictions fail closed.
- Mounted-target `rm` approval reads the shell script text as well as argv, unwraps program runners (`env`, `sudo`, `exec`, ...), and requires approval for every recursive `rm` on hosts without a mount table.
- `shell_parser/live_text.rs` is the only reader of quotes, comments, and heredocs for the preflight scans. Where shells differ, add a rule to `Reading`, not a guess: a script is safe only if it is safe in every one of `readings`. Text that no reading can follow is `Ambiguous`, so everything after it counts as live.
- Do not trust the grammar alone: it accepts scripts that it misreads. Use `BashTree::has_error`, which compares its operators with `live_text`, and never tree-sitter's own error flag.
- Check a new quoting rule in real shells (bash 3.2, bash 5, zsh, dash) before you encode it, and add the script to `command_safety/shell_text_tests.rs`.
- Zero-token execution-policy rules and trusted amendments never match and are rejected at insertion/load; keep ordered matching and atomic reloads.
- `rules_layers` resolves user `.rules` from the canonical config dir plus legacy `~/.vtcode`; keep both roots so unmigrated installs still load rules.
- `classify_git_subcommand` is the single decision home for guarded git subcommands, and only destructive modes are preflight-blocked.

## Gotchas

- Linux sandbox code never compiles on macOS, so every `unsafe` block there needs its own `// SAFETY:` comment plus a `#[allow(unsafe_code, reason = ...)]`, and seccomp `syscall_number` mappings must stay in sync with `BLOCKED_SYSCALLS`. Never delete items as "unused" on a macOS-only signal (`SeccompProfile` accessors, `PathBuf` test imports): gate them `#[cfg(target_os = "linux")]` and verify with a real Linux check.
- Windows-only `command_safety` DB builders are never compiled by Linux CI, so cross-check them with `cargo check --target x86_64-pc-windows-msvc`.
- `split_shell_segments` rejects `\;` even though bash reads it literally: PowerShell uses `^` to escape, so `\;` hides `;` command chaining from this host-agnostic validator.
- Keep `exec_policy_command_validation` fuzzing and traversal/symlink regressions aligned with containment or validation changes.

Details: [maintainer notes](../../../docs/development/maintainer-notes/vtcode-safety.md) — read the section for the subsystem you change before editing it.
