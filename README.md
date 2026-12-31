<!-- markdownlint-disable-next-line MD041 -->
<div align="center">

<img src="./resources/logo/vt_code_adaptive.svg" alt="VT Code" width="600" />

<p>
  <sub>An open-source coding agent for the terminal TUI and native macOS app, powered by a shared runloop.</sub>
</p>

[![Rust](https://img.shields.io/badge/rust-1.100.1%2B-D99A4E?style=flat-square&logo=rust&logoColor=white)](https://github.com/vinhnx/vtcode)
[![License](https://img.shields.io/badge/License-MIT_OR_Apache--2.0-BFB38F?style=flat-square)](#license)
[![GitHub release](https://img.shields.io/github/release/vinhnx/vtcode.svg)](https://github.com/vinhnx/vtcode/releases)
[![Ask DeepWiki](https://img.shields.io/badge/Ask_DeepWiki-007ec6?style=flat-square)](https://deepwiki.com/vinhnx/vtcode)
[![Desktop: macOS 15+](https://img.shields.io/badge/Desktop-macOS_15%2B-383B73?style=flat-square&logo=apple)](#desktop-app)
[![Desktop: Apple Silicon cask](https://img.shields.io/badge/Desktop-Apple_Silicon_cask-30363D?style=flat-square)](#desktop-app)

</div>

<!-- markdownlint-disable MD033 -->
<table align="center" border="0" cellpadding="8" cellspacing="0">
  <tr>
    <td align="center" valign="top">
      <a href="https://raw.githubusercontent.com/vinhnx/vtcode/main/resources/videos/vtcode-mac-film.mp4">
        <img src="./resources/screenshots/vtcode-mac-film-poster.png" width="480"
          alt="Watch VT Code Desktop run an agent coding task" loading="lazy" />
      </a>
      <br />
      <sub>Desktop app</sub>
    </td>
    <td align="center" valign="top">
      <a href="https://raw.githubusercontent.com/vinhnx/vtcode/main/resources/videos/vtcode-cli-film.mp4">
        <img src="./resources/screenshots/vtcode-cli-film-poster.png" width="480"
          alt="Watch VT Code terminal TUI run an agent coding task" loading="lazy" />
      </a>
      <br />
      <sub>Terminal TUI</sub>
    </td>
  </tr>
</table>
<!-- markdownlint-enable MD033 -->

**Jump to:** [Quick start](#quick-start) · [Usage](#usage) ·
[Evaluation results](#evaluation-results) · [Desktop app](#desktop-app) ·
[Documentation](#documentation) · [Development](#development) ·
[Contributing](#contributing) · [Security](#security) ·
[Community](#community) · [Support](#support-vt-code) · [License](#license)

## Overview

Use VT Code in either the terminal TUI or native macOS app. Both interfaces share
the same runloop, provider configuration, tool policy, and session store, so you
can start a task in one and continue it in the other. VT Code is available under
**MIT OR Apache-2.0**; see [License](#license).

The default profile includes six tools: `apply_patch`, `exec_command`,
`write_stdin`, `search_tools`, `record_decision`, and `message_user`. The
advanced profile adds `code_search` and web tools. Use `search_tools` to find
optional tools and capabilities, including skills, MCP servers, subagents, and
planning. See [Tool Specifications](./docs/tools/tool_specs.md).

<!-- markdownlint-disable MD060 -- compact table; keep pipes unpadded -->

| At a glance | What you get |
| ----------- | ------------ |
| **Edit safely** | Review proposed `apply_patch` diffs before committing; sandbox and approval policies govern shell access. |
| **Run headlessly** | Use `vtcode exec` to run the full tool loop, or `vtcode ask` for answers without tools. |
| **Resume and revert** | `vtcode continue` resumes the last session; `vtcode revert --turn <N>` rolls back to a snapshot. |
| **Extend on demand** | Load skills, MCP servers, subagents, plugins, and planning when a task needs them. |
| **Configure providers** | Use hosted or local providers. Add credentials with `vtcode secret add <provider>`; they stay in secure storage, not `vtcode.toml`. |

<!-- markdownlint-enable MD060 -->

## Quick start

Install VT Code, configure a provider, and run your first task on macOS, Linux,
or Windows/WSL. For installation methods, upgrades, and platform details, see the
[installation guide](./docs/installation/README.md).

### 1. Install

Choose an install method:

| Method | Command |
| ------ | ------- |
| Installer script (macOS/Linux/WSL) | `curl -fsSL https://raw.githubusercontent.com/vinhnx/vtcode/main/scripts/install.sh \| bash` |
| Homebrew (macOS/Linux) | `brew install vinhnx/tap/vtcode` |
| Cargo (any platform) | `cargo install vtcode` |
| Windows PowerShell | `irm https://raw.githubusercontent.com/vinhnx/vtcode/main/scripts/install.ps1 \| iex` |

Review the [installer script](https://github.com/vinhnx/vtcode/blob/main/scripts/install.sh)
before running it. After installation, verify with `vtcode --version`. If your
shell cannot find `vtcode`, reopen it to refresh `PATH`. Windows builds are
best-effort and may lag behind macOS and Linux. Install optional search tools
with `vtcode dependencies install search-tools`. For the Desktop app, see
[Desktop app](#desktop-app).

### 2. Configure

In your project directory, initialize VT Code and add a provider credential.
`vtcode init` preserves existing files unless you pass `--force`:

```bash
cd path/to/your/project
vtcode init    # scaffolds vtcode.toml, .vtcodegitignore, .vtcode/README.md, AGENTS.md
vtcode secret add openai
```

Replace `openai` with your provider. Credentials are stored securely, not in
`vtcode.toml`. For subscription or SSO options, see
[getting started](./docs/user-guide/getting-started.md),
[provider guides](./docs/providers/provider_guides.md), and
[OAuth](./docs/guides/oauth-authentication.md).

> **Caution:** Keep API keys out of git and `vtcode.toml`, and never commit a workspace `.env` file.

### 3. Run

```bash
vtcode
```

Give VT Code one focused task in the TUI, then review the diff and test results
before committing. For headless runs and trust levels, see [Usage](#usage).

## Usage

Core commands; see the [command reference](./docs/user-guide/commands.md) for
the full list:

| Goal | Command |
| ---- | ------- |
| Start the TUI | `vtcode` |
| Ask without tools | `vtcode ask "explain Rc vs Arc"` |
| Run a task headlessly | `vtcode exec "refactor main.rs"` |
| Review pending changes | `vtcode review` |
| Resume the last session | `vtcode continue` |
| Roll back to a snapshot | `vtcode revert --turn <N>` |
| Inspect a run log | `vtcode trajectory` |
| Run an eval suite | `vtcode eval --suite <file>` (shorthand for `vtcode exec eval`) |

### Trust levels

- **`ask`** answers questions without invoking tools.
- **`review`** inspects uncommitted changes without running the agent loop.
- **`exec`** runs the full tool loop and requires workspace trust. Trust must
  be pre-granted, granted and persisted with `VTCODE_TRUST_WORKSPACE=full-auto`,
  or approved at an interactive prompt. Without a grant, `exec` fails closed.
  Set `VTCODE_TRUST_WORKSPACE=deny` to refuse and abort without prompting; use
  it in CI.

For larger tasks, begin with a read-only command and review each turn's diff
before committing. See
[interactive mode](./docs/user-guide/interactive-mode.md),
[exec mode](./docs/user-guide/exec-mode.md), and
[full automation](./docs/guides/full-automation.md).

## Evaluation results

These are dated baseline results, not scores for the current release. They were
measured on 2026-12-13 with VT Code 0.190.0, `meta` / `muse-ember-1.1`, a debug
build, and the repository's full-auto config. Each suite ran autonomously in an
isolated worktree. A task counted as passed only after environment probes and
process grading; the agent's own report did not count.

<!-- markdownlint-disable MD060 -- compact table; keep pipes unpadded -->

| Suite | pass@3 | pass^3 | Passed | Known cost |
| ----- | ------ | ------ | ------ | ---------- |
| `smoke-workspace-basics` (post-fix) | 1.000 | 1.000 | 12/12 | $0.0755 |
| `skill-trigger-basics` (post-fix) | 1.000 | 1.000 | 9/9 | $0.0725 |

<!-- markdownlint-enable MD060 -->

Harness fixes raised smoke from 11/12 to 12/12 and skill-trigger from 3/9 to
9/9. The eval guide explains the diagnosis and provides task-level results and
caveats:
[Measured results](./docs/guides/eval.md#measured-results).

The agent-loop comparison on 2026-12-26 used the same model on an unreleased
build. It covered 20 small coding tasks with three attempts each, graded by
hidden checks:

| Build | Passed | Passed and reported `success` | Cost |
| ----- | ------ | ----------------------------- | ---- |
| Before the fixes | 28/60 | 5/60 | $0.60 (+1 unpriced) |
| After the fixes | 59/60 | 57/60 | $1.27 |

The fixes were developed against these same tasks, so this comparison measures
performance on them—not general coding ability. See the eval guide for
failures and caveats:
[Agent-loop comparison](./docs/guides/eval.md#agent-loop-comparison).

### DeepSWE

![DeepSWE on 12 tasks: 0.195.3 solved 10 for $2.12, the unreleased build solved 11 for $1.14](./docs/benchmarks/assets/deepswe-comparison.svg)

Run on 2026-12-30 and 2026-12-31 with DeepSeek-V4.1-Flash at low effort. The
unreleased build has looser headless limits.

| Build | Solved | Cost | Uncached input tokens | Turns | Read commands |
| ----- | ------ | ---- | --------------------- | ----- | ------------- |
| 0.195.3 | 10/12 | $2.12 | 10.83M | 845 | 1,129 |
| Unreleased | 11/12 | $1.14 | 3.63M | 629 | 503 |

Each task ran once per build, so one more solved task is not evidence of a better
solve rate. No other model was tested, and the build lacks fixes made after the
run. This is not a leaderboard score.

<details>
<summary>Results for each task</summary>

"Reported" is the outcome that VT Code gave for its own run.

| Task | 0.195.3 | Reported | Turns | Cost | Unreleased | Reported | Turns | Cost |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `numba-stencil-boundary-modes` | solved | failed | 80 | $0.212 | solved | success | 57 | $0.086 |
| `fastapi-implicit-head-options` | solved | success | 49 | $0.130 | solved | success | 62 | $0.099 |
| `psd-tools-blend-range-api` | solved | success | 35 | $0.073 | solved | success | 54 | $0.071 |
| `vitest-duration-sharding` | solved | loop detected | 89 | $0.265 | solved | success | 69 | $0.108 |
| `eicrud-keyset-pagination-cursor` | solved | success | 98 | $0.250 | solved | success | 56 | $0.093 |
| `task-task-graph-export` | solved | success | 95 | $0.217 | solved | error | 42 | $0.098 |
| `wasmi-trap-coredumps` | **not solved** | turn limit | 100 | $0.298 | solved | success | 68 | $0.219 |
| `mobly-grouped-test-barriers` | solved | success | 57 | $0.160 | solved | success | 24 | $0.046 |
| `mnamer-daemon-watch-lifecycle` | solved | success | 39 | $0.085 | solved | success | 29 | $0.069 |
| `cliffy-config-file-parsing` | **not solved** | turn limit | 100 | $0.232 | solved | failed | 83 | $0.133 |
| `igel-persist-feature-schema` | solved | success | 68 | $0.156 | **not solved** | success | 57 | $0.074 |
| `ytt-jsonpath-query-api` | solved | success | 35 | $0.046 | solved | success | 28 | $0.040 |

</details>

Causes, limits and method:
[DeepSWE comparison](./docs/benchmarks/deepswe-comparison.md).

### Terminal-Bench and DeepSWE on Leaderboard Lite

![Leaderboard Lite pass rates of VT Code 0.191.1 on Terminal-Bench 2.1 and DeepSWE v1.1 with three models](./docs/benchmarks/assets/leaderboard-lite.svg)

[Leaderboard Lite](https://harness-hub-harness-leaderboard.hf.space/lite) ran
VT Code 0.191.1 itself, with one attempt per task. As listed on 2026-12-31:

| Model | Terminal-Bench 2.1 | DeepSWE v1.1 | Cost per task |
| ----- | ------------------ | ------------ | ------------- |
| GLM-5.3-Flash (low) | 50/87 | 3/50 | $0.100 |
| DeepSeek-V4.1-Flash (low) | 60/87 | 2/50 | $0.120 |
| Inkling 2 Mini (max) | 40/87 | 0/50 | $0.141 |

VT Code ranked last of 16 harnesses. The board notes that most of its DeepSWE
attempts ended on VT Code's own limits. Later versions loosened those limits, but
the board has not rerun them, and no newer build has been run on Terminal-Bench.

## Desktop app

The native macOS app supports macOS 15+ on Apple Silicon and Intel. It shares
the CLI's runloop, providers, tool policy, sandboxing, sessions, configuration,
and credentials. Configure a provider first ([Quick start](#quick-start)).

```bash
brew install --cask vinhnx/tap/vtcode-desktop
```

Update with `brew upgrade --cask vinhnx/tap/vtcode-desktop`. Without
Homebrew, run `vtcode update --with-desktop` or `vtcode desktop --install` to
install the latest release in place. Launch with `vtcode desktop` or from
Finder. The release asset and cask are Apple Silicon builds; Intel Macs must
build from source. See the
[installation guide](./docs/installation/README.md).

> [!WARNING]
> **One-time approval on first launch** (ad hoc-signed builds, cask included): open the app from
> Applications, then **System Settings › Privacy & Security › Open Anyway**, then reopen it.
> Notarized releases skip this. Details: [desktop workspace](./docs/development/desktop-workspace.md).

## Documentation

Use the [documentation index](./docs/index.md) for a repo-wide map, or the
[documentation hub](./docs/README.md) for a user and developer overview.

### Start

- [Installation](./docs/installation/README.md) and [getting started](./docs/user-guide/getting-started.md)
- [Providers](./docs/providers/provider_guides.md) and [OAuth login](./docs/guides/oauth-authentication.md)
- [FAQ](./docs/faq.md) · [Compatibility](./docs/compatibility.md)

### Use

- [Interactive mode](./docs/user-guide/interactive-mode.md) and [command reference](./docs/user-guide/commands.md)
- [Configuration](./docs/config/config_field_reference.md) and [security model](./docs/security/security_model.md)
- [Computer Use](./docs/user-guide/computer-use.md) — isolated offline browser preview, per-turn approval

### Automate

- [Full automation](./docs/guides/full-automation.md) and [scheduled tasks](./docs/user-guide/scheduled-tasks.md)
- [Hooks](./docs/guides/hooks-guide.md) · [Decisions probe](./docs/guides/decisions-probe.md)

### Extend

- [Skills](./docs/skills/skills_guide.md), [plugins](./docs/guides/agent-plugins.md),
  and [MCP](./docs/guides/mcp-integration.md)
- [Editors (ACP)](./docs/guides/zed-acp.md) · [WebMCP](./docs/user-guide/webmcp.md) ·
  [A2A](./docs/a2a/README.md) · [Companion](./docs/user-guide/vtcode-companion.md)

### Develop

- [Architecture](./docs/architecture.md) ·
  [desktop workspace](./docs/development/desktop-workspace.md) ·
  [loop engineering](./docs/loop-engineering.md) ·
  [protocols](./docs/protocols/open_responses.md)
- [Development](./docs/development/README.md), [testing](./docs/development/testing.md),
  and [evals](./docs/guides/eval.md)

## Development

The workspace has 28 member crates plus the root `vtcode` binary (see the
[architecture guide](./docs/architecture.md) for the full list). The default
build includes the root binary, `vtcode-core`, `vtcode-skills`,
`vtcode-tui-runtime`, and `vtcode-ui`. This diagram shows the core harness
path, not the full workspace:

```mermaid
graph LR
    BIN["vtcode binary"] --> CORE["vtcode-core harness"]
    BIN --> TUI["vtcode-tui-runtime"]
    BIN --> UI["vtcode-ui"]
    CORE --> LLM["vtcode-llm"]
    CORE --> SAFETY["vtcode-safety"]
    CORE --> EVENTS["vtcode-exec-events (crates/common)"]
    CORE --> MEMORY["vtcode-memory"]
    CORE --> SKILLS["vtcode-skills"]
```

Build with Rust 1.100.1 or later (edition 2024). CI pins dependencies with
`--locked`:

```bash
git clone https://github.com/vinhnx/vtcode.git
cd vtcode
./scripts/run-debug.sh     # build and launch a debug binary
./scripts/check-dev.sh     # fast gate: clippy, fmt, check (add --test for tests)
cargo nextest run          # tests via nextest (see testing guide)
```

Match CI's warning policy locally with `RUSTFLAGS="-D warnings" cargo check --locked`.
For more, see [development](./docs/development/README.md) and
[testing](./docs/development/testing.md). Release binaries and notes live on
[GitHub releases](https://github.com/vinhnx/vtcode/releases).

## Contributing

VT Code is open source and community-driven. Contributions to code, docs,
[evals](./docs/guides/eval.md), and fixes are welcome. When reporting a bug,
include `vtcode trajectory` output if possible. Before opening a PR, read the
[contributing guide](./docs/CONTRIBUTING.md) and consider a
[good first issue](https://github.com/vinhnx/vtcode/labels/good%20first%20issue)
or [help wanted](https://github.com/vinhnx/vtcode/labels/help%20wanted) item.

## Security

Report vulnerabilities through
[GitHub private vulnerability reporting](https://github.com/vinhnx/vtcode/security/advisories/new).
See the [security policy](./docs/SECURITY.md) for details.

## Community

- [Report a bug](https://github.com/vinhnx/vtcode/issues/new?template=bug_report.yml) ·
  [Request a feature](https://github.com/vinhnx/vtcode/issues/new?template=feature_request.yml) ·
  [Discussions](https://github.com/vinhnx/vtcode/discussions)
- Elsewhere: [building VT Code, a year in](https://huggingface.co/blog/vinhnx90/building-vtcode-a-year-in) ·
  [podcast](https://www.youtube.com/watch?v=XLoswcd5rH0) ·
  [video](https://www.youtube.com/watch?v=PvL_kPjgU6o)

The [Code of Conduct](./docs/CODE_OF_CONDUCT.md) keeps review constructive.
Contact: `vinhnguyen2308 [at] gmail [dot] com`.

## Thanks to our contributors

<details open> <!-- NOTE: keep open by default. DO NOT CLOSE this -->
<!-- CONTRIBUTORS-COUNT:START --><summary>View all contributors (32)</summary><!-- CONTRIBUTORS-COUNT:END -->

<!-- CONTRIBUTORS:START -->

<!-- markdownlint-disable MD013 -->

<div align="center">

### Security Advisors

<a href="https://github.com/glmgbj233"><img src="https://avatars.githubusercontent.com/u/115564047?v=4&s=60" width="40" height="40" alt="@glmgbj233" title="@glmgbj233 GHSA-wqgw-crr5-cr2p (security advisory)" /></a>&nbsp;
<a href="https://github.com/nnfrog"><img src="https://avatars.githubusercontent.com/u/142202920?v=4&s=60" width="40" height="40" alt="@nnfrog" title="@nnfrog GHSA-r249-hpfx-x2w7 (security advisory)" /></a>&nbsp;

### Main Contributor

<a href="https://github.com/kernitus"><img src="https://avatars.githubusercontent.com/u/2789734?v=4&s=60" width="40" height="40" alt="@kernitus" title="@kernitus Main Contributor (52 commits)" /></a>&nbsp;

### Core Contributors

<a href="https://github.com/ct-jaryn"><img src="https://avatars.githubusercontent.com/u/151006958?v=4&s=60" width="40" height="40" alt="@ct-jaryn" title="@ct-jaryn Core contributor (7 commits) - lint/model preset test gates (#769), swarm diff fix (#768), CLI test harness (#767), MCP docs (#765)" /></a>&nbsp;
<a href="https://github.com/7jrxt42BxFZo4iAnN4CX"><img src="https://avatars.githubusercontent.com/u/72938937?v=4&s=60" width="40" height="40" alt="@7jrxt42BxFZo4iAnN4CX" title="@7jrxt42BxFZo4iAnN4CX Core contributor (44 commits) - subagents, hooks, config & TUI fixes (#737, #738, #740-#742+)" /></a>&nbsp;
<a href="https://github.com/xcrong"><img src="https://avatars.githubusercontent.com/u/46434477?v=4&s=60" width="40" height="40" alt="@xcrong" title="@xcrong Core contributor (2 commits)" /></a>&nbsp;
<a href="https://github.com/netbrah"><img src="https://avatars.githubusercontent.com/u/162479981?v=4&s=60" width="40" height="40" alt="@netbrah" title="@netbrah Core contributor (2 commits)" /></a>&nbsp;
<a href="https://github.com/Sachin-Bhat"><img src="https://avatars.githubusercontent.com/u/25080916?v=4&s=60" width="40" height="40" alt="@Sachin-Bhat" title="@Sachin-Bhat Core contributor (3 commits)" /></a>&nbsp;
<a href="https://github.com/gzsombor"><img src="https://avatars.githubusercontent.com/u/66230?v=4&s=60" width="40" height="40" alt="@gzsombor" title="@gzsombor Core contributor (2 commits)" /></a>&nbsp;
<a href="https://github.com/leonj1"><img src="https://avatars.githubusercontent.com/u/5171829?v=4&s=60" width="40" height="40" alt="@leonj1" title="@leonj1 Core contributor (2 commits)" /></a>&nbsp;
<a href="https://github.com/chenrui333"><img src="https://avatars.githubusercontent.com/u/1580956?v=4&s=60" width="40" height="40" alt="@chenrui333" title="@chenrui333 Core contributor (3 commits)" /></a>&nbsp;
<a href="https://github.com/oiwn"><img src="https://avatars.githubusercontent.com/u/398035?v=4&s=60" width="40" height="40" alt="@oiwn" title="@oiwn Core contributor (6 commits)" /></a>&nbsp;

### Contributors

<a href="https://github.com/robpalumbowow"><img src="https://avatars.githubusercontent.com/u/288336356?v=4&s=60" width="40" height="40" alt="@robpalumbowow" title="@robpalumbowow Contributor (1 commit)" /></a>&nbsp;
<a href="https://github.com/apewithllm"><img src="https://avatars.githubusercontent.com/u/101594868?v=4&s=60" width="40" height="40" alt="@apewithllm" title="@apewithllm Contributor (1 commit) - OpenLLM provider guide (#804)" /></a>&nbsp;
<a href="https://github.com/pawurb"><img src="https://avatars.githubusercontent.com/u/1131944?v=4&s=60" width="40" height="40" alt="@pawurb" title="@pawurb Contributor (1 commit)" /></a>&nbsp;
<a href="https://github.com/f-o-x11"><img src="https://avatars.githubusercontent.com/u/239233855?v=4&s=60" width="40" height="40" alt="@f-o-x11" title="@f-o-x11 Contributor (1 commit)" /></a>&nbsp;
<a href="https://github.com/shouryamaanjain"><img src="https://avatars.githubusercontent.com/u/72159602?v=4&s=60" width="40" height="40" alt="@shouryamaanjain" title="@shouryamaanjain Contributor (1 commit)" /></a>&nbsp;
<a href="https://github.com/rs545837"><img src="https://avatars.githubusercontent.com/u/114828377?v=4&s=60" width="40" height="40" alt="@rs545837" title="@rs545837 Contributor (1 commit) - optional Sem code discovery docs (#783)" /></a>&nbsp;
<a href="https://github.com/georgeatparallel"><img src="https://avatars.githubusercontent.com/u/297992784?v=4&s=60" width="40" height="40" alt="@georgeatparallel" title="@georgeatparallel Contributor (1 commit) - opt-in Parallel Search MCP config (#779)" /></a>&nbsp;
<a href="https://github.com/S2thend"><img src="https://avatars.githubusercontent.com/u/81468081?v=4&s=60" width="40" height="40" alt="@S2thend" title="@S2thend Contributor (2 commits) - checkpoint rewind/redo (#771)" /></a>&nbsp;
<a href="https://github.com/vivekgupta-memcode"><img src="https://avatars.githubusercontent.com/u/330296621?v=4&s=60" width="40" height="40" alt="@vivekgupta-memcode" title="@vivekgupta-memcode Contributor (4 commits) - Memcode OAuth setup docs (#763)" /></a>&nbsp;
<a href="https://github.com/ericcurtin"><img src="https://avatars.githubusercontent.com/u/1694275?v=4&s=60" width="40" height="40" alt="@ericcurtin" title="@ericcurtin Contributor (1 commit)" /></a>&nbsp;
<a href="https://github.com/Sanjays2402"><img src="https://avatars.githubusercontent.com/u/51058514?v=4&s=60" width="40" height="40" alt="@Sanjays2402" title="@Sanjays2402 Contributor (1 commit)" /></a>&nbsp;
<a href="https://github.com/diegosouzapw"><img src="https://avatars.githubusercontent.com/u/8016841?v=4&s=60" width="40" height="40" alt="@diegosouzapw" title="@diegosouzapw Contributor (1 commit)" /></a>&nbsp;
<a href="https://github.com/raphamorim"><img src="https://avatars.githubusercontent.com/u/3630346?v=4&s=60" width="40" height="40" alt="@raphamorim" title="@raphamorim Contributor (1 commit) - PR #708, rio-vt migration" /></a>&nbsp;
<a href="https://github.com/TuanLe-bk18"><img src="https://avatars.githubusercontent.com/u/222461688?v=4&s=60" width="40" height="40" alt="@TuanLe-bk18" title="@TuanLe-bk18 Contributor (1 commit)" /></a>&nbsp;
<a href="https://github.com/ForrestThump"><img src="https://avatars.githubusercontent.com/u/44280834?v=4&s=60" width="40" height="40" alt="@ForrestThump" title="@ForrestThump Contributor (1 commit)" /></a>&nbsp;
<a href="https://github.com/RobertBorg"><img src="https://avatars.githubusercontent.com/u/1288566?v=4&s=60" width="40" height="40" alt="@RobertBorg" title="@RobertBorg Contributor (1 commit)" /></a>&nbsp;
<a href="https://github.com/EvoLinkAI"><img src="https://avatars.githubusercontent.com/u/253253881?v=4&s=60" width="40" height="40" alt="@EvoLinkAI" title="@EvoLinkAI Contributor (1 commit) - Evolink provider (#664)" /></a>&nbsp;
<a href="https://github.com/uiYzzi"><img src="https://avatars.githubusercontent.com/u/40852301?v=4&s=60" width="40" height="40" alt="@uiYzzi" title="@uiYzzi Contributor (1 commit)" /></a>&nbsp;
<a href="https://github.com/poelzi"><img src="https://avatars.githubusercontent.com/u/66107?v=4&s=60" width="40" height="40" alt="@poelzi" title="@poelzi Contributor (1 commit)" /></a>&nbsp;
<a href="https://github.com/morler"><img src="https://avatars.githubusercontent.com/u/478444?v=4&s=60" width="40" height="40" alt="@morler" title="@morler Contributor (1 commit)" /></a>&nbsp;

</div>

<!-- markdownlint-enable MD013 -->

<!-- CONTRIBUTORS:END -->

</details>

## Support VT Code

<div align="center">

**Current sponsors: [Codemod](https://codemod.com/), [CodeRabbit](https://www.coderabbit.ai/), and [Exa](https://exa.ai/).**

![Exa logo](https://exa.imgix.net/site/brand/exa-mark-email.png)

Sponsored by **Exa**, the search engine for AI. [Try Exa Search →](<https://exa.ai/?utm_source=github&utm_medium=readme&utm_campaign=oss_builder_grant&utm_content=oss_99b6ff1e89016c2760626380843db829>)

[![@codemod](https://avatars.githubusercontent.com/u/78830094?s=80)](https://github.com/codemod)&nbsp;
[![@coderabbitai](https://avatars.githubusercontent.com/u/132028505?s=80)](https://github.com/coderabbitai)&nbsp;

[![GitHub Sponsors](https://img.shields.io/github/sponsors/vinhnx?style=for-the-badge&label=Click%20to%20sponsor&labelColor=BFB38F&color=000000&link=https%3A%2F%2Fgithub.com%2Fsponsors%2Fvinhnx)](https://github.com/sponsors/vinhnx)

If VT Code is useful to you, star the repository or share it with others.
Thank you for supporting the project.

</div>

## Star History

<a href="https://star-history.com/#vinhnx/vtcode&Date">
  <picture>
    <source media="(prefers-color-scheme: dark)"
      srcset="https://api.star-history.com/svg?repos=vinhnx/vtcode&type=Date&theme=dark" />
    <source media="(prefers-color-scheme: light)"
      srcset="https://api.star-history.com/svg?repos=vinhnx/vtcode&type=Date" />
    <img alt="Star History Chart" src="https://api.star-history.com/svg?repos=vinhnx/vtcode&type=Date" />
  </picture>
</a>

## License

First-party code is available under either **MIT** ([LICENSE-MIT](LICENSE-MIT))
or **Apache-2.0** ([LICENSE](LICENSE)). Preserve the license and copyright
notices when distributing copies. Third-party code retains its original
licenses, listed in [THIRD-PARTY-NOTICES](THIRD-PARTY-NOTICES).
