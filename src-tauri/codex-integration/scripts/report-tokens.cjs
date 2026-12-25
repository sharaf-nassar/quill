#!/usr/bin/env node
"use strict";

// Reports token usage from the latest Codex turn to the Quill widget.
// Scans the rollout transcript backward in bounded chunks so large
// transcripts are never loaded into memory and malformed trailing
// records are skipped.

const { createHash } = require("crypto");
const fs = require("fs");
const os = require("os");
const { loadConfig, postJSON } = require("./lib.cjs");

const RFC3339 = /^\d{4}-\d\d-\d\dT(?:[01]\d|2[0-3]):[0-5]\d:(?:[0-5]\d|60)(?:\.\d+)?(?:Z|[+-](?:[01]\d|2[0-3]):[0-5]\d)$/i;
const utf8 = new TextDecoder("utf-8", { fatal: true });
const CHUNK_SIZE = 64 * 1024;
const MAX_TOKEN_COUNT = 100_000_000;
const TOKEN_FIELDS = ["input_tokens", "cached_input_tokens", "output_tokens"];

function isLocal(url) {
  if (!url) return false;
  const { hostname } = new URL(url);
  return hostname === "localhost" || hostname === "localhost." || hostname === "[::1]"
    || /^127\.\d+\.\d+\.\d+$/.test(hostname) || /^\[::ffff:7f[\da-f]{2}:[\da-f]{1,4}\]$/.test(hostname);
}

function reportHostname(config) {
  if (!isLocal(config.url)) return config.hostname || os.hostname().split(".")[0] || "local";
  // Match SessionIndex::local_hostname for local fallback reports.
  const short = (name) => name?.trim().split(".")[0];
  let host = short(process.env.HOSTNAME) || short(process.env.COMPUTERNAME);
  if (!host) {
    try { host = short(fs.readFileSync("/etc/hostname", "utf8")); } catch (_) { /* optional */ }
  }
  return host || short(os.hostname()) || "unknown";
}

function validatedUsage(value, fillMissing = true) {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  if (!TOKEN_FIELDS.some((field) => Object.hasOwn(value, field))) return null;
  const result = {};
  for (const field of TOKEN_FIELDS) {
    if (!fillMissing && !Object.hasOwn(value, field)) continue;
    const count = Object.hasOwn(value, field) ? value[field] : 0;
    if (!Number.isInteger(count) || count < 0 || count > MAX_TOKEN_COUNT) return null;
    result[field] = count;
  }
  if (Object.hasOwn(value, "input_tokens") && result.cached_input_tokens > result.input_tokens) return null;
  return result;
}

function* reverseLines(transcriptPath) {
  const fd = fs.openSync(transcriptPath, "r");
  try {
    let position = fs.fstatSync(fd).size;
    let fragments = [];
    while (position > 0) {
      const size = Math.min(CHUNK_SIZE, position);
      position -= size;
      const chunk = Buffer.allocUnsafe(size);
      if (fs.readSync(fd, chunk, 0, size, position) !== size) throw new Error("Transcript truncated during read");
      let end = size;
      for (let i = size - 1; i >= 0; --i) {
        if (chunk[i] !== 0x0a) continue;
        const start = chunk.subarray(i + 1, end);
        if (fragments.length) {
          fragments.push(start);
          yield { line: Buffer.concat(fragments.reverse()), offset: position + i + 1 };
          fragments = [];
        } else if (start.length) {
          yield { line: start, offset: position + i + 1 };
        }
        end = i;
      }
      if (end) fragments.push(chunk.subarray(0, end));
    }
    if (fragments.length) yield { line: Buffer.concat(fragments.reverse()), offset: 0 };
  } finally {
    fs.closeSync(fd);
  }
}

function parseRecord(line) {
  try {
    return JSON.parse(typeof line === "string" ? line : utf8.decode(line));
  } catch (_) {
    return null;
  }
}

function observedAt(timestamp) {
  if (typeof timestamp !== "string" || timestamp.length > 64 || !RFC3339.test(timestamp)) return undefined;
  const date = timestamp.slice(0, 10);
  const day = new Date(`${date}T00:00:00Z`);
  const time = Date.parse(timestamp);
  return time >= 0 && time <= Date.now() + 300_000 && day.toISOString().startsWith(date) ? timestamp : undefined;
}

function tokenInfo(record) {
  return record?.type === "event_msg" && record.payload?.type === "token_count"
    ? record.payload.info : null;
}

function usageFromLine(line) {
  return validatedUsage(tokenInfo(parseRecord(line))?.last_token_usage);
}

function cumulativeDelta(current, previous) {
  const delta = {};
  for (const field of TOKEN_FIELDS) {
    if (current[field] === undefined || previous[field] === undefined) continue;
    delta[field] = current[field] >= previous[field] ? current[field] - previous[field] : current[field];
  }
  const inputReset = current.input_tokens < previous.input_tokens;
  const cacheReset = current.cached_input_tokens < previous.cached_input_tokens;
  // Unaligned cache/input epochs cannot tell us uncached input. Other counts stand alone.
  if ((current.cached_input_tokens === undefined) !== (previous.cached_input_tokens === undefined) ||
      (delta.cached_input_tokens !== undefined && inputReset !== cacheReset)) {
    delete delta.input_tokens;
  } else if (delta.cached_input_tokens > delta.input_tokens) {
    delete delta.input_tokens;
    delete delta.cached_input_tokens;
  }
  return validatedUsage(delta);
}

function findLastReport(transcriptPath, sessionId) {
  let pending = null;
  let inherited = false;
  let headerId = sessionId;
  for (const { line, offset } of reverseLines(transcriptPath)) {
    const record = parseRecord(line);
    if (record?.type === "session_meta") {
      const meta = record.payload;
      if (meta?.parent_thread_id || meta?.forked_from_id || meta?.thread_source === "subagent" ||
          meta?.source?.subagent || (headerId && meta?.id && headerId !== meta.id)) inherited = true;
      headerId ||= meta?.id;
    }
    const info = tokenInfo(record);
    if (!info || (info.total_token_usage == null && info.last_token_usage == null)) continue;
    const total = validatedUsage(info.total_token_usage, false);
    if (pending) {
      const usage = total && cumulativeDelta(pending.usage, total);
      if (usage) return { ...pending, usage };
      // Never bridge a missing baseline: the difference may cover several turns.
      pending = null;
    }
    const last = validatedUsage(info.last_token_usage);
    if (!last && !total) continue;
    const event_id = `rollout:${createHash("sha256").update(`${offset}:`).update(line).digest("hex")}`;
    const report = { usage: last || total, event_id, observed_at: observedAt(record.timestamp) };
    if (last) return report;
    pending = report;
  }
  // Only a first sample in a rollout without inherited history starts at zero.
  if (!pending || inherited) return null;
  return { ...pending, usage: validatedUsage(pending.usage) };
}

function findLastUsage(transcriptPath) {
  return findLastReport(transcriptPath)?.usage ?? null;
}

function buildPayload(input, config, usage) {
  const payload = {
    provider: "codex",
    session_id: input.session_id,
    hostname: reportHostname(config),
    input_tokens: Math.max(0, usage.input_tokens - usage.cached_input_tokens),
    output_tokens: usage.output_tokens,
    cache_creation_input_tokens: 0,
    cache_read_input_tokens: usage.cached_input_tokens,
  };
  if (input.cwd) payload.cwd = input.cwd;
  return payload;
}

function main() {
  try {
    const input = JSON.parse(fs.readFileSync(0, "utf8") || "{}");
    if (input.stop_hook_active || !input.session_id || !input.transcript_path) return;
    const stat = fs.statSync(input.transcript_path);
    if (!stat.isFile()) return;

    const config = loadConfig();
    if (!config.url || !config.secret) return;
    // Only the receiver knows which transcript events actually committed.
    const report = findLastReport(input.transcript_path, input.session_id);
    if (!report) return;
    const { usage, ...identity } = report;
    postJSON(config, "/api/v1/tokens", { ...buildPayload(input, config, usage), ...identity }, "codex report-tokens");
  } catch (error) {
    if (process.env.QUILL_DEBUG) console.error("codex report-tokens: error:", error.message);
  }
}

if (require.main === module) main();

module.exports = { buildPayload, findLastUsage, usageFromLine, validatedUsage };
