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
| `antigravity` | Google Antigravity CLI       | `agy acp`                | Supported                                        |
| `copilot-cli` | GitHub Copilot CLI           | `copilot --acp --stdio`  | Supported                                        |
| `codex-acp`   | Codex via adapter            | `codex-acp`              | Supported                                             |

Selecting a preset that is not yet available fails with the reason before anything is launched. There is no
`claude-code` preset: Anthropic bars Claude subscription OAuth use through third-party tools, including the
Agent SDK. Use the native Anthropic API provider instead. There is no `pi` preset either: scope is AI
providers' own harnesses only.

## Setup

1. Install the vendor CLI and sign in with the vendor's own command (`agy acp --login`, `copilot login`,
   `codex login`). For `codex-acp`, install the `@agentclientprotocol/codex-acp` adapter (its binary is
   `codex-acp`); the older `@zed-industries/codex-acp` adapter fails against current Codex and is not
   supported. VT Code never reads, stores or forwards vendor credentials, and never runs a login command
   the agent advertises.
2. Select the preset, either in config:

   ```toml
   [agent]
   provider = "antigravity"
   ```

   or in the picker: in the TUI, `/model` lists external agents after the native providers; in VT Code Desktop
   they appear in the model palette as `(external agent)` rows. Picking one saves it as the provider for your
   next session. The current session keeps its runtime, because VT Code fixes the runtime when a session starts.
   A preset that is not yet available shows its reason and changes nothing when picked.

3. Run `vtcode` for an interactive session, `vtcode ask --provider antigravity "..."` for one prompt, or
   `vtcode exec --provider antigravity "..."` headlessly (`--json` for machine output).

When the agent reports that you are not signed in, VT Code shows the vendor's login command and stops.

## Configuration

`[agent.external_acp]` shapes how VT Code launches the agent. Field reference:
[config field reference](../config/config_field_reference.md).

```toml
[agent.external_acp]
# command = "/opt/homebrew/bin/agy"   # binary to launch; default is the preset's
# args = ["acp"]                      # replaces the preset's default arguments
model = "gpt-5.5"                     # Copilot CLI: launch flag. Codex ACP: applied as the session model option
reasoning_effort = "high"             # launch flag, for agents that take one (Copilot CLI)
sandbox = true                        # ask the agent to sandbox its tools (default; see below)
startup_timeout_secs = 30
permission_timeout_secs = 300

[agent.external_acp.env]
# COPILOT_PROVIDERS_CONFIG = "/path/to/providers.json"
```

- `sandbox` passes the agent's own sandbox flag (`agy acp --sandbox`, `copilot --sandbox`). Agents without one
  that works over ACP run their tools with your user permissions; VT Code says so at launch.
- `model` and `reasoning_effort` come from this section, not from `agent.default_model`: the vendor owns its model
  catalog. Changing them takes effect on the next launch. For Codex ACP the model must be one your ChatGPT
  plan can use; set it here when your Codex config default is not in your plan's catalog. Unset uses the
  agent's own default.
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

- `vtcode exec --provider <preset> "<prompt>"` runs one plain turn (with `--json` and `--last-message-file`); its
  `resume`, `review`, `eval`, `--dry-run` and `--events` forms refuse presets. `vtcode analyze` and `--auto` refuse
  presets: the vendor agent owns permissions, and VT Code never auto-approves them.
- Hosted sessions (inline TUI and VT Code Desktop) write the agent's events to VT Code's session event log alongside
  the archive transcript. Line mode, `ask` and `exec` return only the reply text.
- Usage and billing are the vendor's. VT Code shows no token or cost figures for these sessions.
- Google AI Ultra plan connection inside third-party apps is limited to Google's eligible-apps list; VT Code is not
  on it and never connects your plan directly. The Antigravity preset runs the official `agy` runtime, which owns
  sign-in and limits.
- Agents that require client terminals (`terminal/*`), filesystem routing (`fs/*`) or elicitation for a basic turn
  are not supported; elicitation requests are declined.

## Implementation

`src/external_acp/` (client core and runtime) and `src/harness_session.rs` (REPL and archive helpers shared with the
Codex sidecar). Design and spike results: [external ACP agents plan](../project/external-acp-agents-plan.md).
