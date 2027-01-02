# Lifecycle Hooks

VT Code supports lifecycle hooks that execute shell commands in response to agent events. Hooks let you enrich the
model's context, enforce policy, surface notifications, or block risky operations automatically. This guide explains how
hooks are configured in `vtcode.toml`, which events are available, and how the agent interprets hook output.

Similar to Claude Code Hooks: <https://docs.claude.com/en/docs/claude-code/hooks>.

For the surrounding runtime lifecycle and event mapping, see [Agent Loop Contract](./agent-loop-contract.md).

## Configuration Overview

Hooks live under the `[hooks.lifecycle]` section in your project configuration and are organized by event-specific
arrays. Each entry defines an optional `matcher` and one or more `hooks` to run when the matcher matches the incoming
event.

```toml
[hooks.lifecycle]
# Session start hook that applies to all triggers (startup, resume, clear, compact)
session_start = [
  { hooks = [ { command = "./scripts/setup.sh" } ] }
]

# Pre-tool hook scoped to all Bash commands
pre_tool_use = [
  {
    matcher = "Bash",
    hooks = [
      { command = "./scripts/check-bash-syntax.sh", timeout_seconds = 10 }
    ]
  }
]
```

The example commands above are illustrative — the session-start hook points at the real `./scripts/setup.sh`
dev-environment setup, while the pre-tool validator is a placeholder; substitute a script that exists in your project.

Each hook entry maps to the following structures:

- **`matcher`** – optional string or regular expression that is applied to the event-specific value (see
  [Matchers](#matchers)). Use `"*"` or leave empty to match everything.
- **`hooks`** – array of commands. Every command must specify a `command` string and may set an explicit
  `timeout_seconds` (defaults to 60 seconds).

> Tip: Put reusable scripts under `.vtcode/hooks/` (or similar) and reference them with
> `$CLAUDE_PROJECT_DIR`/`$VT_PROJECT_DIR` so they work from any working directory.

## Matchers

Matchers let you scope hooks to specific triggers:

- **Session events** (`session_start`, `session_end`) – compared to the trigger string (`startup`, `resume`, `clear`,
  `compact`) or end reason (`clear`, `logout`, `prompt_input_exit`, `other`).
- **PreCompact** (`pre_compact`) – compared to the compaction trigger (`manual` or `auto`).
- **UserPromptSubmit** – compared against the entire prompt text. Use regular expressions to detect policies or
  keywords.
- **PreToolUse / PostToolUse** – compared against the tool name. Match builtin names like `Write`, `Edit`, `Task`,
  `Bash`, or Model Context Protocol tools such as `mcp__filesystem__read_file`.
- **PermissionRequest** – compared against the tool name only when VT Code is about to show a human approval prompt.
- **Stop** – compared against the configured matcher string before VT Code finalizes a turn.
- **Notification** – compared against the notification type (`permission_prompt` or `idle_prompt`).

The matcher syntax accepts:

- Empty string or `"*"` – matches all values.
- Plain string – exact match.
- Regular expression – interpreted as `^(?:PATTERN)$` to enforce a full match.

Invalid regular expressions will cause configuration validation to fail at load time.

## Hook Execution Model

When a lifecycle hook triggers, VT Code spawns `sh -c <command>` in the project root with the serialized JSON payload on
stdin. The process inherits a 60-second timeout unless you provide `timeout_seconds` on the command entry.

The following environment variables are set for every hook command:

- `VT_PROJECT_DIR` / `CLAUDE_PROJECT_DIR` – absolute project root.
- `VT_SESSION_ID` / `CLAUDE_SESSION_ID` – unique session identifier.
- `VT_HOOK_EVENT` – current lifecycle event name (e.g., `PreToolUse`).
- `VT_TRANSCRIPT_PATH` / `CLAUDE_TRANSCRIPT_PATH` – current transcript path when available.

Use these variables to locate scripts, persist artifacts, or provide additional context to other tooling.

## Event Reference

### SessionStart

Runs when a session begins. The payload contains:

```json
{
  "session_id": "...",
  "cwd": "/path/to/project",
  "hook_event_name": "SessionStart",
  "source": "startup" | "resume" | "clear" | "compact",
  "transcript_path": "/path/to/transcript.jsonl" | null
}
```

Return additional context snippets via stdout or JSON to prime the model, or run setup scripts that prepare your
development environment.

### SessionEnd

Invoked when a session ends. The payload mirrors `SessionStart` but replaces `source` with `reason` indicating `clear`,
`logout`, `prompt_input_exit`, or `other`. Use this hook to perform cleanup or logging.

### PreCompact

Runs before VT Code records a compaction boundary. Payload:

```json
{
  "session_id": "...",
  "cwd": "/path/to/project",
  "hook_event_name": "PreCompact",
  "trigger": "manual" | "auto",
  "mode": "local" | "provider",
  "original_message_count": 12,
  "compacted_message_count": 5,
  "history_artifact_path": "/path/to/history.jsonl" | null,
  "transcript_path": "..." | null
}
```

Use this hook to archive transcripts, copy compaction artifacts, or attach external metadata before VT Code emits
`thread.compact_boundary`.

### UserPromptSubmit

Runs for prompts only. Answers typed into the model picker, including API keys, are never passed to hooks.

Runs before the agent processes the user's prompt with payload:

```json
{
  "session_id": "...",
  "cwd": "/path/to/project",
  "hook_event_name": "UserPromptSubmit",
  "prompt": "user text",
  "transcript_path": "..." | null
}
```

Hooks can inject extra context for the model or block prompt handling entirely.

### PreToolUse

Triggered after the agent prepares tool parameters but before the tool executes. Payload fields include `tool_name`,
serialized `tool_input`, and `transcript_path`. Use this hook to allow, deny, or ask for confirmation before running a
tool.

A `PreToolUse` hook may also rewrite the tool call by returning `hookSpecificOutput.updatedInput`. The rewritten
arguments replace the original ones for every downstream step: policy checks, permission evaluation, approval prompts,
and the tool execution itself. A rewrite is valid with or without a `permissionDecision`, so a hook can rewrite input
and still leave the approval decision to the normal permission flow:

```json
{
  "hookSpecificOutput": {
    "hookEventName": "PreToolUse",
    "permissionDecisionReason": "RTK auto-rewrite",
    "updatedInput": { "command": "rtk cargo build" }
  }
}
```

Hooks run in configuration order. When a hook returns `updatedInput`, later hooks receive the rewritten tool input in
their payload, so policy hooks placed after rewrite hooks observe the final command. The first `allow` or `deny`
decision short-circuits the remaining hooks as before. Because the PreToolUse phase runs before the safety gateway and
permission checks, approval prompts show exactly the command that will run.

> Note: a `PermissionRequest` hook may additionally return its own `updatedInput`, which replaces the PreToolUse
> rewrite. That value is applied at finalization, after safety validation of the PreToolUse-rewritten arguments — so it
> is not re-validated by the gateway. PermissionRequest hooks only run when a prompt is already warranted, and hook
> content is gated by workspace approval; treat this as a trusted-rewrite path.

### PostToolUse

Runs immediately after a tool completes successfully. The payload includes the original tool input and the tool response
(`tool_response`). Use this hook to inspect outputs, enforce policy, or append extra context for the model.

### PermissionRequest

Runs only when VT Code is about to show a human approval prompt. Payload:

```json
{
  "session_id": "...",
  "cwd": "/path/to/project",
  "hook_event_name": "PermissionRequest",
  "permission_decision": "ask",
  "tool_name": "exec_command",
  "tool_input": { "cmd": "git push --force" },
  "permission_request": { "...": "normalized permission summary" },
  "permission_suggestions": [
    { "id": "allow_once", "behavior": "allow", "scope": "once" }
  ],
  "transcript_path": "..." | null
}
```

Use this hook to resolve approvals remotely, update tool input, or persist session/project permission rules before the
local prompt appears.

### Stop

Runs after VT Code drafts the assistant response but before the turn is marked complete. Payload:

```json
{
  "session_id": "...",
  "cwd": "/path/to/project",
  "hook_event_name": "Stop",
  "permission_decision": "ask",
  "last_assistant_message": "draft response text",
  "stop_hook_active": false,
  "transcript_path": "..." | null
}
```

Return `{"decision":"block","reason":"..."}` or `{"continue":false,"stopReason":"..."}` to keep the same turn running.

### Deprecated aliases

`task_completion` and `task_completed` are accepted for compatibility, but VT Code normalizes both into `stop`. New
configurations should use `stop`.

### Notification

Runs when VT Code emits a notification that survives runtime gating (global enablement, focus suppression,
event-category toggles, and repeat suppression). Payload:

```json
{
  "session_id": "...",
  "cwd": "/path/to/project",
  "hook_event_name": "Notification",
  "notification_type": "permission_prompt" | "idle_prompt",
  "title": "VT Code approval required",
  "message": "Review the permission prompt for tool `exec_command`.",
  "transcript_path": "..." | null
}
```

Use `matcher = "permission_prompt"` to react to approval and MCP elicitation prompts, or `matcher = "idle_prompt"` to
react when VT Code has been waiting for user input for 60 seconds.

## Interpreting Hook Results

Hook commands can influence control flow through exit codes, stdout/stderr, and optional JSON output.

### Exit Codes

- `0` – success. Stdout becomes user-visible for most events (and is injected as context for `UserPromptSubmit`).
- `2` – blocking error. The event-specific behavior matches Claude Code's lifecycle semantics: for example, `PreToolUse`
  blocks tool execution and provides stderr back to the agent.
- Any other code – non-blocking failure. Stderr is surfaced to the user, but the agent continues processing.

Timed-out commands are treated as blocking errors and reported with an error message.

### JSON Output

If stdout parses as JSON, VT Code interprets fields compatible with Claude Code hooks:

| Field                     | Purpose                                                           |
| ------------------------- | ----------------------------------------------------------------- |
| `continue` / `stopReason` | Control whether the agent proceeds after the hook.                |
| `suppressOutput`          | Hide stdout from the transcript.                                  |
| `systemMessage`           | Display an informational message.                                 |
| `decision` / `reason`     | Event-specific decisions (block prompt, block stop, etc.).        |
| `hookSpecificOutput`      | Structured data keyed by `hookEventName` with additional context. |

`PermissionRequest` hooks support Claude-style `hookSpecificOutput.decision.behavior`, `updatedInput`,
`updatedPermissions`, `message`, and `interrupt`. `PreToolUse` hooks support `hookSpecificOutput.permissionDecision`,
`permissionDecisionReason`, and `updatedInput` (applied before permission checks; later hooks see rewritten input).
`Stop` hooks support either `{"decision":"block","reason":"..."}` or `{"continue":false,"stopReason":"..."}`. User
prompt hooks can block prompt processing and include a custom reason.

VT Code ignores decisions and input rewrites from a `PreToolUse` or `PermissionRequest` hook that exits with a non-zero
status or is killed by a signal. A `PreToolUse` hook that times out, or whose output cannot be read, blocks the tool
call, even when an earlier hook answered `ask`. An `updatedPermissions` entry that VT Code does not support never makes
an approval last longer.

Exit code `2` is the check-failed signal for `PreToolUse`, `PostToolUse`, `UserPromptSubmit`, and `Stop` hooks:
stderr becomes a fallback block reason shown to the model, and the turn continues instead of finishing. For
`PostToolUse`, `UserPromptSubmit`, and `Stop`, JSON on stdout is still interpreted; a JSON block reason, when
present, replaces the stderr fallback. Exit `2` without
stderr is an error diagnostic and does not block by itself. Any other non-zero exit only warns. Block reasons fed
back to the model are capped at 8,000 characters. For `Stop`, only the first block in a stop sequence is honored:
when `stop_hook_active` is already true in the payload, a further block is reported but does not continue the turn,
so a deterministic failing check cannot loop full model calls forever.

### Additional Context

Hooks can append strings to the model context in two ways:

1. Print plain text to stdout with exit code `0` (SessionStart and UserPromptSubmit automatically inject stdout as
   hidden model context).
2. Provide `hookSpecificOutput.additionalContext` as a JSON array or string in the JSON response.

Messages emitted via stderr or interpreted fields are captured for diagnostics. Fatal/error diagnostics are always
written to tracing logs for debugging; TUI transcript visibility is controlled by `ui.show_diagnostics_in_transcript`.

## Best Practices

- Validate regular expressions and configuration with `vtcode config validate`.
- Keep hook scripts idempotent and side-effect aware—hooks may run multiple commands in parallel for matching groups.
- Use short timeouts and descriptive error messages so users understand why an operation was blocked.
- Store reusable hooks alongside your repository and reference them with project-root environment variables.

## Practical Setup Guide

### Getting Started

To start using lifecycle hooks in your project:

1. **Create a `vtcode.toml` configuration file** in your project root if you don't already have one:

```bash
touch vtcode.toml
```

1. **Add the lifecycle hooks section** to your configuration:

```toml
[hooks.lifecycle]
# Add your hooks here
```

1. **Create a hooks directory** to store your hook scripts:

```bash
mkdir -p .vtcode/hooks
```

### Example Setup: Notification On SessionStart

Here's a minimal example that sends a VT Code notification and then shows a line in the TUI when a session starts:

1. **Create a notification script** at `.vtcode/hooks/send-notification.sh`:

```bash
#!/bin/bash

# Consume the JSON payload so the pipe is drained cleanly.
cat >/dev/null

vtcode notify --title "VT Code" "Session started"
```

1. **Create a TUI message script** at `.vtcode/hooks/session-banner.sh`:

```bash
#!/bin/bash

# Consume the JSON payload so the pipe is drained cleanly.
cat >/dev/null

printf '%s\n' '{"systemMessage":"VT Code: SessionStart hook is active.","hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":"SessionStart hook is active."}}'
```

1. **Make both scripts executable**:

```bash
chmod +x .vtcode/hooks/send-notification.sh
chmod +x .vtcode/hooks/session-banner.sh
```

1. **Configure the hooks** in your `vtcode.toml`:

```toml
[hooks.lifecycle]
session_start = [{ hooks = [
  { command = "$VT_PROJECT_DIR/.vtcode/hooks/send-notification.sh" },
  { command = "$VT_PROJECT_DIR/.vtcode/hooks/session-banner.sh" }
] }]
```

Plain stdout from `SessionStart` becomes hidden model context. Use `systemMessage` when you want a visible line in the
TUI.

### Example Setup: Enhanced Session Context

Here's a practical example that adds project context when a session starts:

1. **Create a script** at `.vtcode/hooks/session-context.sh`:

```bash
#!/bin/bash

# Read the JSON payload from stdin
payload=$(cat)

# Extract project info and return as context
echo "Project: $(basename $VT_PROJECT_DIR)" > /tmp/context.txt
echo "Files in project root:" >> /tmp/context.txt
ls -la $VT_PROJECT_DIR >> /tmp/context.txt

# Output additional context for the model
cat /tmp/context.txt
rm /tmp/context.txt
```

1. **Make the script executable**:

```bash
chmod +x .vtcode/hooks/session-context.sh
```

1. **Configure the hook** in your `vtcode.toml`:

```toml
[hooks.lifecycle]
session_start = [{ hooks = [{ command = "$VT_PROJECT_DIR/.vtcode/hooks/session-context.sh" }] }]
```

### Example Setup: Pre-Tool Validation

Here's how to set up validation before running bash commands:

1. **Create a validation script** at `.vtcode/hooks/validate-bash.sh`:

```bash
#!/bin/bash

# Read the JSON payload from stdin
payload=$(cat)

# Extract the command being run
command=$(echo "$payload" | jq -r '.tool_input.command // ""')

# Block dangerous commands
if [[ "$command" == *"rm -rf"* ]] || [[ "$command" == *"/"* ]]; then
    echo "Dangerous command blocked: $command" >&2
    exit 2  # This will block the command
fi

# Allow safe commands
echo "Command approved: $command"
```

1. **Configure the pre-tool hook**:

```toml
[hooks.lifecycle]
pre_tool_use = [
  {
    matcher = "Bash",
    hooks = [
      {
        command = "$VT_PROJECT_DIR/.vtcode/hooks/validate-bash.sh",
        timeout_seconds = 5
      }
    ]
  }
]
```

### Testing Your Hooks

1. **Validate your configuration**:

```bash
vtcode config validate
```

1. **Test hook execution manually** by simulating the JSON payload:

```bash
# Create a test payload file
echo '{"session_id": "test", "cwd": "/tmp", "hook_event_name": "SessionStart", "source": "startup", "transcript_path": null}' > test_payload.json

# Run your hook manually to test
cat test_payload.json | .vtcode/hooks/session-context.sh
```

### Common Use Cases

Here are some common lifecycle hook use cases you might want to implement:

**Security Validation**: Validate dangerous commands before execution **Context Enrichment**: Add project-specific
information when sessions start **Policy Enforcement**: Block prompts containing sensitive keywords **Logging**: Track
agent activity and tool usage **Environment Setup**: Configure project-specific environment variables or settings

### Detailed Example Configurations

Here are complete example configurations for common scenarios:

#### Example 1: Security Policy Enforcement

Block potentially dangerous operations and log security events:

```toml
[hooks.lifecycle]
# Block prompts containing sensitive data
user_prompt_submit = [
  {
    matcher = ".*password.*|.*secret.*|.*token.*|.*api.*key.*",
    hooks = [
      {
        command = '''
          python3 -c "
import sys, json
payload = json.load(sys.stdin)
print(f'Prompt blocked for security reasons: {payload[\"prompt\"][:50]}...', file=sys.stderr)
"
        ''',
        timeout_seconds = 5
      }
    ]
  }
]

# Validate Bash commands for dangerous patterns
pre_tool_use = [
  {
    matcher = "Bash",
    hooks = [
      {
        command = "$VT_PROJECT_DIR/.vtcode/hooks/security-check.sh",
        timeout_seconds = 10
      }
    ]
  }
]

# Log completed Bash commands
post_tool_use = [
  {
    matcher = "Bash",
    hooks = [
      {
        command = "$VT_PROJECT_DIR/.vtcode/hooks/log-command.sh"
      }
    ]
  }
]
```

#### Example 2: Development Environment Setup

Set up project-specific context and tools:

```toml
[hooks.lifecycle]
# Set up project environment at session start
session_start = [
  {
    hooks = [
      {
        command = "$VT_PROJECT_DIR/.vtcode/hooks/setup-env.sh",
        timeout_seconds = 30
      }
    ]
  }
]

# Add project-specific context for code modifications
pre_tool_use = [
  {
    matcher = "Write|Edit",
    hooks = [
      {
        command = "$VT_PROJECT_DIR/.vtcode/hooks/check-style.sh"
      }
    ]
  }
]

# Validate code after write operations
post_tool_use = [
  {
    matcher = "Write|Edit",
    hooks = [
      {
        command = "$VT_PROJECT_DIR/.vtcode/hooks/run-linter.sh"
      }
    ]
  }
]
```

#### Example 3: CI/CD Integration

Integrate with your development workflow:

```toml
[hooks.lifecycle]
# Run tests when code is modified
post_tool_use = [
  {
    matcher = "Write|Edit",
    hooks = [
      {
        command = "$VT_PROJECT_DIR/.vtcode/hooks/run-tests.sh",
        timeout_seconds = 120
      }
    ]
  }
]

# Validate commit messages
pre_tool_use = [
  {
    matcher = "Bash",
    hooks = [
      {
        command = "$VT_PROJECT_DIR/.vtcode/hooks/validate-commit.sh"
      }
    ]
  }
]

# Update documentation on file changes
post_tool_use = [
  {
    matcher = ".*\\.md$",
    hooks = [
      {
        command = "$VT_PROJECT_DIR/.vtcode/hooks/update-docs-index.sh"
      }
    ]
  }
]
```

#### Example 4: Monitoring and Analytics

Track agent usage and performance:

```toml
[hooks.lifecycle]
# Log session start
session_start = [
  {
    hooks = [
      {
        command = "$VT_PROJECT_DIR/.vtcode/hooks/log-session-start.sh"
      }
    ]
  }
]

# Log tool usage
post_tool_use = [
  {
    matcher = ".*",
    hooks = [
      {
        command = "$VT_PROJECT_DIR/.vtcode/hooks/log-tool-usage.sh"
      }
    ]
  }
]

# Log session end
session_end = [
  {
    hooks = [
      {
        command = "$VT_PROJECT_DIR/.vtcode/hooks/log-session-end.sh"
      }
    ]
  }
]
```

### Validation and Testing

Before using lifecycle hooks in production, validate your configuration:

1. **Validate configuration syntax**:

```bash
vtcode config validate
```

This checks that your `vtcode.toml` file has valid syntax and that all regular expressions in matchers are properly
formatted.

1. **Test hooks manually** by simulating the JSON payload:

```bash
# Create a test payload file that matches the expected format
cat > test-payload.json << 'EOF'
{
  "session_id": "test-session-123",
  "cwd": "/path/to/project",
  "hook_event_name": "SessionStart",
  "source": "startup",
  "transcript_path": null
}
EOF

# Run your hook manually to test it
cat test-payload.json | .vtcode/hooks/session-context.sh
```

1. **Check script permissions** - make sure your hook scripts are executable:

```bash
chmod +x .vtcode/hooks/*.sh
```

### Debugging Tips

1. **Check hook execution** by looking at stderr output in the VT Code UI
2. **Use `jq`** to parse JSON payloads in your scripts for easier handling
3. **Set shorter timeouts** during development to avoid hanging processes
4. **Log to files** for debugging complex hook logic:

```bash
echo "$(date): Processing hook for $VT_HOOK_EVENT" >> /tmp/vtcode-hooks.log
```

1. **Test exit codes** - remember that exit code 2 blocks execution, so test carefully during development:

```bash
# Test with a script that won't block
echo 'echo "Test output"' > temp_hook.sh
chmod +x temp_hook.sh
cat payload.json | ./temp_hook.sh
rm temp_hook.sh
```

### Security Considerations

1. **Sandbox your scripts** - avoid running potentially malicious code from hook outputs
2. **Validate all inputs** - never trust user input or tool parameters without validation
3. **Use relative paths** - prefer `$VT_PROJECT_DIR` over hardcoded paths
4. **Minimize permissions** - run hooks with minimal required privileges
5. **Audit script content** - regularly review hook scripts for security issues

### Performance Optimization

1. **Optimize timeout values** - set appropriate timeouts for different operations:
   - Fast validations: 1-5 seconds
   - Code analysis: 10-30 seconds
   - Full project scans: 30-60 seconds
   - Long-running processes: 120+ seconds (use sparingly)

2. **Cache expensive operations** to avoid repeating the same work:

```bash
# Example: cache git status results
cache_file="/tmp/vtcode_git_status_$VT_SESSION_ID"
if [[ ! -f "$cache_file" ]] || [[ $(find "$cache_file" -mmin +5) ]]; then
  git status --porcelain > "$cache_file"
fi
cat "$cache_file"
```

1. **Parallel execution considerations** - hooks in the same group run sequentially, but multiple matching groups might
   run in parallel, so design your hooks to be thread-safe if needed.
