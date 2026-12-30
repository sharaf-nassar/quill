// quill-managed:pi
// quill-managed-pi-payload: 3
// Quill-managed Pi integration, payload/stamp 3.
// Disable Pi in Quill to remove this file.
// @ts-nocheck - untyped Node payload loaded by Pi, outside this repo's TS
// program (tsconfig covers src/ only and there is no @types/node).

import { createHash, randomUUID } from "node:crypto";
import {
  closeSync,
  existsSync,
  openSync,
  readFileSync,
  readSync,
} from "node:fs";
import { hostname, homedir } from "node:os";
import { join, resolve } from "node:path";

// Keep equal to LOCAL_TIMEOUT_MS in ../codex-integration/scripts/lib.cjs.
const LOCAL_TIMEOUT_MS = 1500;
// Tool budgets above the lifecycle timeout. Execute waits for the server's
// own command timeout plus reaping and output indexing; fetch covers the
// server's 30-second per-hop remote timeout. Everything else is a local
// SQLite read (FTS over tens of thousands of chunks) and gets 10 s.
const TOOL_TIMEOUT_MS = 10000;
const EXECUTE_TIMEOUT_DEFAULT_MS = 30000;
const EXECUTE_TIMEOUT_MAX_MS = 120000;
const EXECUTE_TIMEOUT_MARGIN_MS = 5000;
const FETCH_TIMEOUT_MS = 35000;
const CONTEXT_PORT = "19877";
const FEATURES = {
  context_preservation: true,
  activity_tracking: true,
  context_telemetry: true,
};
export const EXTENSION_VERSION = "0.3.0";

export const PI_PROTOCOL_V2 = 2;
export const PI_PROTOCOL_V2_REPORTER_VERSION = EXTENSION_VERSION;
export const PI_PROTOCOL_V2_QUILL_BUILD = "0.0.0-injected-by-ci";
export const PI_PROTOCOL_V2_TRACKING_SCHEMA = 2;
export const PI_PROTOCOL_V2_CAPABILITIES = Object.freeze([
  "direct-lineage",
  "lifecycle-occurrence",
  "persisted-session-entry",
  "typed-outcomes",
  "span-receipts",
]);
// Span receipts read `message_update.assistantMessageEvent.{type,contentIndex}`
// and `tool_execution_{start,end}.toolCallId`; both shapes are verified against
// the pi-coding-agent 0.84.0 package (dist/core/agent-session.js and pi-ai
// types.d.ts); src-tauri/src/integrations/pi.rs owns that version floor.
// Bounded in-memory span buffers: thinking blocks per assistant message and
// tool calls in flight. Anything past the cap is dropped, never guessed.
const MAX_THINKING_SPANS_PER_MESSAGE = 32;
const MAX_PENDING_TOOL_SPANS = 256;
export const PI_PROTOCOL_V2_CAPABILITY_DIGEST = createHash("sha256")
  .update(PI_PROTOCOL_V2_CAPABILITIES.join("\n"))
  .digest("hex");
// Keep equal to sessions::COMPACT_SEARCH_MAX_BYTES.
const HISTORY_RESULT_MAX_BYTES = 32 * 1024;
const REPORTER_NOTICES = Symbol.for("quill.pi.reporter.notices.v1");
// Process identity survives extension reload for remote lifecycle ordering.
const LIFECYCLE_PROCESS = Symbol.for("quill.pi.lifecycle.process");
const objectSchema = (properties, required = []) => ({
  type: "object",
  properties,
  required,
  additionalProperties: false,
});
const string = (description) => ({ type: "string", description });
const integer = (description, minimum, maximum, defaultValue) => ({
  type: "integer",
  description,
  minimum,
  maximum,
  default: defaultValue,
});
const boolean = (description, defaultValue) => ({
  type: "boolean",
  description,
  default: defaultValue,
});

const TOOLS = [
  {
    name: "quill_search_history",
    label: "Search Quill history",
    description: "Search indexed Quill session history.",
    kind: "history",
    parameters: objectSchema(
      {
        query: string("Full-text search query."),
        project: string("Optional project working directory."),
        host: string("Optional hostname."),
        role: string("Optional user or assistant role."),
        git_branch: string("Optional git branch."),
        date_from: string("Optional start date in YYYY-MM-DD form."),
        date_to: string("Optional end date in YYYY-MM-DD form."),
        limit: integer("Maximum result count.", 1, 50, 10),
      },
      ["query"],
    ),
  },
  {
    name: "quill_fetch_and_index",
    label: "Fetch and index Quill context",
    description:
      "Use first for plain public HTTP(S) text. Search the returned source_ref (indexed.source_ref on a fresh fetch) with quill_search_context. Keep GitHub, media, PDFs and authenticated requests on their native tools.",
    endpoint: "fetch",
    timeoutMs: () => FETCH_TIMEOUT_MS,
    parameters: objectSchema(
      {
        url: string("HTTP(S) URL to fetch."),
        source: string("Optional source label."),
        force: boolean("Bypass the 24-hour cache.", false),
        max_bytes: integer(
          "Maximum response bytes.",
          1024,
          2 * 1024 * 1024,
          2 * 1024 * 1024,
        ),
      },
      ["url"],
    ),
  },
  {
    name: "quill_execute",
    label: "Execute with Quill context",
    description: "Run a bounded local command and index large output.",
    endpoint: "execute",
    withCwd: true,
    timeoutMs: (params) =>
      Math.min(
        Number.isFinite(params.timeout_ms)
          ? params.timeout_ms
          : EXECUTE_TIMEOUT_DEFAULT_MS,
        EXECUTE_TIMEOUT_MAX_MS,
      ) + EXECUTE_TIMEOUT_MARGIN_MS,
    parameters: objectSchema(
      {
        command: string("Shell command to execute."),
        cwd: string("Working directory."),
        timeout_ms: integer(
          "Execution timeout in milliseconds.",
          100,
          EXECUTE_TIMEOUT_MAX_MS,
          EXECUTE_TIMEOUT_DEFAULT_MS,
        ),
        max_output_bytes: integer(
          "Maximum stdout and stderr bytes.",
          1024,
          512 * 1024,
          512 * 1024,
        ),
        index_output: boolean("Index large or truncated output.", true),
      },
      ["command"],
    ),
  },
  {
    name: "quill_search_context",
    label: "Search Quill context",
    description:
      "Search indexed working-context chunks and return bounded refs.",
    endpoint: "search",
    parameters: objectSchema(
      {
        query: string("Working-context search query."),
        source: string("Optional source label or source:N ref."),
        limit: integer("Maximum result count.", 1, 20, 5),
      },
      ["query"],
    ),
  },
  {
    name: "quill_get_context_source",
    label: "Get Quill context source",
    description: "Retrieve bounded source metadata or chunk content by ref.",
    endpoint: "source",
    parameters: objectSchema({
      source_ref: string("Source ref or numeric source id."),
      chunk_ref: string("Chunk ref or numeric chunk id."),
      source: string("Source label substring."),
      include_content: boolean("Return bounded chunk content.", false),
      limit: integer("Maximum chunks to list.", 1, 100, 20),
    }),
  },
];

const EVENT_MAP = {
  session_start: "SessionStart",
  input: "UserPromptSubmit",
  tool_execution_start: "PreToolUse",
  tool_execution_end: "PostToolUse",
  session_shutdown: "SessionEnd",
  session_before_compact: "PreCompact",
  session_compact: "PostCompact",
};
const TRACKING_EVENTS = new Set([
  "session_start",
  "session_shutdown",
  "agent_start",
  "agent_settled",
  "turn_end",
  "tool_execution_start",
  "tool_execution_end",
  "input",
]);

export class QuillExtensionError extends Error {
  constructor(message, options = {}) {
    super(message, options);
    this.name = new.target.name;
  }
}

export class ConfigError extends QuillExtensionError {}
export class TransportError extends QuillExtensionError {}
export class UnknownSessionError extends QuillExtensionError {}
export class RegistrationError extends QuillExtensionError {}
export class PersistenceError extends QuillExtensionError {}

function errorMessage(error) {
  return error instanceof Error
    ? `${error.name}: ${error.message}`
    : `Error: ${String(error)}`;
}

function localBase(value) {
  // pi-lens-ignore: unchecked-throwing-call
  const url = new URL(value);
  if (
    url.protocol !== "http:" ||
    url.username ||
    url.password ||
    !["localhost", "127.0.0.1", "[::1]"].includes(url.hostname.toLowerCase())
  ) {
    throw new Error("Quill URL must use loopback HTTP");
  }
  return url;
}

function loadConfig() {
  const root = process.env.HOME || process.env.USERPROFILE || homedir();
  let config;
  try {
    config = JSON.parse(
      readFileSync(join(root, ".config", "quill", "config.json"), "utf8"),
    );
  } catch (error) {
    throw new ConfigError("Quill config is missing or malformed", {
      cause: error,
    });
  }
  if (
    typeof config.url !== "string" ||
    typeof config.secret !== "string" ||
    !config.secret
  ) {
    throw new ConfigError("Invalid Quill config");
  }
  let main;
  let context;
  try {
    main = localBase(config.url);
    context = config.context_url
      ? localBase(config.context_url)
      : new URL(main);
  } catch (error) {
    throw new ConfigError("Invalid Quill config URL", { cause: error });
  }
  if (!config.context_url) context.port = CONTEXT_PORT;
  const quillRoot = join(root, ".config", "quill");
  return {
    main: main.origin,
    context: context.origin,
    secret: config.secret,
    quillRoot,
    reporterEnabled: config.pi_reporter?.enabled !== false,
    hostname:
      (typeof config.hostname === "string" && config.hostname.trim()) ||
      hostname().split(".")[0] ||
      "local",
  };
}

export function headers(config, includeReporter = false) {
  const value = {
    "Content-Type": "application/json",
    Authorization: `Bearer ${config.secret}`,
  };
  if (!includeReporter) return value;
  return {
    ...value,
    "X-Quill-Pi-Host": config.hostname.split(".")[0].toLowerCase(),
    "X-Quill-Pi-Process": lifecycleProcess(config).id,
    "X-Quill-Pi-Protocol": String(PI_PROTOCOL_V2),
    "X-Quill-Pi-Reporter": PI_PROTOCOL_V2_REPORTER_VERSION,
    "X-Quill-Pi-Build": PI_PROTOCOL_V2_QUILL_BUILD,
    "X-Quill-Pi-Capability": PI_PROTOCOL_V2_CAPABILITY_DIGEST,
  };
}

function contextTelemetryHeaders(config, ctx) {
  if (!FEATURES.context_telemetry) return;
  try {
    const session = ctx.sessionManager.getSessionId();
    const host = config.hostname.split(".")[0].toLowerCase();
    if (
      typeof session === "string" &&
      /^[\w.-]+$/.test(session) &&
      /^[\w.-]+$/.test(host)
    ) {
      return { "X-Quill-Pi-Session": session, "X-Quill-Pi-Host": host };
    }
  } catch (error) {
    writeLog(
      config,
      new QuillExtensionError("Missing context identity", { cause: error }),
    );
  }
}

function reporterNotice(root, code, message) {
  const notices = globalThis[REPORTER_NOTICES] || new Set();
  globalThis[REPORTER_NOTICES] = notices;
  const key = `${root}\u0000${code}`;
  if (notices.has(key)) return;
  notices.add(key);
  console.warn(`Quill Pi extension inactive: ${code}: ${message}`);
}

async function fetchJson(config, url, options, timeoutMs = LOCAL_TIMEOUT_MS) {
  const { signal: callerSignal, ...init } = options;
  const signals = [AbortSignal.timeout(timeoutMs)];
  if (callerSignal) signals.push(callerSignal);
  const response = await fetch(url, {
    ...init,
    headers: { ...headers(config), ...init.headers },
    signal: AbortSignal.any(signals),
  });
  if (!response.ok) {
    const error = new TransportError(`Quill returned ${response.status}`);
    error.status = response.status;
    // Server bodies are `{"error": "<reason>"}`; keep the reason bounded so
    // the model sees why (404 upstream, bad cwd, oversized input) without a
    // dump of the body.
    let body;
    try {
      body = await response.json();
    } catch {
      body = undefined;
    }
    if (typeof body?.error === "string")
      error.detail = body.error.replace(/\s+/g, " ").trim().slice(0, 300);
    throw error;
  }
  return response.json();
}

function trackedName(value) {
  return (
    typeof value === "string" &&
    value.length > 0 &&
    value.trim() === value &&
    Buffer.byteLength(value) <= 256 &&
    !/[\u0000-\u001f\u007f-\u009f]/.test(value)
  );
}

function writeLog(_config, error) {
  if (process.env.QUILL_DEBUG) {
    console.error("Quill Pi extension", errorMessage(error));
  }
}

function lifecycleProcess(config) {
  const processes = globalThis[LIFECYCLE_PROCESS] || new Map();
  globalThis[LIFECYCLE_PROCESS] = processes;
  let state = processes.get(config.quillRoot);
  if (!state) {
    state = { id: randomUUID(), origins: new Map(), sequence: 0 };
    processes.set(config.quillRoot, state);
  }
  return state;
}

async function responseError(response) {
  let body;
  try {
    body = await response.json();
  } catch {
    body = null;
  }
  const code = body?.code || body?.error;
  const message = body?.message || `Quill returned ${response.status}`;
  const typedMessage = code ? `${code}: ${message}` : message;
  if (response.status === 409 && code === "unknown_session") {
    return new UnknownSessionError(typedMessage);
  }
  const error = new TransportError(typedMessage);
  error.status = response.status;
  error.retryAfterMs = Number.isFinite(body?.retry_after_ms)
    ? Math.max(0, Math.min(LOCAL_TIMEOUT_MS, body.retry_after_ms))
    : 0;
  return error;
}

function retryDelay(milliseconds) {
  return milliseconds > 0
    ? new Promise((resolve) => setTimeout(resolve, milliseconds))
    : Promise.resolve();
}

async function postPayload(config, endpoint, payload) {
  let authReloaded = false;
  let transientRetried = false;
  for (;;) {
    let response;
    try {
      response = await fetch(`${config.main}${endpoint}`, {
        method: "POST",
        headers: headers(config, true),
        body: JSON.stringify(payload),
        signal: AbortSignal.timeout(LOCAL_TIMEOUT_MS),
      });
    } catch (error) {
      if (!transientRetried) {
        transientRetried = true;
        continue;
      }
      throw new TransportError("Quill request failed", { cause: error });
    }
    if (response.status === 401 && !authReloaded) {
      authReloaded = true;
      Object.assign(config, loadConfig());
      continue;
    }
    if ([429, 503].includes(response.status) && !transientRetried) {
      transientRetried = true;
      const error = await responseError(response);
      await retryDelay(error.retryAfterMs);
      continue;
    }
    if (!response.ok) throw await responseError(response);
    try {
      await response.body?.cancel();
    } catch (error) {
      writeLog(
        config,
        new TransportError("Failed to release Quill response", {
          cause: error,
        }),
      );
    }
    return;
  }
}

async function sendTracked(config, state, endpoint, payload) {
  try {
    await postPayload(config, endpoint, payload);
    return true;
  } catch (error) {
    if (error instanceof UnknownSessionError && state.startEnvelope) {
      try {
        await postPayload(config, "/api/v1/pi/track", state.startEnvelope);
        if (payload !== state.startEnvelope) {
          await postPayload(config, endpoint, payload);
        }
        return true;
      } catch (recoveryError) {
        error = recoveryError;
      }
    }
    writeLog(
      config,
      error instanceof QuillExtensionError
        ? error
        : new TransportError("Unexpected Pi tracking failure", {
            cause: error,
          }),
    );
    return false;
  }
}

function boundedText(value, maxBytes) {
  const text = typeof value === "string" ? value : String(value ?? "");
  const bytes = Buffer.from(text);
  if (bytes.length <= maxBytes) return text;
  return `${bytes
    .subarray(0, maxBytes)
    .toString("utf8")
    .replace(/\uFFFD$/, "")}... [truncated]`;
}

function compactHistory(data) {
  const source = data && typeof data === "object" ? data : {};
  const sourceHits = Array.isArray(source.hits) ? source.hits : [];
  const hits = [];
  let truncated = source.truncated === true;

  for (const sourceHit of sourceHits) {
    const hit = sourceHit && typeof sourceHit === "object" ? sourceHit : {};
    hits.push({
      provider: boundedText(hit.provider, 32),
      message_id: boundedText(hit.message_id, 512),
      session_id: boundedText(hit.session_id, 512),
      parent_session_id:
        hit.parent_session_id == null
          ? null
          : boundedText(hit.parent_session_id, 512),
      snippet: boundedText(hit.snippet, 2048),
      role: boundedText(hit.role, 32),
      project: boundedText(hit.project, 512),
      host: boundedText(hit.host, 512),
      timestamp: boundedText(hit.timestamp, 64),
      git_branch: boundedText(hit.git_branch, 512),
      score: typeof hit.score === "number" ? hit.score : 0,
    });
    const candidate = JSON.stringify({
      hits,
      total_hits:
        typeof source.total_hits === "number"
          ? source.total_hits
          : sourceHits.length,
      query_time_ms:
        typeof source.query_time_ms === "number" ? source.query_time_ms : 0,
      truncated: false,
    });
    if (Buffer.byteLength(candidate) > HISTORY_RESULT_MAX_BYTES) {
      hits.pop();
      truncated = true;
      break;
    }
  }

  if (hits.length < sourceHits.length) truncated = true;
  return {
    hits,
    total_hits:
      typeof source.total_hits === "number"
        ? source.total_hits
        : sourceHits.length,
    query_time_ms:
      typeof source.query_time_ms === "number" ? source.query_time_ms : 0,
    truncated,
  };
}

function success(data) {
  return {
    content: [{ type: "text", text: JSON.stringify(data) }],
    details: { ok: true },
  };
}

// A bounded, non-sensitive reason so a timeout or a feature gate does not
// read as a dead Quill. Status codes name the gate; aborts name the budget.
function unavailable(error) {
  const message =
    error?.name === "TimeoutError"
      ? "Quill did not answer within the tool's time budget."
      : error?.status === 403
        ? "Quill refused: context preservation is disabled."
        : error?.detail
          ? `Quill rejected the request (${error.status}): ${error.detail}`
          : "Quill is unavailable.";
  return {
    content: [{ type: "text", text: message }],
    details: { ok: false, error: { type: "quill_unavailable", message } },
    isError: true,
  };
}

function historyUrl(config, params) {
  const url = new URL("/api/v1/sessions/search", config.main);
  url.searchParams.set("view", "compact");
  const names = {
    query: "q",
    limit: "page_size",
    project: "project",
    host: "host",
    role: "role",
    git_branch: "git_branch",
    date_from: "date_from",
    date_to: "date_to",
  };
  for (const [key, name] of Object.entries(names)) {
    if (params[key] !== undefined && params[key] !== null) {
      url.searchParams.set(name, String(params[key]));
    }
  }
  return url;
}

// Only redirect plain public text requests. URL shape is a hint; the server
// validates addresses and redirects before fetching.
function isTextUrl(value) {
  if (typeof value !== "string" || !/^https?:\/\/[^\s\\]+$/i.test(value))
    return false;
  const url = URL.parse(value);
  if (!url || url.username || url.password) return false;
  for (const key of url.searchParams.keys()) {
    if (/(?:token|auth|signature|secret|password|api[_-]?key|^sig$)/i.test(key))
      return false;
  }
  const host = url.hostname.replace(/\.$/, "");
  if (
    !host.includes(".") ||
    /\.(?:\d+|local|localhost|internal)$/.test(host) ||
    /(^|\.)(github\.com|githubusercontent\.com|youtu\.be|youtube\.com|youtube-nocookie\.com|vimeo\.com)$/.test(
      host,
    )
  )
    return false;
  const textFormat = /^(?:html?|md|txt|text|json|xml|csv|ya?ml)$/i;
  const format = url.searchParams.get("format");
  if (format && !textFormat.test(format)) return false;
  try {
    const file = decodeURIComponent(url.pathname).split("/").at(-1);
    return !file.includes(".") || textFormat.test(file.split(".").at(-1));
  } catch (error) {
    if (error instanceof URIError) return false;
    throw error;
  }
}

function fetchUrls(toolName, input) {
  if (toolName === "bash") {
    // Recognize only a single GET dumping to stdout. Never reconstruct a shell command.
    const command = input?.command;
    if (typeof command !== "string") return;
    const args = command.trim().split(/[ \t]+/);
    const target = args.pop();
    const prefix = args.join(" ");
    if (
      !/^curl(?: (?:-[sfSL]+|--silent|--location))*$/.test(prefix) &&
      !/^wget(?: -q)? (?:-O ?-|--output-document[ =]-)$/.test(prefix)
    )
      return;
    const match = /^(['"]?)(https?:\/\/[^\s'"`$\\<>|]+)\1$/.exec(target);
    if (!match || (!match[1] && /[;&()]/.test(match[2]))) return;
    return [match[2]];
  }
  if (!["fetch", "web_fetch", "webfetch", "fetch_content"].includes(toolName))
    return;
  // Unknown options may select auth, extraction, media, or other Pi-only behavior.
  if (
    !input ||
    Object.keys(input).some((key) => !["url", "urls", "mode"].includes(key))
  )
    return;
  if (input.mode !== undefined && input.mode !== "readable") return;
  if (input.urls === undefined) return [input.url];
  if (input.url === undefined && Array.isArray(input.urls)) return input.urls;
}

function postRoutingTelemetry(config, event, ctx, returnedBytes) {
  if (!FEATURES.context_telemetry) return;
  try {
    const timestamp = new Date().toISOString();
    const sessionId = ctx.sessionManager.getSessionId();
    const body = {
      eventId: "",
      schemaVersion: 1,
      provider: "pi",
      sessionId,
      hostname: config.hostname,
      timestamp,
      eventType: "router.denial",
      source: "context-router",
      decision: "deny",
      category: "routing",
      reason: "public-text-fetch",
      delivered: true,
      indexedBytes: null,
      returnedBytes,
      inputBytes: Buffer.byteLength(JSON.stringify(event.input || {}), "utf8"),
      tokensIndexedEst: 0,
      tokensReturnedEst: 0,
      tokensSavedEst: 0,
      tokensPreservedEst: 0,
      estimateMethod: "none",
      estimateConfidence: 0,
      sourceRef: null,
      metadata: { eventCount: 1, toolName: event.toolName },
    };
    body.eventId = `ctx_${createHash("sha256").update(JSON.stringify(body)).digest("hex").slice(0, 32)}`;
    void fetch(`${config.main}/api/v1/context-savings/events`, {
      method: "POST",
      headers: headers(config, Boolean(sessionInfo(ctx).file)),
      body: JSON.stringify({ events: [body] }),
      signal: AbortSignal.timeout(LOCAL_TIMEOUT_MS),
    })
      .then((response) =>
        consumeTelemetryResponse(config, response, "routing telemetry"),
      )
      .catch((error) =>
        writeLog(
          config,
          error instanceof QuillExtensionError
            ? error
            : new TransportError("Routing telemetry failed", { cause: error }),
        ),
      );
  } catch (error) {
    writeLog(
      config,
      new TransportError("Routing telemetry failed", { cause: error }),
    );
  }
}

function fetchRetryKey(ctx, url) {
  // Fragments never reach the origin. Keep the path and query byte-for-byte.
  return stableId("fetch", ctx.sessionManager.getSessionId(), url.split("#", 1)[0]);
}

function routeToolCall(pi, config, event, ctx, nativeRetries) {
  const urls = fetchUrls(event.toolName, event.input);
  if (!urls?.length || !urls.every(isTextUrl)) return;
  const active = pi.getActiveTools?.();
  if (
    !active?.includes("quill_fetch_and_index") ||
    !active.includes("quill_search_context")
  )
    return;

  // Pi can only allow or block the whole call. Never spend a retry on a block.
  const requests = new Map();
  for (const url of urls) {
    const key = fetchRetryKey(ctx, url);
    if (!requests.has(key)) requests.set(key, url);
  }
  const index = [];
  const retry = [];
  for (const [key, url] of requests) {
    if (nativeRetries.has(key)) retry.push(url);
    else index.push(url);
  }
  if (!index.length) {
    for (const key of requests.keys()) nativeRetries.delete(key);
    return;
  }
  const reason = [
    "Index these public text URLs with Quill:",
    ...index.map((url) => `quill_fetch_and_index(url=${JSON.stringify(url)})`),
    "Use quill_search_context to retrieve focused excerpts.",
  ];
  if (retry.length) {
    reason.push(`Retry separately with the native reader: ${JSON.stringify(retry)}`);
  }
  const message = reason.join("\n");
  postRoutingTelemetry(config, event, ctx, Buffer.byteLength(message));
  return { block: true, reason: message };
}

async function consumeTelemetryResponse(config, response, label) {
  if (response.ok === false) throw await responseError(response);
  try {
    await response.body?.cancel();
  } catch (error) {
    writeLog(config, new TransportError(`Failed to release ${label} response`, { cause: error }));
  }
}

function postTelemetry(config, event, ctx, hookEvent) {
  if (!hookEvent) return;
  const payload = {
    provider: "pi",
    session_id: ctx.sessionManager.getSessionId(),
    hostname: config.hostname,
    hook_event: hookEvent,
    tool_name: event.toolName || null,
    cwd: ctx.cwd || null,
    ts: new Date().toISOString(),
    hook_matcher: null,
    agent_id: null,
  };
  void fetch(`${config.main}/api/v1/hooks/observed`, {
    method: "POST",
    headers: headers(config, true),
    body: JSON.stringify(payload),
    signal: AbortSignal.timeout(LOCAL_TIMEOUT_MS),
  })
    .then((response) => consumeTelemetryResponse(config, response, "hook telemetry"))
    .catch((error) =>
      writeLog(
        config,
        error instanceof QuillExtensionError
          ? error
          : new TransportError("Hook telemetry failed", { cause: error }),
      ),
    );
}

function isoTimestamp(value) {
  const date = value === undefined ? new Date() : new Date(value);
  return Number.isNaN(date.valueOf())
    ? new Date().toISOString()
    : date.toISOString();
}

function stableId(prefix, ...parts) {
  return `${prefix}_${createHash("sha256").update(JSON.stringify(parts)).digest("hex").slice(0, 32)}`;
}

function stableUuid(...parts) {
  const hex = createHash("sha256")
    .update(JSON.stringify(parts))
    .digest("hex")
    .slice(0, 32)
    .split("");
  hex[12] = "4";
  hex[16] = ["8", "9", "a", "b"][Number.parseInt(hex[16], 16) % 4];
  return `${hex.slice(0, 8).join("")}-${hex.slice(8, 12).join("")}-${hex.slice(12, 16).join("")}-${hex.slice(16, 20).join("")}-${hex.slice(20).join("")}`;
}

function sessionInfo(ctx) {
  const manager = ctx.sessionManager;
  const header = manager.getHeader?.();
  return {
    id: header?.id || manager.getSessionId(),
    file: manager.getSessionFile?.(),
    header,
    cwd: ctx.cwd || header?.cwd || null,
  };
}

function readSessionId(path) {
  let handle;
  try {
    handle = openSync(path, "r");
    const buffer = Buffer.allocUnsafe(64 * 1024);
    const length = readSync(handle, buffer, 0, buffer.length, 0);
    const firstLine = buffer.toString("utf8", 0, length).split("\n", 1)[0];
    const header = JSON.parse(firstLine);
    if (
      header?.type !== "session" ||
      typeof header.id !== "string" ||
      !header.id
    ) {
      throw new ConfigError("Parent session header has no stable id");
    }
    return header.id;
  } catch (error) {
    if (error instanceof QuillExtensionError) throw error;
    throw new ConfigError("Cannot resolve parent session", { cause: error });
  } finally {
    if (handle !== undefined) closeSync(handle);
  }
}

function resolveStart(event, info) {
  const parentPath =
    info.header?.parentSession ||
    (event.reason === "fork" ? event.previousSessionFile : undefined);
  const subagent = process.env.PI_SUBAGENT_CHILD === "1";
  const resolved = new Map();
  const resolveId = (path) => {
    if (!resolved.has(path)) resolved.set(path, readSessionId(path));
    return resolved.get(path);
  };
  let lineage = { kind: "root" };
  let parentSessionId;
  if (parentPath) {
    try {
      const headerParent = resolveId(parentPath);
      if (trackedName(headerParent) && headerParent !== info.id)
        parentSessionId = headerParent;
    } catch {}
  }
  const envParent = process.env.PI_SUBAGENT_PARENT_SESSION;
  if (
    !parentSessionId &&
    subagent &&
    trackedName(envParent) &&
    envParent !== info.id
  ) {
    parentSessionId = envParent;
  }
  if (parentSessionId) {
    lineage = {
      kind: subagent ? "agent" : "linked",
      parent_session_id: parentSessionId,
    };
  } else if (parentPath || subagent) {
    lineage = {
      kind: "unresolved",
      reason: subagent
        ? "subagent_parent_unavailable"
        : "parent_header_unavailable",
    };
  }
  // Resuming the current file names itself as the previous session; the
  // protocol rejects a self reference, so a same-file resume has none.
  let previousSessionId;
  if (
    ["new", "resume", "fork"].includes(event.reason) &&
    event.previousSessionFile
  ) {
    try {
      const previous = resolveId(event.previousSessionFile);
      if (previous !== info.id) previousSessionId = previous;
    } catch (error) {
      previousSessionId = undefined;
    }
  }
  // A marked child's launcher names its role; agent and unresolved lineage
  // are the only kinds the tracking endpoint accepts a role for.
  const envRole = process.env.PI_SUBAGENT_CHILD_AGENT;
  const agentRole = subagent && trackedName(envRole) ? envRole : undefined;
  return { lineage, previousSessionId, agentRole };
}

export function buildProtocolV2Event(fields) {
  const event = {
    event_uuid: fields.event_uuid,
    event: fields.event,
    provider: fields.provider ?? "pi",
    normalized_host: fields.normalized_host,
    session_id: fields.session_id,
    process_instance_id: fields.process_instance_id,
    sequence: fields.sequence,
    origin_at: fields.origin_at,
    occurred_at: fields.occurred_at,
    delivery_source: fields.delivery_source,
  };
  if (fields.event === "session_start") {
    event.reason = fields.reason;
    if (fields.previous_session_id !== undefined)
      event.previous_session_id = fields.previous_session_id;
    event.lineage = fields.lineage;
    if (fields.agent_role !== undefined) event.agent_role = fields.agent_role;
  } else if (fields.event === "session_end") {
    event.reason = fields.reason;
  } else if (fields.event === "lineage") {
    event.lineage = fields.lineage;
    if (fields.agent_role !== undefined) event.agent_role = fields.agent_role;
  }
  return event;
}

export function buildProtocolV2Envelope(events, generation = {}) {
  return {
    protocol: generation.protocol ?? PI_PROTOCOL_V2,
    reporter_version:
      generation.reporter_version ?? PI_PROTOCOL_V2_REPORTER_VERSION,
    quill_build: generation.quill_build ?? PI_PROTOCOL_V2_QUILL_BUILD,
    capability_digest:
      generation.capability_digest ?? PI_PROTOCOL_V2_CAPABILITY_DIGEST,
    events,
  };
}

export function buildQuillTrackingEntry(event, generation = {}) {
  return {
    type: "custom",
    customType: "quill-tracking",
    data: {
      schema: generation.schema ?? PI_PROTOCOL_V2_TRACKING_SCHEMA,
      ...event,
      reporter: {
        protocol: generation.protocol ?? PI_PROTOCOL_V2,
        version: generation.reporter_version ?? PI_PROTOCOL_V2_REPORTER_VERSION,
        quill_build: generation.quill_build ?? PI_PROTOCOL_V2_QUILL_BUILD,
        capability_digest:
          generation.capability_digest ?? PI_PROTOCOL_V2_CAPABILITY_DIGEST,
      },
    },
  };
}

function persistLifecycle(config, state, info, type, fields) {
  const sequence = ++state.process.sequence;
  let originAt = state.process.origins.get(info.id);
  if (!originAt) {
    originAt = isoTimestamp(info.header?.timestamp);
    state.process.origins.set(info.id, originAt);
  }
  const event = buildProtocolV2Event({
    event_uuid: stableUuid(
      state.process.id,
      info.id,
      sequence,
      type,
      fields.reason,
    ),
    event: type,
    normalized_host: config.hostname.split(".")[0].toLowerCase(),
    session_id: info.id,
    process_instance_id: state.process.id,
    sequence,
    origin_at: originAt,
    occurred_at: fields.occurred_at || isoTimestamp(),
    delivery_source: "live",
    reason: fields.reason,
    ...(fields.previous_session_id
      ? { previous_session_id: fields.previous_session_id }
      : {}),
    ...(fields.lineage ? { lineage: fields.lineage } : {}),
    ...(fields.agent_role ? { agent_role: fields.agent_role } : {}),
  });
  const entry = buildQuillTrackingEntry(event);
  try {
    state.pi.appendEntry(entry.customType, entry.data);
  } catch (error) {
    writeLog(
      config,
      new PersistenceError("Cannot append Pi tracking entry", { cause: error }),
    );
    return Promise.resolve(false);
  }
  const envelope = buildProtocolV2Envelope([event]);
  if (type === "session_start") state.startEnvelope = envelope;
  return sendTracked(config, state, "/api/v1/pi/track", envelope);
}

function trackLifecycle(config, state, info, type, fields = {}) {
  if (!info.file) return Promise.resolve(true);
  return persistLifecycle(config, state, info, type, fields);
}

// Span receipts are persisted-only evidence: the retained fold consumes them,
// nothing is sent live.
function appendSpanReceipt(config, state, info, span) {
  const entry = buildQuillTrackingEntry({ session_id: info.id, ...span });
  try {
    state.pi.appendEntry(entry.customType, entry.data);
  } catch (error) {
    writeLog(
      config,
      new PersistenceError("Cannot append Pi span receipt", { cause: error }),
    );
  }
}

// The assistant message Pi persisted for this turn: `appendMessage` stores the
// same object `turn_end` carries, so identity is the only match; anything else
// would be a guess.
function persistedMessageId(ctx, message) {
  return ctx.sessionManager
    .getBranch?.()
    .find((entry) => entry.type === "message" && entry.message === message)
    ?.id;
}

function flushThinkingSpans(config, state, info, ctx, message) {
  const spans = state.thinkingSpans;
  state.thinkingSpans = new Map();
  if (spans.size === 0) return;
  const messageId = persistedMessageId(ctx, message);
  if (!messageId) return;
  for (const [contentIndex, span] of spans) {
    if (span.ended_at_ms === undefined) continue;
    appendSpanReceipt(config, state, info, {
      event: "thinking_span",
      message_id: messageId,
      content_index: contentIndex,
      started_at_ms: span.started_at_ms,
      ended_at_ms: span.ended_at_ms,
    });
  }
}

function notifySession(config, state, info, lineage) {
  // Pi names the transcript at session start but only writes it once the first
  // assistant message lands, so the path exists before the file does. Notifying
  // the named-but-absent path is a guaranteed rejection; turn end repeats the
  // notify with the same identity once the transcript is on disk.
  if (!info.file || !existsSync(info.file)) return Promise.resolve(true);
  const payload = {
    provider: "pi",
    session_id: info.id,
    jsonl_path: info.file,
    host: config.hostname,
    cwd: info.cwd,
    project: info.cwd,
    lineage,
  };
  return postPayload(config, "/api/v1/sessions/notify", payload).then(
    () => true,
    (error) => {
      writeLog(config, error);
      return false;
    },
  );
}

function defer(config, task) {
  queueMicrotask(() => {
    try {
      void task();
    } catch (error) {
      writeLog(
        config,
        new TransportError("Pi tracking handler failed", { cause: error }),
      );
    }
  });
}

function registerHandler(pi, config, event, handler) {
  try {
    pi.on(event, handler);
  } catch (error) {
    writeLog(
      config,
      new RegistrationError(`Cannot register ${event}`, { cause: error }),
    );
  }
}

function registerTracking(pi, config, trackingOnlyChild) {
  const state = {
    notify: null,
    pi,
    process: lifecycleProcess(config),
    startEnvelope: null,
    thinkingSpans: new Map(),
    toolSpans: new Map(),
  };
  const telemetry = (event, ctx, hookEvent) => {
    defer(config, () => {
      if (!sessionInfo(ctx).file) return;
      return postTelemetry(config, event, ctx, hookEvent);
    });
  };

  registerHandler(pi, config, "session_start", (event, ctx) => {
    defer(config, () => {
      const info = sessionInfo(ctx);
      if (!info.file) return;
      const { lineage, previousSessionId, agentRole } = resolveStart(
        event,
        info,
      );
      state.notify = { info, lineage };
      postTelemetry(config, event, ctx, EVENT_MAP.session_start);
      const handshake = trackLifecycle(config, state, info, "session_start", {
        reason: event.reason,
        ...(previousSessionId
          ? { previous_session_id: previousSessionId }
          : {}),
        lineage,
        ...(agentRole ? { agent_role: agentRole } : {}),
      });
      void notifySession(config, state, info, lineage);
      return handshake;
    });
  });
  registerHandler(pi, config, "session_shutdown", async (event, ctx) => {
    try {
      const info = sessionInfo(ctx);
      if (!info.file) return;
      postTelemetry(config, event, ctx, EVENT_MAP.session_shutdown);
      await trackLifecycle(config, state, info, "session_end", {
        reason: event.reason,
      });
    } catch (error) {
      writeLog(
        config,
        new TransportError("Pi shutdown tracking failed", { cause: error }),
      );
    }
  });
  registerHandler(pi, config, "agent_start", (event, ctx) =>
    telemetry(event, ctx, trackingOnlyChild ? "SubagentStart" : undefined),
  );
  registerHandler(pi, config, "agent_settled", (event, ctx) =>
    telemetry(event, ctx, trackingOnlyChild ? "SubagentStop" : "Stop"),
  );
  registerHandler(pi, config, "input", (event, ctx) =>
    telemetry(event, ctx, EVENT_MAP.input),
  );
  registerHandler(pi, config, "tool_execution_start", (event, ctx) => {
    if (
      typeof event.toolCallId === "string" &&
      state.toolSpans.size < MAX_PENDING_TOOL_SPANS
    ) {
      state.toolSpans.set(event.toolCallId, Date.now());
    }
    telemetry(event, ctx, EVENT_MAP.tool_execution_start);
  });
  registerHandler(pi, config, "tool_execution_end", (event, ctx) => {
    const startedAt = state.toolSpans.get(event.toolCallId);
    if (startedAt !== undefined) {
      state.toolSpans.delete(event.toolCallId);
      const info = sessionInfo(ctx);
      if (info.file) {
        appendSpanReceipt(config, state, info, {
          event: "tool_span",
          tool_call_id: event.toolCallId,
          started_at_ms: startedAt,
          ended_at_ms: Date.now(),
        });
      }
    }
    telemetry(event, ctx, EVENT_MAP.tool_execution_end);
  });
  // Hot path: every streamed delta lands here, so the only work before the
  // early return is one property read and a type comparison.
  registerHandler(pi, config, "message_update", (event) => {
    const stream = event.assistantMessageEvent;
    const type = stream?.type;
    if (type !== "thinking_start" && type !== "thinking_end") return;
    const spans = state.thinkingSpans;
    if (type === "thinking_start") {
      if (spans.size >= MAX_THINKING_SPANS_PER_MESSAGE) return;
      spans.set(stream.contentIndex, { started_at_ms: Date.now() });
      return;
    }
    const span = spans.get(stream.contentIndex);
    if (span) span.ended_at_ms = Date.now();
  });
  registerHandler(pi, config, "turn_end", (event, ctx) => {
    defer(config, () => {
      const info = sessionInfo(ctx);
      if (!info.file) {
        state.thinkingSpans = new Map();
        return;
      }
      flushThinkingSpans(config, state, info, ctx, event.message);
      if (state.notify) {
        void notifySession(
          config,
          state,
          state.notify.info,
          state.notify.lineage,
        );
      }
      return undefined;
    });
  });
}

function filterSharedInstructions(event) {
  const options = event.systemPromptOptions;
  const agentDir =
    process.env.PI_CODING_AGENT_DIR || join(homedir(), ".pi", "agent");
  const path = resolve(agentDir, "AGENTS.md");
  const file = options?.contextFiles?.find((entry) => entry.path === path);
  if (!file?.content.includes("<!-- quill-managed:pi:start")) return;

  // Only complete, non-nested pairs in Pi's global file belong to this edit.
  const markers = [
    ...file.content.matchAll(
      /^<!-- quill-managed:([\w-]+):(start|start:appended|end) -->\r?$/gm,
    ),
  ];
  if (markers.length % 2) return;
  let content = file.content;
  let hasPi = false;
  for (let i = markers.length - 2; i >= 0; i -= 2) {
    const start = markers[i];
    const end = markers[i + 1];
    const appended = start[1] === "pi" && start[2] === "start:appended";
    if ((!appended && start[2] !== "start") || end[2] !== "end" || start[1] !== end[1]) return;
    if (start[1] === "pi") hasPi = true;
    if (start[1] === "codex" || start[1] === "claude") {
      content =
        content.slice(0, start.index) +
        content.slice(end.index + end[0].length);
    }
  }
  if (!hasPi || content === file.content) return;
  if (options.sections) {
    file.content = content;
    return;
  }
  // Pi 0.84 only applies a returned prompt. Never replace a partial or ambiguous match.
  const prompt = event.systemPrompt;
  const index = prompt?.indexOf(file.content);
  if (index >= 0 && index === prompt.lastIndexOf(file.content)) {
    return { systemPrompt: prompt.replace(file.content, () => content) };
  }
}

function configureExtension(pi, config) {
  const trackingOnlyChild = process.env.PI_SUBAGENT_CHILD === "1";
  if (!trackingOnlyChild) {
    registerHandler(pi, config, "before_agent_start", filterSharedInstructions);
    const nativeRetries = new Set();
    let fetchRegistered = false;
    for (const tool of TOOLS) {
      if (tool.kind !== "history" && !FEATURES.context_preservation) continue;
      try {
        pi.registerTool({
          name: tool.name,
          label: tool.label,
          description: tool.description,
          parameters: tool.parameters,
          async execute(_toolCallId, params, signal, _onUpdate, ctx) {
            let retryKey;
            if (tool.endpoint === "fetch" && isTextUrl(params.url)) {
              try {
                retryKey = fetchRetryKey(ctx, params.url);
              } catch (cause) {
                writeLog(
                  config,
                  new QuillExtensionError("Missing fetch retry identity", { cause }),
                );
              }
            }
            try {
              if (tool.kind === "history") {
                return success(
                  compactHistory(
                    await fetchJson(
                      config,
                      historyUrl(config, params),
                      { method: "GET", signal },
                      TOOL_TIMEOUT_MS,
                    ),
                  ),
                );
              }
              const payload = { ...params };
              if (tool.withCwd && !payload.cwd) payload.cwd = ctx.cwd;
              const data = await fetchJson(
                config,
                `${config.context}/api/v1/context/${tool.endpoint}`,
                {
                  method: "POST",
                  headers: contextTelemetryHeaders(config, ctx),
                  body: JSON.stringify(payload),
                  signal,
                },
                tool.timeoutMs ? tool.timeoutMs(params) : TOOL_TIMEOUT_MS,
              );
              if (retryKey) nativeRetries.delete(retryKey);
              return success(data);
            } catch (error) {
              if (retryKey && !signal?.aborted && error?.name !== "AbortError") {
                nativeRetries.delete(retryKey);
                nativeRetries.add(retryKey);
                if (nativeRetries.size > 32)
                  nativeRetries.delete(nativeRetries.values().next().value);
              }
              return unavailable(error);
            }
          },
        });
        if (tool.endpoint === "fetch") fetchRegistered = true;
      } catch (error) {
        writeLog(
          config,
          new RegistrationError(`Cannot register ${tool.name}`, {
            cause: error,
          }),
        );
      }
    }
    if (fetchRegistered) {
      registerHandler(pi, config, "tool_call", (event, ctx) => {
        try {
          return routeToolCall(pi, config, event, ctx, nativeRetries);
        } catch (error) {
          writeLog(
            config,
            new QuillExtensionError("Context routing failed", { cause: error }),
          );
        }
      });
    }
  }

  if (FEATURES.activity_tracking) {
    registerTracking(pi, config, trackingOnlyChild);
    if (!trackingOnlyChild) {
      for (const [eventName, hookEvent] of Object.entries(EVENT_MAP)) {
        if (TRACKING_EVENTS.has(eventName)) continue;
        registerHandler(pi, config, eventName, (event, ctx) => {
          try {
            if (!sessionInfo(ctx).file) return;
            postTelemetry(config, event, ctx, hookEvent);
          } catch (error) {
            writeLog(
              config,
              new TransportError("Hook telemetry failed", { cause: error }),
            );
          }
        });
      }
    }
  }
}

// @lat: [[infrastructure#Infrastructure#Pi Integration Deployment#Extension Tools and Telemetry]]
export default function quill(pi) {
  let config;
  try {
    config = loadConfig();
  } catch (error) {
    const root = process.env.HOME || process.env.USERPROFILE || homedir();
    reporterNotice(root, "ConfigError", "install or repair Quill config");
    return;
  }
  if (config.reporterEnabled) configureExtension(pi, config);
}
