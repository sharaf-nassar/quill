---
lat:
  require-code-mention: true
---

# Pi Extension Test Specs

These tests pin the managed Pi extension's persisted tracking reporter, local-only tools, routing, root/child capability boundary, and real-loader compatibility.

## Self disabling load

Missing, malformed, or non-loopback Quill config registers no tools or lifecycle handlers and causes no Pi load failure.

## No Quill inertness

Invalid config causes no disk writes or registrations and emits one discoverable notice per attempted Pi home.

## Tracking registration

The extension registers lifecycle, agent, turn-end, tool-execution, message-update, and input handlers; persisted files supply model and assistant-message evidence.

## Protocol v2 fixture contract

The test-only `protocol-v2-fixture.mjs` generator uses the shipped protocol builders and request headers to freeze the protocol-v2 lifecycle and persisted-entry wire.

The checked-in JSONL covers canonical identity, lifecycle occurrence fields, every start/end reason, delivery source, lineage state, optional field, legacy generation metadata, protocol mismatch, and typed outcome. Valid `quill-tracking` entries contain no prompt, message, or tool output. Live emission and persisted entries use protocol 2.

The same file freezes each `/api/v1/pi/track` lifecycle request: exact envelope bytes, lifecycle identity headers, and router status. The records replay in order as one session, so the start opens it and the end closes it.

## Span receipts

Interleaved parallel tools produce one `tool_span` per call id in completion order, and each finalized thinking block produces one `thinking_span` keyed by the persisted message entry id plus content index.

A thinking block that never ends, a tool end without a start, and a turn whose message Pi did not persist produce no receipt. Every receipt carries schema 2, the session id, and the `span-receipts` capability digest, and contains no thinking or tool text.

## Span hot path

A streamed `text_delta` costs one type check: 200,000 deltas run under 1 µs each with under 1 MiB of heap growth and append nothing. The recorded bound is about 10 ns per delta.

## Persisted lifecycle evidence

A persistent session appends `quill-tracking` lifecycle/direct-lineage data through Pi before sending the same event UUID in its protocol-v2 live envelope. Pi buffers pre-assistant entries and flushes them with the native session file.

## No-session tracking boundary

A session without a persistent Pi file appends and sends no tracking evidence while retaining the root process's five tools and context router when preservation is enabled.

## Typed bounded delivery

[[src-tauri/pi-integration/quill.ts#persistLifecycle]] delivers lifecycle with bounded retry, authentication reload, and unknown-session reannouncement.

Timeout, `429`, and `503` retry once; `401` reloads config once; `409 unknown_session` reannounces the persisted start once before one lifecycle replay. No periodic 30-second replay or generation-mismatch latch remains because the folded sweep recovers local sessions. A contained event-level rejection drops only that delivery and leaves later lifecycle pushes live. Hook and routing telemetry never change Pi behavior or escape handlers; unavailable-server and contained protocol failures are silent unless `QUILL_DEBUG` is set.

## Handshake and lineage

Session start appends and sends protocol-v2 lifecycle evidence, resolves one stable parent header id, and notifies indexing only when a transcript path exists.

## Same-file resume

Resuming the session file already open names that file as the previous session; the start omits `previous_session_id` rather than writing the self reference the protocol rejects, and lineage stays root.

## Deferred transcript notify

Pi names the session file at start but writes it only once the first assistant message lands, so a named-but-absent transcript sends the lifecycle handshake without notifying; turn end delivers the deferred notify once the file exists.

## Environment Agent Lineage

A Pi process marked as a subagent uses its validated parent-session environment id when its fresh session header has no parent path, and pushes explicit agent lineage with the launcher's agent role to tracking and search notify.

The session start carries the launcher's validated agent-name environment value as the agent role, so the rail can name the child before its transcript first flushes. An unmarked process never sends a role even when that environment value leaks.

## Invalid Environment Agent Lineage

A marked Pi subagent with an unusable parent-session environment id pushes unresolved proof instead of masquerading as a root session, and an unusable agent-name environment value is omitted rather than sent.

## Invalid Header Agent Lineage

A marked Pi subagent rejects malformed or self-referential parent ids read from a session header and pushes unresolved proof instead.

## Turn-end search freshness

After Pi persists a turn, the extension repeats notify with the transcript identity and lineage captured at session start.

## Process lifecycle identity

Reloading the extension in one Pi process preserves its process-instance UUID and advances the per-instance lifecycle sequence; distinct occurrences keep distinct event UUIDs.

## Persisted source durability

Failed live tracking leaves lifecycle evidence in Pi's buffered/persisted session source and creates no failure spool or extension log.

## Tracking capability boundary

Root persistent and no-session modes expose `quill_search_history` independently of context preservation.

Enabling preservation adds `quill_fetch_and_index`, `quill_execute`, `quill_search_context`, `quill_get_context_source`, and context routing. `PI_SUBAGENT_CHILD=1` registers tracking only, with no child tools or router.

Generic launcher configuration may explicitly load the Quill extension and provide best-effort runtime acknowledgement. Quill does not auto-inject the broker-selected path or pin a Quill-specific launcher release; ambient-disabled children without explicit Quill configuration remain unsupported.

## Tool registration boundary

Pi receives the five `quill_`-prefixed tools with dependency-free plain JSON Schema parameter objects.

## Feature gates

Rendered `context_preservation`, `activity_tracking`, and `context_telemetry` values independently gate working-context tools and routing, tracking handlers, and context measurements. Disabling the reporter itself leaves the extension inert.

## Exception containment

Typed registration, persistence, transport, protocol, and config failures remain contained so Pi keeps running while Quill is unavailable or incompatible.

## HTTP tool contract

History and working-context tools preserve loopback hostname semantics, authenticate requests, map parameters, and return typed results.

Only context requests with telemetry enabled carry `X-Quill-Pi-Session` from Pi’s current session and `X-Quill-Pi-Host` from the normalized hostname. The Rust listener measures successful responses.

## Tool time budgets

Execute and fetch tools outlive the 1500 ms lifecycle budget: execute waits its requested server timeout plus a margin, capped at the schema maximum; fetch waits for the remote hop; history and local context reads get 10 s.

Pi's abort signal still cancels a long budget immediately, and a timeout, a `403` feature gate, and an unreachable Quill produce distinct bounded messages under the same `quill_unavailable` error type. After a failed Quill fetch, Pi can retry the same URL natively once in that session. The extension keeps only the last 32 pending retry keys as hashes in memory. A non-2xx whose body carries a string `error` surfaces that reason with the status, whitespace-collapsed and capped under 350 characters; a non-JSON body falls back to the unavailable message.

## Bounded History Results

Pi requests compact history responses, removes duplicate detail payloads, and applies the shared byte ceiling even when an older backend returns oversized hits.

## Bounded synchronous work

Tool and telemetry handlers start their bounded HTTP work and return from synchronous work within 10 milliseconds.

## Telemetry mapping and timeout

Pi telemetry has one canonical tool pair and settled root/child stop semantics.

`tool_execution_start` maps to `PreToolUse` and `tool_execution_end` maps to `PostToolUse`; `tool_call` and `tool_result` never duplicate it. Root `agent_settled` emits `Stop`, while configured child `agent_start`/`agent_settled` exclusively emit `SubagentStart`/`SubagentStop`; turn completion emits neither.

Every authenticated telemetry request carries the managed reporter's normalized host, process instance, and exact generation headers and uses Codex's exact local timeout value.

## Selective Pi fetch routing

Pi redirects plain public HTTP(S) text fetches and simple `curl` or `wget` stdout dumps only when Quill fetch and search are active.

Authenticated, raw, answer, extraction, media, GitHub, PDF, local, mixed, and otherwise specialized requests pass through. File downloads and subsequent reads are unrestricted and create no path markers. The tool time budget fixture also exercises a native retry after a rejected fetch.

Manual checks: failed public text fetches permit one retry per session and URL, excluding cancellations. Fragments do not distinguish retries, but queries do. Successful indexing clears stale retries. Malformed percent escapes in paths pass through.

## Ready URL rewrites

Every block suggests an exact `quill_fetch_and_index(url=...)` call per distinct fresh URL and no generated shell command.

Manual batch check: fail one URL and mix it with a new one. The block should list the retry separately. Fail the second URL too and verify the batch proceeds once, consuming both retries.

## Routing feature gate

Rendering context preservation off keeps only the root history tool, registers no router, and emits no routing telemetry even when context telemetry stays on.

## Routing telemetry

Routing denials post provider `pi`, category `routing`, a fixed reason, byte counts, and zero values for every routing token estimate.

URLs, commands, working directories, and rendered guidance stay out of the event. Disabling context telemetry leaves routing active without posts or context identity headers.

## Routing telemetry containment

A synchronous or asynchronous context-savings request failure cannot escape the handler or change its deny result.

## Sustained event load

The reporter sustains 1,000 events per minute for a configurable ten-minute run with sub-10 ms handler work and bounded RSS growth.

## Privacy-Safe Tracking Baseline

The isolated baseline harness measures the current extension handler and 64-child synthetic loopback, persisted-source, SQLite/WAL, reconciliation, and Sessions fixtures.

It reports aggregate statistics only, cleans every temporary artifact, and never starts or touches Quill's live window or runtime state.

## Real Pi session

The installed Pi loads the extension, flushes a `quill-tracking` custom entry with the native JSONL, pushes matching tracking/runtime envelopes, and calls `quill_search_context` in an isolated persisted session.

The request session header matches the persisted session ID. For a shared global `AGENTS.md`, the model receives Pi and user guidance without the paired Codex and Claude managed sections, and the file retains its original bytes.

`npm test` includes the Pi suite. The loader requires Pi 0.84.0 or newer and skips only when Pi is absent locally and `QUILL_PI_BIN` is unset. Linux CI pins `@earendil-works/pi-coding-agent@1.11.0` and requires the loader. The persisted file also carries a `tool_span` naming the probe tool call, proving the real loader's `tool_execution_start`/`tool_execution_end` payloads match the span contract.
