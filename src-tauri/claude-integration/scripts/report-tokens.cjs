#!/usr/bin/env node
"use strict";

const { createHash } = require("crypto");
const fs = require("fs");
const http = require("http");
const https = require("https");
const os = require("os");
const path = require("path");

const RFC3339 = /^\d{4}-\d\d-\d\dT(?:[01]\d|2[0-3]):[0-5]\d:(?:[0-5]\d|60)(?:\.\d+)?(?:Z|[+-](?:[01]\d|2[0-3]):[0-5]\d)$/i;
const utf8 = new TextDecoder("utf-8", { fatal: true });
const CHUNK_SIZE = 64 * 1024;
const MAX_TOKEN_COUNT = 100_000_000;
const LOCAL_TIMEOUT_MS = 1500;
const REMOTE_TIMEOUT_MS = 2000;
const TOKEN_FIELDS = [
  "input_tokens",
  "output_tokens",
  "cache_creation_input_tokens",
  "cache_read_input_tokens",
];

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

function validatedUsage(value) {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  if (!TOKEN_FIELDS.some((field) => Object.hasOwn(value, field))) return null;
  const result = {};
  for (const field of TOKEN_FIELDS) {
    const count = Object.hasOwn(value, field) ? value[field] : 0;
    if (!Number.isInteger(count) || count < 0 || count > MAX_TOKEN_COUNT) return null;
    result[field] = count;
  }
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

function findLastReport(transcriptPath) {
  for (const { line, offset } of reverseLines(transcriptPath)) {
    const record = parseRecord(line);
    if (record?.type !== "assistant") continue;
    const usage = validatedUsage(record.message?.usage);
    if (!usage) continue;
    // Claude can write several assistant blocks for a single API response.
    const report = { usage, observed_at: observedAt(record.timestamp) };
    for (const [kind, id] of [["request", record.requestId], ["message", record.message.id], ["uuid", record.uuid]]) {
      if (typeof id === "string" && id.trim()) {
        report.event_id = `${kind}:${createHash("sha256").update(id).digest("hex")}`;
        break;
      }
    }
    report.event_id ??= `assistant:${createHash("sha256").update(`${offset}:`).update(line).digest("hex")}`;
    return report;
  }
  return null;
}

function findLastUsage(transcriptPath) {
  return findLastReport(transcriptPath)?.usage ?? null;
}

function postJSON(config, payload) {
  const body = JSON.stringify(payload);
  const url = new URL(`${config.url}/api/v1/tokens`);
  const transport = url.protocol === "https:" ? https : http;
  const timeout = isLocal(config.url) ? LOCAL_TIMEOUT_MS : REMOTE_TIMEOUT_MS;
  const request = transport.request(url, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${config.secret}`,
      "Content-Length": Buffer.byteLength(body),
    },
  }, (response) => response.resume());
  request.on("error", () => {});
  const timer = setTimeout(() => request.destroy(), timeout);
  timer.unref?.();
  request.on("close", () => clearTimeout(timer));
  request.end(body);
}

function buildPayload(input, config, usage) {
  const payload = {
    session_id: input.session_id,
    hostname: reportHostname(config),
    provider: "claude",
    ...usage,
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

    const configPath = path.join(
      process.env.HOME || process.env.USERPROFILE || os.homedir(),
      ".config",
      "quill",
      "config.json",
    );
    const config = JSON.parse(fs.readFileSync(configPath, "utf8"));
    if (!config.url || !config.secret) return;
    // Only the receiver knows which transcript events actually committed.
    const report = findLastReport(input.transcript_path);
    if (!report) return;
    const { usage, ...identity } = report;
    postJSON(config, { ...buildPayload(input, config, usage), ...identity });
  } catch (error) {
    if (process.env.QUILL_DEBUG) console.error("report-tokens: error:", error.message);
  }
}

if (require.main === module) main();

module.exports = { buildPayload, findLastUsage, validatedUsage };
