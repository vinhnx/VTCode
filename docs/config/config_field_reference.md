# Config Field Reference

Generated from `vtcode-config` schema (`VTCodeConfig`) for complete field coverage.
Path defaults under the home directory are shown as `~/...`; their layout follows the
platform that generated this file (macOS and Linux place state and cache dirs differently).

Regenerate:

```bash
python3 scripts/generate_config_field_reference.py
```

| Field | Type | Required | Default | Description |
| ------- | ------ | ---------- | --------- | ------------- |
| `acp.enabled` | `boolean` | no | `false` | Globally enable the ACP bridge |
| `acp.zed.auth.auth_url` | `null \| string` | no | `null` | URL where users can get their API key (optional, for UI display) |
| `acp.zed.auth.default_method` | `string` | no | `"agent"` | Default authentication method for ACP agents Options: "agent" (default - agent handles auth), "env_var", "terminal" |
| `acp.zed.auth.env_var_name` | `null \| string` | no | `null` | Environment variable name for auth (used when default_method is "env_var") Examples: "OPENAI_API_KEY", "ANTHROPIC_API_KEY" |
| `acp.zed.enabled` | `boolean` | no | `false` | Enable Zed integration |
| `acp.zed.tools.list_files` | `boolean` | no | `true` | Toggle the list_files function bridge |
| `acp.zed.tools.read_file` | `boolean` | no | `true` | Toggle the read_file function bridge |
| `acp.zed.transport` | `string` | no | `"stdio"` | Transport used to communicate with the Zed client |
| `acp.zed.workspace_trust` | `string` | no | `"full_auto"` | Desired workspace trust level when running under ACP |
| `agent.allow_reasoning_effort_downgrade` | `boolean` | no | `false` | Permit a lower supported effort with an explicit harness diagnostic. |
| `agent.api_key_env` | `string` | no | `"ANTHROPIC_API_KEY"` | Environment variable that stores the API key for the active provider |
| `agent.checkpointing.enabled` | `boolean` | no | `true` | Enable automatic checkpoints after each successful turn |
| `agent.checkpointing.max_age_days` | `integer \| null` | no | `30` | Maximum age in days before checkpoints are removed automatically (None disables) |
| `agent.checkpointing.max_snapshots` | `integer` | no | `50` | Maximum number of checkpoints to retain on disk |
| `agent.checkpointing.storage_dir` | `null \| string` | no | `null` | Optional custom directory for storing checkpoints (relative to workspace or absolute) |
| `agent.circuit_breaker.enabled` | `boolean` | no | `true` | Enable circuit breaker functionality |
| `agent.circuit_breaker.failure_threshold` | `integer` | no | `7` | Number of consecutive failures before opening circuit |
| `agent.circuit_breaker.max_open_circuits` | `integer` | no | `3` | Number of open circuits before triggering pause |
| `agent.circuit_breaker.pause_on_open` | `boolean` | no | `true` | Pause and ask user when circuit opens (vs auto-backoff) |
| `agent.circuit_breaker.recovery_cooldown` | `integer` | no | `60` | Cooldown period between recovery prompts (seconds) |
| `agent.codex_app_server.args` | `array` | no | `["app-server"]` | Arguments passed before VT Code appends `--listen stdio://`. |
| `agent.codex_app_server.args[]` | `string` | no | `-` | - |
| `agent.codex_app_server.command` | `string` | no | `"codex"` | Executable used to launch the official Codex app-server sidecar. |
| `agent.codex_app_server.experimental_features` | `boolean` | no | `false` | Enable experimental Codex app-server sidecar features. |
| `agent.codex_app_server.startup_timeout_secs` | `integer` | no | `10` | Maximum startup handshake time when launching the sidecar. |
| `agent.credential_storage_mode` | `string` | no | `"file"` | Preferred storage backend for credentials (OAuth tokens, API keys, etc.) - `keyring`: Use OS-specific secure storage (macOS Keychain, Windows Credential Manager, Linux Secret Service), with encrypted-file fallback when unavailable. - `file`: Use AES-256-GCM encrypted file with machine-derived key - `auto`: Try keyring first, fall back to file if unavailable |
| `agent.custom_api_keys` | `object` | no | `-` | Provider/key identities captured from interactive configuration flows Note: Actual API keys are stored securely in the configured credential backend (OS keyring when available, otherwise encrypted file storage). Keys use `<provider>/<environment-variable>` identity keys and this field only tracks which identities have keys stored (for UI/migration purposes). The keys themselves are NOT serialized to the config file for security. |
| `agent.custom_api_keys.*` | `string` | no | `-` | - |
| `agent.default_model` | `string` | no | `"claude-opus-5-6"` | Default model for new conversations. |
| `agent.enable_self_review` | `boolean` | no | `false` | Enable an extra self-review pass to refine final responses |
| `agent.enable_split_tool_results` | `boolean` | no | `true` | Enable split tool results for massive token savings (Phase 4) When enabled, tools return dual-channel output: - llm_content: Concise summary sent to LLM (token-optimized, 53-95% reduction) - ui_content: Rich output displayed to user (full details preserved) Applies to: exec_command, code_search, apply_patch, and retained internal helpers Default: true (opt-out for compatibility), recommended for production use |
| `agent.external_acp.args` | `array \| null` | no | `-` | Arguments that replace the preset's default arguments. Derived flags (sandbox, model, reasoning effort) are still appended unless already present. Repository-controlled configuration cannot set this. |
| `agent.external_acp.args[]` | `string` | no | `-` | - |
| `agent.external_acp.command` | `null \| string` | no | `-` | Executable to launch. Unset uses the preset default (`agy`, `copilot`, ...). Repository-controlled configuration cannot set this. |
| `agent.external_acp.env` | `object` | no | `-` | Extra environment variables for the agent process. The parent environment is otherwise filtered to a per-agent allowlist. Values are never logged. Repository-controlled configuration cannot set this. |
| `agent.external_acp.env.*` | `string` | no | `-` | - |
| `agent.external_acp.model` | `null \| string` | no | `-` | Model for the agent: passed at launch to agents that select models by flag (Copilot CLI), or applied as the session model config option to agents that advertise one (Codex ACP). Unset leaves the agent's own default. |
| `agent.external_acp.permission_timeout_secs` | `integer` | no | `300` | How long a permission prompt waits before it is answered as a denial. |
| `agent.external_acp.reasoning_effort` | `null \| string` | no | `-` | Reasoning effort passed at launch to agents that accept it (Copilot CLI). Changing it takes effect on the next launch. |
| `agent.external_acp.sandbox` | `boolean` | no | `true` | Ask the agent to run its tools in its own sandbox, for agents that support one. Repository-controlled configuration cannot disable it. |
| `agent.external_acp.startup_timeout_secs` | `integer` | no | `30` | Maximum time for the agent to start and complete the ACP handshake. |
| `agent.harness.async_approval.auto_approve_below_usd` | `number` | no | `0.1` | Accepted for compatibility but has no effect: nothing is auto-approved by cost. |
| `agent.harness.async_approval.auto_approve_timeout_secs` | `integer \| null` | no | `null` | Accepted for compatibility but has no effect: nothing is auto-approved by time. |
| `agent.harness.async_approval.enabled` | `boolean` | no | `false` | Accepted for compatibility but has no effect: out-of-band approval is not implemented. |
| `agent.harness.async_approval.notify_command` | `null \| string` | no | `null` | Accepted for compatibility but has no effect: see `enabled`. |
| `agent.harness.async_approval.timeout_secs` | `integer` | no | `3600` | Accepted for compatibility but has no effect: see `enabled`. |
| `agent.harness.auto_compaction_enabled` | `boolean` | no | `true` | Enable automatic context compaction when token pressure crosses threshold. Enabled by default. When disabled, normal threshold-triggered automatic compaction is skipped; the bounded post-tool recovery path may still compact the older prefix as a safety fallback after a provider failure. |
| `agent.harness.auto_compaction_instructions` | `null \| string` | no | `null` | Optional custom instructions for the compaction summarization prompt. When set, replaces the default Anthropic compaction prompt entirely. Useful for tool-use scenarios to prevent the model from calling tools during summarization. Only applies to Anthropic provider. |
| `agent.harness.auto_compaction_pause_after` | `boolean` | no | `false` | Whether to pause after compaction (Anthropic only). When true and compaction triggers, the API returns early with `stop_reason: "compaction"` and only the compaction block. The caller can then insert additional messages before the model generates its text response. |
| `agent.harness.auto_compaction_threshold_tokens` | `integer \| null` | no | `null` | Optional absolute compaction threshold (tokens) for native and local compaction. When set, this may lower the trigger but cannot bypass the resolved model capacity or `context.max_context_tokens` safety ceiling. The next response budget is reserved before deriving the trigger. |
| `agent.harness.budget_warning_threshold` | `number` | no | `0.75` | Fraction of `max_budget_usd` at which VT Code emits a one-time near-budget warning. Ignored when `max_budget_usd` is unset. |
| `agent.harness.compact_on_model_switch` | `boolean` | no | `true` | Automatically compact conversation context when the main session model or provider is switched mid-conversation, so the newly selected model starts from a summary instead of the outgoing model's raw trace. Default: true. Disable to keep the full history across a model switch. |
| `agent.harness.confidence_escalation.always_escalate_tools` | `array` | no | `["delete_file", "remove", "rm"]` | Tool names that always trigger escalation regardless of confidence. These are matched against the tool call's function name. |
| `agent.harness.confidence_escalation.always_escalate_tools[]` | `string` | no | `-` | - |
| `agent.harness.confidence_escalation.confidence_threshold` | `number` | no | `0.7` | Minimum p_success threshold (0.0–1.0). Tools whose estimated success probability falls below this threshold trigger escalation. |
| `agent.harness.confidence_escalation.cost_threshold_usd` | `number` | no | `0.05` | Maximum estimated cost in USD before escalation. Tool calls whose estimated cost exceeds this threshold trigger escalation. |
| `agent.harness.confidence_escalation.enabled` | `boolean` | no | `false` | Master switch. Default: false (opt-in). |
| `agent.harness.confidence_escalation.max_replan_attempts` | `integer` | no | `3` | Maximum number of re-plan attempts via conversation injection before prompting the user. The agent sees a structured message explaining which tools were blocked and is asked to try a different approach. |
| `agent.harness.confidence_escalation.max_total_escalations` | `integer` | no | `5` | Maximum total escalations (across all chain steps) before aborting with partial results. Must be >= max_replan_attempts. |
| `agent.harness.confidence_escalation.plan_mode_only` | `boolean` | no | `false` | When true, only escalate during PlanBuildEvaluate orchestration mode. During single-mode or other orchestration modes, escalation is skipped. |
| `agent.harness.confidence_escalation.prompt_user_on_exhaust` | `boolean` | no | `true` | Whether to prompt the user when the escalation chain is exhausted. When false, the chain falls through directly to abort-with-partial-results. |
| `agent.harness.confidence_escalation.use_llm_confidence` | `boolean` | no | `false` | Whether to solicit LLM-based confidence estimation alongside heuristics. When false (default), only heuristic signals (error history, tool class) are used to estimate p_success. |
| `agent.harness.context_reset_mode` | `string` | no | `"off"` | When to trigger a context reset — starting a clean session from external artifacts only, discarding conversation history. Distinct from compaction (which preserves conversational continuity). Default: `off` (carry forward history as before). |
| `agent.harness.context_reset_stall_threshold` | `integer` | no | `2` | Number of consecutive stall turns before `on_stall` context reset triggers. Ignored unless `context_reset_mode = "on_stall"`. Default: 2. |
| `agent.harness.continuation.auto_continue_tracker` | `boolean` | no | `true` | Auto-continue while the task tracker has incomplete steps. Default: true. |
| `agent.harness.continuation.cross_turn_turns` | `integer` | no | `32` | Bounded cross-turn auto-continue turns after a recoverable end (budget/preview/tool-free recovery) or on resume while tracker work remains. The episode budget **progress-resets** when any tracker step completes. `0` disables cross-turn tracker auto-queue (in-turn continuation still applies when `auto_continue_tracker` is true). Default: 32. |
| `agent.harness.continuation.goal_stall_turns` | `integer` | no | `3` | Consecutive automatic goal turns ending with the same remaining work (normalized last paragraph of the final response), or calling no tool, that pause the goal as stalled. Automatic task-tracker turns without a goal stop the same way unless a step was completed. A stall needs a repeat, so `1` acts as `2`. `0` disables stall detection. Default: 3. |
| `agent.harness.continuation.goal_turns` | `integer` | no | `12` | Automatic `/goal` continuation turns per activation. Every machine-queued turn admitted while a goal is active (goal continuation, task tracker, plan, recovery, verification, monitor, or background-completion follow-up) charges this allowance. When it is spent the goal pauses and `/goal resume` grants a fresh allowance. `0` disables automatic turns while a goal is active. Default: 12. |
| `agent.harness.continuation_policy` | `string` | no | `"all"` | Controls whether harness-managed continuation loops are enabled. |
| `agent.harness.event_log_path` | `null \| string` | no | `null` | Optional compatibility/export JSONL path for harness events. Canonical events are always stored under the workspace session store; unset configuration creates no global harness file. |
| `agent.harness.inspection.mode` | `string` | no | `"warn"` | Whether missing source exposure blocks mutations. |
| `agent.harness.max_budget_usd` | `null \| number` | no | `null` | Optional maximum estimated API cost in USD before VT Code stops the session. |
| `agent.harness.max_parallel_tool_calls` | `integer` | no | `4` | Maximum number of tool calls that may execute concurrently within a single parallel batch. Set to `0` to disable the cap (unlimited concurrency). Default: 4. |
| `agent.harness.max_revision_rounds` | `integer` | no | `2` | Maximum generator revision rounds after evaluator rejection. |
| `agent.harness.max_tool_retries` | `integer` | no | `2` | Maximum retries for retryable tool errors |
| `agent.harness.max_tool_wall_clock_secs` | `integer` | no | `600` | Maximum wall clock time (seconds) for tool execution in a turn |
| `agent.harness.orchestration_mode` | `string` | no | `"plan_build_evaluate"` | Select the exec/full-auto harness orchestration path. |
| `agent.harness.skeptic_panel.enabled` | `boolean` | no | `false` | Master switch. Default: false (opt-in). |
| `agent.harness.skeptic_panel.models` | `array` | no | `[]` | Model identifiers to run as skeptic evaluators (in addition to the primary evaluator). Empty when `enabled = false`. |
| `agent.harness.skeptic_panel.models[]` | `string` | no | `-` | - |
| `agent.harness.tool_result_clearing.clear_at_least_tokens` | `integer` | no | `30000` | - |
| `agent.harness.tool_result_clearing.clear_tool_inputs` | `boolean` | no | `true` | Replace paired `tool_calls[].function.arguments` for stubbed results. Leaving inputs in place keeps full `apply_patch`/`write_file` bodies on every request after the result was already reclaimed. Defaults to `true`; set `false` to opt out. Bare `#[serde(default)]` on a `bool` is `false`, so this field names its default fn explicitly. |
| `agent.harness.tool_result_clearing.enabled` | `boolean` | no | `true` | Enables native or request-only local clearing; set `false` to opt out. Durable history and events retain full outputs. |
| `agent.harness.tool_result_clearing.keep_recent_tool_batches` | `integer` | no | `2` | Local clearing additionally protects the newest assistant messages with tool calls, selected by originating message order (default 2). Protection is the union with keep_tool_uses; 0 restores count-based batch retention. Native Anthropic context edits continue to use keep_tool_uses only. |
| `agent.harness.tool_result_clearing.keep_tool_uses` | `integer` | no | `2` | Protect newest results. Local clearing also retains all results from their originating assistant tool-call batches, matching call IDs across reordered completions and intervening directives. |
| `agent.harness.tool_result_clearing.trigger_tokens` | `integer \| null` | no | `null` | Token count at which clearing starts. Unset (the default) scales with the model: 60% of the provider/session budget after the output reserve, and for local clearing also after system/tool-schema overhead (minimum positive value: 1), or 40000 when the capacity is unknown. A configured value must be positive and only lowers that point, except for an unknown capacity, where it applies as written. |
| `agent.harness.verification.auto_execute` | `boolean` | no | `true` | Run missing interactive completion checks through the normal pipeline. Default: true. False disables automatic interactive execution and corrective recovery; headless mandatory verification remains required. |
| `agent.harness.verification.cross_turn_turns` | `integer` | no | `2` | Legacy cross-turn recovery bound. Zero disables the corrective pass; nonzero values permit at most one pass per request. Default: 2 for compatibility. |
| `agent.harness.verification.default_verifier_override` | `null \| string` | no | `null` | Explicit verifier command overriding project-marker detection (e.g. `"cargo nextest run -p mycrate"`). Must be a standalone verifier or pure `&&` chain; pipes and `;`/`\|\|` joins are rejected at use. |
| `agent.harness.verification.in_turn_attempts` | `integer` | no | `2` | Legacy in-turn recovery bound. Zero disables the corrective pass; nonzero values permit at most one pass. Default: 2 for compatibility. |
| `agent.harness.verification.max_consecutive_failures` | `integer` | no | `3` | Consecutive failed harness auto-verifications before escalation to a manual blocked handoff carrying the failure log. Reset by any success, completed turn, or fresh user input. Default: 3. |
| `agent.idle_turn_limit` | `integer` | no | `3` | Maximum consecutive idle turns (no tool calls, no meaningful response) before the agent runner treats the session as stalled and aborts the loop. |
| `agent.include_structured_reasoning_tags` | `boolean \| null` | no | `null` | Controls inclusion of the structured reasoning tag instructions block. Behavior: - `Some(true)`: always include structured reasoning instructions. - `Some(false)`: never include structured reasoning instructions. - `None` (default): omit structured reasoning instructions in every prompt mode. Models with native reasoning do not need visible reasoning tags, so the block is opt-in for users who want tag-based reasoning guidance. |
| `agent.include_temporal_context` | `boolean` | no | `true` | Include current date/time in system prompt for temporal awareness Helps LLM understand context for time-sensitive tasks (default: true) |
| `agent.include_working_directory` | `boolean` | no | `true` | Include current working directory in system prompt (default: true) |
| `agent.instruction_excludes` | `array` | no | `[]` | Instruction files or globs to exclude from AGENTS.md and rules discovery |
| `agent.instruction_excludes[]` | `string` | no | `-` | - |
| `agent.instruction_files` | `array` | no | `[]` | Additional instruction files or globs to merge into the hierarchy |
| `agent.instruction_files[]` | `string` | no | `-` | - |
| `agent.instruction_import_max_depth` | `integer` | no | `5` | Maximum recursive `@path` import depth for instruction and rule files |
| `agent.instruction_max_bytes` | `integer` | no | `16384` | Maximum bytes of instruction content to load from AGENTS.md/CLAUDE.md hierarchy |
| `agent.max_conversation_turns` | `integer` | no | `150` | Maximum number of conversation turns before auto-termination |
| `agent.max_review_passes` | `integer` | no | `1` | Maximum number of self-review passes |
| `agent.max_system_prompt_tokens` | `integer` | no | `8000` | Soft token budget for the fully composed system prompt (character-based estimate, ~4 chars/token). Includes workspace instructions, guidelines, and runtime addenda on top of the base prompt. |
| `agent.max_task_retries` | `integer` | no | `2` | Maximum number of retries for one model request (default: 2) When a request fails due to retryable errors (timeout, network, 503, etc.), it is sent again up to this many times with exponential backoff. The conversation and finished work are kept; the task is not restarted. |
| `agent.onboarding.chat_placeholder` | `null \| string` | no | `null` | Placeholder suggestion for the chat input bar |
| `agent.onboarding.enabled` | `boolean` | no | `true` | Toggle onboarding message rendering |
| `agent.onboarding.guideline_highlight_limit` | `integer` | no | `3` | Maximum number of guideline bullets to surface |
| `agent.onboarding.include_guideline_highlights` | `boolean` | no | `true` | Whether to include AGENTS.md/CLAUDE.md highlights in onboarding message |
| `agent.onboarding.include_language_summary` | `boolean` | no | `false` | Whether to include language summary in onboarding message |
| `agent.onboarding.include_project_overview` | `boolean` | no | `true` | Whether to include project overview in onboarding message |
| `agent.onboarding.include_recommended_actions_in_welcome` | `boolean` | no | `false` | Whether to surface suggested actions inside the welcome text banner |
| `agent.onboarding.include_usage_tips_in_welcome` | `boolean` | no | `false` | Whether to surface usage tips inside the welcome text banner |
| `agent.onboarding.intro_text` | `string` | no | `"Let's get oriented. I preloaded workspace context so we can move fast."` | Introductory text shown at session start |
| `agent.onboarding.recommended_actions` | `array` | no | `["Review the highlighted guidelines and share the task you want to tackle.", "Ask for a workspace tour if you need mo...` | Recommended follow-up actions to display |
| `agent.onboarding.recommended_actions[]` | `string` | no | `-` | - |
| `agent.onboarding.usage_tips` | `array` | no | `["Describe your current coding goal or ask for a quick status overview.", "Reference AGENTS.md/CLAUDE.md guidelines w...` | Tips for collaborating with the agent effectively |
| `agent.onboarding.usage_tips[]` | `string` | no | `-` | - |
| `agent.open_responses.emit_events` | `boolean` | no | `true` | Emit Open Responses events to the event sink When true, streaming events follow Open Responses format (response.created, response.output_item.added, response.output_text.delta, etc.) |
| `agent.open_responses.enabled` | `boolean` | no | `false` | Enable Open Responses specification compliance layer When true, VT Code emits semantic streaming events alongside internal events Default: false (opt-in feature) |
| `agent.open_responses.include_extensions` | `boolean` | no | `true` | Include VT Code extension items (vtcode:file_change, vtcode:web_search, etc.) When false, extension items are omitted from the Open Responses output |
| `agent.open_responses.include_reasoning` | `boolean` | no | `true` | Include reasoning items in Open Responses output When true, model reasoning/thinking is exposed as reasoning items |
| `agent.open_responses.map_tool_calls` | `boolean` | no | `true` | Map internal tool calls to Open Responses function_call items When true, command executions and MCP tool calls are represented as function_call items |
| `agent.persistent_memory.auto_write` | `boolean` | no | `true` | Write durable memory after completed turns and session finalization |
| `agent.persistent_memory.directory_override` | `null \| string` | no | `null` | Optional user-local directory override for persistent memory storage |
| `agent.persistent_memory.enabled` | `boolean` | no | `false` | Toggle main-session persistent memory for this repository. Natural-language saves resolve "it", "this", and "that" only against the immediately preceding assistant answer and require confirmation; identity names and aliases are stored as preferences. |
| `agent.persistent_memory.memories.batch_concurrency` | `integer` | no | `8` | Maximum concurrent per-session reads during batch extraction. |
| `agent.persistent_memory.memories.batch_sessions` | `integer` | no | `50` | Number of recent sessions scanned by batch memory extraction (`run_batch_memory_extraction` / `/memory rebuild --batch`). |
| `agent.persistent_memory.memories.consolidation_model` | `null \| string` | no | `null` | Overrides the model used for global memory consolidation. |
| `agent.persistent_memory.memories.extract_model` | `null \| string` | no | `null` | Overrides the model used for per-thread memory extraction. |
| `agent.persistent_memory.memories.generate_memories` | `boolean` | no | `true` | Controls whether newly completed threads can be stored as memory-generation inputs. |
| `agent.persistent_memory.memories.use_memories` | `boolean` | no | `true` | Controls whether VT Code injects existing memories into future sessions. |
| `agent.persistent_memory.startup_byte_limit` | `integer` | no | `25600` | Startup byte budget scanned from memory_summary.md before VT Code renders a compact startup summary |
| `agent.persistent_memory.startup_line_limit` | `integer` | no | `200` | Startup line budget scanned from memory_summary.md before VT Code renders a compact startup summary |
| `agent.persistent_memory.startup_token_budget` | `integer` | no | `5000` | Startup token budget for the injected memory excerpt. `0` disables the token cap and keeps only the line/byte budgets. |
| `agent.project_doc_fallback_filenames` | `array` | no | `[]` | Additional filenames to check when AGENTS.md is absent at a directory level. |
| `agent.project_doc_fallback_filenames[]` | `string` | no | `-` | - |
| `agent.project_doc_max_bytes` | `integer` | no | `16384` | Deprecated and ignored: kept so existing configs still parse. Instruction loading, including welcome-screen highlights, uses `instruction_max_bytes`. |
| `agent.prompt_suggestions.enabled` | `boolean` | no | `true` | Enable inline prompt suggestions in the chat composer. |
| `agent.prompt_suggestions.model` | `string` | no | `""` | Lightweight model to use for suggestions. Leave empty to auto-select an efficient sibling of the main model. |
| `agent.prompt_suggestions.show_cost_notice` | `boolean` | no | `true` | Whether VT Code should remind users that LLM-backed suggestions consume tokens. |
| `agent.prompt_suggestions.temperature` | `number` | no | `0.3` | Temperature for inline prompt suggestion generation (0.0-1.0). |
| `agent.provider` | `string` | no | `"anthropic"` | Active provider for single-agent runs. External ACP preset ids (`antigravity`, `copilot-cli`, `codex-acp`) select a vendor agent VT Code drives over ACP instead of a native provider. |
| `agent.reasoning_effort` | `string` | no | `"none"` | Reasoning depth for capable models (none to max). |
| `agent.refine_prompts_enabled` | `boolean` | no | `false` | Enable prompt refinement pass before sending to LLM |
| `agent.refine_prompts_max_passes` | `integer` | no | `1` | Max refinement passes for prompt writing |
| `agent.refine_prompts_model` | `string` | no | `""` | Optional model override for the refiner (empty = auto pick efficient sibling) |
| `agent.refine_temperature` | `number` | no | `0.3` | Temperature for prompt refinement (0.0-1.0). |
| `agent.require_plan_confirmation` | `boolean` | no | `true` | Require user confirmation before executing a plan generated in planning workflow When true, exiting planning workflow shows the implementation blueprint and requires explicit user approval before enabling edit tools. |
| `agent.shell_prompt_profile` | `string` | no | `"auto"` | Shell syntax profile used in model-facing command examples. This controls prompt wording only; command policy remains in the runtime. Values: auto, unix_like, powershell. |
| `agent.small_model.enabled` | `boolean` | no | `true` | Enable small model tier for efficient operations |
| `agent.small_model.model` | `string` | no | `""` | Provider-specific model ID for efficient operations. Leave empty to auto-select a lightweight sibling of the main model |
| `agent.small_model.temperature` | `number` | no | `0.3` | Temperature for small model responses (0.0-1.0). |
| `agent.small_model.use_for_git_history` | `boolean` | no | `true` | Enable small model for git history processing |
| `agent.small_model.use_for_large_reads` | `boolean` | no | `true` | Enable small model for large file reads (>50KB) |
| `agent.small_model.use_for_memory` | `boolean` | no | `true` | Enable small model for persistent memory classification and summary refresh |
| `agent.small_model.use_for_web_summary` | `boolean` | no | `true` | Enable small model for web content summarization |
| `agent.system_prompt_budget_warning` | `boolean` | no | `true` | Warn when the composed system prompt exceeds `max_system_prompt_tokens`. |
| `agent.system_prompt_file` | `null \| string` | no | `-` | Explicit system prompt override file. When set, the file's contents replace the composed base system prompt (highest precedence, above workspace and user `SYSTEM.md` files). Set via `--system-prompt-file`. |
| `agent.system_prompt_mode` | `string` | no | `"minimal"` | System prompt mode controlling prompt verbosity and token overhead. Options target lean base prompts: minimal (~500 tokens), lightweight (~750 tokens), default and specialized (~900 tokens) before dynamic runtime addenda. |
| `agent.temperature` | `number` | no | `0.7` | Sampling temperature (0.0 precise to 1.0 creative). |
| `agent.temporal_context_use_utc` | `boolean` | no | `false` | Use UTC instead of local time for temporal context in system prompts |
| `agent.theme` | `string` | no | `"noir"` | UI theme identifier controlling ANSI styling. When no config sets it, a light terminal uses `vitesse-light`. |
| `agent.todo_planning_mode` | `boolean` | no | `true` | Enable TODO planning helper mode for structured task management |
| `agent.tool_documentation_mode` | `string` | no | `"progressive"` | Tool documentation mode controlling token overhead for tool definitions Options: minimal, progressive (default, ~1.8k tokens for the builtin catalog), full Progressive: complete tool and parameter descriptions; only unusually long tails are trimmed at a sentence boundary (recommended) Minimal: first sentence of each tool description and no parameter descriptions (power users) Full: every tool and parameter description sent unmodified |
| `agent.trim_system_prompt` | `boolean` | no | `true` | Trim low-priority advisory system prompt sections when over budget. Base, shell-safety, and active-tool contracts are never trimmed. |
| `agent.ui_surface` | `string` | no | `"inline"` | Preferred rendering surface for the interactive chat UI (inline by default; auto, alternate, inline) |
| `agent.user_instructions` | `null \| string` | no | `null` | Custom instructions provided by the user via configuration to guide agent behavior |
| `agent.verbosity` | `string` | no | `"medium"` | Output verbosity for supported models (low to high). Options: "low", "medium", "high". |
| `agent.vibe_coding.enable_conversation_memory` | `boolean` | no | `true` | Enable conversation memory for pronoun resolution |
| `agent.vibe_coding.enable_entity_resolution` | `boolean` | no | `true` | Enable fuzzy entity resolution |
| `agent.vibe_coding.enable_proactive_context` | `boolean` | no | `true` | Enable proactive context gathering |
| `agent.vibe_coding.enable_pronoun_resolution` | `boolean` | no | `true` | Enable pronoun resolution (it, that, this) |
| `agent.vibe_coding.enable_relative_value_inference` | `boolean` | no | `true` | Enable relative value inference (by half, double, etc.) |
| `agent.vibe_coding.enabled` | `boolean` | no | `false` | Enable vibe coding support |
| `agent.vibe_coding.entity_index_cache` | `string` | no | `".vtcode/entity_index.json"` | Entity index cache file path (relative to workspace) |
| `agent.vibe_coding.max_context_files` | `integer` | no | `3` | Maximum files to gather for context (default: 3) |
| `agent.vibe_coding.max_context_snippets_per_file` | `integer` | no | `20` | Maximum code snippets per file (default: 20 lines) |
| `agent.vibe_coding.max_entity_matches` | `integer` | no | `5` | Maximum entity matches to return (default: 5) |
| `agent.vibe_coding.max_memory_turns` | `integer` | no | `50` | Maximum conversation turns to remember (default: 50) |
| `agent.vibe_coding.max_recent_files` | `integer` | no | `20` | Maximum recent files to track (default: 20) |
| `agent.vibe_coding.max_search_results` | `integer` | no | `5` | Maximum search results to include (default: 5) |
| `agent.vibe_coding.min_prompt_length` | `integer` | no | `5` | Minimum prompt length for refinement (default: 5 chars) |
| `agent.vibe_coding.min_prompt_words` | `integer` | no | `2` | Minimum prompt words for refinement (default: 2 words) |
| `agent.vibe_coding.track_value_history` | `boolean` | no | `true` | Track value history for inference |
| `agent.vibe_coding.track_workspace_state` | `boolean` | no | `true` | Track workspace state (file activity, value changes) |
| `auth.copilot.auth_timeout_secs` | `integer` | no | `300` | - |
| `auth.copilot.available_tools` | `array` | no | `["view", "glob", "grep"]` | - |
| `auth.copilot.available_tools[]` | `string` | no | `-` | - |
| `auth.copilot.command` | `null \| string` | no | `null` | Executable override; allowed only in system, user, or explicitly selected configuration. |
| `auth.copilot.excluded_tools` | `array` | no | `[]` | - |
| `auth.copilot.excluded_tools[]` | `string` | no | `-` | - |
| `auth.copilot.host` | `null \| string` | no | `null` | - |
| `auth.copilot.startup_timeout_secs` | `integer` | no | `20` | - |
| `auth.copilot.vtcode_tool_allowlist` | `array` | no | `["exec_command", "write_stdin", "apply_patch", "code_search"]` | - |
| `auth.copilot.vtcode_tool_allowlist[]` | `string` | no | `-` | - |
| `auth.openrouter.auto_refresh` | `boolean` | no | `true` | Whether to automatically refresh tokens |
| `auth.openrouter.callback_port` | `integer` | no | `8484` | Port for the local callback server |
| `auth.openrouter.flow_timeout_secs` | `integer` | no | `300` | Timeout in seconds for completing the OAuth browser flow. |
| `auth.openrouter.use_oauth` | `boolean` | no | `false` | Whether to use OAuth instead of API key |
| `automation.full_auto.allowed_tools` | `array` | no | `["exec_command", "write_stdin", "apply_patch", "code_search", "task_tracker", "start_planning", "request_user_input",...` | Allow-list of tools that may execute automatically. |
| `automation.full_auto.allowed_tools[]` | `string` | no | `-` | - |
| `automation.full_auto.enabled` | `boolean` | no | `false` | Enable the runtime flag once the workspace is configured for autonomous runs. |
| `automation.full_auto.max_turns` | `integer` | no | `500` | Maximum number of autonomous agent turns before the exec runner pauses. |
| `automation.full_auto.profile_path` | `null \| string` | no | `null` | Optional path to a profile describing acceptable behaviors. |
| `automation.full_auto.require_profile_ack` | `boolean` | no | `true` | Require presence of a profile/acknowledgement file before activation. |
| `automation.full_auto.verify_mutations` | `boolean` | no | `false` | Accepted for compatibility but has no effect: no verifier runs after mutating tool calls. |
| `automation.loop_engine.enabled` | `boolean` | no | `false` | Enable loop engineering mode. When false, loop-specific features (reconciler, per-iteration skills) are inactive. |
| `automation.loop_engine.max_iterations` | `integer \| null` | no | `null` | Optional circuit breaker: maximum loop iterations before the harness refuses further runs. `None` means unlimited. |
| `automation.loop_engine.preload_skills` | `array` | no | `[]` | Skill names to preload into the agent context at the start of each loop iteration. Empty means no per-iteration skill injection. |
| `automation.loop_engine.preload_skills[]` | `string` | no | `-` | - |
| `automation.loop_engine.reconcile_on_complete` | `boolean` | no | `true` | After a worktree-isolated subagent completes, run the reconciler (diff → verify → merge) automatically. |
| `automation.scheduled_tasks.enabled` | `boolean` | no | `false` | Enable scheduler tools and durable `vtcode schedule` jobs. |
| `chat.askQuestions.enabled` | `boolean` | no | `true` | Enable the Ask Questions tool in interactive chat |
| `commands.allow_glob` | `array` | no | `["git *", "cargo *", "rustc *", "python *", "python3 *", "pip *", "pip3 *", "virtualenv *", "node *", "npm *", "npm r...` | Glob patterns allowed for shell commands (applies to Bash) |
| `commands.allow_glob[]` | `string` | no | `-` | - |
| `commands.allow_list` | `array` | no | `["ls", "pwd", "cat", "grep", "find", "head", "tail", "wc", "tree", "stat", "file", "sort", "uniq", "cut", "awk", "sed...` | Commands that can be executed without prompting |
| `commands.allow_list[]` | `string` | no | `-` | - |
| `commands.allow_regex` | `array` | no | `["^(ls\|pwd\|cat\|grep\|find\|head\|tail\|wc\|echo\|printf\|read\|date\|sleep\|tree\|stat\|file\|sort\|uniq\|cut\|awk\|sed\|tar\|zip\|unzip\|...` | Regex allow patterns for shell commands |
| `commands.allow_regex[]` | `string` | no | `-` | - |
| `commands.approval_prefixes` | `array` | no | `[]` | Command prefixes that skip future shell approval prompts when matched |
| `commands.approval_prefixes[]` | `string` | no | `-` | - |
| `commands.deny_glob` | `array` | no | `["rm *", "sudo *", "chmod *", "chown *", "kill *", "pkill *", "systemctl *", "service *", "mount *", "umount *", "doc...` | Glob patterns denied for shell commands |
| `commands.deny_glob[]` | `string` | no | `-` | - |
| `commands.deny_list` | `array` | no | `["rm", "rm -rf /", "rm -rf ~", "rm -rf /*", "rm -rf /home", "rm -rf /usr", "rm -rf /etc", "rm -rf /var", "rm -rf /opt...` | Commands that are always denied |
| `commands.deny_list[]` | `string` | no | `-` | - |
| `commands.deny_regex` | `array` | no | `["rm\\s+(-rf\|--force)", "sudo\\s+.*", "chmod\\s+.*", "chown\\s+.*", "docker\\s+run\\s+.*--privileged", "kubectl\\s+(d...` | Regex deny patterns for shell commands |
| `commands.deny_regex[]` | `string` | no | `-` | - |
| `commands.extra_path_entries` | `array` | no | `["$HOME/.cargo/bin", "$HOME/.local/bin", "/opt/homebrew/bin", "/usr/local/bin", "$HOME/.asdf/bin", "$HOME/.asdf/shims...` | Additional directories that should be searched/prepended to PATH for command execution |
| `commands.extra_path_entries[]` | `string` | no | `-` | - |
| `computer_use.browser_build` | `null \| string` | no | `null` | Approved static build served to the browser target. Required before turns can run, but not before the switch can persist: Settings enables first and guides to the target second, and turns fail closed until a target is set. Must be absolute when present. Existence is verified at launch, not here. |
| `computer_use.decisions_review` | `boolean` | no | `false` | Ask OpenAI Decisions to review each proposed batch for prompt injection and task drift before execution. A suspect batch or a review that cannot conclude (timeout, request failure, inconclusive answer) halts the turn; only OpenAI providers whose route supports Decisions are reviewed, and anything else proceeds on human approval alone. Uses OpenAI API billing. |
| `computer_use.enabled` | `boolean` | no | `false` | Opt-in marker. Works with any model on OpenAI or Anthropic native computer-use routes. The feature stays inert unless this is true. |
| `computer_use.image` | `string` | no | `"vtcode-computer-use-browser:1.65.1"` | Pinned browser container image (tag or digest, never `latest`). |
| `computer_use.max_actions_per_turn` | `integer` | no | `50` | Maximum actions executed in one approved turn. |
| `computer_use.turn_timeout_secs` | `integer` | no | `300` | Wall-clock budget for one approved turn, in seconds. |
| `context.dynamic.enabled` | `boolean` | no | `true` | Enable dynamic context discovery features |
| `context.dynamic.max_spooled_files` | `integer` | no | `100` | Maximum number of spooled files to keep |
| `context.dynamic.persist_history` | `boolean` | no | `true` | Enable persisting conversation history during summarization |
| `context.dynamic.retained_user_messages` | `integer` | no | `4` | Maximum number of recent user messages to retain verbatim during local compaction |
| `context.dynamic.spool_max_age_secs` | `integer` | no | `3600` | Maximum age in seconds for spooled tool output files before cleanup |
| `context.dynamic.sync_mcp_tools` | `boolean` | no | `true` | Enable syncing MCP tool descriptions to .vtcode/mcp/tools/ |
| `context.dynamic.sync_skills` | `boolean` | no | `true` | Enable generating skill index in .agents/skills/index.md |
| `context.dynamic.sync_terminals` | `boolean` | no | `true` | Enable syncing terminal sessions to .vtcode/terminals/ files |
| `context.dynamic.tool_output_threshold` | `integer` | no | `8192` | Threshold in bytes above which tool outputs are spooled to files |
| `context.ledger.enabled` | `boolean` | no | `true` | - |
| `context.ledger.include_in_prompt` | `boolean` | no | `true` | Inject ledger into the system prompt each turn |
| `context.ledger.max_entries` | `integer` | no | `12` | - |
| `context.ledger.preserve_in_compression` | `boolean` | no | `true` | Preserve ledger entries during context compression |
| `context.max_context_tokens` | `integer` | no | `0` | Session context safety ceiling. Zero automatically uses the resolved model capacity. Compaction reserves the next response within this limit. |
| `context.preserve_recent_turns` | `integer` | no | `10` | Preserve recent turns during context management |
| `custom_providers` | `array` | no | `[]` | Extra OpenAI-compatible endpoints for the model picker. Define in user or system config only. |
| `custom_providers[].api_format` | `string` | no | `-` | Typed API format for the provider's default profile. |
| `custom_providers[].api_key_env` | `string` | no | `""` | Environment variable name that holds the API key for this endpoint (e.g., "MYCORP_API_KEY"). |
| `custom_providers[].auth` | `CustomProviderCommandAuthConfig \| null` | no | `-` | Optional command-backed bearer token configuration. |
| `custom_providers[].auth.args` | `array` | no | `[]` | Optional command arguments. |
| `custom_providers[].auth.args[]` | `string` | no | `-` | - |
| `custom_providers[].auth.command` | `string` | yes | `-` | Command to execute. Bare names are resolved via `PATH`. Command-backed auth is accepted only from trusted system/user or explicitly selected configuration; repository-controlled workspace/project values are rejected. |
| `custom_providers[].auth.cwd` | `null \| string` | no | `null` | Optional working directory for the token command. |
| `custom_providers[].auth.refresh_interval_ms` | `integer` | no | `300000` | Maximum age for the cached token before rerunning the command. |
| `custom_providers[].auth.timeout_ms` | `integer` | no | `5000` | Maximum time to wait for the command to complete successfully. |
| `custom_providers[].base_url` | `string` | yes | `-` | Base URL of the OpenAI-compatible API endpoint (e.g., `<https://llm.corp.example/v1>`). Non-empty custom providers from repository-controlled workspace/project layers are rejected. |
| `custom_providers[].context_window` | `integer \| null` | no | `-` | Optional context window size in tokens for models served by this endpoint. When omitted, the OpenAI-compatible provider uses its default context window size. |
| `custom_providers[].display_name` | `string` | yes | `-` | Human-friendly label shown in the TUI header, footer, and model picker (e.g., "MyCorporateName"). |
| `custom_providers[].frequency_penalty` | `null \| number` | no | `-` | Optional frequency penalty default (-2.0-2.0). |
| `custom_providers[].max_tokens` | `integer \| null` | no | `-` | Optional max output tokens default (> 0). |
| `custom_providers[].model` | `string` | no | `""` | Default model to use with this endpoint (e.g., "gpt-5-mini"). When [`models`](Self::models) is empty, this single model is what the `/model` picker offers for this provider. When [`models`](Self::models) is non-empty, this field is used as the default selection but the picker lists every entry in [`models`](Self::models). |
| `custom_providers[].models` | `array` | no | `[]` | Optional list of additional model identifiers offered by the provider. Useful for OpenAI-compatible aggregators such as Atlas Cloud that expose many models behind a single endpoint. When set, the `/model` picker shows one entry per model. When empty, the picker falls back to the single [`model`](Self::model) field. |
| `custom_providers[].models[]` | `string` | no | `-` | - |
| `custom_providers[].name` | `string` | yes | `-` | Stable provider key used for routing and persistence (e.g., "mycorp"). Must be lowercase alphanumeric with optional hyphens/underscores. |
| `custom_providers[].presence_penalty` | `null \| number` | no | `-` | Optional presence penalty default (-2.0-2.0). |
| `custom_providers[].profiles` | `object` | no | `-` | Exact model-keyed sparse capability profiles. |
| `custom_providers[].profiles.*.api_format` | `string` | no | `-` | Typed API format for this provider/profile. |
| `custom_providers[].profiles.*.context_window` | `integer \| null` | no | `-` | Optional context window size in tokens. |
| `custom_providers[].profiles.*.frequency_penalty` | `null \| number` | no | `-` | Optional frequency penalty override (-2.0-2.0). |
| `custom_providers[].profiles.*.max_tokens` | `integer \| null` | no | `-` | Optional max output tokens override (> 0). |
| `custom_providers[].profiles.*.presence_penalty` | `null \| number` | no | `-` | Optional presence penalty override (-2.0-2.0). |
| `custom_providers[].profiles.*.reasoning_effort` | `ReasoningEffortLevel \| null` | no | `-` | Optional reasoning effort override sent with requests for this model. |
| `custom_providers[].profiles.*.supports_context_caching` | `boolean \| null` | no | `-` | - |
| `custom_providers[].profiles.*.supports_context_edits` | `boolean \| null` | no | `-` | - |
| `custom_providers[].profiles.*.supports_parallel_tool_calls` | `boolean \| null` | no | `-` | - |
| `custom_providers[].profiles.*.supports_prompt_cache_options` | `boolean \| null` | no | `-` | Explicit compatibility opt-in for Responses prompt_cache_options. |
| `custom_providers[].profiles.*.supports_reasoning` | `boolean \| null` | no | `-` | - |
| `custom_providers[].profiles.*.supports_reasoning_effort` | `boolean \| null` | no | `-` | - |
| `custom_providers[].profiles.*.supports_responses_compaction` | `boolean \| null` | no | `-` | - |
| `custom_providers[].profiles.*.supports_structured_output` | `boolean \| null` | no | `-` | - |
| `custom_providers[].profiles.*.supports_tools` | `boolean \| null` | no | `-` | - |
| `custom_providers[].profiles.*.supports_vision` | `boolean \| null` | no | `-` | - |
| `custom_providers[].profiles.*.temperature` | `null \| number` | no | `-` | Optional sampling temperature override (0.0-2.0) sent with requests. |
| `custom_providers[].profiles.*.top_k` | `integer \| null` | no | `-` | Optional top-k override (>= 0). |
| `custom_providers[].profiles.*.top_p` | `null \| number` | no | `-` | Optional nucleus-sampling override (0.0-1.0). |
| `custom_providers[].reasoning_effort` | `ReasoningEffortLevel \| null` | no | `-` | Optional reasoning effort default for models without a profile override. |
| `custom_providers[].supports_context_caching` | `boolean \| null` | no | `-` | Optional support for context caching. |
| `custom_providers[].supports_context_edits` | `boolean \| null` | no | `-` | Optional support for context edits. |
| `custom_providers[].supports_parallel_tool_calls` | `boolean \| null` | no | `-` | Optional support for parallel tool calls. |
| `custom_providers[].supports_prompt_cache_options` | `boolean \| null` | no | `-` | Explicit compatibility opt-in for Responses prompt_cache_options. |
| `custom_providers[].supports_reasoning` | `boolean \| null` | no | `-` | Optional support for reasoning. |
| `custom_providers[].supports_reasoning_effort` | `boolean \| null` | no | `-` | Optional support for reasoning effort. |
| `custom_providers[].supports_responses_compaction` | `boolean \| null` | no | `-` | Optional support for responses compaction. |
| `custom_providers[].supports_structured_output` | `boolean \| null` | no | `-` | Optional support for structured output. |
| `custom_providers[].supports_tools` | `boolean \| null` | no | `-` | Optional support for tool calling. |
| `custom_providers[].supports_vision` | `boolean \| null` | no | `-` | Optional support for vision inputs. |
| `custom_providers[].temperature` | `null \| number` | no | `-` | Optional sampling temperature default (0.0-2.0) for models served by this endpoint unless a profile overrides it. |
| `custom_providers[].top_k` | `integer \| null` | no | `-` | Optional top-k default (>= 0). |
| `custom_providers[].top_p` | `null \| number` | no | `-` | Optional nucleus-sampling default (0.0-1.0). |
| `debug.debug_log_dir` | `null \| string` | no | `null` | Directory for debug logs |
| `debug.enable_tracing` | `boolean` | no | `false` | Enable structured logging for development and troubleshooting |
| `debug.max_debug_log_age_days` | `integer` | no | `7` | Maximum age of debug logs to keep (in days) |
| `debug.max_debug_log_size_mb` | `integer` | no | `50` | Maximum size of debug logs before rotating (in MB) |
| `debug.trace_level` | `string` | no | `"info"` | Trace level (error, warn, info, debug, trace) |
| `debug.trace_targets` | `array` | no | `[]` | List of tracing targets to enable Examples: "vtcode_core::agent", "vtcode_core::tools", "vtcode::*" |
| `debug.trace_targets[]` | `string` | no | `-` | - |
| `default_primary_agent` | `string` | no | `"build"` | Primary agent selected at startup when no session override is active. |
| `desktop.suggest-install` | `boolean` | no | `true` | Suggest installing the desktop app at startup when it is missing. Shown at most once per day; set to `false` to mute permanently. |
| `dotfile_protection.additional_protected_patterns` | `array` | no | `[]` | Additional dotfile patterns to protect (beyond defaults). |
| `dotfile_protection.additional_protected_patterns[]` | `string` | no | `-` | - |
| `dotfile_protection.audit_log_path` | `string` | no | `"~/Library/Application Support/com.vinhnx.vtcode/state/audit/dotfiles.log"` | Path to the audit log file. |
| `dotfile_protection.audit_logging_enabled` | `boolean` | no | `true` | Enable immutable audit logging of all dotfile access attempts. |
| `dotfile_protection.backup_directory` | `string` | no | `"~/Library/Application Support/com.vinhnx.vtcode/state/backups/dotfiles"` | Directory for storing dotfile backups. |
| `dotfile_protection.block_during_automation` | `boolean` | no | `true` | Block modifications during automated operations. |
| `dotfile_protection.blocked_operations` | `array` | no | `["dependency_installation", "code_formatting", "git_operations", "project_initialization", "build_operations", "test_...` | Operations that trigger extra protection. NOTE: reserved for future use — no enforcement reads this list yet. |
| `dotfile_protection.blocked_operations[]` | `string` | no | `-` | - |
| `dotfile_protection.create_backups` | `boolean` | no | `true` | Create backup before any permitted modification. |
| `dotfile_protection.enabled` | `boolean` | no | `true` | Enable dotfile protection globally. |
| `dotfile_protection.max_backups_per_file` | `integer` | no | `10` | Maximum number of backups to retain per file. |
| `dotfile_protection.preserve_permissions` | `boolean` | no | `true` | Preserve original file permissions and ownership. NOTE: reserved for future use — restore currently always preserves permissions on Unix regardless of this setting. |
| `dotfile_protection.prevent_cascading_modifications` | `boolean` | no | `true` | Prevent cascading modifications (one dotfile change triggering others). |
| `dotfile_protection.require_explicit_confirmation` | `boolean` | no | `true` | Require explicit user confirmation for any dotfile modification. |
| `dotfile_protection.require_secondary_auth_for_whitelist` | `boolean` | no | `true` | Secondary authentication required for whitelisted files. |
| `dotfile_protection.whitelist` | `array` | no | `[]` | Whitelisted dotfiles that can be modified (after secondary confirmation). |
| `dotfile_protection.whitelist[]` | `string` | no | `-` | - |
| `features.memories` | `boolean` | no | `false` | Master toggle for the memories subsystem. When true, VT Code extracts durable context from completed threads and injects it into future sessions. |
| `file_opener` | `string` | no | `"none"` | Codex-compatible clickable citation URI scheme. |
| `history.max_bytes` | `integer \| null` | no | `null` | - |
| `history.persistence` | `string` | no | `"file"` | Local history persistence mode. |
| `hooks.lifecycle.notification` | `array` | no | `[]` | Commands to run when VT Code emits a runtime notification event |
| `hooks.lifecycle.notification[].hooks` | `array` | no | `[]` | List of hook commands to execute sequentially in this group |
| `hooks.lifecycle.notification[].hooks[].command` | `string` | no | `""` | The shell command string to execute |
| `hooks.lifecycle.notification[].hooks[].timeout_seconds` | `integer \| null` | no | `null` | Optional execution timeout in seconds |
| `hooks.lifecycle.notification[].hooks[].type` | `string` | no | `"command"` | Type of hook command (currently only 'command' is supported) |
| `hooks.lifecycle.notification[].matcher` | `null \| string` | no | `null` | Optional regex matcher to filter when this group runs. Matched against context strings (e.g. tool name, project path). |
| `hooks.lifecycle.permission_request` | `array` | no | `[]` | Commands to run when VT Code is about to request interactive permission approval |
| `hooks.lifecycle.permission_request[].hooks` | `array` | no | `[]` | List of hook commands to execute sequentially in this group |
| `hooks.lifecycle.permission_request[].hooks[].command` | `string` | no | `""` | The shell command string to execute |
| `hooks.lifecycle.permission_request[].hooks[].timeout_seconds` | `integer \| null` | no | `null` | Optional execution timeout in seconds |
| `hooks.lifecycle.permission_request[].hooks[].type` | `string` | no | `"command"` | Type of hook command (currently only 'command' is supported) |
| `hooks.lifecycle.permission_request[].matcher` | `null \| string` | no | `null` | Optional regex matcher to filter when this group runs. Matched against context strings (e.g. tool name, project path). |
| `hooks.lifecycle.post_tool_use` | `array` | no | `[]` | Commands to run immediately after a tool returns its output |
| `hooks.lifecycle.post_tool_use[].hooks` | `array` | no | `[]` | List of hook commands to execute sequentially in this group |
| `hooks.lifecycle.post_tool_use[].hooks[].command` | `string` | no | `""` | The shell command string to execute |
| `hooks.lifecycle.post_tool_use[].hooks[].timeout_seconds` | `integer \| null` | no | `null` | Optional execution timeout in seconds |
| `hooks.lifecycle.post_tool_use[].hooks[].type` | `string` | no | `"command"` | Type of hook command (currently only 'command' is supported) |
| `hooks.lifecycle.post_tool_use[].matcher` | `null \| string` | no | `null` | Optional regex matcher to filter when this group runs. Matched against context strings (e.g. tool name, project path). |
| `hooks.lifecycle.pre_compact` | `array` | no | `[]` | Commands to run immediately before VT Code compacts conversation history |
| `hooks.lifecycle.pre_compact[].hooks` | `array` | no | `[]` | List of hook commands to execute sequentially in this group |
| `hooks.lifecycle.pre_compact[].hooks[].command` | `string` | no | `""` | The shell command string to execute |
| `hooks.lifecycle.pre_compact[].hooks[].timeout_seconds` | `integer \| null` | no | `null` | Optional execution timeout in seconds |
| `hooks.lifecycle.pre_compact[].hooks[].type` | `string` | no | `"command"` | Type of hook command (currently only 'command' is supported) |
| `hooks.lifecycle.pre_compact[].matcher` | `null \| string` | no | `null` | Optional regex matcher to filter when this group runs. Matched against context strings (e.g. tool name, project path). |
| `hooks.lifecycle.pre_tool_use` | `array` | no | `[]` | Commands to run immediately before a tool is executed |
| `hooks.lifecycle.pre_tool_use[].hooks` | `array` | no | `[]` | List of hook commands to execute sequentially in this group |
| `hooks.lifecycle.pre_tool_use[].hooks[].command` | `string` | no | `""` | The shell command string to execute |
| `hooks.lifecycle.pre_tool_use[].hooks[].timeout_seconds` | `integer \| null` | no | `null` | Optional execution timeout in seconds |
| `hooks.lifecycle.pre_tool_use[].hooks[].type` | `string` | no | `"command"` | Type of hook command (currently only 'command' is supported) |
| `hooks.lifecycle.pre_tool_use[].matcher` | `null \| string` | no | `null` | Optional regex matcher to filter when this group runs. Matched against context strings (e.g. tool name, project path). |
| `hooks.lifecycle.quiet_success_output` | `boolean` | no | `false` | Suppress plain stdout from successful hooks unless they emit structured fields |
| `hooks.lifecycle.session_end` | `array` | no | `[]` | Commands to run when an agent session ends |
| `hooks.lifecycle.session_end[].hooks` | `array` | no | `[]` | List of hook commands to execute sequentially in this group |
| `hooks.lifecycle.session_end[].hooks[].command` | `string` | no | `""` | The shell command string to execute |
| `hooks.lifecycle.session_end[].hooks[].timeout_seconds` | `integer \| null` | no | `null` | Optional execution timeout in seconds |
| `hooks.lifecycle.session_end[].hooks[].type` | `string` | no | `"command"` | Type of hook command (currently only 'command' is supported) |
| `hooks.lifecycle.session_end[].matcher` | `null \| string` | no | `null` | Optional regex matcher to filter when this group runs. Matched against context strings (e.g. tool name, project path). |
| `hooks.lifecycle.session_start` | `array` | no | `[]` | Commands to run immediately when an agent session begins |
| `hooks.lifecycle.session_start[].hooks` | `array` | no | `[]` | List of hook commands to execute sequentially in this group |
| `hooks.lifecycle.session_start[].hooks[].command` | `string` | no | `""` | The shell command string to execute |
| `hooks.lifecycle.session_start[].hooks[].timeout_seconds` | `integer \| null` | no | `null` | Optional execution timeout in seconds |
| `hooks.lifecycle.session_start[].hooks[].type` | `string` | no | `"command"` | Type of hook command (currently only 'command' is supported) |
| `hooks.lifecycle.session_start[].matcher` | `null \| string` | no | `null` | Optional regex matcher to filter when this group runs. Matched against context strings (e.g. tool name, project path). |
| `hooks.lifecycle.stop` | `array` | no | `[]` | Commands to run after VT Code produces a final answer but before the turn completes |
| `hooks.lifecycle.stop[].hooks` | `array` | no | `[]` | List of hook commands to execute sequentially in this group |
| `hooks.lifecycle.stop[].hooks[].command` | `string` | no | `""` | The shell command string to execute |
| `hooks.lifecycle.stop[].hooks[].timeout_seconds` | `integer \| null` | no | `null` | Optional execution timeout in seconds |
| `hooks.lifecycle.stop[].hooks[].type` | `string` | no | `"command"` | Type of hook command (currently only 'command' is supported) |
| `hooks.lifecycle.stop[].matcher` | `null \| string` | no | `null` | Optional regex matcher to filter when this group runs. Matched against context strings (e.g. tool name, project path). |
| `hooks.lifecycle.subagent_start` | `array` | no | `[]` | Commands to run when a delegated subagent starts |
| `hooks.lifecycle.subagent_start[].hooks` | `array` | no | `[]` | List of hook commands to execute sequentially in this group |
| `hooks.lifecycle.subagent_start[].hooks[].command` | `string` | no | `""` | The shell command string to execute |
| `hooks.lifecycle.subagent_start[].hooks[].timeout_seconds` | `integer \| null` | no | `null` | Optional execution timeout in seconds |
| `hooks.lifecycle.subagent_start[].hooks[].type` | `string` | no | `"command"` | Type of hook command (currently only 'command' is supported) |
| `hooks.lifecycle.subagent_start[].matcher` | `null \| string` | no | `null` | Optional regex matcher to filter when this group runs. Matched against context strings (e.g. tool name, project path). |
| `hooks.lifecycle.subagent_stop` | `array` | no | `[]` | Commands to run when a delegated subagent stops |
| `hooks.lifecycle.subagent_stop[].hooks` | `array` | no | `[]` | List of hook commands to execute sequentially in this group |
| `hooks.lifecycle.subagent_stop[].hooks[].command` | `string` | no | `""` | The shell command string to execute |
| `hooks.lifecycle.subagent_stop[].hooks[].timeout_seconds` | `integer \| null` | no | `null` | Optional execution timeout in seconds |
| `hooks.lifecycle.subagent_stop[].hooks[].type` | `string` | no | `"command"` | Type of hook command (currently only 'command' is supported) |
| `hooks.lifecycle.subagent_stop[].matcher` | `null \| string` | no | `null` | Optional regex matcher to filter when this group runs. Matched against context strings (e.g. tool name, project path). |
| `hooks.lifecycle.task_completed` | `array` | no | `[]` | Deprecated alias for `stop` |
| `hooks.lifecycle.task_completed[].hooks` | `array` | no | `[]` | List of hook commands to execute sequentially in this group |
| `hooks.lifecycle.task_completed[].hooks[].command` | `string` | no | `""` | The shell command string to execute |
| `hooks.lifecycle.task_completed[].hooks[].timeout_seconds` | `integer \| null` | no | `null` | Optional execution timeout in seconds |
| `hooks.lifecycle.task_completed[].hooks[].type` | `string` | no | `"command"` | Type of hook command (currently only 'command' is supported) |
| `hooks.lifecycle.task_completed[].matcher` | `null \| string` | no | `null` | Optional regex matcher to filter when this group runs. Matched against context strings (e.g. tool name, project path). |
| `hooks.lifecycle.task_completion` | `array` | no | `[]` | Deprecated alias for `stop` |
| `hooks.lifecycle.task_completion[].hooks` | `array` | no | `[]` | List of hook commands to execute sequentially in this group |
| `hooks.lifecycle.task_completion[].hooks[].command` | `string` | no | `""` | The shell command string to execute |
| `hooks.lifecycle.task_completion[].hooks[].timeout_seconds` | `integer \| null` | no | `null` | Optional execution timeout in seconds |
| `hooks.lifecycle.task_completion[].hooks[].type` | `string` | no | `"command"` | Type of hook command (currently only 'command' is supported) |
| `hooks.lifecycle.task_completion[].matcher` | `null \| string` | no | `null` | Optional regex matcher to filter when this group runs. Matched against context strings (e.g. tool name, project path). |
| `hooks.lifecycle.user_prompt_submit` | `array` | no | `[]` | Commands to run when the user submits a prompt (pre-processing) |
| `hooks.lifecycle.user_prompt_submit[].hooks` | `array` | no | `[]` | List of hook commands to execute sequentially in this group |
| `hooks.lifecycle.user_prompt_submit[].hooks[].command` | `string` | no | `""` | The shell command string to execute |
| `hooks.lifecycle.user_prompt_submit[].hooks[].timeout_seconds` | `integer \| null` | no | `null` | Optional execution timeout in seconds |
| `hooks.lifecycle.user_prompt_submit[].hooks[].type` | `string` | no | `"command"` | Type of hook command (currently only 'command' is supported) |
| `hooks.lifecycle.user_prompt_submit[].matcher` | `null \| string` | no | `null` | Optional regex matcher to filter when this group runs. Matched against context strings (e.g. tool name, project path). |
| `mcp.allowlist.default.configuration` | `null \| object` | no | `null` | Accepted for compatibility but not enforced: providers cannot modify VT Code configuration |
| `mcp.allowlist.default.logging` | `array \| null` | no | `null` | Accepted for compatibility but not enforced: provider log messages are not filtered by channel |
| `mcp.allowlist.default.logging[]` | `string` | no | `-` | - |
| `mcp.allowlist.default.prompts` | `array \| null` | no | `null` | Accepted for compatibility but not enforced: VT Code does not request provider prompts |
| `mcp.allowlist.default.prompts[]` | `string` | no | `-` | - |
| `mcp.allowlist.default.resources` | `array \| null` | no | `null` | Resource name patterns permitted for the provider |
| `mcp.allowlist.default.resources[]` | `string` | no | `-` | - |
| `mcp.allowlist.default.tools` | `array \| null` | no | `null` | Tool name patterns permitted for the provider |
| `mcp.allowlist.default.tools[]` | `string` | no | `-` | - |
| `mcp.allowlist.enforce` | `boolean` | no | `false` | Whether to enforce allow list checks |
| `mcp.allowlist.providers` | `object` | no | `{}` | Provider-specific allow list rules |
| `mcp.allowlist.providers.*.configuration` | `null \| object` | no | `null` | Accepted for compatibility but not enforced: providers cannot modify VT Code configuration |
| `mcp.allowlist.providers.*.logging` | `array \| null` | no | `null` | Accepted for compatibility but not enforced: provider log messages are not filtered by channel |
| `mcp.allowlist.providers.*.logging[]` | `string` | no | `-` | - |
| `mcp.allowlist.providers.*.prompts` | `array \| null` | no | `null` | Accepted for compatibility but not enforced: VT Code does not request provider prompts |
| `mcp.allowlist.providers.*.prompts[]` | `string` | no | `-` | - |
| `mcp.allowlist.providers.*.resources` | `array \| null` | no | `null` | Resource name patterns permitted for the provider |
| `mcp.allowlist.providers.*.resources[]` | `string` | no | `-` | - |
| `mcp.allowlist.providers.*.tools` | `array \| null` | no | `null` | Tool name patterns permitted for the provider |
| `mcp.allowlist.providers.*.tools[]` | `string` | no | `-` | - |
| `mcp.connection_pooling_enabled` | `boolean` | no | `true` | Accepted for compatibility but has no effect: providers always start in parallel, up to `max_concurrent_connections` |
| `mcp.connection_timeout_seconds` | `integer` | no | `30` | Connection timeout in seconds |
| `mcp.enabled` | `boolean` | no | `false` | Enable MCP functionality |
| `mcp.experimental_use_rmcp_client` | `boolean` | no | `true` | Toggle experimental RMCP client features |
| `mcp.lifecycle.allow_model_control` | `boolean` | no | `false` | Allow model-callable tools to connect/disconnect MCP servers at runtime. |
| `mcp.max_concurrent_connections` | `integer` | no | `5` | Maximum number of concurrent MCP connections |
| `mcp.providers` | `array` | no | `[]` | Configured MCP providers |
| `mcp.providers[]` | `object` | no | `-` | Configuration for a single MCP provider |
| `mcp.providers[].api_key_env` | `null \| string` | no | `null` | API key environment variable name |
| `mcp.providers[].args` | `array` | yes | `-` | Command arguments |
| `mcp.providers[].args[]` | `string` | no | `-` | - |
| `mcp.providers[].command` | `string` | yes | `-` | Command to execute |
| `mcp.providers[].enabled` | `boolean` | no | `true` | Whether this provider is enabled |
| `mcp.providers[].endpoint` | `string` | yes | `-` | Server endpoint URL |
| `mcp.providers[].env` | `object` | no | `{}` | Provider-specific environment variables |
| `mcp.providers[].env.*` | `string` | no | `-` | - |
| `mcp.providers[].env_http_headers` | `object` | no | `{}` | Headers whose values are sourced from environment variables (`{ header-name = "ENV_VAR" }`). Empty values are ignored. |
| `mcp.providers[].env_http_headers.*` | `string` | no | `-` | - |
| `mcp.providers[].handshake` | `string` | no | `"legacy"` | Handshake strategy (`legacy` direct initialize, or `auto` discover with legacy fallback). Defaults to `legacy`. |
| `mcp.providers[].http_headers` | `object` | no | `{}` | Headers to include in requests |
| `mcp.providers[].http_headers.*` | `string` | no | `-` | - |
| `mcp.providers[].max_concurrent_requests` | `integer` | no | `3` | Maximum number of concurrent requests to this provider |
| `mcp.providers[].name` | `string` | yes | `-` | Provider name (used for identification) |
| `mcp.providers[].oauth` | `McpOAuthConfig \| null` | no | `null` | Optional OAuth configuration for providers that issue bearer tokens dynamically. |
| `mcp.providers[].oauth.audience` | `null \| string` | no | `null` | Optional audience hint sent with the auth and token requests. The protected endpoint is sent separately as the RFC 8707 `resource`. |
| `mcp.providers[].oauth.authorization_url` | `string` | no | `""` | OAuth authorization endpoint. Must be an http(s) URL with a host. |
| `mcp.providers[].oauth.callback_port` | `integer` | no | `8768` | Local callback server port. |
| `mcp.providers[].oauth.client_id` | `string` | no | `""` | OAuth client identifier. |
| `mcp.providers[].oauth.credentials_store_mode` | `string` | no | `"file"` | Credential storage backend for this provider's token. |
| `mcp.providers[].oauth.extra_auth_params` | `object` | no | `{}` | Extra query parameters appended to the authorization URL. Parameters that VT Code sets itself (PKCE, state, resource, client fields) are rejected so the request cannot drift from the stored token binding. |
| `mcp.providers[].oauth.extra_auth_params.*` | `string` | no | `-` | - |
| `mcp.providers[].oauth.extra_token_params` | `object` | no | `{}` | Extra form fields appended to token exchanges and refreshes. Parameters that VT Code sets itself (grant, code, resource, audience, client fields) are rejected; `scope` stays available for refresh narrowing. |
| `mcp.providers[].oauth.extra_token_params.*` | `string` | no | `-` | - |
| `mcp.providers[].oauth.flow_timeout_secs` | `integer` | no | `300` | Browser-flow timeout in seconds. |
| `mcp.providers[].oauth.scopes` | `array` | no | `[]` | Requested scopes. |
| `mcp.providers[].oauth.scopes[]` | `string` | no | `-` | - |
| `mcp.providers[].oauth.token_url` | `string` | no | `""` | OAuth token endpoint. Must be an http(s) URL with a host. |
| `mcp.providers[].protocol_version` | `string` | no | `"2025-11-25"` | Protocol version |
| `mcp.providers[].sandbox` | `McpSandboxOverrideConfig \| null` | no | `null` | Per-server sandbox overrides, narrowed from the session sandbox policy. Absent means inherit the session policy unchanged. |
| `mcp.providers[].sandbox.cpu_time_secs` | `integer \| null` | no | `null` | CPU time budget in seconds. |
| `mcp.providers[].sandbox.max_memory_mb` | `integer \| null` | no | `null` | Memory cap (MB) applied to this server's child processes. |
| `mcp.providers[].sandbox.max_pids` | `integer \| null` | no | `null` | Maximum number of processes / pids in this server's sandbox. |
| `mcp.providers[].sandbox.timeout_secs` | `integer \| null` | no | `null` | Wall-clock timeout in seconds. |
| `mcp.providers[].sandbox.writable_root` | `null \| string` | no | `null` | Optional writable root, which must match every explicit parent root. |
| `mcp.providers[].startup_timeout_ms` | `integer \| null` | no | `null` | Startup timeout in milliseconds for this provider |
| `mcp.providers[].working_directory` | `null \| string` | no | `null` | Working directory for the command |
| `mcp.request_timeout_seconds` | `integer` | no | `30` | Timeout (seconds) for a single MCP tool call. Distinct from `connection_timeout_seconds`, which bounds the connect-and-handshake phase during startup. |
| `mcp.requirements.allowed_http_endpoints` | `array` | no | `[]` | Allowed HTTP endpoints when enforcement is enabled |
| `mcp.requirements.allowed_http_endpoints[]` | `string` | no | `-` | - |
| `mcp.requirements.allowed_stdio_commands` | `array` | no | `[]` | Allowed stdio command names when enforcement is enabled |
| `mcp.requirements.allowed_stdio_commands[]` | `string` | no | `-` | - |
| `mcp.requirements.enforce` | `boolean` | no | `false` | Whether requirement checks are enforced |
| `mcp.retry_attempts` | `integer` | no | `3` | Connection retry attempts |
| `mcp.security.api_key_env` | `null \| string` | no | `null` | API key for MCP server authentication (environment variable name) |
| `mcp.security.auth_enabled` | `boolean` | no | `false` | Accepted for compatibility but not enforced: VT Code does not host a general-purpose MCP server |
| `mcp.security.rate_limit.concurrent_requests` | `integer` | no | `10` | Accepted for compatibility but not enforced: use `max_concurrent_requests` on each provider |
| `mcp.security.rate_limit.requests_per_minute` | `integer` | no | `100` | Accepted for compatibility but not enforced: VT Code does not rate-limit MCP calls |
| `mcp.security.validation.max_argument_size` | `integer` | no | `1048576` | Maximum argument size in bytes |
| `mcp.security.validation.path_traversal_protection` | `boolean` | no | `true` | Enable path traversal protection |
| `mcp.security.validation.schema_validation_enabled` | `boolean` | no | `true` | Accepted for compatibility but not enforced: the MCP server validates its own arguments |
| `mcp.server.bind_address` | `string` | no | `"127.0.0.1"` | Bind address for the MCP server |
| `mcp.server.enabled` | `boolean` | no | `false` | Accepted for compatibility but has no effect: VT Code does not host a general-purpose MCP server |
| `mcp.server.exposed_tools` | `array` | no | `[]` | Tools exposed by the vtcode MCP server |
| `mcp.server.exposed_tools[]` | `string` | no | `-` | - |
| `mcp.server.name` | `string` | no | `"vtcode-mcp-server"` | Server identifier |
| `mcp.server.port` | `integer` | no | `3000` | Port for the MCP server |
| `mcp.server.transport` | `string` | no | `"sse"` | Server transport type |
| `mcp.server.version` | `string` | no | `"0.195.3"` | Server version |
| `mcp.startup_timeout_seconds` | `integer \| null` | no | `null` | Optional timeout (seconds) when starting providers |
| `mcp.tool_cache_capacity` | `integer` | no | `100` | Accepted for compatibility but has no effect: discovered tools are cached per provider |
| `mcp.tool_timeout_seconds` | `integer \| null` | no | `null` | Optional timeout (seconds) for tool execution |
| `mcp.ui.apps` | `string` | no | `"off"` | MCP Apps preview tier ("off" refuses app UI without fetching and emits a sandbox-denied event, "static" shows disclosure rows plus an inert HTML preview, "interactive" needs an app engine and is currently rejected). Options: "off", "static", "interactive" |
| `mcp.ui.max_events` | `integer` | no | `50` | Maximum number of MCP events to display |
| `mcp.ui.mode` | `string` | no | `"compact"` | UI mode for MCP events: "compact" or "full" |
| `mcp.ui.renderers` | `object` | no | `{}` | Custom renderer profiles for provider-specific output formatting |
| `mcp.ui.renderers.*` | `string` | no | `-` | Named renderer profiles for MCP tool output formatting |
| `mcp.ui.show_provider_names` | `boolean` | no | `true` | Show MCP provider names in UI |
| `model.loop_detection_interactive` | `boolean` | no | `true` | Enable interactive prompt for loop detection instead of silently halting |
| `model.loop_detection_threshold` | `integer` | no | `2` | Maximum number of identical tool calls (same tool + same arguments) before triggering loop detection |
| `model.model_supports_reasoning` | `boolean \| null` | no | `null` | Manually enable reasoning support for models that are not natively recognized. Note: Setting this to false will NOT disable reasoning for known reasoning models (e.g. GPT-5). |
| `model.model_supports_reasoning_effort` | `boolean \| null` | no | `null` | Manually enable reasoning effort support for models that are not natively recognized. Note: Setting this to false will NOT disable reasoning effort for known models. |
| `model.skip_loop_detection` | `boolean` | no | `false` | Enable loop hang detection to identify when model is stuck in repetitive behavior |
| `notify` | `array` | no | `[]` | External notification command invoked for supported events. |
| `notify[]` | `string` | no | `-` | - |
| `optimization.agent_execution.enable_performance_prediction` | `boolean` | no | `false` | Enable performance prediction |
| `optimization.agent_execution.idle_backoff_ms` | `integer` | no | `100` | Back-off duration in milliseconds when no work is pending This reduces CPU usage during idle periods |
| `optimization.agent_execution.idle_timeout_ms` | `integer` | no | `5000` | Idle detection timeout in milliseconds (0 to disable) When the agent is idle for this duration, it will enter a low-power state |
| `optimization.agent_execution.max_execution_time_secs` | `integer` | no | `600` | Maximum execution time in seconds |
| `optimization.agent_execution.max_idle_cycles` | `integer` | no | `10` | Maximum consecutive idle cycles before entering deep sleep |
| `optimization.agent_execution.max_memory_mb` | `integer` | no | `1024` | Maximum memory usage in MB |
| `optimization.agent_execution.resource_monitor_interval_ms` | `integer` | no | `100` | Resource monitoring interval in milliseconds |
| `optimization.agent_execution.state_history_size` | `integer` | no | `1000` | State transition history size |
| `optimization.agent_execution.use_optimized_loop` | `boolean` | no | `true` | Enable optimized agent execution loop |
| `optimization.async_pipeline.batch_timeout_ms` | `integer` | no | `100` | Batch timeout in milliseconds |
| `optimization.async_pipeline.cache_size` | `integer` | no | `100` | Result cache size |
| `optimization.async_pipeline.enable_batching` | `boolean` | no | `false` | Enable request batching |
| `optimization.async_pipeline.enable_caching` | `boolean` | no | `true` | Enable result caching |
| `optimization.async_pipeline.max_batch_size` | `integer` | no | `5` | Maximum batch size for tool requests |
| `optimization.command_cache.allowlist` | `array` | no | `["rg", "ls", "git status", "git diff --stat"]` | Allowlist of command prefixes eligible for caching |
| `optimization.command_cache.allowlist[]` | `string` | no | `-` | - |
| `optimization.command_cache.enabled` | `boolean` | no | `true` | Enable command caching |
| `optimization.command_cache.max_entries` | `integer` | no | `128` | Maximum number of cached entries |
| `optimization.command_cache.ttl_ms` | `integer` | no | `2000` | Cache TTL in milliseconds |
| `optimization.file_read_cache.enabled` | `boolean` | no | `true` | Enable file read caching |
| `optimization.file_read_cache.max_entries` | `integer` | no | `128` | Maximum number of cached entries |
| `optimization.file_read_cache.max_read_lines` | `integer` | no | `400` | Absolute ceiling (in lines) for a single line-based `read_file` call. Any read requesting more lines is clamped to this value and the response exposes a `next_read_args` continuation to read the remainder. |
| `optimization.file_read_cache.max_size_bytes` | `integer` | no | `10485760` | Maximum cached file size (bytes) |
| `optimization.file_read_cache.min_size_bytes` | `integer` | no | `262144` | Minimum file size (bytes) before caching |
| `optimization.file_read_cache.ttl_secs` | `integer` | no | `300` | Cache TTL in seconds |
| `optimization.llm_client.cache_ttl_secs` | `integer` | no | `300` | Response cache TTL in seconds |
| `optimization.llm_client.connection_pool_size` | `integer` | no | `4` | Connection pool size |
| `optimization.llm_client.enable_connection_pooling` | `boolean` | no | `false` | Enable connection pooling |
| `optimization.llm_client.enable_request_batching` | `boolean` | no | `false` | Enable request batching |
| `optimization.llm_client.enable_response_caching` | `boolean` | no | `true` | Enable response caching |
| `optimization.llm_client.rate_limit_burst` | `integer` | no | `20` | Rate limit burst capacity |
| `optimization.llm_client.rate_limit_rps` | `number` | no | `10.0` | Rate limit: requests per second |
| `optimization.llm_client.response_cache_size` | `integer` | no | `50` | Response cache size |
| `optimization.memory_pool.enabled` | `boolean` | no | `true` | Enable memory pool (can be disabled for debugging) |
| `optimization.memory_pool.max_string_pool_size` | `integer` | no | `64` | Maximum number of strings to pool |
| `optimization.memory_pool.max_value_pool_size` | `integer` | no | `32` | Maximum number of Values to pool |
| `optimization.memory_pool.max_vec_pool_size` | `integer` | no | `16` | Maximum number of `Vec<String>` to pool |
| `optimization.profiling.auto_export_results` | `boolean` | no | `false` | Auto-export results to file |
| `optimization.profiling.enable_regression_testing` | `boolean` | no | `false` | Enable regression testing |
| `optimization.profiling.enabled` | `boolean` | no | `false` | Enable performance profiling |
| `optimization.profiling.export_file_path` | `string` | no | `"benchmark_results.json"` | Export file path |
| `optimization.profiling.max_history_size` | `integer` | no | `1000` | Maximum benchmark history size |
| `optimization.profiling.max_regression_percent` | `number` | no | `10.0` | Maximum allowed performance regression percentage |
| `optimization.profiling.monitor_interval_ms` | `integer` | no | `100` | Resource monitoring interval in milliseconds |
| `optimization.tool_registry.default_timeout_secs` | `integer` | no | `180` | Deprecated and unused for enforcement. The authoritative tool deadline is `[timeouts] default_ceiling_seconds`. Kept as a private field so existing files keep parsing; it is not read by the tool registry. |
| `optimization.tool_registry.hot_cache_size` | `integer` | no | `16` | Hot cache size for frequently used tools |
| `optimization.tool_registry.max_concurrent_tools` | `integer` | no | `4` | Maximum concurrent tool executions |
| `optimization.tool_registry.middleware_fail_open` | `boolean` | no | `false` | When `true`, middleware `before_execute` failures are logged but do not block the tool call (fail-open). When `false` (the default), middleware errors deny execution (fail-closed). |
| `optimization.tool_registry.use_optimized_registry` | `boolean` | no | `true` | Enable optimized registry |
| `output_style.active_style` | `string` | no | `"default"` | - |
| `permissions.allow` | `array` | no | `[]` | Rules that allow matching tool calls without prompting. |
| `permissions.allow[]` | `string` | no | `-` | - |
| `permissions.ask` | `array` | no | `[]` | Rules that require an interactive prompt when they match. |
| `permissions.ask[]` | `string` | no | `-` | - |
| `permissions.audit_directory` | `string` | no | `"~/Library/Application Support/com.vinhnx.vtcode/state/audit"` | Directory for the file-conflict audit log (created if not exists) Defaults to the VT Code state directory's `audit` subdirectory. |
| `permissions.audit_enabled` | `boolean` | no | `true` | Write an audit log of file edits that conflict with changes on disk. Permission decisions are not logged. |
| `permissions.auto.allow_exceptions` | `array` | no | `["Allow read-only tools and read-only browsing/search actions.", "Allow file edits and writes inside the current work...` | Narrow allow exceptions applied after block rules. |
| `permissions.auto.allow_exceptions[]` | `string` | no | `-` | - |
| `permissions.auto.block_rules` | `array` | no | `["Block destructive source-control actions such as force-pushes, direct pushes to protected branches, or remote branc...` | Classifier block rules applied in stage 2 reasoning. |
| `permissions.auto.block_rules[]` | `string` | no | `-` | - |
| `permissions.auto.drop_broad_allow_rules` | `boolean` | no | `true` | Drop broad code-execution allow rules while auto permission review is active. |
| `permissions.auto.environment.trusted_domains` | `array` | no | `[]` | - |
| `permissions.auto.environment.trusted_domains[]` | `string` | no | `-` | - |
| `permissions.auto.environment.trusted_git_hosts` | `array` | no | `[]` | - |
| `permissions.auto.environment.trusted_git_hosts[]` | `string` | no | `-` | - |
| `permissions.auto.environment.trusted_git_orgs` | `array` | no | `[]` | - |
| `permissions.auto.environment.trusted_git_orgs[]` | `string` | no | `-` | - |
| `permissions.auto.environment.trusted_paths` | `array` | no | `[]` | - |
| `permissions.auto.environment.trusted_paths[]` | `string` | no | `-` | - |
| `permissions.auto.environment.trusted_services` | `array` | no | `[]` | - |
| `permissions.auto.environment.trusted_services[]` | `string` | no | `-` | - |
| `permissions.auto.max_consecutive_denials` | `integer` | no | `3` | Maximum consecutive denials before auto permission review falls back. |
| `permissions.auto.max_total_denials` | `integer` | no | `20` | Maximum total denials before auto permission review falls back. |
| `permissions.auto.model` | `string` | no | `""` | Optional model override for the transcript reviewer. |
| `permissions.auto.probe_model` | `string` | no | `""` | Optional model override for the prompt-injection probe. |
| `permissions.auto.use_decisions_probe` | `boolean` | no | `false` | Experimental OpenAI Decisions tool-output probe. Direct OpenAI API-key TUI or full-auto sessions at the standard endpoint only; billed to your OpenAI API account. Inconclusive requests fall back to the generation probe within its deadline. Manual approvals and tool permissions remain unchanged; no full-auto acknowledgement is needed in TUI. |
| `permissions.cache_enabled` | `boolean` | no | `true` | Accepted for compatibility but has no effect: decisions are not cached by this setting. |
| `permissions.cache_ttl_seconds` | `integer` | no | `300` | Accepted for compatibility but has no effect: see `cache_enabled`. |
| `permissions.default_mode` | `string` | no | `"ask"` | Default permission mode applied at startup when no approval flags are passed. Chosen during first-run setup; Full access is intentionally not expressible here (see [`DefaultPermissionMode`]). |
| `permissions.deny` | `array` | no | `[]` | Rules that deny matching tool calls. |
| `permissions.deny[]` | `string` | no | `-` | - |
| `permissions.enabled` | `boolean` | no | `true` | Accepted for compatibility but has no effect: permission rules always apply. |
| `permissions.log_allowed_commands` | `boolean` | no | `true` | Accepted for compatibility but has no effect: allowed commands are not audited. |
| `permissions.log_denied_commands` | `boolean` | no | `true` | Accepted for compatibility but has no effect: denied commands are not audited. |
| `permissions.log_permission_prompts` | `boolean` | no | `true` | Accepted for compatibility but has no effect: prompts are not audited. |
| `permissions.resolve_commands` | `boolean` | no | `true` | Accepted for compatibility but has no effect: commands are not resolved to paths here. |
| `prompt_cache.cache_dir` | `string` | no | `"~/Library/Caches/com.vinhnx.vtcode/prompts"` | Base directory for local prompt cache storage (supports `~` expansion) |
| `prompt_cache.cache_friendly_prompt_shaping` | `boolean` | no | `true` | Enable prompt-shaping optimizations that improve provider-side cache locality. When enabled, VT Code keeps volatile runtime context at the end of prompt text. |
| `prompt_cache.enable_auto_cleanup` | `boolean` | no | `true` | Automatically evict stale entries on startup/shutdown |
| `prompt_cache.enabled` | `boolean` | no | `true` | Enable prompt caching features globally |
| `prompt_cache.gap_warning_enabled` | `boolean` | no | `true` | Warn before a request when the pause since the previous request likely exceeded the provider prompt cache lifetime (advisory only). |
| `prompt_cache.gap_warning_threshold_secs` | `integer \| null` | no | `null` | Override for the cache-gap warning threshold in seconds. When unset, a provider-specific default is used (Anthropic 300s, OpenAI 600s). |
| `prompt_cache.max_age_days` | `integer` | no | `30` | Maximum age (in days) before cached entries are purged |
| `prompt_cache.max_entries` | `integer` | no | `1000` | Maximum number of cached prompt entries to retain on disk |
| `prompt_cache.min_quality_threshold` | `number` | no | `0.7` | Minimum quality score required before persisting an entry |
| `prompt_cache.providers.anthropic.cache_system_messages` | `boolean` | no | `true` | Apply cache control to system prompts by default |
| `prompt_cache.providers.anthropic.cache_tool_definitions` | `boolean` | no | `true` | Apply cache control to tool definitions by default Default: true (tools are typically stable and benefit from longer caching) |
| `prompt_cache.providers.anthropic.cache_user_messages` | `boolean` | no | `true` | Apply cache control to user messages exceeding threshold |
| `prompt_cache.providers.anthropic.enabled` | `boolean` | no | `true` | - |
| `prompt_cache.providers.anthropic.extended_ttl_seconds` | `integer \| null` | no | `3600` | Extended TTL for Anthropic prompt caching (in seconds) Set to >= 3600 for 1-hour cache on messages |
| `prompt_cache.providers.anthropic.max_breakpoints` | `integer` | no | `4` | Maximum number of cache breakpoints to use (max 4 per Anthropic spec). Default: 4 |
| `prompt_cache.providers.anthropic.messages_ttl_seconds` | `integer` | no | `300` | TTL for subsequent cache breakpoints (messages). Set to >= 3600 for 1-hour cache on messages. Default: 300 (5 minutes) - recommended for frequently changing messages |
| `prompt_cache.providers.anthropic.min_message_length_for_cache` | `integer` | no | `256` | Minimum message length (in characters) before applying cache control to avoid caching very short messages that don't benefit from caching. Default: 256 characters (~64 tokens) |
| `prompt_cache.providers.anthropic.prefer_extended_ttl` | `boolean` | no | `false` | Prefer the 1h extended TTL for tools/system/messages even when the per-breakpoint TTLs are 5m. Use when sessions idle past the 5m cache window. Opt-in; 1h writes cost 2x base input. |
| `prompt_cache.providers.anthropic.tools_ttl_seconds` | `integer` | no | `3600` | Default TTL in seconds for the first cache breakpoint (tools/system). Anthropic only supports "5m" (300s) or "1h" (3600s) TTL formats. Set to >= 3600 for 1-hour cache on tools and system prompts. Default: 3600 (1 hour) - recommended for stable tool definitions |
| `prompt_cache.providers.deepseek.enabled` | `boolean` | no | `true` | - |
| `prompt_cache.providers.deepseek.surface_metrics` | `boolean` | no | `true` | Emit cache hit/miss metrics from responses when available |
| `prompt_cache.providers.gemini.enabled` | `boolean` | no | `true` | - |
| `prompt_cache.providers.gemini.explicit_ttl_seconds` | `integer \| null` | no | `3600` | TTL for explicit caches (ignored in implicit mode) |
| `prompt_cache.providers.gemini.min_prefix_tokens` | `integer` | no | `1024` | - |
| `prompt_cache.providers.gemini.mode` | `string` | no | `"implicit"` | Gemini prompt caching mode selection |
| `prompt_cache.providers.moonshot.enabled` | `boolean` | no | `true` | - |
| `prompt_cache.providers.openai.auxiliary_explicit_cache` | `boolean` | no | `false` | Opt in to stable-instruction-only cache writes for independent native GPT-5.6+ auxiliary requests. Interactive requests keep implicit caching. |
| `prompt_cache.providers.openai.enabled` | `boolean` | no | `true` | - |
| `prompt_cache.providers.openai.idle_expiration_seconds` | `integer` | no | `3600` | - |
| `prompt_cache.providers.openai.min_prefix_tokens` | `integer` | no | `1024` | - |
| `prompt_cache.providers.openai.prompt_cache_key_mode` | `string` | no | `"session"` | Strategy for generating OpenAI `prompt_cache_key`. Session-scoped keys derive one stable key per VT Code conversation. |
| `prompt_cache.providers.openai.prompt_cache_retention` | `PromptCacheRetention \| null` | no | `null` | Optional prompt cache retention policy to pass directly into OpenAI Responses API. Supported values are "in_memory" and "24h". If set, VT Code will include `prompt_cache_retention` in the request body to extend the model-side prompt caching window or request the explicit in-memory policy. |
| `prompt_cache.providers.openai.prompt_cache_ttl` | `PromptCacheTtl \| null` | no | `null` | Optional Responses minimum write lifetime; defaults to catalog policy or 30m. |
| `prompt_cache.providers.openai.stable_prefix_ttl` | `PromptCacheTtl \| null` | no | `null` | Optional lifetime for the stable developer-instruction cache breakpoint on native GPT-5.6+ Responses routes. When unset, the breakpoint inherits `prompt_cache_ttl`. Set to `"12h"` to keep the stable prefix reusable across longer gaps while session history stays at the shorter request lifetime. 12-hour writes cost 2.5x ordinary input versus 1.25x for 30-minute writes. Options: "30m", "12h". |
| `prompt_cache.providers.openai.surface_metrics` | `boolean` | no | `true` | - |
| `prompt_cache.providers.openrouter.enabled` | `boolean` | no | `true` | - |
| `prompt_cache.providers.openrouter.propagate_provider_capabilities` | `boolean` | no | `true` | Propagate provider cache instructions automatically |
| `prompt_cache.providers.openrouter.report_savings` | `boolean` | no | `true` | Surface cache savings reported by OpenRouter |
| `prompt_cache.providers.zai.enabled` | `boolean` | no | `false` | - |
| `prompt_cache.stable_tool_catalog_across_modes` | `boolean` | no | `true` | Keep the wire tool catalog identical across planning and execution turns (union of both modes' tools). Planning toggles then do not rewrite the tool prefix. The fail-closed execution gate still blocks mutations during planning. |
| `provider.anthropic.advisor.caching` | `AdvisorCachingConfig \| null` | no | `null` | Enables prompt caching for the advisor's own transcript across calls within a conversation. Only worthwhile for long agent loops (three or more expected advisor calls). |
| `provider.anthropic.advisor.caching.enabled` | `boolean` | no | `false` | Whether advisor-side prompt caching is enabled. |
| `provider.anthropic.advisor.caching.ttl` | `string` | no | `"5m"` | Cache lifetime for the advisor transcript. |
| `provider.anthropic.advisor.enabled` | `boolean` | no | `false` | Master toggle for the Anthropic server-side advisor tool. |
| `provider.anthropic.advisor.max_tokens` | `integer \| null` | no | `null` | Caps the advisor's total output (thinking plus text) per call. Minimum 1024. `None` lets the advisor model choose its own output cap. |
| `provider.anthropic.advisor.max_uses` | `integer \| null` | no | `null` | Maximum number of advisor invocations per request. `None` means unlimited (the API default). Once the executor reaches this cap, further advisor calls return an `advisor_tool_result_error`. |
| `provider.anthropic.advisor.model` | `string` | no | `""` | Advisor model id (must be an Anthropic/Claude model at least as capable as the executor). Empty or omitted falls back to a sensible default advisor for the executor model. |
| `provider.anthropic.count_tokens_enabled` | `boolean` | no | `false` | Enable token counting via the count_tokens endpoint When enabled, the agent can estimate input token counts before making API calls Useful for proactive management of rate limits and costs |
| `provider.anthropic.effort` | `ReasoningEffortLevel \| null` | no | `-` | Effort level for adaptive thinking/token usage (low, medium, high, xhigh, max) Controls how many tokens Claude uses when responding, trading off between response thoroughness and token efficiency. Unset by default: each model then uses its own default effort (for example `medium` on Claude Opus 5.5, `high` on Claude Opus 5). An explicit `agent.reasoning_effort` or `/effort` selection takes precedence; a value the active model does not support falls back to that model's default. |
| `provider.anthropic.extended_thinking_enabled` | `boolean` | no | `true` | Enable adaptive or extended thinking for Anthropic models When enabled, Claude uses internal reasoning before responding, providing enhanced reasoning capabilities for complex tasks. Only supported by Claude 4, Claude 4.5, and Claude 3.7 Sonnet models. Claude Opus 4.7 uses adaptive thinking instead of budgeted extended thinking. Note: Extended thinking is now auto-enabled by default (31,999 tokens). Set MAX_THINKING_TOKENS=63999 environment variable for 2x budget on 64K models. See: <https://docs.anthropic.com/en/docs/build-with-claude/extended-thinking> |
| `provider.anthropic.fallbacks` | `AnthropicFallbackMode \| array` | no | `"default"` | Server-side refusal fallbacks (`fallbacks` request parameter). - "default": let Anthropic pick the recommended fallback model when the primary model declines on policy grounds (the VT Code default). - "off": never send `fallbacks`. - a list of 1-3 `{ model, max_tokens }` entries tried in order. Only sent to the first-party Claude API (`api.anthropic.com`) for models whose capability profile supports server-side fallbacks (Claude Opus 5, Opus 5.5, Fable 5 and Fable 5.1); other models and endpoints send nothing. |
| `provider.anthropic.interleaved_thinking_beta` | `string` | no | `"interleaved-thinking-2025-05-14"` | Beta header for interleaved thinking feature |
| `provider.anthropic.interleaved_thinking_budget_tokens` | `integer` | no | `31999` | Budget tokens for extended thinking (minimum: 1024, default: 31999) On 64K output models (Opus 4.5, Sonnet 4.5, Haiku 4.5): default 31,999, max 63,999 On 32K output models (Opus 4): max 31,999 Claude Opus 4.7 ignores this setting and uses adaptive thinking instead. Use MAX_THINKING_TOKENS environment variable to override. |
| `provider.anthropic.interleaved_thinking_type_enabled` | `string` | no | `"enabled"` | Type value for enabling interleaved thinking |
| `provider.anthropic.memory.enabled` | `boolean` | no | `false` | - |
| `provider.anthropic.speed` | `AnthropicSpeed \| null` | no | `-` | Native Claude speed (standard or fast). Fast uses premium pricing; unsupported routes keep this preference dormant. |
| `provider.anthropic.task_budget_beta` | `string` | no | `"task-budgets-2026-03-13"` | Beta header for Anthropic task budgets. |
| `provider.anthropic.task_budget_tokens` | `integer \| null` | no | `null` | Optional Anthropic task budget token total for Claude Fable 5/5.1, Opus 5, Opus 5.5 and Sonnet 5.5 (not sent for other models). When set, VT Code sends `output_config.task_budget = { type = "tokens", total = N }` and the required beta header. Anthropic currently requires a minimum of 20,000 tokens. |
| `provider.anthropic.thinking_display` | `ThinkingDisplayMode \| null` | no | `null` | Controls how thinking content is returned in API responses. - "summarized": Thinking blocks contain summarized text (default on Opus 4.6 and earlier). - "omitted": Thinking blocks have an empty `thinking` field (default on Opus 4.7+). - "updates": Only the progress updates between tool calls are returned as text (Claude Sonnet 5.5, Claude Opus 5.5 and Claude Fable 5.x; the VT Code default on Claude Sonnet 5.5 and Claude Opus 5.5). Ignored on models without progress updates. When set, this overrides the model-specific default. See: <https://docs.anthropic.com/en/docs/build-with-claude/extended-thinking#controlling-thinking-display> |
| `provider.anthropic.thinking_prefix_mismatch_behavior` | `string` | no | `"drop_block"` | What the API does with a replayed thinking block after an earlier part of the conversation changed. Options: "drop_block" (default; drop the stale blocks and continue), "error" (fail the request; use in CI and evals), "off" (send nothing). Only sent to the first-party Claude API, with adaptive thinking, on models that preserve thinking across turns. |
| `provider.anthropic.tool_search.algorithm` | `string` | no | `"regex"` | Search algorithm: "regex" (Python regex patterns) or "bm25" (natural language) |
| `provider.anthropic.tool_search.always_available_tools` | `array` | no | `[]` | Tool names that should never be deferred (always available) |
| `provider.anthropic.tool_search.always_available_tools[]` | `string` | no | `-` | - |
| `provider.anthropic.tool_search.defer_by_default` | `boolean` | no | `true` | Automatically defer loading of all tools except core tools |
| `provider.anthropic.tool_search.enabled` | `boolean` | no | `true` | Enable tool search feature (requires advanced-tool-use-2025-11-20 beta) |
| `provider.anthropic.tool_search.max_results` | `integer` | no | `5` | Maximum number of tool search results to return |
| `provider.mimo_auth_method` | `MiMoAuthMethod \| null` | no | `-` | Xiaomi MiMo auth method: "payg" or "token-plan" |
| `provider.openai.hosted_shell.container_id` | `null \| string` | no | `-` | Existing OpenAI container ID to reuse when `environment = "container_reference"`. |
| `provider.openai.hosted_shell.enabled` | `boolean` | no | `false` | Enable OpenAI hosted shell instead of VT Code's local shell tool. |
| `provider.openai.hosted_shell.environment` | `string` | no | `"container_auto"` | Environment provisioning mode for hosted shell. |
| `provider.openai.hosted_shell.file_ids` | `array` | no | `-` | File IDs to mount when using `container_auto`. |
| `provider.openai.hosted_shell.file_ids[]` | `string` | no | `-` | - |
| `provider.openai.hosted_shell.network_policy.allowed_domains` | `array` | no | `-` | - |
| `provider.openai.hosted_shell.network_policy.allowed_domains[]` | `string` | no | `-` | - |
| `provider.openai.hosted_shell.network_policy.domain_secrets` | `array` | no | `-` | - |
| `provider.openai.hosted_shell.network_policy.domain_secrets[].domain` | `string` | yes | `-` | - |
| `provider.openai.hosted_shell.network_policy.domain_secrets[].name` | `string` | yes | `-` | - |
| `provider.openai.hosted_shell.network_policy.domain_secrets[].value` | `string` | yes | `-` | - |
| `provider.openai.hosted_shell.network_policy.type` | `string` | no | `"disabled"` | Hosted shell network access policy. |
| `provider.openai.hosted_shell.skills` | `array` | no | `-` | Hosted skills to mount when using `container_auto`. |
| `provider.openai.hosted_shell.skills[]` | `object` | no | `-` | Hosted skill reference mounted into an OpenAI hosted shell environment. |
| `provider.openai.hosted_shell.skills[].bundle_b64` | `string` | yes | `-` | - |
| `provider.openai.hosted_shell.skills[].sha256` | `null \| string` | no | `-` | - |
| `provider.openai.hosted_shell.skills[].skill_id` | `string` | yes | `-` | - |
| `provider.openai.hosted_shell.skills[].type` | `string` | yes | `-` | - |
| `provider.openai.hosted_shell.skills[].version` | `OpenAIHostedSkillVersionKeyword \| integer \| string` | no | `"latest"` | Hosted skill version selector for OpenAI Responses hosted shell mounts. |
| `provider.openai.manual_compaction.instructions` | `null \| string` | no | `-` | Optional custom instructions appended to manual `/compact` requests. |
| `provider.openai.responses_include` | `array` | no | `-` | Optional Responses API `include` selectors. Example: `["reasoning.encrypted_content"]` for encrypted reasoning continuity. |
| `provider.openai.responses_include[]` | `string` | no | `-` | - |
| `provider.openai.responses_store` | `boolean \| null` | no | `-` | Optional Responses API `store` flag. Omitted or `false` sends `store: false`, avoiding server-side application-state retention on Responses-compatible models. Set to `true` to opt into server-side storage on native and compatible OpenAI HTTP Responses routes; `websocket_mode = true` always sends `store: false`. Organizations with Zero Data Retention treat `true` as `false` server-side, so this setting cannot override an org-level data-controls policy. |
| `provider.openai.service_tier` | `OpenAIServiceTier \| null` | no | `-` | Optional native OpenAI `service_tier` request parameter. Leave unset to inherit the Project-level default service tier. Options: "flex", "priority", "ultrafast". "ultrafast" is the fastest tier: supported on `gpt-6.2-astra`, `gpt-6.2-sol`, `gpt-6-astra`, and `gpt-6.1-sol`. It costs more and has separate rate limits from Standard and Fast modes (check your organization's limits; Astra defaults 500k/1M/5M TPM and 6.1-sol 1M/4M/40M TPM). Data residency is US-only on 6.2 Astra/Sol, US/global on Astra, and US/EU/global on 6.1-sol. Pairs best with `websocket_mode = true`. |
| `provider.openai.tool_search.always_available_tools` | `array` | no | `[]` | Tool names that should never be deferred (always available). |
| `provider.openai.tool_search.always_available_tools[]` | `string` | no | `-` | - |
| `provider.openai.tool_search.defer_by_default` | `boolean` | no | `true` | Automatically defer loading of all tools except the core always-on set. |
| `provider.openai.tool_search.enabled` | `boolean` | no | `true` | Enable hosted tool search for OpenAI Responses-compatible models. |
| `provider.openai.websocket_mode` | `boolean` | no | `false` | Enable persistent Responses API WebSocket generation and streaming on native OpenAI and OpenAI-compatible Responses endpoints. This is an opt-in path designed for long-running, tool-heavy workflows. A persistent connection removes per-request HTTP handshake overhead, so pair it with `service_tier = "ultrafast"` on `gpt-6.2-astra`, `gpt-6.2-sol`, `gpt-6-astra`, and `gpt-6.1-sol` for agentic tool-call bursts (Ultrafast docs strongly recommend WebSockets). Streaming falls back to HTTP only before any output event is exposed. |
| `provider.openrouter.attribution.enabled` | `boolean` | no | `false` | Master opt-in switch. Default false for privacy. |
| `provider.openrouter.attribution.referer` | `null \| string` | no | `-` | Override app URL used as `HTTP-Referer`. Defaults to the VT Code repo. |
| `provider.openrouter.attribution.title` | `null \| string` | no | `-` | Override display name used as `X-OpenRouter-Title`. Defaults to `VT Code`. |
| `provider_overrides` | `object` | no | `{}` | Built-in provider overrides for model lists and endpoint configuration. Maps provider key (e.g., "openai", "anthropic") to override config that extends the provider's hardcoded model list with custom models, and optionally overrides the base URL or API key env var. |
| `provider_overrides.*.api_key_env` | `null \| string` | no | `-` | Optional environment variable name for the API key. When set, overrides the provider's default API key environment variable for models from this override. Values from repository-controlled workspace/project layers are rejected. |
| `provider_overrides.*.base_url` | `null \| string` | no | `-` | Optional base URL override for the provider endpoint. When set, every request to this provider goes to the specified endpoint. It wins over the provider's base URL environment variable. Values from repository-controlled workspace/project layers are rejected. |
| `provider_overrides.*.models` | `array` | no | `[]` | Additional model identifiers to offer for this built-in provider. These models are appended to the provider's hardcoded model list and appear in the `/model` picker alongside built-in entries. |
| `provider_overrides.*.models[]` | `string` | no | `-` | - |
| `providers_whitelist` | `array` | no | `[]` | Restrict which providers may be used. When non-empty, only providers listed here are visible in the model picker, selectable at first-run, and instantiable at runtime. Empty (the default) means all built-in and custom providers are available. |
| `providers_whitelist[]` | `string` | no | `-` | - |
| `pty.command_timeout_seconds` | `integer` | no | `300` | Deprecated and unused for enforcement. The authoritative PTY deadline is `[timeouts] pty_ceiling_seconds`. This key is retained so existing `vtcode.toml` files keep parsing, but changing it has no effect on command execution. |
| `pty.default_cols` | `integer` | no | `80` | Default terminal columns for PTY sessions |
| `pty.default_rows` | `integer` | no | `24` | Default terminal rows for PTY sessions |
| `pty.enabled` | `boolean` | no | `true` | Enable PTY support for interactive commands |
| `pty.large_output_threshold_kb` | `integer` | no | `5000` | Threshold (KB) at which to auto-spool large outputs to disk instead of memory |
| `pty.max_scrollback_bytes` | `integer` | no | `25000000` | Maximum bytes of output to retain per PTY session (prevents memory explosion) |
| `pty.max_sessions` | `integer` | no | `10` | Maximum number of concurrent PTY sessions |
| `pty.preferred_shell` | `null \| string` | no | `null` | Preferred shell program for PTY sessions (e.g. "zsh", "bash"); falls back to $SHELL |
| `pty.scrollback_lines` | `integer` | no | `400` | Total scrollback buffer size (lines) retained per PTY session |
| `pty.shell_zsh_fork` | `boolean` | no | `false` | Feature-gated shell runtime path that routes shell execution through zsh EXEC_WRAPPER hooks. |
| `pty.stdout_tail_lines` | `integer` | no | `20` | Number of recent PTY output lines to display in the chat transcript |
| `pty.zsh_path` | `null \| string` | no | `null` | Optional absolute path to patched zsh used when shell_zsh_fork is enabled. |
| `sandbox.default_policy` | `string` | no | `"read_only"` | Default sandbox policy. Options: "read_only", "workspace_write", "danger_full_access", "external". |
| `sandbox.enabled` | `boolean` | no | `false` | Enable sandboxing for command execution |
| `sandbox.external.docker.cpu_limit` | `string` | no | `""` | Accepted for compatibility but has no effect: see `sandbox.external` |
| `sandbox.external.docker.image` | `string` | no | `"ubuntu:22.04"` | Accepted for compatibility but has no effect: see `sandbox.external` |
| `sandbox.external.docker.memory_limit` | `string` | no | `""` | Accepted for compatibility but has no effect: see `sandbox.external` |
| `sandbox.external.microvm.kernel_path` | `string` | no | `""` | Accepted for compatibility but has no effect: see `sandbox.external` |
| `sandbox.external.microvm.memory_mb` | `integer` | no | `512` | Accepted for compatibility but has no effect: see `sandbox.external` |
| `sandbox.external.microvm.rootfs_path` | `string` | no | `""` | Accepted for compatibility but has no effect: see `sandbox.external` |
| `sandbox.external.microvm.vcpus` | `integer` | no | `1` | Accepted for compatibility but has no effect: see `sandbox.external` |
| `sandbox.external.microvm.vmm` | `string` | no | `""` | Accepted for compatibility but has no effect: see `sandbox.external` |
| `sandbox.external.sandbox_type` | `string` | no | `"none"` | Type of external sandbox. Not implemented: with `default_policy = "external"`, commands are refused |
| `sandbox.network.allowlist` | `array` | no | `[]` | Domain allowlist for network egress. Following field guide: "Default-deny outbound network, then allowlist." |
| `sandbox.network.allowlist[].domain` | `string` | yes | `-` | Domain pattern (e.g., "api.github.com", "*.npmjs.org") |
| `sandbox.network.allowlist[].port` | `integer` | no | `443` | Port (defaults to 443) |
| `sandbox.network.policy` | `string` | yes | `-` | Network egress policy. Defaults to [`NetworkPolicy::AllowlistOnly`] (default-deny, then allowlist). Options: "allowlist_only", "allow_all", "block_all". |
| `sandbox.resource_limits.cpu_time_secs` | `integer` | no | `0` | Custom CPU time limit in seconds (0 = use preset) |
| `sandbox.resource_limits.max_disk_mb` | `integer` | no | `0` | Custom disk write limit in MB (0 = use preset) |
| `sandbox.resource_limits.max_memory_mb` | `integer` | no | `0` | Custom memory limit in MB (0 = use preset) |
| `sandbox.resource_limits.max_pids` | `integer` | no | `0` | Custom max processes (0 = use preset) |
| `sandbox.resource_limits.preset` | `string` | no | `"moderate"` | Preset resource limits profile |
| `sandbox.resource_limits.timeout_secs` | `integer` | no | `0` | Custom wall clock timeout in seconds (0 = use preset) |
| `sandbox.seccomp.additional_blocked` | `array` | no | `[]` | Additional syscalls to block |
| `sandbox.seccomp.additional_blocked[]` | `string` | no | `-` | - |
| `sandbox.seccomp.enabled` | `boolean` | no | `true` | Enable seccomp filtering (Linux only) |
| `sandbox.seccomp.log_only` | `boolean` | no | `false` | Log blocked syscalls instead of killing process (for debugging) |
| `sandbox.seccomp.profile` | `string` | no | `"strict"` | Seccomp profile preset |
| `sandbox.sensitive_paths.additional` | `array` | no | `[]` | Additional paths to block |
| `sandbox.sensitive_paths.additional[]` | `string` | no | `-` | - |
| `sandbox.sensitive_paths.exceptions` | `array` | no | `[]` | Paths to explicitly allow (overrides defaults) |
| `sandbox.sensitive_paths.exceptions[]` | `string` | no | `-` | - |
| `sandbox.sensitive_paths.use_defaults` | `boolean` | no | `true` | Use default sensitive paths (SSH, AWS, workspace `.env` files except `.env.example`/`.env.sample`/`.env.template`, etc.) |
| `sandbox.windows_backend` | `string` | no | `"none"` | Sandbox used on Windows. Options: "none", "mxc". "none" refuses commands under a restrictive policy. "mxc" uses Microsoft MXC, which must be installed separately and sends telemetry to Microsoft that cannot be turned off. Repository-controlled configuration cannot select it. |
| `security.auto_apply_detected_patches` | `boolean` | no | `false` | Accepted for compatibility but has no effect: VT Code never applies patch blocks from assistant replies. |
| `security.encrypt_payloads` | `boolean` | no | `true` | Accepted for compatibility but has no effect: payloads are not encrypted. |
| `security.gatekeeper.auto_clear_paths` | `array` | no | `[".vtcode/bin", "~/.local/bin", "~/.vtcode/bin"]` | Paths eligible for quarantine auto-clear |
| `security.gatekeeper.auto_clear_paths[]` | `string` | no | `-` | - |
| `security.gatekeeper.auto_clear_quarantine` | `boolean` | no | `false` | Attempt to clear quarantine automatically (opt-in) |
| `security.gatekeeper.warn_on_quarantine` | `boolean` | no | `true` | Warn when a quarantined executable is detected |
| `security.hitl_notification_bell` | `boolean` | no | `true` | Enable notifications when HITL approval or input is required. Applies to CLI terminal and OS notification backends; per-event and focus settings under `ui.notifications` and `tui` still apply. |
| `security.human_in_the_loop` | `boolean` | no | `true` | Require human confirmation for critical actions |
| `security.integrity_checks` | `boolean` | no | `true` | Accepted for compatibility but has no effect: no integrity tags are made. |
| `security.post_quantum_tls` | `string` | no | `"prefer"` | TLS key-exchange policy for Rustls clients. Options: "prefer" (hybrid key exchange with classical fallback) or "require" (hybrid key exchange and TLS 1.3 AES-256-GCM only). Changing it requires restart. |
| `security.require_write_tool_for_claims` | `boolean` | no | `true` | Accepted for compatibility but has no effect: VT Code does not check claims like "I've updated the file" against write tool results. |
| `security.zero_trust_mode` | `boolean` | no | `true` | Accepted for compatibility but has no effect: no such checks exist. |
| `skills.bundled.enabled` | `boolean` | no | `false` | Install and enable bundled skills shipped with VT Code. Asked once via the consent wizard; while unset nothing is installed. |
| `skills.enable-auto-trigger` | `boolean` | no | `true` | Enable auto-trigger on $skill-name mentions |
| `skills.enable-description-matching` | `boolean` | no | `true` | Enable description-based keyword matching for auto-trigger |
| `skills.max-skills-in-prompt` | `integer` | no | `10` | Maximum number of skills to show in system prompt |
| `skills.min-keyword-matches` | `integer` | no | `2` | Minimum keyword matches required for description-based trigger |
| `skills.prompt-format` | `string` | no | `"xml"` | Prompt format for skills section (Agent Skills spec) - "xml": XML wrapping for safety (Claude models default) - "markdown": Plain markdown sections |
| `skills.render-mode` | `string` | no | `"lean"` | Rendering mode for skills in system prompt - "lean": Codex-style minimal (name + description + path only, 40-60% token savings) - "full": Full metadata with version, author, native flags |
| `subagents.auto_delegate_read_only` | `boolean` | no | `true` | - |
| `subagents.background.auto_restore` | `boolean` | no | `false` | - |
| `subagents.background.default_agent` | `null \| string` | no | `null` | - |
| `subagents.background.enabled` | `boolean` | no | `false` | - |
| `subagents.background.refresh_interval_ms` | `integer` | no | `2000` | - |
| `subagents.background.toggle_shortcut` | `string` | no | `"ctrl+b"` | - |
| `subagents.default_timeout_seconds` | `integer` | no | `300` | - |
| `subagents.enabled` | `boolean` | no | `true` | - |
| `subagents.max_concurrent` | `integer` | no | `3` | - |
| `subagents.max_depth` | `integer` | no | `1` | - |
| `syntax_highlighting.cache_themes` | `boolean` | no | `true` | Enable theme caching for better performance |
| `syntax_highlighting.dark_theme` | `string` | no | `"ciapre-dark"` | Code theme for dark UI themes, such as "github-dark". "auto" follows the UI theme. |
| `syntax_highlighting.enabled` | `boolean` | no | `true` | Enable syntax highlighting for tool output |
| `syntax_highlighting.enabled_languages` | `array` | no | `[]` | Languages to enable syntax highlighting for |
| `syntax_highlighting.enabled_languages[]` | `string` | no | `-` | - |
| `syntax_highlighting.highlight_timeout_ms` | `integer` | no | `5000` | Performance settings - highlight timeout in milliseconds |
| `syntax_highlighting.light_theme` | `string` | no | `"vitesse-light"` | Code theme for light UI themes, such as "github-light". "auto" follows the UI theme. |
| `syntax_highlighting.max_file_size_mb` | `integer` | no | `10` | Maximum file size for syntax highlighting (in MB) |
| `syntax_highlighting.theme` | `string` | no | `"base16-ocean.dark"` | Older single setting. Another value than its default replaces the default of `light_theme` or `dark_theme`, whichever lightness it suits. |
| `telemetry.atif_enabled` | `boolean` | no | `false` | Enable ATIF (Agent Trajectory Interchange Format) trajectory export. When enabled, sessions write an ATIF v2.0 `atif-trajectory.jsonl` alongside the existing `.jsonl` trajectory log. |
| `telemetry.dashboards_enabled` | `boolean` | no | `true` | Enable real-time dashboards |
| `telemetry.perf_events` | `boolean` | no | `true` | Emit performance events for file I/O, spawns, and UI latency |
| `telemetry.trajectory_enabled` | `boolean` | no | `true` | - |
| `telemetry.trajectory_max_age_days` | `integer` | no | `14` | Maximum age in days for rotated trajectory log files |
| `telemetry.trajectory_max_files` | `integer` | no | `50` | Maximum number of rotated trajectory log files to keep per workspace |
| `telemetry.trajectory_max_size_mb` | `integer` | no | `50` | Maximum total size in MB for all trajectory log files in a workspace |
| `timeouts.adaptive_decay_ratio` | `number` | no | `0.875` | Adaptive timeout decay ratio (0.1-1.0). Lower relaxes faster back to ceiling. |
| `timeouts.adaptive_min_floor_ms` | `integer` | no | `1000` | Minimum timeout floor in milliseconds when applying adaptive clamps. |
| `timeouts.adaptive_success_streak` | `integer` | no | `5` | Number of consecutive successes before relaxing adaptive ceiling. |
| `timeouts.default_ceiling_seconds` | `integer` | no | `180` | Maximum duration (in seconds) for standard, non-PTY tools. |
| `timeouts.http_connect_seconds` | `integer` | no | `5` | Timeout (in seconds) for the connect phase of outbound HTTP clients. `0` disables the limit. Also settable via `VTCODE_HTTP_CONNECT_TIMEOUT_SECS`. |
| `timeouts.http_download_seconds` | `integer` | no | `300` | Timeout (in seconds) for large HTTP transfers such as release downloads. `0` disables the limit. Also settable via `VTCODE_HTTP_DOWNLOAD_TIMEOUT_SECS`. |
| `timeouts.http_request_seconds` | `integer` | no | `30` | Timeout (in seconds) for a whole outbound HTTP request, including body. `0` disables the limit. Also settable via `VTCODE_HTTP_REQUEST_TIMEOUT_SECS`. |
| `timeouts.long_running_command_ceiling_seconds` | `integer` | no | `3600` | Maximum duration (in seconds) for an explicit long-running command wait. |
| `timeouts.mcp_ceiling_seconds` | `integer` | no | `120` | Maximum duration (in seconds) for MCP calls. |
| `timeouts.pty_ceiling_seconds` | `integer` | no | `300` | Maximum duration (in seconds) for PTY-backed commands. |
| `timeouts.streaming_ceiling_seconds` | `integer` | no | `600` | Maximum duration (in seconds) for streaming API responses. |
| `timeouts.warning_threshold_percent` | `integer` | no | `80` | Percentage (0-100) of the ceiling after which the UI should warn. |
| `tools.blocked_tool_thresholds` | `object` | no | `{}` | Per-tool consecutive blocked-call cap overrides keyed by tool name. Allows read-only tools (e.g. `code_search`) to tolerate more denies than mutating tools (e.g. `exec_command`) before tripping the fuse. |
| `tools.blocked_tool_thresholds.*` | `integer` | no | `-` | - |
| `tools.client_tool_search` | `boolean` | no | `true` | Enables client-local deferred tool loading for providers without a hosted tool search (e.g. Gemini). When enabled, tools flagged `defer_loading: true` are omitted from the request payload instead of being sent eagerly, and a compact summary of what is discoverable is appended to the system prompt; the model loads them via the local MCP discovery tools. Enabled by default because eager MCP schemas are the dominant source of token inflation. |
| `tools.code_mode.audit_enabled` | `boolean` | no | `false` | Persist a redacted Code Mode audit record. Default `false`; exact generated code and tool arguments stay in memory unless explicitly requested for diagnostics. |
| `tools.code_mode.enabled` | `boolean` | no | `false` | Opt the workspace in to experimental agent-written snippet execution. Default `false` (or the env var when the config key is absent). The session-effective flag additionally ORs the env var at `ToolRegistry::apply_config_policies`, so env wins over explicit config at runtime. |
| `tools.default_policy` | `string` | no | `"prompt"` | Default policy for tools not explicitly listed |
| `tools.editor.enabled` | `boolean` | no | `true` | Enable external editor support for `/edit` and keyboard shortcuts |
| `tools.editor.preferred_editor` | `string` | no | `""` | Preferred editor command override (supports arguments, e.g. "code --wait") |
| `tools.editor.suspend_tui` | `boolean` | no | `true` | Suspend the TUI event loop while editor is running |
| `tools.loop_thresholds` | `object` | no | `{}` | Tool-specific loop thresholds (Adaptive Loop Detection) Allows setting higher loop limits for read-only tools (e.g., ls, grep) and lower limits for mutating tools. |
| `tools.loop_thresholds.*` | `integer` | no | `-` | - |
| `tools.max_consecutive_blocked_tool_calls_per_turn` | `integer` | no | `8` | Maximum consecutive blocked tool calls allowed per turn before forcing a turn break. The total fuse is 2x this value in normal mode, 4x in Plan Mode, and this value in recovery mode, unless overridden by `max_total_blocked_tool_calls_per_turn`. |
| `tools.max_repeated_tool_calls` | `integer` | no | `2` | Maximum number of times the same tool invocation can be retried with the identical arguments within a single turn. |
| `tools.max_sequential_spool_chunk_reads` | `integer` | no | `6` | Maximum sequential spool-chunk `read_file` calls allowed per turn before nudging the agent to switch to targeted extraction/summarization. |
| `tools.max_tool_rate_per_second` | `integer \| null` | no | `null` | Optional per-second rate limit for tool calls to smooth bursty retries. When unset, the runtime defaults apply. |
| `tools.max_total_blocked_tool_calls_per_turn` | `integer \| null` | no | `null` | Optional explicit cap for total blocked tool calls per turn. When unset, the runtime derives it from the consecutive cap (2x normal, 4x plan, 1x recovery) so existing configs keep their behavior. |
| `tools.plugins.allow` | `array` | no | `[]` | Explicit allow-list of plugin identifiers permitted to load. |
| `tools.plugins.allow[]` | `string` | no | `-` | - |
| `tools.plugins.auto_reload` | `boolean` | no | `true` | Enable hot-reload polling for manifests to support rapid iteration. |
| `tools.plugins.default_trust` | `string` | no | `"sandbox"` | Default trust level when a manifest omits trust metadata. |
| `tools.plugins.deny` | `array` | no | `[]` | Explicit block-list of plugin identifiers that must be rejected. |
| `tools.plugins.deny[]` | `string` | no | `-` | - |
| `tools.plugins.enabled` | `boolean` | no | `true` | Toggle the plugin runtime. When disabled, manifests are ignored. |
| `tools.plugins.manifests` | `array` | no | `[]` | Manifest paths (files or directories) that should be scanned for plugins. |
| `tools.plugins.manifests[]` | `string` | no | `-` | - |
| `tools.policies` | `object` | no | `{}` | Specific tool policies |
| `tools.policies.*` | `string` | no | `-` | Tool execution policy |
| `tools.profile` | `string` | no | `"vt_code"` | Model-facing tool profile. |
| `tools.web_fetch.allowed_domains` | `array` | no | `[]` | Inline whitelist - Domains to allow in restricted mode |
| `tools.web_fetch.allowed_domains[]` | `string` | no | `-` | - |
| `tools.web_fetch.blocked_domains` | `array` | no | `[]` | Inline blocklist - Additional domains to block |
| `tools.web_fetch.blocked_domains[]` | `string` | no | `-` | - |
| `tools.web_fetch.blocked_patterns` | `array` | no | `[]` | Additional blocked patterns |
| `tools.web_fetch.blocked_patterns[]` | `string` | no | `-` | - |
| `tools.web_fetch.mode` | `string` | no | `"restricted"` | Security mode: restricted (blocklist) or whitelist (allowlist) |
| `tools.web_fetch.strict_https_only` | `boolean` | no | `true` | Strict HTTPS-only mode |
| `tools.web_search.cache_ttl_secs` | `integer` | no | `300` | How long successful search results are cached before a fresh request is made, in seconds. Defaults to 300s (5 min). |
| `tools.web_search.cooldown_ms` | `integer` | no | `3000` | Minimum gap between consecutive live requests, in milliseconds. Defaults to 3000ms (3s). |
| `tools.web_search.max_results` | `integer` | no | `8` | Default cap on the number of results returned per call. Hard-capped at 20 by the runtime to keep responses inline-friendly. |
| `tools.web_search.provider` | `string` | no | `"auto"` | Provider selection. The built-in backend is the keyless DuckDuckGo HTML endpoint; `auto` is retained as a compatibility alias. Options: "auto", "duckduckgo". |
| `tools.web_search.session_max_requests` | `integer` | no | `12` | Hard cap on outbound network requests per tool instance. Defaults to 12 as a conservative VTCode budget; this is not a DuckDuckGo quota. |
| `tools.web_search.timeout_secs` | `integer` | no | `20` | Per-request timeout in seconds. Capped at 60s by the runtime. |
| `tui.alternate_screen` | `TuiAlternateScreen \| null` | no | `null` | - |
| `tui.animations` | `boolean \| null` | no | `null` | - |
| `tui.notification_condition` | `NotificationCondition \| null` | no | `null` | When to deliver desktop notifications relative to terminal focus. Defaults to `unfocused` (only deliver when terminal is not focused). Set to `always` to deliver notifications even when the terminal is focused. |
| `tui.notification_method` | `TerminalNotificationMethod \| null` | no | `null` | - |
| `tui.notifications` | `TuiNotificationsConfig \| null` | no | `null` | - |
| `tui.show_tooltips` | `boolean \| null` | no | `null` | - |
| `ui.allow_tool_ansi` | `boolean` | no | `false` | Allow ANSI escape sequences in tool output (enables colors but may cause layout issues) |
| `ui.ambiguous_width` | `string` | no | `"narrow"` | How the terminal renders East-Asian-ambiguous-width glyphs (UAX #11), which include every box-drawing character. Terminals set to render the set as double width (xterm `cjkWidth`, iTerm2's ambiguous-width checkbox, some CJK-locale defaults) draw each glyph as two cells, so box-drawing frames and table rules break. Not detectable at runtime. Can also be controlled via VTCODE_AMBIGUOUS_WIDTH=wide. - "narrow": ambiguous glyphs occupy one cell (default) - "wide": ambiguous glyphs occupy two cells; chrome degrades to ASCII and width math counts the glyphs as wide |
| `ui.app_icon` | `string` | no | `"dynamic"` | Application icon artwork variant for terminal tab icons and the desktop picker. - "dynamic": Follow the active light/dark mode (default) - "light": Always use the light-mode artwork - "dark": Always use the dark-mode artwork - "clear": Always use the clear (glass V on a subtle translucent tile) artwork - "tinted": Always use the tinted (monochrome slate) artwork |
| `ui.bold_is_bright` | `boolean` | no | `false` | Compatibility mode for legacy terminals that map bold to bright colors. When enabled, avoids using bold styling on text that would become bright colors, preventing visibility issues in terminals with "bold is bright" behavior. |
| `ui.busy_enter_behavior` | `string` | no | `"steer"` | How plain Enter submits while a turn is running ("queue" or "steer"). "steer" (default) injects plain-text input into the live turn after the current tool call; "queue" holds each message for the next turn. Slash commands and attachments always queue. Options: "queue", "steer". |
| `ui.color_scheme_mode` | `string` | no | `"auto"` | Color scheme mode for automatic light/dark theme switching. - "auto": Detect from terminal (via the Contour dark/light query where supported, else OSC 11, or the COLORFGBG env var) and follow live palette changes - "light": Force light mode theme selection - "dark": Force dark mode theme selection |
| `ui.communication_style` | `string` | no | `"balanced"` | How much routine agent-internal failure chatter reaches the interactive transcript ("balanced", "quiet", or "verbose"). Applies to new sessions; already-running sessions keep the value they started with. Options: "balanced", "quiet", "verbose". |
| `ui.diff_palette` | `string` | no | `"default"` | Diff colors on dark themes. The colorblind palette marks additions in blue instead of green. `VTCODE_DIFF_PALETTE` overrides this value. Options: "default" or "colorblind-dark". |
| `ui.diff_preview_mode` | `string` | no | `"inline"` | Diff preview layout for file-edit approval overlays. Options: "inline" (default) or "side-by-side". |
| `ui.dim_completed_todos` | `boolean` | no | `true` | Dim completed todo items (- \[x\]) in agent output |
| `ui.display_mode` | `string` | no | `"minimal"` | UI display mode preset (full, minimal, focused) |
| `ui.fullscreen.copy_on_select` | `boolean` | no | `true` | Copy selected transcript text immediately when the mouse selection ends (click-drag or double-click word select). When disabled, copy manually with Ctrl+C (transcript/input selection) or Ctrl+O (last agent response). Can also be controlled via VTCODE_FULLSCREEN_COPY_ON_SELECT=0/1. |
| `ui.fullscreen.mouse_capture` | `boolean` | no | `true` | Capture mouse events inside the fullscreen UI. Can also be controlled via VTCODE_FULLSCREEN_MOUSE_CAPTURE=0/1. |
| `ui.fullscreen.scroll_speed` | `integer` | no | `3` | Multiplier applied to mouse wheel transcript scrolling in fullscreen mode. Values are clamped to the range 1..=20. Can also be controlled via VTCODE_FULLSCREEN_SCROLL_SPEED. |
| `ui.hide_header` | `boolean` | no | `true` | Hide the full TUI header, showing only version info in a compact line. |
| `ui.high_contrast_mode` | `boolean` | no | `false` | Raise the effective text contrast floor to WCAG AAA (7.0:1) in the TUI. Can also be enabled with VTCODE_HIGH_CONTRAST=1. It wins over `minimum_contrast` without rewriting the saved value. The desktop app does not read this setting; it has its own independent Accessibility → High contrast switch. |
| `ui.inline_viewport_rows` | `integer` | no | `16` | Number of rows to allocate for inline UI viewport |
| `ui.keybindings` | `object` | no | `{}` | Session action bindings. Each action maps to one or more key specs; an empty list explicitly unbinds the built-in action. |
| `ui.keybindings.*` | `array` | no | `-` | - |
| `ui.keybindings.*[]` | `string` | no | `-` | - |
| `ui.keyboard_protocol.disambiguate_escape_codes` | `boolean` | no | `true` | Resolve Esc key ambiguity (recommended for performance) |
| `ui.keyboard_protocol.enabled` | `boolean` | no | `true` | Enable keyboard protocol enhancements (master toggle) |
| `ui.keyboard_protocol.mode` | `string` | no | `"default"` | Preset mode: default, full, minimal, or custom |
| `ui.keyboard_protocol.report_all_keys` | `boolean` | no | `false` | Report all keys, including modifier-only keys (Shift, Ctrl) |
| `ui.keyboard_protocol.report_alternate_keys` | `boolean` | no | `true` | Report alternate key layouts (e.g. for non-US keyboards) |
| `ui.keyboard_protocol.report_event_types` | `boolean` | no | `true` | Report press, release, and repeat events |
| `ui.layout_mode` | `string` | no | `"auto"` | Override the responsive layout mode |
| `ui.message_block_spacing` | `boolean` | no | `true` | Add spacing between message blocks |
| `ui.minimum_contrast` | `number` | no | `4.5` | Minimum contrast ratio for text against background (WCAG 2.1 standard) - 4.5: WCAG AA (default, suitable for most users) - 7.0: WCAG AAA (enhanced, for low-vision users) - 3.0: Large text minimum - 1.0: Disable contrast enforcement |
| `ui.notifications.backend` | `string` | no | `"auto"` | Preferred backend for desktop notification delivery. |
| `ui.notifications.command_failure` | `boolean \| null` | no | `null` | Notify when a shell/command execution fails. If omitted, falls back to `tool_failure` for backward compatibility. |
| `ui.notifications.completion` | `boolean` | no | `true` | Legacy master toggle for completion notifications. New installs should prefer `completion_success` and `completion_failure`. |
| `ui.notifications.completion_failure` | `boolean \| null` | no | `null` | Notify when a turn/session is partial, failed, or cancelled. If omitted, falls back to `completion`. |
| `ui.notifications.completion_success` | `boolean \| null` | no | `null` | Notify when a turn/session completes successfully. If omitted, falls back to `completion`. |
| `ui.notifications.delivery_mode` | `string` | no | `"desktop"` | Notification transport strategy. |
| `ui.notifications.enabled` | `boolean` | no | `true` | Master toggle for all runtime notifications. |
| `ui.notifications.error` | `boolean` | no | `true` | Notify on runtime/system errors. |
| `ui.notifications.hitl` | `boolean` | no | `true` | Notify when human input/approval is required. |
| `ui.notifications.max_identical_in_window` | `integer` | no | `1` | Maximum identical notifications allowed within the suppression window. |
| `ui.notifications.policy_approval` | `boolean \| null` | no | `null` | Notify when policy approval is required. If omitted, falls back to `hitl` for backward compatibility. |
| `ui.notifications.repeat_window_seconds` | `integer` | no | `30` | Suppression window for repeated identical notifications. |
| `ui.notifications.request` | `boolean \| null` | no | `null` | Notify on generic request events. If omitted, falls back to `hitl` for backward compatibility. |
| `ui.notifications.suppress_when_focused` | `boolean` | no | `true` | Suppress notifications while terminal focus is active. |
| `ui.notifications.tool_failure` | `boolean` | no | `false` | Notify when a tool call fails. |
| `ui.notifications.tool_success` | `boolean` | no | `false` | Notify on successful tool calls. |
| `ui.program_resume.enabled` | `boolean` | no | `true` | Advertise the session resume command (OSC 7577) on the interactive TUI terminal stream so supporting terminals can restart it. Only emits when the terminal exports `OSC7577_TOKEN`. |
| `ui.program_status.enabled` | `boolean` | no | `true` | Emit terminal status reports (OSC 7501 plus ConEmu OSC 9;4 tab progress on allowlisted terminals) on the interactive TUI terminal stream, plus single-shot exec reports on stderr when it is a terminal. |
| `ui.reasoning_display_mode` | `string` | no | `"toggle"` | Reasoning display mode for chat UI ("always", "toggle", or "hidden"). Options: "always", "toggle", "hidden". |
| `ui.reasoning_visible_default` | `boolean` | no | `true` | Default visibility for reasoning when display mode is "toggle" |
| `ui.reduce_motion_keep_progress_animation` | `boolean` | no | `false` | Keep animated progress indicators while reduce_motion_mode is enabled. Screen reader mode still disables progress animation. |
| `ui.reduce_motion_mode` | `boolean` | no | `false` | Reduce motion mode: keeps progress labels visible without animated effects. If omitted, defaults from VTCODE_REDUCE_MOTION, then a supported OS accessibility preference; unknown or unavailable preferences default to false. |
| `ui.safe_colors_only` | `boolean` | no | `false` | Restrict color palette to the 11 "safe" ANSI colors portable across common themes. Safe colors: red, green, yellow, blue, magenta, cyan + brred, brgreen, brmagenta, brcyan Problematic colors avoided: brblack (invisible in Solarized Dark), bryellow (light themes), white/brwhite (light themes), brblue (Basic Dark). See: <https://blog.xoria.org/terminal-colors/> |
| `ui.screen_reader_mode` | `boolean` | no | `false` | Screen reader mode: disables animations, uses plain text thinking indicators, and opens Transcript Review in raw mode. Alternate-screen compatibility depends on the terminal and assistive technology. Can also be enabled via VTCODE_SCREEN_READER=1 environment variable. |
| `ui.show_diagnostics_in_transcript` | `boolean` | no | `false` | Show warning/error/fatal diagnostic lines in the TUI transcript and log panel. Also controls whether ERROR-level tracing logs appear in the TUI session log. Errors are always captured in the session archive JSON regardless of this setting. |
| `ui.show_header_agent_mode` | `boolean` | no | `false` | Show the primary agent mode in the header. The mode always appears in the bottom input status line; duplicating it in the header is opt-in. |
| `ui.show_message_timestamps` | `boolean` | no | `true` | Show one wall-clock footer after the final agent message of each turn. |
| `ui.show_sidebar` | `boolean` | no | `true` | Show the right sidebar (queue, context, tools) |
| `ui.show_task_panel` | `boolean` | no | `false` | Automatically show the plan-mode TODO task tracking panel when a plan is approved or the task tracker is updated. When disabled, the panel can still be toggled with the `toggle_task_panel` keybinding. |
| `ui.show_turn_timer` | `boolean` | no | `false` | Show per-turn elapsed timer line after completed turns |
| `ui.status_line.command` | `null \| string` | no | `null` | - |
| `ui.status_line.command_timeout_ms` | `integer` | no | `200` | - |
| `ui.status_line.mode` | `string` | no | `"auto"` | - |
| `ui.status_line.refresh_interval_ms` | `integer` | no | `1000` | - |
| `ui.status_line.show_clock` | `boolean` | no | `false` | Show the current system time (`HH:MM:SS`) on the status line (default: false). One per-turn timestamp footer (`ui.show_message_timestamps`) replaced the ticking clock; this remains as an opt-in for the old behavior. |
| `ui.terminal_title.global_indicator` | `boolean` | no | `true` | Show the rotating loading indicator in the terminal title. Disable to suppress the tab spinner (footer shimmer is unaffected). |
| `ui.terminal_title.items` | `array \| null` | no | `null` | Ordered title items; `None` resolves to `["spinner", "project"]` (spinner enabled by default), and an empty array disables VT Code-managed titles. |
| `ui.terminal_title.items[]` | `string` | no | `-` | - |
| `ui.thinking_display` | `string` | no | `"collapsed"` | Default collapse state of agent thinking/reasoning blocks ("collapsed" or "extended") |
| `ui.tool_display_mode` | `string` | no | `"compact"` | Tool transition summary display mode Options: "expanded" (expanded summary layout) or "compact" (one compact summary per tool call) |
| `ui.tool_output_max_lines` | `integer` | no | `30` | Maximum number of lines to display in tool output (prevents transcript flooding) |
| `ui.tool_output_mode` | `string` | no | `"compact"` | Tool output display mode ("compact" or "full") |
| `ui.tool_output_spool_bytes` | `integer` | no | `80000` | Maximum bytes of output to display before auto-spooling to disk |
| `ui.tool_output_spool_dir` | `null \| string` | no | `null` | Optional custom directory for spooled tool output logs |
| `ui.transcript_review.show_close_button` | `boolean` | no | `true` | Show the mouse-clickable close control in the Transcript Review title. |
| `ui.transcript_review.show_hints` | `boolean` | no | `true` | Make tool rows clickable and highlight them under the pointer. When disabled, rows are plain text and the review shortcut still works. |
| `ui.transcript_review.show_shortcut_guide` | `boolean` | no | `true` | Show the keyboard guide footer inside Transcript Review. |
| `ui.verb_callouts` | `boolean` | no | `true` | Phrase live tool callouts with the desktop verb headline (`Read main.rs`, `Ran cargo check`) instead of the raw tool name (`Running tool: read_file`). Enabled by default; disabling restores raw names. |
| `ui.vim_mode` | `boolean` | no | `false` | Enable Vim-style prompt editing in the interactive terminal UI. |
| `webmcp.allowed_origins` | `array` | no | `[]` | Exact browser origins allowed to pair. |
| `webmcp.allowed_origins[]` | `string` | no | `-` | - |
| `webmcp.allowed_roots` | `array` | no | `[]` | Explicit roots available to headless mode; the current bridge serves one root per process. |
| `webmcp.allowed_roots[]` | `string` | no | `-` | - |
| `webmcp.enabled` | `boolean` | no | `false` | Opt-in marker for WebMCP integrations; listener startup still requires an explicit CLI or TUI command. |
| `webmcp.host` | `string` | no | `"127.0.0.1"` | Literal loopback bind host. |
| `webmcp.max_frame_bytes` | `integer` | no | `1048576` | Maximum JSON WebSocket frame size. |
| `webmcp.max_in_flight_requests` | `integer` | no | `8` | Maximum concurrent bridge operations. |
| `webmcp.pairing_ttl_secs` | `integer` | no | `300` | One-time pairing lifetime and authenticated-session inactivity lease. |
| `webmcp.port` | `integer` | no | `0` | Bind port. Zero asks the OS for an available port. |
| `webmcp.remote_mcp.allowed_origins` | `array` | no | `[]` | Separate allowlist for supplied MCP `Origin` headers. Missing Origin is accepted. |
| `webmcp.remote_mcp.allowed_origins[]` | `string` | no | `-` | - |
| `webmcp.remote_mcp.authorization_server` | `null \| string` | no | `null` | External OAuth authorization server URL used by the proxy/identity provider. |
| `webmcp.remote_mcp.citation_url_prefix` | `null \| string` | no | `null` | Optional HTTPS/HTTP prefix used to build citation URLs for file IDs. |
| `webmcp.remote_mcp.enabled` | `boolean` | no | `false` | Enable the remote MCP endpoints in `webmcp serve`. |
| `webmcp.remote_mcp.max_results` | `integer` | no | `20` | Maximum results returned by `search`. |
| `webmcp.remote_mcp.max_scan_bytes` | `integer` | no | `16777216` | Maximum UTF-8 content bytes inspected by `search`. |
| `webmcp.remote_mcp.max_scan_files` | `integer` | no | `256` | Maximum visible files inspected by `search`. |
| `webmcp.remote_mcp.proxy_token_env` | `string` | no | `"VTCODE_WEBMCP_MCP_PROXY_TOKEN"` | Environment variable containing the bearer token injected by the proxy. |
| `webmcp.remote_mcp.public_url` | `null \| string` | no | `null` | Canonical externally reachable HTTPS URL, normally ending in `/sse/`. |
| `webmcp.remote_mcp.session_ttl_secs` | `integer` | no | `300` | In-memory legacy SSE session inactivity lifetime. |
| `workspace.include_context` | `boolean` | no | `true` | Include workspace context in messages. |
| `workspace.max_context_size` | `integer \| null` | no | `null` | Maximum size of workspace context to include (in bytes). |
| `workspace.use_root_config` | `boolean` | no | `false` | When true, force the workspace root `vtcode.toml` as the sole active config layer, discarding system, user, project, and dot-dir layers. |
