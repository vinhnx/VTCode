# External ACP Agents

VT Code can drive another vendor's coding agent as an [Agent Client Protocol](https://agentclientprotocol.com/) client.
The vendor binary runs its own loop, tools, model, sign-in and quota; VT Code launches it over stdio, relays your
prompts, renders its replies, answers its permission requests and keeps a session archive you can resume.

Use this to work with a subscription that is only usable from inside the vendor's own CLI. Native providers stay the
default; nothing changes unless you select a preset. Protocol reference: <https://agentclientprotocol.com/llms.txt>.

## Presets

Select a preset with `agent.provider` (or `--provider`). Preset ids never collide with native providers: `copilot-cli`
is the Copilot CLI agent, while `copilot` stays VT Code's native Copilot provider.

| Provider id   | Agent                        | Launch                   | Status                                      |
| ------------- | ---------------------------- | ------------------------ | ------------------------------------------- |
| `antigravity` | Google Antigravity CLI       | `agy acp`                | Supported                                   |
| `copilot-cli` | GitHub Copilot CLI           | `copilot --acp --stdio`  | Supported                                   |
| `gemini-cli`  | Gemini CLI                   | `gemini --acp`           | Not yet: awaiting a real-binary smoke test  |
| `claude-code` | Claude Code via adapter      | `claude-agent-acp`       | Not yet: bring-your-own adapter, terms gate |
| `pi`          | Pi via community adapter     | `pi-acp`                 | Not yet: needs Pi 0.99 or later             |
| `codex-acp`   | Codex via adapter            | `codex-acp`              | Not yet: use the native `codex` provider    |

Selecting a preset that is not yet available fails with the reason before anything is launched.

## Setup

1. Install the vendor CLI and sign in with the vendor's own command (`agy acp --login`, `copilot login`). VT Code never
   reads, stores or forwards vendor credentials, and never runs a login command the agent advertises.
2. Select the preset:

   ```toml
   [agent]
   provider = "antigravity"
   ```

3. Run `vtcode` for an interactive session, or `vtcode ask --provider antigravity "..."` for one prompt.

When the agent reports that you are not signed in, VT Code shows the vendor's login command and stops.

## Configuration

`[agent.external_acp]` shapes how VT Code launches the agent. Field reference:
[config field reference](../config/config_field_reference.md).

```toml
[agent.external_acp]
# command = "/opt/homebrew/bin/agy"   # binary to launch; default is the preset's
# args = ["acp"]                      # replaces the preset's default arguments
model = "gpt-5.5"                     # launch flag, for agents that take one (Copilot CLI, Gemini CLI)
reasoning_effort = "high"             # launch flag, for agents that take one (Copilot CLI)
sandbox = true                        # ask the agent to sandbox its tools (default; see below)
startup_timeout_secs = 30
permission_timeout_secs = 300

[agent.external_acp.env]
# COPILOT_PROVIDERS_CONFIG = "/path/to/providers.json"
```

- `sandbox` passes the agent's own sandbox flag (`agy acp --sandbox`, `copilot --sandbox`). Agents without one
  that works over ACP, such as Gemini CLI, run their tools with your user permissions; VT Code says so at launch.
- `model` and `reasoning_effort` come from this section, not from `agent.default_model`: the vendor owns its model
  catalog. Changing them takes effect on the next launch.
- Repository configuration (a checked-in `vtcode.toml`) cannot set `command`, `args` or `env`, and cannot turn
  `sandbox` off. It may pick `model` and `reasoning_effort`.
- The agent process does not inherit your environment. It receives `PATH`, `HOME`, locale, proxy and certificate
  variables, the variables its preset documents (for example `COPILOT_GITHUB_TOKEN` for Copilot CLI), and what you set
  under `env`. Other secrets, such as `OPENAI_API_KEY`, are not passed.
- VT Code's MCP servers are not forwarded to the agent; configure MCP in the vendor CLI.

## Sessions

- **Prompts.** Plain text goes to the agent. `/help` lists VT Code's commands and the commands the agent advertised; an
  advertised `/command` is sent to the agent, and an unknown one is refused locally. `exit` or `/exit` ends the session.
- **Where it runs.** On a terminal the session uses VT Code's inline TUI: streamed replies, tool rows, plans, a status
  line with the agent's mode, session title and context usage, and a slash menu that labels each command `VT Code:`
  or with the agent's name. VT Code Desktop runs presets the same way. Without a terminal (piped input) the session
  falls back to line mode.
- **Permissions.** The agent's permission requests open the approval overlay (numbered options in line mode) with the
  agent's own labels; the preselected row is a rejection. Only an explicit choice of an offered option counts:
  dismissing the overlay, an empty answer, a timeout, a non-interactive session (`vtcode ask` with piped input) or a
  cancelled turn rejects the request. `--full-auto` does not auto-approve them.
- **Cancel.** Ctrl+C (or Stop in VT Code Desktop) cancels the running turn over ACP and answers pending permission
  requests as cancelled. A second one ends a session whose agent does not stop. Prompts submitted while a turn runs
  queue and run next.
- **Untrusted output.** Agent text is neutralized before it is rendered: control and escape sequences are made
  visible, and VT Code never opens links or renders images an agent sends. Agents only send text; attachments you add
  are not forwarded.
- **Resume.** `vtcode continue` and `vtcode --resume` restore the agent's session with `session/resume` when the agent
  supports it, otherwise `session/load`. If neither works, a new agent session starts; earlier turns stay in VT Code's
  archive, but the agent does not see them. A fork always starts a new agent session.

## Limitations

- `vtcode exec`, `vtcode analyze` and `--auto` do not support external agents yet.
- The agent's events reach the TUI and VT Code Desktop but are not written to VT Code's session event log; the
  session archive keeps the transcript.
- Usage and billing are the vendor's. VT Code shows no token or cost figures for these sessions.
- Agents that require client terminals (`terminal/*`) or elicitation for a basic turn are not supported.

## Implementation

`src/external_acp/` (client core and runtime) and `src/harness_session.rs` (REPL and archive helpers shared with the
Codex sidecar). Design and spike results: [external ACP agents plan](../project/external-acp-agents-plan.md).
