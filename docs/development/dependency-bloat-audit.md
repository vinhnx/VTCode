# Dependency Bloat Audit (2026-11-14)

Audit of redundant and bloated dependencies across the workspace, with the goal of keeping the
`vtcode` CLI binary and the `vtcode-desktop` binary lightweight. Follows the precedent of
[prompt-and-dependency-simplification](prompt-and-dependency-simplification.md): every verdict carries
evidence and a citation. Related policy: [ci-cd](ci-cd.md) (cargo-deny/vet gates),
`.agents/skills/crate-ops` (manifest-change procedure), `.agents/skills/evaluate-crate` (adding deps).

## Method note: Cargo.lock presence ≠ compiled

`Cargo.lock` lists *optional* dependencies that a build would never compile. Verdicts below were
derived from manifests, registry `Cargo.toml` feature tables, and `cargo tree` with the workspace's
actual feature selection — not from raw lock entries.

## Baseline (2026-11-14, macOS aarch64, local)

| Metric | Value |
| --- | --- |
| `target/release/vtcode` size | 30.1 MB (`opt-level="z"`, fat LTO, `codegen-units=1`, strip) |
| Duplicate-version groups (`cargo tree --workspace -d`) | 160 lines / ~66 unique names |
| `vtcode` dependency closure (`cargo tree -p vtcode -e normal`) | 2186 nodes |
| Binary ↔ desktop relationship | separate binaries; CLI links only `vtcode-desktop-protocol` (JSON-RPC) |

After the applied changes below: release binary **30,124,576 bytes vs 30,124,592 baseline (−16 bytes —
unchanged; fat LTO + strip had already dead-stripped everything removed here)**, closure 2186 → 2172
nodes, duplicate groups 160 → 159. The honest read: this round's value is manifest honesty, resolved
lint flags, per-crate feature correctness, and the Cargo manifest-lint check — the size-relevant items
(harmony/reqwest dual stack) are upstream-bound and listed under DEFERRED. Note `once_cell` remains in
the closure as a *transitive* dep (jsonschema→ahash, color-eyre, better-panic) — unavoidable from our
side; only our direct edges were removed.

The release profile itself is already optimal (see `decisions.md` 2026-10-09/2026-08-06: `codegen-units=1`
for fat LTO gave −17%, `opt-level="z"` took 61 MB → 34 MB, cold start 1.16 s → 0.29–0.65 s). Do not
re-tune profiles without re-measuring; this audit targets the dependency graph instead.

## Applied changes (this audit)

1. **Manifest centralization** (`6b7ed4ae7`): root path+version internals migrated to
   `workspace = true`; inline version bypasses aligned (`smallvec`, `zip`, `axum` in vtcode-auth,
   `arc-swap` in vtcode-core/vtcode-mcp, `async-stream` + `colorchoice` centralized, root dev `rand`
   0.9 → workspace 0.10); root `axum` made optional behind `anthropic-api`; `tokio-util`/`compat`
   dropped (only `CancellationToken` used); `itertools` removed (one call site inlined).
2. **Unused deps removed**: `flate2` + `zip` from vtcode-core (skill packaging lives in
   vtcode-skills, which declares its own `zip`; verified via `rg` + Cargo's built-in
   `unused_dependencies` manifest lint).
3. **tokio "full" trimmed** (`6c1d696ce`): workspace entry is bare `tokio = "1.52"`; every
   workspace-inherited consumer declares its real feature subset (crate-ops rule). Lock drops
   tokio's `parking_lot 0.12.5` dep line. Compile-time win; LTO already dead-stripped most of it.
4. **once_cell removed** (`0749f9868`): 40 files migrated to `std::sync::LazyLock`/`OnceLock`
   (MSRV 1.100; std types stable since 1.80; 262 files already used the std convention).
   once_cell dropped from `[workspace.dependencies]` + 6 crate manifests.
5. **Cargo 1.100 manifest-lint gate**: `unused_dependencies = "warn"` in root `Cargo.toml`, surfaced
   by the existing `clippy --all-targets --all-features` step in `check-dev.sh` and `scripts/check.sh`
   (plain `cargo check` without `--all-targets` does not reliably show it). This replaced the earlier
   `cargo-machete` external gate (retired 2026-11-17 as a regex-based, less accurate duplicate).
6. **Exec layer consolidated on tokio::process** (`8095f910e`): `exec/async_command.rs` replaced
   async-process with tokio::process + safe `process_group(0)`; timeout/cancellation kills now
   target the whole process group via vtcode-bash-runner's `kill_process_group_by_pid` (DRY reuse),
   fixing the grandchild-survival limitation the old doc comment documented. The
   `Arc<Mutex<Child>>` deadlock workaround disappeared. Also fixed a latent bash-runner bug:
   `kill_process_group_by_pid_with_signal` treated ESRCH as success via `ErrorKind::NotFound`,
   which Rust does not produce on macOS; it now matches `Errno::ESRCH` directly.
7. **agent-client-protocol 2.0.0 → 3.6.0** (`dcef0d1a3`): the CLI binary no longer compiles
   async-process/async-io at all (optional behind ACP's `process` feature since 3.0; we enable
   only `stdio` + `schemars`). Closure 2172 → 2140 nodes. Protocol change absorbed: upstream
   removed env-var auth methods from the schema, so ACP advertisement now covers the two OAuth
   agent methods + terminal login; vtcode's own env-var/API-key configuration is unaffected.
   The remaining smol slice is `blocking` via the `stdio` feature (see DEFERRED).

## KEEP verdicts (verified, not bloat)

| Dependency | Why it stays |
| --- | --- |
| `tree-sitter` + `tree-sitter-bash` (vtcode-safety, unconditional) | Load-bearing for shell-command safety parsing; prior audit verdict (2026-11-12) reaffirmed. |
| `syntect` (`default-fancy`, ~250 grammars) | Product surface: markdown code blocks, diff/log highlighting; grammars are embedded dump data. Trimming needs a custom dump — not worth the maintenance. |
| `terminal_size` (vtcode-core) | Used in non-TUI code paths that must work without the optional `crossterm`. |
| `humantime` (2 sites) | Real API (`parse_duration`, `format_rfc3339_seconds`); std has no equivalent; crate is tiny and dep-free. |
| `glob` (vtcode-core) | Distinct API from `ignore` (Pattern/MatchOptions semantics); replacement is non-trivial. |
| `iana-time-zone` (vtcode-mcp) | Direct usage (`get_timezone()`); depending on chrono's transitive would be unsound. |
| `rmcp` client+server, `axum`/webmcp stack | Product surface (MCP client, WebMCP server, desktop-server mode). |
| `openai-harmony` | Only codec for OpenAI gpt-oss harmony encoding; `default = []` so its deps (clap, bstr, reqwest 0.12 blocking, fancy-regex 0.13) are mandatory upstream. The unused `image` dependency is removed in `patches/openai-harmony`. |
| `mimalloc` / `tikv-jemallocator` | Allocator design (mutually exclusive cargo features) — the reason `unused_dependencies` stays `warn`, not `deny`. |
| `[patch.crates-io]` vendored patches | Intentional, each with `patches/<crate>/PATCH.md` rationale. |

## DEFERRED — upstream-bound, with revisit triggers

| Item | Blocker | Revisit trigger |
| --- | --- | --- |
| reqwest 0.12 + 0.13 dual stack in the CLI binary | `openai-harmony` 0.0.8 (newest) pins reqwest ^0.12.5; rmcp 3.9 + rig 0.40 require 0.13. The `rmcp-reqwest` alias in vtcode-mcp is load-bearing (type-level, not a hygiene bug). | openai-harmony release with reqwest 0.13 → migrate workspace 0.12 → 0.13 (~30 sites), drop the alias. |
| `ratatui-cheese` re-enables ratatui default features via unification (calendar widget → duplicate `time` crate, `ratatui-macros`, `underline-color`) | cheese's own manifest requests plain `ratatui = "0.30"` with defaults; feature unification takes the union, so `default-features = false` on *our* edge is a no-op (verified: the flag was applied and reverted as ineffective). Load-bearing dep (13 files: input/help/theme/spinner), so vendoring a fork is disproportionate. Note: `time` stays compiled regardless via the mac-notification-sys patch and syntect→plist. | ratatui-cheese sets `default-features = false` upstream, or a `cargo bloat` run shows the calendar+macros chain is material. |
| fancy-regex ×3 (0.13 harmony / 0.16 syntect / 0.19 jsonschema), tokio-tungstenite 0.29+0.30 (axum ws / vtcode-llm), toml_edit 0.22+0.25, base64 0.22+0.23, dirs ×3, hashbrown ×5 (desktop) | transitive pins of always-on product deps | parent-crate bumps; `deny.toml` `multiple-versions = "warn"` tracks drift. |
| desktop gpui-fork duplicates (gpui-pre-reqwest 0.12.15, dirs 5/6, rand 0.8, toml 0.8, serde-saphyr 1.3) | `patches/gpui-pre-macos` fork | gpui-pre fork update; desktop-only, no CLI impact. |
| agent-client-protocol 3.6.0 → 5.x | 5.0.0 restructures the SDK: v1/v2 versioned modules (`schema::v1` → `v1::schema`), version-neutral `Builder`, `SessionSetup`, request handles typed by protocol version. Empirically 24 structural errors vs 12 mechanical ones for 3.6.0. Our 3.6.0 landing (`dcef0d1a3`) already removed async-process/async-io from the CLI binary — the remaining smol slice is `blocking` (+ async-channel/async-task) pulled by ACP's `stdio` feature for the native Stdio transport. | Dedicated migration onto the settled 5.x surface; check whether 5.x's transport story allows dropping `blocking` too (custom byte-stream adapter instead of the native Stdio adapter). |

## Known manifest-lint expectations

- cargo ≥1.100 emits an "unused dependency mimalloc" warning when the check-dev clippy run uses
  `--all-features`: with `profiling` + `allocator-jemalloc` both on, both allocators
  are cfg'd out. Documented in `.vtcode/memory/gotchas.md` (2026-11-14); keep
  `unused_dependencies = "warn"`.
- The previous "unused workspace deps vtcode-acp/vtcode-eval/vtcode-webmcp" warnings are resolved by
  the `workspace = true` migration (the crates are real dependencies; the lints flagged
  workspace-entry entries that nothing inherited from).

## Re-audit (2026-12-10): all-binaries size pass

Trigger: reported 40 MB macOS x86_64 CLI binary. Scope widened to every shipped
binary (CLI on macOS/Linux/Windows paths, desktop app + bundle helper).
`xtask` and fuzz targets are dev-only (`publish = false` / excluded workspace)
and stay non-targets.

### Measured baseline (this machine, arm64 host unless noted)

| Artifact | Profile | Bytes |
| --- | --- | --- |
| CLI arm64, ship (`release`, fat LTO, auditable) | `release` | 31,160,832 (Nov: 30,124,576; +3.4%) |
| CLI arm64, stripped copy of unstripped build | `release-fast` | ~56 MB |
| CLI x86_64 unstripped (cross) | `release-fast` | 117,611,056 |
| CLI x86_64 stripped copy | `release-fast` | ~67 MB (x86 code +36% `__text` vs arm64) |
| Desktop arm64 unstripped / stripped copy | `release-fast` | 49,499,376 / ~25 MB |

Reading: arm64 ship size is essentially flat since November. The reported
~40 MB x86_64 figure is the arch effect (larger x86 code) on fat LTO; thin-LTO
stripped ratio 67/56 applied to the fat arm64 byte count estimates ~37 MB.
Growth since November is organic (closure 2172 → 2218 nodes, external ACP
client, cache features) plus the deliberate post-quantum provider change.
`aws-lc-sys` static library measures 3.3 MB before dead-strip (linked subset
smaller); `ring` core library is 470 KB but both stay: `ring` is a direct
auth-encryption dependency, `aws-lc-rs` is the documented PQ choice
(`prefer-post-quantum`, commits `c8b2b02bd`/`b7fe0a188`). Do not revert
either for size without a security decision.

### Cleared suspects (probed, with false-warning guards)

Every candidate below was checked for real call sites, cfg-gated callers,
test/example-only use, optional-feature enablement, and CI feature legs
(`clippy --all-features`, desktop gate, `docs.rs all-features`) before its
verdict. Apparent-but-false leads found and rejected this round include
`tokio/test-util` (dev-dependency only) and format-trimming `image`
(clipboard `image::open` accepted user files in any format; that code is gone, see the 2026-12-27 update).

| Dependency | Verdict |
| --- | --- |
| `syntect` (`default-fancy`) | KEEP. Embedded newlines packdump is 360 KB; themes 5 KB. Not a size driver. |
| `tiktoken` (cl100k only) | KEEP. Compressed vocab is 364 KB. |
| `rig` / `rig-core` | KEEP. Request/response types used in `vtcode-llm` builders. |
| `jsonschema` | KEEP. Tool-argument validation in `vtcode-core` + MCP. |
| `rmcp` (client+server) | KEEP. MCP product surface; unification means per-crate feature trims save nothing in the CLI graph. |
| `image` jpeg/png/gif/webp | KEEP these four. The other formats came from `openai-harmony` and `arboard` defaults and are now off (2026-12-27 update). |
| `better-panic` + `human-panic` + `color-eyre` | KEEP all three; each has call sites in `vtcode-ui` panic hook. |
| `rusqlite` (`bundled`, optional) | KEEP. Behind `vtcode-core/sqlite`, enabled by no shipped edge; zero linked cost today. |
| `walkdir` (vtcode-memory) | KEEP. Two real call sites; swapping to `ignore` would heavyen the published crate for ~0 linked saving. |
| `notify` 9, `dirs` 7, `nix` 0.32, `lru` 0.19 pins | Already unified on our side; lock duplicates (140 groups) are transitive/deferred, not direct pins. |
| Test-only crates in `[dependencies]` | None (section-aware manifest scan). |

### Fixes landed with this re-audit

1. **Desktop `-dead_strip` parity** (`scripts/package-desktop-macos.sh`):
   packaging now sets `CARGO_TARGET_{X86_64,AARCH64}_APPLE_DARWIN_RUSTFLAGS`
   with `-Wl,-dead_strip` (append-preserving, plus folds caller `RUSTFLAGS`
   into the target variables so Cargo precedence cannot drop it), mirroring
   `release.sh`. Previously CI bundles and clean checkouts relied on the
   gitignored `.cargo/config.toml`. Regression tests in
   `scripts/tests/test_package_desktop_macos.sh` (19 PASS).
2. **Indexer debug-helper cfg bug** (`vtcode-indexer/src/lib.rs`): a
   `#[cfg(debug_assertions)]` helper was called from `debug_assert!`, which
   still type-checks its arguments with assertions off, so any
   assertions-off build failed with E0599. Helper is now ungated (dead-code
   elimination removes it where unused). Sibling sites audited: callers in
   runloop are cfg-gated correctly; the checkpoint helper is test-only.
   Consequence: release `debug-assertions`/`overflow-checks` are load-bearing
   policy, not mere preference — code currently assumes them.

### Deferred (unchanged, upstream-bound)

Dual `reqwest` 0.12/0.13 (harmony pins 0.12), `ratatui-cheese` feature
re-unification, gpui-fork desktop duplicates, transitive duplicate groups.
The agent-client-protocol 5.x migration listed as deferred in November has
since landed (5.5.1 in lock); remaining smol/`blocking` slice unchanged.

## Re-audit (2026-12-12): volume, not count

Trigger: Dmitrii Aleksandrov, ["The More Dependencies, the
Better"](https://home.expurple.me/posts/the-more-dependencies-the-better/)
(2026-12-10). Thesis: the number of distinct packages and the depth of the
tree are the wrong bloat/supply-chain metrics. The bloat metric is total
compiled code volume (lines/bytes actually built into the artifact); the
supply-chain metric is the number of distinct maintainers actually trusted.
Small optional-feature crates are how Rust avoids compiling unneeded code —
a larger crate count with trimmed features can be strictly less code than
one monolith with everything on.

Re-measured baseline (same unique-node method throughout: `cargo tree -e
normal --prefix none | sort -u`): lockfile 1,308 packages / 1,114 unique
names / 137 duplicate-name groups (194 extra packages, overwhelmingly
transitive upstream pins plus Windows-only `windows-*` families that never
compile on macOS). Duplicate groups we own were already centralized in the
November round; the remaining ones are upstream-bound (DEFERRED above).

### Applied: `rmcp` defaults off

Workspace `rmcp` was the plain string `"3.9.0"` (resolves to 3.13.0 in the
lock), so every consumer inherited default features
`base64 + chrono + macros + server` whether it used them or not. Measured
consumer reality: `vtcode-webmcp` enables `server + macros +
transport-streamable-http-server + transport-io` explicitly (its
`#[tool_router]`/`#[tool_handler]` in `remote_mcp/mod.rs` are the only macro uses in the workspace);
`vtcode-mcp` enables only client + child-process/streamable-http-client
transports; `vtcode-utility-tool-specs` uses only `rmcp::model::Tool`,
and `model` is unconditional in rmcp's `lib.rs`. The workspace entry is now
`rmcp = { version = "3.9.0", default-features = false }` with a comment in
root `Cargo.toml`; no consumer manifest changed.

| Graph (isolated) | Before | After |
| --- | --- | --- |
| `vtcode-mcp` closure | 375 | 362 (−13: server/macros-only edges leave) |
| `vtcode-utility-tool-specs` + `mcp` | 239 | 224 (−15; `pastey`/`rmcp-macros` gone) |
| `vtcode-webmcp` closure | 299 | 299 (unchanged — declares server/macros itself) |
| `vtcode` CLI binary closure | 837 | 837 (unchanged — webmcp still enables server in the union; honest no-op for the shipped binary) |

Lockfile effect: two dependency edges removed (`rmcp → chrono`,
`schemars → chrono` for the instance rmcp enabled), zero packages removed.
The win is per-crate/published-consumer volume and compile time, not
shipped-binary bytes — the shipped binary already linked the server code
for webmcp. Gates: isolated `cargo check --locked` (default and
`--all-features`) pass for all three consumers; clippy `--all-targets
--all-features` clean; nextest 181 passed / 1 skipped across the three
crates; `cargo publish --dry-run --allow-dirty` passes for all three
packages (needs `CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE=allow` because
the internal `vtcode-commons` 0.189.2 requirement trips the min-publish-age
policy — pre-existing, unrelated to this change). Root `vtcode` publish
dry-run currently fails pre-existing and unrelated
to this change: root `src/` uses `vtcode_ui::tui::queue`, which published
`vtcode-ui` 0.189.2 does not contain (no `tui/queue.rs` in the registry
copy), so the packaged verification build cannot resolve it; in-tree
`cargo check -p vtcode` passes.

### Probed and rejected this round

| Candidate | Verdict |
| --- | --- |
| `arboard` `default-features = false` (drop `image-data`) | REJECT, reversed on 2026-12-27 because the image paste code is gone. `vtcode-ui` clipboard paste calls `Clipboard::get_image()` (`session/clipboard_image.rs:340`), which is gated by `image-data`. Trimming would break a product path for zero shipped saving (`image` is already a direct dep of the same crates). |
| Feature-gate `vtcode-commons` `http`/`tokens` (drop `reqwest`/`tiktoken` for minimal consumers) | REJECT for now. `http` is used by core, llm, config, auth, a2a, mcp, and root; `http_body` by core, llm, auth, a2a, and root; `tokens` by core, llm, and root — the shipped binary's union enables all three regardless, so unification makes the shipped saving exactly zero while churning every manifest. Revisit only if a genuinely HTTP-free consumer of commons appears. |
| `axum` defaults (`form`, `query`, `matched-path`, `original-uri`, `tower-log`) off | DEFER. Consumers declare only partial subsets (`json`/`macros`, `ws`) and still rely on defaults elsewhere (`vtcode-auth` uses the `Query` extractor at `oauth_server.rs:280` and needs `http1`/`tokio` for `axum::serve` at `:187`); trimming is per-consumer archaeology across six manifests for code the shipped binary already dead-strips. Revisit if the axum surface grows. |

## Update (2026-12-27): `image` formats

The workspace asks `image` for JPEG, PNG, GIF, and WebP, but the CLI binary was built with every format. Cargo merges
features across the build, and two dependencies turned the rest on:

- `openai-harmony` depends on `image` with default features and never uses it. `patches/openai-harmony` removes it.
- `arboard` enables TIFF through its default `image-data` feature. Its only user, image paste in `vtcode-ui`, was removed
  in `9bd28f461`, so the workspace now sets `default-features = false`.

Measured on macOS arm64, stripped release build: 32,811,528 to 32,147,192 bytes (-664 KB, 2.0%).

The desktop app still builds every format, because `gpui` needs them. Check the CLI with
`cargo tree --locked -e features -p vtcode -i image --depth 1`.

## Ongoing policy

- Cargo's built-in `unused_dependencies` manifest lint is the sole unused-dependency check. It is
  `warn`-level (the root allocator design prevents `deny`, see root `Cargo.toml`) and surfaces in the
  `clippy --all-targets --all-features` gate (plain `cargo check` lacks `--all-targets`). Before
  removing a flagged dep, verify the call site with `rg`; if it is feature-gated, declare the dep
  `optional = true` with `dep:<name>` on that feature instead of deleting it (gotchas #2, #11). No
  `ignored` allowlist exists — the built-in lint cannot be silenced per-manifest, which is why the
  regex-based `cargo-machete` gate was retired.
- Adding a dependency goes through `evaluate-crate` (redundancy check is step 1 there).
- Manifest edits go through `crate-ops`: isolated `cargo check --locked -p <crate>` per touched
  crate — workspace-wide builds mask missing features via unification (observed twice in this
  audit: `tokio::join!` needed an explicit `macros` edge; vtcode-safety needed `process`).
- Supply-chain policy (grounded in Kerkour, ["Securing Rust's supply chain with an extended
  standard library"](https://kerkour.com/rust-supply-chain-security-stdx), 2026-11-11, and
  Aleksandrov, ["The More Dependencies, the Better"](https://home.expurple.me/posts/the-more-dependencies-the-better/),
  2026-12-10): the metrics are compiled code volume and distinct trusted maintainers, not crate
  count — prefer std where it is equivalent (e.g. root `main.rs` already uses
  `std::thread::available_parallelism()`), prefer small optional-feature crates over hand-rolling
  a monolith, and keep workspace entries `default-features = false` with consumers declaring their
  real feature subsets (the `rmcp` entry is the model; the bare `tokio` entry works the same
  way only because tokio's own defaults are empty); verify a crate's exact
  name/source against typosquatting before adding it. Git sources are fail-closed in `deny.toml`
  (`unknown-git = "deny"`) so an unreviewed URL cannot enter the graph silently. The registry's
  published bytes can diverge from the source repo, so `cargo-vet` provenance + committed
  `Cargo.lock` + `--locked` are the integrity boundary; the shipped agent carries the same rule
  in `RUNTIME_GUIDANCE_SECTION`.
