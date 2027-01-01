# vtcode-desktop-protocol

[Root AGENTS.md](../../../AGENTS.md) | Internal wire contract for the desktop app and local service.

## Conventions

- `PermissionMode` owns shared permission labels, descriptions, and translation keys; Desktop tests enforce English parity.

- Keep messages typed and framing bounded; Git review echoes request/workspace identities to reject stale snapshots.
- Grouped wizard answers carry choice IDs per step; validate each ID against its owning step and enforce selection cardinality.
- Preserve opaque interaction option identities across the wire. `sharedUi` carries only non-secret CLI preferences.
- For `interaction/respond`, validate without consuming, enqueue to the active runtime, then resolve; failed delivery
  must leave it retryable.
- `sessionOptions` are typed idle-session selections; `availableModes` holds CLI-discovered primary-agent metadata.
  `FullAccess` needs one-shot `fullAccessConfirmed` (desktop consent modal only); the service rejects unattested
  requests and never merges the attestation into stored options. Resource names are bounded CLI-safe tokens.
- Primary-agent display notifications are ephemeral and session-scoped; keep configured `sessionOptions.mode` separate.
- `config/theme` accepts a built-in CLI theme ID. Settings DTOs carry bounded dotted keys and JSON values, never
  config file paths, full TOML, or credentials.
- `config/secret/store` is the one credential-carrying command: the key travels the local channel only, responses and
  errors carry provider labels, and `SecretStoreParams` redacts the key in `Debug`.
- `workspace/trust/update` grants or revokes shared CLI trust: grants target only the service workspace and require
  `confirmed` from the desktop consent modal; revoke carries an exact stored key that the service matches as opaque data,
  never as a filesystem path. Snapshot absence means restricted (fail closed).
- `workspace/review` comparisons name a branch from `workspace/review/refs` or a full commit id; the service resolves both
  to object ids, so client text never reaches Git as a revision.
- Use `vtcode-exec-events` history types; review/activity snapshots never replay live lifecycle events.
- Hidden model-only history rows retain archive indices; only system rows may be omitted from the visible transcript.
- Shared scalar wire values (method names, sentinel ids like `SESSION_START_TURN_ID`) live as `pub const` here
  so the service and client reference one definition.
- `handoff_url` owns both `vtcode://` shapes: `session/<id>` opens a thread, `settings/<tab>` opens a
  settings tab; both are fail-closed and carry a workspace only.
- `session_lock` owns the session-busy text: the service builds it, the app detects it; never retype the marker.
- `browser/request` goes from the service to the app and `browser/respond` answers it; an answer names session, turn, and
  request. Page pixels and typed text travel only here, and every `Debug` omits them.
- Bump `PROTOCOL_VERSION` minor for additive methods/fields (range-negotiated); major only for breaking changes. Keep the
  previous release inside `SUPPORTED_PROTOCOLS`, and gate a new notification on the client's negotiated version.
- `goal/execute` carries `overrideConfirmed` bound to `overrideGoalId`; the service rechecks both at commit.
- `session/recent_prompts` returns newest-first prompts bounded by `MAX_RECENT_PROMPTS`,
  echoing the scope so clients discard stale responses.
- `session/quit-assessment` echoes `sessionId` and reports `unknown` (never idle) when the service
  cannot read lifecycle state; counts are probe-capped and cover owned work only.
- The live event channel (`live_event_channel`) coalesces under saturation: snapshots replace per item,
  plan deltas merge, ordered events are only dropped when nothing coalescable remains. A slow consumer
  must never fail the producing turn; only a dropped consumer half is fatal.
- `item/textDelta` is live only and carries byte offsets; `TextStreamCursor` decides which snapshots the client still
  needs. Read frames in `tokio::select!` only through `FrameReader`; a cancelled `read_frame` loses a partial line.
