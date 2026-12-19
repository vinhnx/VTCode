<!-- markdownlint-disable MD013 -->
# vtcode-exec-events

[Root AGENTS.md](../../../AGENTS.md) | Authoritative `ThreadEvent` contract through which all runtime events flow.

## Rules

- Do not invent parallel event types; extend `ThreadEvent` and `ThreadItemDetails` instead.
- Wire `type` names come only from `wire_type::*` / `ThreadEvent::wire_name()` (`event_wire.rs`); the serialize-compare test guards serde tags. Item statuses expose `as_str()`; tracker statuses use `tracker::TrackerItemStatus` as the canonical 4/5-state contract. Catch-all `Unknown` serializes as `"Unknown"` (no serde rename).
- Bump `EVENT_SCHEMA_VERSION` whenever the serialized contract changes, including `HarnessEventKind` additions.
- New fields stay optional and omitted when unset so legacy payloads keep decoding, and ATIF output stays stable.
- `ToolOutputItem.is_delta == Some(true)` marks a chunk; unmarked updates and completion items are snapshots.
- Keep `ThreadEvent` at or under 80 bytes by boxing large sparse payloads (guarded by `thread_event_stays_compact`).
- Redact diagnostics before persistence using the canonical severity/code/summary/details/identity/actions payload.
- Bounded failures use `ReasoningItem` stage `"diagnosis"`, never a parallel variant.
- Matrix runtime identities and cleanup confirmations belong to the scheduler, never to worker-selected report fields.
- Only explicit human input may call `PlanningRecoverySnapshot::begin_explicit_cycle`, and `PlanApprovalDecision` stays stable for headless/Open Responses clients.
- Record recovery response shapes only through `PlanningRecoverySnapshot::record_response_class` so previous/current stay exact.

## Gotchas

- Consumers should import through `vtcode-core::exec::events` rather than depending on this crate directly.
- New variants are unknown to old readers, so ATIF projects them as system steps with identity kept in step `extra`.
- ATIF v1.4 fold (`atif/builder.rs`) projects to v2.0 trajectories NDJSON (`atif/v2.rs`); one root trajectory per document, `actor_id` kept as step `agent_name` (no lineage splitting). The binary exporter applies `redact_json_value` centrally; never add per-call-site redaction to the builder.

Details: [maintainer notes](../../../docs/development/maintainer-notes/vtcode-exec-events.md) — read the section for the subsystem you change before editing it.
