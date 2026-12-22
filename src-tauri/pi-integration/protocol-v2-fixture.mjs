import {
  PI_PROTOCOL_V2,
  PI_PROTOCOL_V2_CAPABILITY_DIGEST,
  PI_PROTOCOL_V2_QUILL_BUILD,
  PI_PROTOCOL_V2_REPORTER_VERSION,
  buildProtocolV2Envelope,
  buildProtocolV2Event,
  buildQuillTrackingEntry,
  headers,
} from "./quill.ts";

function fixtureEvent(index, fields = {}) {
  return buildProtocolV2Event({
    event_uuid: `00000000-0000-4000-8000-${String(index).padStart(12, "0")}`,
    event: "session_start",
    normalized_host: "pi-host",
    session_id: "session-root",
    process_instance_id: "10000000-0000-4000-8000-000000000001",
    sequence: index,
    origin_at: "2026-08-18T02:00:00.000Z",
    occurred_at: `2026-08-18T02:00:${String(index).padStart(2, "0")}.000Z`,
    delivery_source: "live",
    reason: "startup",
    lineage: { kind: "root" },
    ...fields,
  });
}

export function protocolV2FixtureJsonl() {
  const cases = [];
  const add = (name, kind, expectation, coverage, value, error_code) => {
    cases.push({
      name,
      kind,
      expectation,
      coverage,
      ...(error_code ? { error_code } : {}),
      wire: JSON.stringify(value),
    });
  };

  const startCases = [
    ["startup", "live", { kind: "root" }, {}],
    [
      "reload",
      "live",
      { kind: "linked", parent_session_id: "session-parent" },
      {},
    ],
    [
      "new",
      "live",
      { kind: "agent", parent_session_id: "session-parent" },
      { previous_session_id: "session-old", agent_role: "reviewer" },
    ],
    [
      "resume",
      "reconciliation",
      { kind: "unresolved", reason: "subagent_parent_unavailable" },
      { previous_session_id: "session-old", agent_role: "researcher" },
    ],
    [
      "fork",
      "reconciliation",
      { kind: "linked", parent_session_id: "session-parent" },
      { previous_session_id: "session-old" },
    ],
  ];
  startCases.forEach(([reason, delivery_source, lineage, options], offset) => {
    const event = fixtureEvent(offset + 1, {
      reason,
      delivery_source,
      lineage,
      ...options,
    });
    add(
      `envelope.start.${reason}`,
      "envelope",
      "accept",
      [
        `start:${reason}`,
        `delivery:${delivery_source}`,
        `lineage:${lineage.kind}`,
        `option:previous_session_id:${options.previous_session_id ? "present" : "omitted"}`,
        `option:agent_role:${options.agent_role ? "present" : "omitted"}`,
      ],
      buildProtocolV2Envelope([event]),
    );
  });

  ["quit", "reload", "new", "resume", "fork"].forEach((reason, offset) => {
    const event = fixtureEvent(offset + 6, {
      event: "session_end",
      reason,
      delivery_source: offset === 4 ? "reconciliation" : "live",
    });
    add(
      `envelope.end.${reason}`,
      "envelope",
      "accept",
      [`end:${reason}`, `delivery:${event.delivery_source}`],
      buildProtocolV2Envelope([event]),
    );
  });

  const lineageEvents = [
    { kind: "root" },
    { kind: "linked", parent_session_id: "session-parent" },
    { kind: "agent", parent_session_id: "session-parent" },
    { kind: "unresolved", reason: "parent_header_unavailable" },
  ];
  lineageEvents.forEach((lineage, offset) => {
    const event = fixtureEvent(offset + 11, {
      event: "lineage",
      lineage,
      ...(lineage.kind === "agent" ? { agent_role: "reviewer" } : {}),
    });
    add(
      `envelope.lineage.${lineage.kind}`,
      "envelope",
      "accept",
      [
        `lineage:${lineage.kind}`,
        `option:agent_role:${event.agent_role ? "present" : "omitted"}`,
      ],
      buildProtocolV2Envelope([event]),
    );
  });

  const entryEvent = fixtureEvent(15, {
    reason: "new",
    lineage: { kind: "agent", parent_session_id: "session-parent" },
    previous_session_id: "session-old",
    agent_role: "reviewer",
  });
  add(
    "entry.valid",
    "entry",
    "accept",
    ["entry:schema:2", "option:agent_role:present"],
    buildQuillTrackingEntry(entryEvent),
  );

  const invalidEnvelope = buildProtocolV2Envelope([fixtureEvent(16)]);
  invalidEnvelope.unexpected = true;
  add(
    "envelope.invalid_field",
    "envelope",
    "reject",
    ["invalid:field", "invalid:envelope_field"],
    invalidEnvelope,
    "invalid_envelope",
  );
  const invalidEvent = { ...fixtureEvent(17), unexpected: true };
  add(
    "event.invalid_field",
    "envelope",
    "reject",
    ["invalid:field", "invalid:event_field"],
    buildProtocolV2Envelope([invalidEvent]),
    "invalid_event",
  );
  const invalidLineageEvent = fixtureEvent(18, {
    lineage: { kind: "root", unexpected: true },
  });
  add(
    "lineage.invalid_field",
    "envelope",
    "reject",
    ["invalid:field", "invalid:lineage_field"],
    buildProtocolV2Envelope([invalidLineageEvent]),
    "invalid_event",
  );
  const nullOptionEvent = fixtureEvent(19, {
    reason: "new",
    previous_session_id: null,
  });
  add(
    "event.null_option",
    "envelope",
    "reject",
    ["invalid:field", "invalid:optional_null"],
    buildProtocolV2Envelope([nullOptionEvent]),
    "invalid_event",
  );

  for (const [name, generation, coverage, error] of [
    [
      "protocol_older",
      { protocol: 1 },
      "mismatch:protocol:older",
      "protocol_mismatch",
    ],
    [
      "protocol_newer",
      { protocol: 3 },
      "mismatch:protocol:newer",
      "protocol_mismatch",
    ],
  ]) {
    add(
      `envelope.${name}`,
      "envelope",
      "reject",
      [coverage],
      buildProtocolV2Envelope([fixtureEvent(20)], generation),
      error,
    );
  }

  add(
    "envelope.legacy_generation",
    "envelope",
    "accept",
    ["generation:legacy-compatible"],
    buildProtocolV2Envelope([fixtureEvent(20)], {
      reporter_version: "0.1.0",
      quill_build: "0.9.0",
      capability_digest: "0".repeat(64),
    }),
  );

  for (const [schema, direction] of [
    [1, "older"],
    [3, "newer"],
  ]) {
    add(
      `entry.schema_${direction}`,
      "entry",
      "reject",
      [`mismatch:schema:${direction}`],
      buildQuillTrackingEntry(entryEvent, { schema }),
      "tracking_schema_mismatch",
    );
  }

  // Span receipts are persisted-only; the same builder that appends them in
  // production freezes their bytes here.
  const toolSpan = {
    session_id: "session-root",
    event: "tool_span",
    tool_call_id: "call-1",
    started_at_ms: 1786694400000,
    ended_at_ms: 1786694400250,
  };
  const thinkingSpan = {
    session_id: "session-root",
    event: "thinking_span",
    message_id: "assistant-1",
    content_index: 0,
    started_at_ms: 1786694400000,
    ended_at_ms: 1786694401500,
  };
  add(
    "span.tool",
    "span",
    "accept",
    ["span:tool_span"],
    buildQuillTrackingEntry(toolSpan),
  );
  add(
    "span.thinking",
    "span",
    "accept",
    ["span:thinking_span"],
    buildQuillTrackingEntry(thinkingSpan),
  );
  add(
    "span.legacy_generation",
    "span",
    "accept",
    ["span:generation:legacy-compatible"],
    buildQuillTrackingEntry(toolSpan, {
      reporter_version: "0.2.0",
      quill_build: "0.9.0",
      capability_digest: "0".repeat(64),
    }),
  );
  add(
    "span.inverted",
    "span",
    "reject",
    ["span:invalid:inverted"],
    buildQuillTrackingEntry({
      ...toolSpan,
      ended_at_ms: toolSpan.started_at_ms - 1,
    }),
    "invalid_event",
  );
  add(
    "span.missing_field",
    "span",
    "reject",
    ["span:invalid:missing_field"],
    buildQuillTrackingEntry({ ...thinkingSpan, content_index: undefined }),
    "invalid_event",
  );
  add(
    "span.unknown_field",
    "span",
    "reject",
    ["span:invalid:field"],
    buildQuillTrackingEntry({ ...toolSpan, unexpected: true }),
    "invalid_event",
  );

  add(
    "response.accepted",
    "response",
    "accept",
    [
      "handshake:accepted",
      "outcome:applied",
      "outcome:duplicate",
      "outcome:stale",
    ],
    {
      status: "accepted",
      quill_build: PI_PROTOCOL_V2_QUILL_BUILD,
      protocol: PI_PROTOCOL_V2,
      reporter_version: PI_PROTOCOL_V2_REPORTER_VERSION,
      capability_digest: PI_PROTOCOL_V2_CAPABILITY_DIGEST,
      outcomes: ["applied", "duplicate", "stale"],
    },
  );
  add(
    "response.unknown_session",
    "response",
    "accept",
    [
      "outcome:unknown_session",
      "response:409",
      "option:required:omitted",
      "option:retry_after_ms:omitted",
    ],
    {
      status: "error",
      code: "unknown_session",
      message: "Session lifecycle must be reannounced",
    },
  );
  add(
    "response.rate_limited",
    "response",
    "accept",
    [
      "response:429",
      "option:required:omitted",
      "option:retry_after_ms:present",
    ],
    {
      status: "error",
      code: "rate_limited",
      message: "Retry after the bounded delay",
      retry_after_ms: 1500,
    },
  );

  // Exact `/api/v1/pi/track` request bytes for every lifecycle builder in
  // this file, so the real router is asserted against what the extension emits
  // rather than against shapes it already accepts.
  const wireHeaders = headers(
    {
      secret: "fixture-secret",
      hostname: "pi-host",
      quillRoot: "protocol-v2-fixture",
    },
    true,
  );
  delete wireHeaders.Authorization;
  wireHeaders["X-Quill-Pi-Process"] = "10000000-0000-4000-8000-000000000001";
  const addWire = (events, status, value) => {
    cases.push({
      name: `wire.${events.join("+")}`,
      kind: "wire",
      expectation: "accept",
      coverage: events.map((event) => `track:event:${event}`),
      status,
      headers: wireHeaders,
      wire: JSON.stringify(value),
    });
  };
  addWire(["session_start"], 202, buildProtocolV2Envelope([fixtureEvent(21)]));
  addWire(
    ["session_end"],
    202,
    buildProtocolV2Envelope([
      fixtureEvent(22, { event: "session_end", reason: "quit" }),
    ]),
  );

  return `${cases.map((entry) => JSON.stringify(entry)).join("\n")}\n`;
}
