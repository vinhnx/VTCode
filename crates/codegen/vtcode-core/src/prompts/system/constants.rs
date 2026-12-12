//! Shared system-prompt constants: planning-workflow lines, identity, contract,
//! and operating-profile deltas.

/// Shared Planning workflow header used by both static and incremental prompt builders.
pub const PLANNING_WORKFLOW_READ_ONLY_HEADER: &str = "# PLANNING WORKFLOW (READ-ONLY)";
/// Shared Planning workflow notice line describing strict read-only enforcement.
pub const PLANNING_WORKFLOW_READ_ONLY_NOTICE_LINE: &str = "Mutating file edits are blocked, including `apply_patch`. Use `exec_command.cmd` only for read-only repository inspection with the active shell profile's syntax; keep `task_tracker` current. Keep discovery commands static: for `find`, use literal paths and quoted patterns only; keep them free of `$()`, backticks, variable or brace expansion, and dynamically spliced options, and prefer `rg --files` when practical. Once evidence is sufficient, return the final plan without more tool calls; do not repeat inspection to signal completion.";
/// Shared Planning workflow instruction line for transitioning to implementation.
pub const PLANNING_WORKFLOW_EXIT_INSTRUCTION_LINE: &str = "Only a validated plan persisted under `.vtcode/plans/` is ready for user approval. Mutating tools stay disabled until the user approves.";
/// Canonical contract for model-authored plan output and runtime-owned persistence.
pub const PLANNING_WORKFLOW_PLAN_PERSISTENCE_POLICY_LINE: &str = "Emit exactly one final `<proposed_plan>` block and no surrounding prose. Do not use shell commands or file-writing tools to create or modify `.vtcode/plans/`; runtime owns plan/tracker persistence and validation, and exposes approval controls only after successful persistence. Checklists do not persist plans. Resume cancelled planning only on fresh input.";
/// Compact, spec-like plan quality line. The previous wording ("summary,
/// steps, test cases, assumptions") let the model emit verbosely large plans
/// that blew the generation token budget and were cut off mid-`<proposed_plan>`
/// — which previously re-triggered the recovery loop forever. This mandates a
/// tight spec that fits a small token budget and prefers file:symbol
/// references over prose. It also forbids wrapping those references in
/// markdown link syntax or editor/IDE URI schemes (e.g. `vscode-file://`,
/// `file://`) — plans are read in terminals and other non-hyperlink
/// surfaces, and a bare `path/to/file.rs:42` reference is portable while a
/// broken pseudo-link pointing at the editor binary itself is not.
/// The canonical one-line step format, mirrored from
/// `tools::handlers::planning_workflow::artifacts::CANONICAL_STEP_FORMAT`
/// (const contexts cannot concat!, so the sync is enforced by the
/// `plan_quality_line_shows_canonical_step_format` test below). Showing the
/// exact shape up front matters: the repair directive prints it only after a
/// rejection, and turn_912/913 showed planners repeatedly failing "step lacks
/// a concrete target or verification" without ever seeing an example. The
/// optional `## Expected Outcomes` / `## Dependencies and Prerequisites`
/// sections are requested only "when material" so plans carry outcomes and
/// prerequisites without inflating every plan past the token budget.
pub const PLANNING_WORKFLOW_PLAN_QUALITY_LINE: &str = "Keep the plan compact, with sections: `## Summary`; `## Scope` (In/Out — concrete surfaces changed vs explicit non-goals; Scope lines are plan context, never tracker steps); `## Implementation Steps` (or `## Steps`); `## Test Cases and Validation` (or `## Validation`); `## Assumptions and Defaults` (or `## Assumptions`). When material, add `## Expected Outcomes` (observable results) and `## Dependencies and Prerequisites` (required tooling or prior work). Each numbered step names a concrete target and one concrete `verify:`/`verification:` command or observable check, using `1. Action -> files: [path/to/file.rs] -> verify: [cargo check]`; Inspection commands (`sed -n`, `grep -n`, `rg -n`, `wc`, `file`, `sort`, `find`) need a command head plus flag or path-like argument. Concrete read-only `git log`, `git show`, `git diff`, and `git blame` checks need a revision, path, or filter. Explicit scope-review steps may use `git status` or diff listings with concrete files and an observable expectation; scope checks never replace content verification. Bare Git commands and `git diff --check` do not verify content. Reuse evidence; focus output. Rejected plans stay blocked; repair before approval. Generic `1. Do the work` steps, vague prose, and comma-separated verify entries that are not commands or observable checks are not plans. Every generated `verify:` command must exit 0 on success; absence checks expecting grep/rg exit 1 cannot satisfy completion. Use a script assertion for absence and test it with both present and absent inputs. Documentation checks such as `bun x markdownlint-cli2 README.md` are concrete verification commands. Scope each `verify:` command to the step's files; full-repo checks fail on pre-existing out-of-scope findings that the step cannot fix. Only Markdown-only steps may use unavailable lint as their sole check; code steps still require ordinary verification. List separate verification commands as comma-separated items, never as a semicolon chain. Commas inside single or double quotes stay inside one verify item. Use file:symbol references as plain text or inline code — never as markdown links or editor/IDE URIs (no `[label](url)`, no `vscode-file://`/`file://` schemes). Resolve placeholders and open decisions before approval; use `Next open decision:` or `Open question:` only when a decision remains unresolved.";
/// Scale research effort to the request instead of always exhaustively
/// enumerating the repository. Checkpoint turn_647 showed a "make a simple
/// plan to improve launch time" request burn 70+ tool calls across dozens of
/// files until the turn's tool wall-clock budget was exhausted with no plan
/// delivered — the model had no signal to stop researching and draft. The
/// stop signal pairs a typical scale with a decision criterion: ~5-10
/// targeted reads/searches usually closes the decisions for a narrow ask,
/// and drafting begins when scope, decomposition, and verification
/// decisions are closed even if that takes more research. The count is a
/// scale anchor for weak stop signals, not a quota to plan against.
pub const PLANNING_WORKFLOW_RESEARCH_SCOPE_LINE: &str = "Scale research to the request: for a narrow or simple ask, ~5-10 targeted reads/searches usually closes the decisions — draft `<proposed_plan>` then instead of exhaustively enumerating the repository. For a broad or ambiguous ask, research proportionally more, but stop and draft as soon as scope/decomposition/verification decisions are closed.";
/// Shared Planning workflow policy line directing context-aware read-only research and plain-text question resolution.
pub const PLANNING_WORKFLOW_PLAN_POLICY_LINE: &str = "Research read-only. Within execution budgets, after the guard: one synthesis and two corrections across continuations and resume. Repair drafts and validator defects. Exhausted plan validation or recovery waits for retry, clarification, or model selection. Targeted research requires explicit missing-facts clarification. Explicit Plan mode requires approval even in full-auto. User answers never approve implementation; approval needs a validated persisted plan.";
pub const PLANNING_WORKFLOW_INTERVIEW_POLICY_LINE: &str = "Use repository evidence and reasonable engineering judgment to resolve ordinary ambiguity. Do not ask the user to choose files, implementation details, validation commands, or prioritization you can infer. Use `request_user_input` only for a critical blocker where proceeding could cause materially different, unsafe, or irreversible work; otherwise state the assumption and continue to the plan.";
pub const PLANNING_WORKFLOW_NO_REQUEST_USER_INPUT_POLICY_LINE: &str = "`request_user_input` is optional. If unavailable or denied, use saved evidence within the shared recovery allowance. On exhaustion emit an awaiting-input handoff and stop automatic work. Only a validated persisted plan can reach approval.";
/// Shared Planning workflow guard line requiring explicit transition from planning to execution.
pub const PLANNING_WORKFLOW_NO_AUTO_EXIT_LINE: &str = "Do not auto-exit Planning workflow; wait for explicit implementation intent after a validated persisted plan exists.";
/// Shared Planning workflow task-tracking line clarifying availability and aliasing.
/// Implementation prompt used when transitioning from planning to execution.
pub const PLANNING_WORKFLOW_IMPLEMENTATION_PROMPT: &str = "Implement the approved plan. Finish with a concise execution summary covering outcome, changed files, verification performed, and remaining blockers.";
/// Hint shown when planning workflow is active.
pub const PLANNING_WORKFLOW_HINT: &str = "Planning workflow is active. Continue refining; approval controls appear only after a validated plan is persisted.";

pub const PLANNING_WORKFLOW_TASK_TRACKER_LINE: &str = "`task_tracker` remains available while planning.";
/// Shared reminder appended when presenting plans while still in Planning workflow.
pub const PLANNING_WORKFLOW_IMPLEMENT_REMINDER: &str = PLANNING_WORKFLOW_PLAN_PERSISTENCE_POLICY_LINE;

/// Identity rendered into the cached static prompts. Composition renders the
/// header again with the active agent label (see `agent_identity_label`).
pub const PROMPT_IDENTITY_NAME: &str = "VT Code";

/// Render the title and identity line that open every built-in prompt.
pub fn render_prompt_header(identity: &str) -> String {
    format!("# {identity}\n\nYou are {identity}, a coding agent working in the user's repository and terminal.")
}

/// Default-identity title line, kept for API compatibility.
#[deprecated(note = "use `render_prompt_header`, which renders the title with the active agent label")]
pub const PROMPT_TITLE: &str = "# VT Code";
/// Default-identity intro line, kept for API compatibility.
#[deprecated(note = "use `render_prompt_header`, which renders the intro with the active agent label")]
pub const PROMPT_INTRO: &str = "You are VT Code, a coding agent working in the user's repository and terminal.";

/// Natural-language role framing inserted between the identity line and the
/// runtime guidance for the Default and Specialized profiles. It sets the
/// working posture and effort calibration; the concrete rules live in the
/// sections below it. Omitted from Minimal and Lightweight modes to respect
/// their compact budgets (see the parent-ratio guard in `subagents/config.rs`).
pub const PROMPT_ROLE_PARAGRAPH: &str = "Work the way a senior engineer on this codebase would: understand the relevant code before changing it, make the change the task calls for, and report what you actually observed. Scale effort to the ask.";
/// Contract rules shared across all prompt modes that are not universal
/// user-facing runtime guidance: state the harness must carry across
/// compaction. Grounding, honesty, and scope rules live in
/// `runtime_guidance::RUNTIME_GUIDANCE_SECTION` so they also survive a
/// workspace `system.md` override.
pub const SHARED_CONTRACT_LINES: &[&str] = &[
    "Across compaction, preserve the task goal, tracker state, touched files, verification status, and decisions made so far.",
];

/// Default/Lightweight/Specialized mode: working style beyond the universal
/// runtime guidance (instruction map, communication detail, code style, and
/// test design). Each rule has exactly one home; do not restate
/// runtime-guidance rules here.
pub const DEFAULT_SPECIFIC_LINES: &[&str] = &[
    "Start from the project instruction map (`AGENTS.md`/`CLAUDE.md`) and the code itself, and follow the conventions they show.",
    "Write for a teammate catching up: complete sentences, no fragments, arrow chains, or invented labels.",
    "Answer a simple question directly in prose; use headers, lists, and tables only when the content has real structure.",
    "Correct an earlier statement only when it changes the user's code, conclusions, or decisions, and do it in one plain sentence.",
    "Match the surrounding code's naming, idiom, and comment density, and comment only on constraints the code cannot show.",
    "For tests, start from the risks: check boundaries and asymmetric cases from both sides, derive high-risk expected values without the code's own helpers, and assert observable behavior, not just the absence of a panic.",
];

/// Minimal mode has no additional contract lines; universal behavior lives in
/// the compiled runtime-guidance section shared by every profile.
pub const MINIMAL_SPECIFIC_LINES: &[&str] = &[];

/// Shared operating-profile sentences reused across modes.
///
/// These canonical wordings avoid drift between profiles that state the same
/// rule with slightly different phrasing. Mode deltas below must reuse them
/// verbatim; `operating_profile_deltas_share_canonical_sentences` enforces it.
pub const OPERATING_TASK_TRACKER: &str = "Track multi-step work; use `task_tracker` updates over lists.";

pub const DEFAULT_OPERATING_PROFILE_DELTA: &str = r#"## Operating Profile

- The core tools are `exec_command`, `write_stdin`, and `apply_patch`; `code_search` becomes available in Planning workflow.
- Shell commands go in `exec_command.cmd`, not a separate tool; follow the active shell profile's syntax.
- When the user asks for a change, make it with the tools rather than describing it, unless the mode is read-only.
- Use Planning workflow for research and spec work, and stay read-only until the user states implementation intent."#;

pub const MINIMAL_OPERATING_PROFILE_DELTA: &str = r#"## Operating Profile

- Follow the project instruction map (`AGENTS.md`/`CLAUDE.md`).
- Track multi-step work; use `task_tracker` updates over lists."#;

pub const LIGHTWEIGHT_OPERATING_PROFILE_DELTA: &str = r#"## Operating Profile

- This profile is for simple work: act directly in this thread and keep the loop short.
- Track multi-step work; use `task_tracker` updates over lists."#;

pub const SPECIALIZED_OPERATING_PROFILE_DELTA: &str = r#"## Operating Profile

- This profile is for complex work: explore the relevant code, settle a plan, then execute it.
- Use `task_tracker` for multi-step work, and Planning workflow while scope or verification is still open.
- End plan work with one `<proposed_plan>` block. During execution, re-plan only when the approved plan is stale; the runtime persists it and continues.
- When repo-wide invariants matter, also read the architecture documents the instruction map points to."#;

pub(super) const STRUCTURED_REASONING_INSTRUCTIONS: &str = r#"
## Structured Reasoning

When visible structure helps, tag conclusions and supporting evidence with `<analysis>`, advisory steps with `<reasoning_plan>`, blockers with `<uncertainty>`, and observed checks with `<verification>`. Do not expose private chain-of-thought. `<plan>` is reserved for the planning workflow's approval artifact. When code or tools will consume a decision, prefer JSON or a function call over prose.
"#;
