---
lat:
  require-code-mention: true
---
# Pi Live Session Test Specs

These tests pin Pi protocol-2 lifecycle state alongside persisted session reconciliation.

## Push Lifecycle

Pushed starts create normalized Pi live keys, replacement starts remove the prior identity, and shutdown removes the active identity deterministically.

## Push Continuity

Startup or reload of the same stable id preserves its original start and existing transcript fold while advancing activity.

A superseding process does not discard the model, accumulated tokens, or structural lineage already folded for that file. If an end removed the fold, a later resume reads the transcript from byte zero so an old offset cannot hide the model, tokens, or lineage or make the total start from the next appended turn.

## Push Crash Eviction

A pushed Pi session with no shutdown ages out through the shared 15-minute idle sweep, and a shutdown arriving after eviction stays an idempotent no-op.

## Persisted Source Presentation

Persisted Pi work never renders the retired EPHEMERAL badge. The additive database field remains inert for schema compatibility, while no-file sessions intentionally produce no row.

## Authenticated Protocol v2 Router

The real `/api/v1/pi/track` router authenticates and validates protocol-2 lifecycle before mutation.

It bounds the body at 1 MiB, feeds exact fixture bytes through the open protocol-v2 decoder, and returns typed `400`, `401`, `409`, `429`, and `503` responses. Reporter/build/capability metadata remains bounded and non-empty but is not an exact desktop-generation latch.

Accepted responses include current Quill build, protocol, reporter version, capability digest, and ordered dispositions. A legacy protocol-2 generation is accepted; a different protocol receives `400` without reporter-health persistence or reload remediation.

## Extension Track Wire Contract

Every payload builder in the extension that posts to `/api/v1/pi/track` has a generated wire fixture, and the real router answers each one's exact request bytes and lifecycle identity headers.

The lifecycle builders are enumerated from the extension source rather than from the endpoint string, so a new tracking shape fails the suite until it carries a fixture.

Only protocol-2 lifecycle shapes are accepted; reporter, build, and capability generation metadata may be older.

## Transactional Lifecycle Disposition

One SQLite transaction returns `applied`, `duplicate`, `stale`, or `unknown_session` for each validated event.

Only committed `applied` wire events mutate `LiveTracker`; newer process starts supersede older instances, while stale process ends and reconciliation cannot reopen or remove the replacement.

Durable open rows load as recovering after restart or tracking re-enable. Recently closed rows load only inside the shared idle window, preserving their host, session id, and close instant for tombstone seeding. Same-process lifecycle evidence can prove an open row live; a mismatched process is stale and an absent or closed lifecycle returns `unknown_session`.

## Lifecycle Recovery

A persistent Pi session sends its start once. Fold sweeps recover local persisted sessions, while `409 unknown_session` triggers one targeted start reannouncement before retrying the current lifecycle event.

Durable lifecycle and receipt rows remain for remote-host ordering, idempotency, and lineage; no reporter-health diagnostic row is created.

A row rehydrated as `recovering` leaves that state only through same-process proof or the idle window. Pi hook telemetry carries the reporter's process in `X-Quill-Pi-Process`, so [[src-tauri/src/server.rs#prove_pi_session_from_hook]] resolves each accepted Pi hook through [[src-tauri/src/storage.rs#Storage#prove_pi_session_live]]: the owning process's hook flips the durable row to `open` and clears the tracker's recovering flag, a superseded process is `stale`, an absent or closed row is `unknown_session`, and a hook without a process is audit only. None of those outcomes changes the hook's `202` or its stored audit row.

[[src-tauri/src/storage.rs#Storage#expire_pi_recovering_sessions]] closes recovering rows nothing has proven inside [[src-tauri/src/live_tracker.rs#IDLE_AFTER]], stamping the expiry instant as `closed_at_ms`, on the retained reconciliation cadence. A proven-open row never expires, and an expired row answers later proof with `unknown_session`.

## Persisted Turn Recovery

Persisted Pi user and assistant messages produce source-owned `response_times`, so removing runtime-message acceleration does not remove turn pairing.
## Protocol v2 decoder contract

The pure Rust decoder accepts only the exact protocol-v2 generation and persisted-entry schema.

It reads open generation metadata before closed lifecycle/lineage variants, rejects unknown or null optional fields, validates canonical Pi identity and occurrence ordering, and decodes typed accepted, mismatch, and unknown-session responses from the exact TypeScript fixture bytes.

The same fixture freezes `tool_span` and `thinking_span` receipts: both kinds decode through [[src-tauri/src/pi_tracking.rs#decode_protocol_v2_span_receipt]] under the current and a legacy reporter generation, while inverted times, a missing field, or an unknown field reject as `invalid_event`. A span is not a lifecycle event, so the lifecycle decoder still rejects it, the span decoder rejects a non-`quill-tracking` outer entry as `invalid_entry`, and the session parser routes on the declared event kind first. Accepted span bytes contain no prompt, message text, or tool output.

## Tracking Rate Headroom

The independent Pi tracking limiter charges contained events and accepts 4,000 events in one 60-second window, four times the specified stream even when envelopes batch 200 events.

## Pi Session Message Rate Isolation

Pi runtime traffic charges contained messages, accepts 4,000 messages per minute, and consumes no session-notify or other-provider capacity.

## Pi Runtime Message Mapping

Pi turn, input, and tool execution types map to canonical runtime events. Live `/sessions/messages` keeps rejecting `asst_thinking`; retained reconciliation owns Pi thinking evidence.

`server::observed_subagent_tests::pi_session_message_types_map_without_thinking_events` pins the live mapping and rejection through the row validator.

## Remote Message Evidence Wire

Remote `/sessions/messages` accepts bounded evidence without creating context runtime events.

`custom_message` rows carry optional `custom_type`; one flattened remote tool
row retains bounded object `details_json`, nullable `is_error`, and bounded
image count. Old envelopes write NULL evidence. Invalid or oversized custom
content, details, or image counts reject in row validation.

`server::observed_subagent_tests::remote_session_message_evidence_is_bounded_and_durable`
pins role admission, indexing, source-less persistence, NULL old-envelope
semantics, and typed bound/shape rejection.

## Split Turn Response Pairing

A reply pairs with a prompt pushed in an earlier request, because the extension sends one message per request.

Later replies inside the same turn stay unpaired, so one prompt counts as one turn, and re-pushing a message invents no extra turns.

## Pi Runtime Hostname

Pi runtime messages normalize their hostname to the same lowercase short key used by lifecycle tracking before analytics storage.

## Cumulative Token Display

A live Pi row renders the cumulative total maintained by pushed usage instead of replacing it with an em dash.

## Explicit Pi Agent Lineage

An explicitly marked Pi subagent becomes a live agent on its resolved root with model, validated launcher role, count, runtime, and activity while its child session row is omitted; generic Pi links remain separate.

While any child stays open, the root's activity reads as the overlay instant itself rather than the newest transcript flush, so a root turn-settle terminal older than that instant can never present the rail's session as ended while its agents are still working.

## Depth-Bounded Agent Projection

Nested explicit agents preserve direct lineage internally but flatten into one visible root rail.

Missing parents remain independent unresolved live rows, late proof attaches the same identity, and completion removes the child projection. Family activity and runtime include descendants; agent count/runtime remain explicit; root tokens and turns stay root-only.

## Reporter End Tombstone

A reporter-announced end closes that Pi child occurrence: later sweeps over its still-recent transcript cannot resurrect it through either the warm tail or the cold header path.

When the reporter persisted `session_shutdown` but lost its wire delivery, [[src-tauri/src/live_tracker.rs#LiveTracker#reconcile_pi_closed_occurrences]] projects the recently closed rows committed by retained reconciliation. It removes the stale child from the live rail and leaves a tombstone. A closure snapshot cannot remove a superseding process or a later sequence in the same process, even when the old end and the reload start share a timestamp. The watcher reads these rows on the retained worker so database reads do not block transcript folding.

A restarted tracker reaches the same answer from durable closed lifecycle rows — seeding drops a child its startup sweep already re-folded while that child claims no process. A newer `session_start` for the same identity reopens folding and restores the transcript's model, cumulative usage, and role.

## Depth 64 Cycle And Cross-Host Rejection

The memoized lineage resolver supports 64 direct edges. A 65th edge, cycle, missing ancestor, or parent found only on another host stays an unresolved independent live row rather than disappearing or attaching across identity boundaries.

## Pi Agent Retained Parent Overlay

An active explicit Pi agent keeps its otherwise-idle parent live and rankable, so limited storage reads return the parent with the child attached and no independent child.

## Pi Agent Runtime Projection

Native runtime enrichment preserves pushed Pi agent totals and per-agent baselines so storage coverage cannot erase the live fold before IPC serialization.

## Durable Pi Agent Lifetime

Durable Pi direct-parent edges preserve closed-agent lifetime totals without recreating the live agent rail.

Edges use the live resolver's 64-edge, cycle, missing-parent, and cross-host exclusions. Closed descendants contribute their `origin_at_ms`-to-`closed_at_ms` lifetime count and runtime after `SessionEnd`; current live descendants union by session id without double-counting and remain the only entries in `observed_agents`.

## Pushed Lineage Proof

Pushed root, linked, and unresolved states remain distinct in the live overlay, including the unresolved reason and the linked parent's stable id.
