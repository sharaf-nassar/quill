# Backend

The Rust backend handles storage, ingestion, search, LLM analysis, provider lifecycle management, and the cross-platform status indicator.

It communicates with the frontend through a broad Tauri IPC surface and documented push events.

## Entry Point

[[src-tauri/src/lib.rs]] is the application entry point. It initializes storage, starts the HTTP server, registers all Tauri commands, sets up the tray icon, and launches [[architecture#Background Tasks]].

Tauri plugins configured: `tauri-plugin-dialog`, `tauri-plugin-log`, `tauri-plugin-single-instance`, `tauri-plugin-updater`, and `tauri-plugin-window-state`. Session transcript catch-up is no longer part of app launch; the Sessions window requests an incremental sync when search is opened.

### Startup migration surface

Database upgrades keep a responsive, explicit startup window instead of leaving the transparent main window apparently hung.

[[src-tauri/src/storage.rs#Storage#startup_migration_plan]] performs a read-only schema check before normal setup. When an existing database is below the supported schema ceiling, [[src-tauri/src/lib.rs#show_migration_window]] hides (but never resizes or moves) `main` and creates a centered, non-resizable, undecorated, transparent, always-on-top 520×300px `migration` webview. The migration label is excluded from window-state tracking and shares the default capability only for normal Tauri IPC. A database already at the current schema keeps the direct startup path and never flashes the migration surface; a read-only probe failure falls back to authoritative read-write `Storage::init`, preserving WAL recovery behavior. If the transient window cannot be created, `main` is shown again and the same direct startup path remains available instead of misreporting a database failure.

The pre-migration copy is the recovery boundary for migrations 46 and 48, which rebuild or re-key persisted analytics tables. SQLite transaction rollback protects ordinary migration errors, while the separately verified pre-change database also protects against interruption, filesystem failure, or a faulty new build; Quill can be stopped and the versioned sibling backup restored before retrying. The exact restore contract is pinned in [[pi-model-usage-tests#Pi Model Usage Test Specs#Analytics Migration Backup Preflight And Recovery]].

[[src-tauri/src/lib.rs#start_storage_migration]] returns from Tauri setup so the webview can paint, then runs `Storage::init_with_progress` on a worker thread. [[src-tauri/src/storage.rs#MigrationProgressCallback]] reports named preparation, backup, verification, publishing, rebuild, finalization, and completion stages without coupling storage to Tauri. During `VACUUM INTO`, a bounded monitor reads the temporary backup file length every 250ms and reports bytes copied against the source database size as an approximate phase denominator; stages without a trustworthy denominator remain indeterminate.

[[src-tauri/src/lib.rs#get_startup_status]] exposes the latest process-local status before storage exists, while the `startup-status` event pushes subsequent changes. [[src/components/MigrationView.tsx#MigrationView]] renders the same state as a compact Flat Polish instrument with stage copy, approximate percentage, bytes, smoothed backup-only ETA, accessible determinate/indeterminate progress semantics, reduced-motion behavior, and an explicit quit action. Button quit and native close terminate directly while startup is not ready, before window-state exit persistence can overwrite the still-unrestored `main` cache. After `ready`, the same close handler allows Rust's programmatic migration-window close instead of exiting the newly initialized app. Once any event has arrived, `StartupGate` ignores an older point-read snapshot. Only after migration succeeds does [[src-tauri/src/lib.rs#finish_setup]] restore persisted `main` geometry, create managed state, start listeners and background work, build the tray, publish `ready`, close `migration`, and reveal `main`; the migration webview renders nothing after `ready`, preventing a transient widget mount.

[[src-tauri/src/lib.rs#initialize_storage_or_report_fatal]] publishes the process-wide storage handle or returns `None`, and the setup path abandons the rest of startup rather than running against absent storage. It never calls `process::exit` itself: a bare exit made a failed migration look like an app that silently refuses to launch. [[src-tauri/src/lib.rs#report_fatal_storage_failure]] instead hides (not closes — a close on the last window requests app exit and would race the dialog away) every window and queues a `tauri-plugin-dialog` error dialog naming the failure and the database folder. The dialog offers Open Database Folder or Quit and exits either way; [[src-tauri/src/lib.rs#fatal_storage_message]] strips the `SCHEMA_TOO_NEW:` marker and substitutes upgrade-or-move-aside guidance because a too-new database is not an integrity failure. The dialog cannot be shown synchronously because setup runs inside the event loop's `Ready` handler and `blocking_show` would freeze the thread it needs. Because termination then hangs off a callback, a session with no working dialog backend would leave a hidden UI-less process alive forever, so a watchdog armed alongside the dialog exits after `FATAL_STORAGE_DIALOG_TIMEOUT` (60s) regardless. Callback and watchdog race for one function-scoped `AtomicBool`, so exactly one terminates and the loser is a no-op.

## HTTP API Server

[[src-tauri/src/server.rs]] (995 lines) runs an Axum HTTP server on port 19876 (configurable via `QUILL_PORT` env var) to receive data from external hook scripts.

### Loopback context API

Large transient output uses a separate authenticated HTTP server implemented by [[src-tauri/src/context_store.rs#spawn_context_server]]. It shares the Python tools' context SQLite database and writer contract.

The main server still binds `0.0.0.0` for remote provider ingestion. Context routes never mount there. `context_http.enabled` gates a distinct `127.0.0.1:19877` listener, and `QUILL_CONTEXT_PORT` may override only its port.

Both writers use WAL, foreign keys, a 30-second busy timeout, and transactional source replacement. Python serializes complete reads and transactions on its shared connection. Purge removes cache references before sources in one transaction. Requests and serialized responses are capped; Rust indexing reads at most the byte budget plus one overflow byte off the executor. Fetch rejects non-global destinations and pins every redirect to validated numeric addresses while preserving Host and TLS identity, without ambient proxies. Execute checks `context_preservation`, canonicalizes its working directory under configured roots, and rejects destructive command patterns. One deadline covers child exit and bounded pipe draining. Unix timeouts kill the process group; Windows kills the direct child and bounds pipe waiting, without claiming descendant cleanup. Large execution results return bounded previews and indexed output references; persistence failure reports the completed command outcome rather than implying retry is safe. See [[pipeline-context-rust-tests]] and [[pipeline-context-python-tests]].

The route set is `/api/v1/context/{index,fetch,execute,search,source,stats,purge}`. [[context-http-api-tests]] records network, auth, execution, and exact shared-store parity coverage.

### Web UI protocol contract

[[src-tauri/src/web_server/mod.rs]] defines the third listener's closed invoke and pairing protocol, separate from writable ingestion.

The listener is disabled by default; its `web_ui.*` configuration, live status, and pairing-code rotation remain desktop IPC rather than HTTP endpoints.

[[src/web/httpTransport.ts]] sends the exact `{ cmd, args }` envelope to `POST /api/web/invoke` and maps the closed response envelopes back to Tauri-style promise resolution or rejection. [[src-tauri/src/web_allowlist.rs#is_permitted_command]] is the only command boundary: its exact default-deny match permits the seventeen cache/local-storage monitor reads and excludes `fetch_usage_data`, `refresh_usage_data`, retry/backfill and maintenance commands, every setter, and every `plugin:*` command. No prefix, suffix, alias, or command count widens that boundary. An authenticated command denial is a JSON `403`; host, budget, and session refusals are empty-body `403`s before dispatch.

Desktop configuration serializes as `{ config: { enabled, port, allowlist }, pairing_code }`; status serializes as `{ running, bound_addr, reachable_urls, last_error }`. Reachable URLs use concrete interface IPs, explicit ports, IPv6 brackets, and a trailing slash: the bare origin is correct because an unpaired `GET /` redirects to the pairing page. Settings no longer renders them — it links the bound socket and builds pairing QR codes from the allowlist instead — so `reachable_urls` is currently a produced field with no consumer, retained rather than removed because it is part of the published status contract and its round-trip fixtures. Pairing sets `quill_web_session` for 30 days with `Path=/`, `HttpOnly`, and `SameSite=Strict`, omitting `Domain`, `Secure`, and `Expires` for the intentionally plain-HTTP listener. Cross-language payloads and round-trip fixtures are normative in `specs/029-web-ui-server.md#web-transport-protocol-contract`.

### Web UI pairing credential

[[src-tauri/src/web_pairing.rs]] owns the browser-facing credential and the sessions derived from it: a separate 160-bit secret, base64url-encoded for display, at [[src-tauri/src/data_paths.rs#web_pairing_secret_path]] with mode 0o600.

It is never `auth_secret`, which authorizes writes to `:19876` and `/api/v1/context/execute` and so is never transmitted to a browser. The path resolves through [[src-tauri/src/data_paths.rs#default_app_data_dir]], not the shared provider-contract root: nothing outside Quill reads this credential, and a dev build must not issue sessions signed with the installed app's one. Creation and rotation stage a temp file in the same directory and rename it into place, so a crash mid-rotation leaves exactly one valid secret, and a process-wide mutex around the cached value serializes two first-time callers.

A session is an HMAC-SHA256 of the credential over `issued_at.nonce`, carried verbatim as the `quill_web_session` value; verification recomputes the MAC, compares it constant-time, and re-enforces the cookie's 30-day `Max-Age` against a copied cookie jar. Because every session derives from the credential, `regenerate_web_pairing_code` invalidates all of them with no session table. Pairing-code comparison is constant-time for the same reason bearer auth is.

### Web UI configuration

[[src-tauri/src/web_config.rs]] owns the four writable `web_ui.*` settings
rows. Absent values resolve to safe defaults; no migration or schema bump is
needed.

The defaults are `enabled=false`, `port=19878`, and `allowlist=[]`.
`web_ui.last_error` is listener status rather than writable configuration;
absent means `null`.

`web_ui.host_policy` is retired. Its `all` value bypassed the allowlist
entirely, so one click made the list decorative — a hole, not a setting. The key
is read only to be blanked on the next save, so a downgrade cannot rediscover a
stale `all`; a database still carrying one loses the bypass on load, leaving the
allowlist as the only answer and an empty one as loopback. Migration is closed
by omission.

The config commands read related keys while the storage lock is held, validate
before calling `set_settings_atomically`, then write all four rows in its one
SQLite transaction. A rejected port, collision, allowlist candidate, or listener
transition cannot partially persist or replace the previous config. Both config
commands return the protocol's `WebUiConfigResponse`, including the separate
pairing code.

`port` must be 1024–65535 and cannot equal the resolved `QUILL_PORT` or
`QUILL_CONTEXT_PORT`. The allowlist accepts IPv4/IPv6 literals or RFC-1123
hostnames; wildcards, malformed entries, and more than 64 entries fail at the
settings boundary. Accepted entries trim surrounding space, lowercase
hostnames, normalize IP spelling, sort, and deduplicate.

CIDR ranges are now rejected. An entry is a name a browser may put in a URL, and
a `Host` header carries one name — no browser sends `/24`. Ranges were coherent
while the list filtered peer addresses; under a name check they could only be
stored as entries that never match, so they fail at entry instead.

#### Web UI Config Test Specs

These specs pin canonical persistence and the typed rejection boundary.

##### Canonical grammar and atomic persistence

A valid config must round-trip through the four dotted rows with its canonical,
deduplicated allowlist. A rejected later candidate must leave that persisted
config unchanged.

##### Rejected inputs

Wildcard, malformed IP/CIDR/hostname, entry 65, privileged port, and either
resolved Quill listener collision must return a typed display-safe error.

### Web UI listener lifecycle

[[src-tauri/src/web_server/controller.rs]] is the sole runtime owner of the
third listener. Tauri setup only creates and manages the controller, then spawns
its initialization future; settings reads, binds, shutdowns, and startup-error
writes remain off setup's critical path.

Empty or loopback-only allowlists bind `127.0.0.1`; the first entry naming
anything else binds `0.0.0.0`. Listing a name only another device would use is
the act that asks for a network-visible socket, so the bind follows the list
rather than a separate switch, and the feature stays closed until asked for. Disable persists first and then
gracefully releases the socket. A different-port change binds the replacement
first, persists only after success, swaps it into status, then gracefully stops
the old listener. A same-port address change must stop the old listener first;
if candidate bind or persistence fails, the controller rebinds the previous
address and leaves its durable config unchanged. Shutdown waits two seconds
before aborting a stuck task.

Startup bind failures leave the enabled config intact and persist their
display-safe message in `web_ui.last_error`; a later successful transition
clears it. `get_web_ui_status` reports the live task separately from config:
`running`, canonical `bound_addr`, concrete loopback or route-selected local
URLs, and the latest startup or runtime error. It never treats a wildcard bind
as proof that a firewall permits external traffic.

### Web UI request gates

[[src-tauri/src/web_server/gates.rs]] wraps every browser route, including the
fallback, so no route can be mounted outside the host, budget, size, and time
bounds.

Host, request-budget, and session refusals are empty-body `403`s decided before a route reads Quill data, which makes "not a partial render" hold for pages, assets, and invokes. Malformed invokes remain empty-body `400`s, oversized bodies `413`s, and a timed-out request `408`.

The allowlist is compared against the request's `Host` name, lowercased with
any port stripped, plus the implicit `localhost`, `127.0.0.1`, and `[::1]` so
the desktop's own link works whatever is configured. Nothing is resolved: an
entry is matched as a name, so this machine's `/etc/hosts`, DNS, or search
domain cannot widen or collapse it. The gate adopts the durable commit, so a
failed transition keeps the previous set.

This is a rebinding defence, not access control — a hostile domain pointed at
this address is refused, but any device that can route to the port may still
connect using an allowed name, and the pairing credential is what stops it.
Rate limiting still keys on the accepted socket's address delivered through
Axum `ConnectInfo`, which no header can forge. The authenticated class still
verifies a `quill_web_session` cookie through
[[src-tauri/src/web_pairing.rs#verify_session]].

Budgets are per peer over a size-capped table rather than the one global deque
per endpoint that guards `:19876`, because a single hostile client must not be
able to starve every other. The general class allows 120 requests per minute;
the pairing class carries its own stricter window on top of it. The peer table
evicts its least recently active entry at its cap, since an unbounded peer map
is itself the denial-of-service. A bounded listener takes a semaphore permit
before `accept` and releases it when the connection's IO drops, so at most eight
live connections exist and an idle keep-alive socket still costs its slot.
Bodies are capped at 1 MiB and a whole request, gates included, is bounded at
ten seconds.

### Web UI routes

[[src-tauri/src/web_server/router.rs]] mounts the three request classes, and
mounting is what enforces them.

`GET /pair` and `POST /api/web/pair` are the only public routes, though both still cross the peer filter and per-peer budgets. The document, `/assets/*`, invoke route, and fallback share [[src-tauri/src/web_server/gates.rs#require_session]]: an unpaired request is an empty-body `403`, while a paired request outside the monitor asset graph is a plain `404`.

The entry document is the exception, and it is mounted separately for that reason. `/` is the address a human types or bookmarks, so an unpaired navigation is answered `303` to `/pair` by [[src-tauri/src/web_server/router.rs#pair_or_document]] rather than refused — making the user find a bootstrap-only URL is a worse contract than the listener noticing for itself. [[src-tauri/src/web_server/router.rs#pair_page]] closes the loop from the other side, answering `303` to `/` when [[src-tauri/src/web_server/gates.rs#session_is_live]] already recognizes the cookie; the two redirects fire on opposite session states and so cannot cycle.

Nothing else moved. `/assets/*`, the invoke route, and the fallback keep the empty-body `403`, because a redirect is only meaningful for a navigation and would be nonsense as an answer to an asset or an RPC. The redirect discloses nothing new either: `/pair` is already public to the same peer, and the peer filter and per-peer budgets still run ahead of it, so a denied peer is refused on `/` exactly as before. The document itself is still never served without a session.

The pairing page is rendered by the server rather than served from the bundle,
so an unpaired browser can bootstrap without receiving an application chunk. It
carries its own `Content-Security-Policy` that pins its one inline script by
sha256 hash, keeping the bundle's `script-src` guarantee with no chunk to load.
That script also completes a scanned pairing: Settings' QR codes encode
`/pair#<code>`, and a fragment never reaches the server or its logs, so the page
reads it, replaces the history entry with the bare `/pair`, fills the field, and
submits the same `POST /api/web/pair` a typed code would. A rotated code fails
the same way and leaves the form for retyping.
[[src-tauri/src/web_server/router.rs#pair]] refuses a body that is not the
contracted request exactly as it refuses a wrong code, because answering them
differently would say which half failed; a correct code returns `204` with the
contracted session cookie.

[[src-tauri/src/web_server/router.rs#invoke]] decides admission from
[[src-tauri/src/web_allowlist.rs#is_permitted_command]] before it decodes any
arguments, so a denied command reveals no argument shape. Permitted commands
decode into one closed `WebCommand` enum keyed on the complete command string,
whose fields are the desktop command's own parameters under Tauri's camelCase
argument convention, and each arm calls the same desktop implementation the app
window calls rather than a second read path. `get_session_breakdown` resolves
its live tracker from the Tauri handle held in
[[src-tauri/src/web_server/mod.rs#WebServerState]], which is what makes the
browser's overlay the desktop's overlay. A malformed envelope or argument shape
is an empty-body `400`, a command failure is `200` with the command's own
display-safe message, and a path outside the invoke route and the bundle's asset
graph is a plain `404`.

### Web UI bundle serving

[[src-tauri/src/web_server/assets.rs]] serves the browser bundle's asset graph
inside the authenticated request class, so an unpaired peer never receives a
chunk. The entry document it also renders is mounted by the router under the
redirecting gate instead, since `/` is a navigation.

Isolation from the Manage and Release Notes chunks is structural, not filtered:
the desktop bundle builds from `index.html` into `dist/` and the monitor bundle
builds from `web.html` into `dist-web/`, and only the latter is embedded, so no
desktop-only chunk exists in the folder to reach.

Release builds embed `dist-web/`; debug builds read it from disk per request, which lets `npm run tauri -- dev` serve a bundle Vite rebuilt after the Rust binary was compiled. The folder must exist when the crate compiles; [[infrastructure#Infrastructure#Build Configuration#Frontend Build]] records the required build order.

The monitor surface is one document with no client-side router, so the SPA
fallback set is exactly `/`; every other path resolves against real files under
`assets/` and otherwise falls through to `404`. Nothing outside `assets/`,
including the Vite manifest, is addressable, and a browser cannot reach the
entry document by asking for an arbitrary path. Traversal needs no check of its
own: the release lookup is an exact key match against the embedded set, and the
debug lookup canonicalizes the candidate and refuses anything outside the
folder.

### Authentication

All endpoints require a Bearer token validated with constant-time comparison (`subtle` crate). The token is generated on first launch by [[src-tauri/src/auth.rs]] and stored at `~/.local/share/com.quilltoolkit.app/auth_secret` with mode 0o600.

### Rate Limiting

Sliding window rate limiter with 60-second buckets. Limits per endpoint type:

| Category | Limit |
| ---------- | ------- |
| General | 100 req/min |
| Observations | 500 req/min |
| Context savings | 500 req/min |
| Session notify | 500 req/min |
| Session messages | 100 req/min |
| Pi session messages | 4,000 req/min |
| Pi tracking | 4,000 req/min |

`/api/v1/hooks/observed` (feature 009) shares the **Observations** bucket because both endpoints accept hook-fire telemetry whose call rate scales with tool-call volume in active sessions, and a hook chain that fires `PreToolUse` + `PostToolUse` + Quill's own scripts can saturate a stricter limit on a heavy bash-driven turn. The handler accepts Claude, Codex, and Pi, then runs `check_auth` → `check_rate_limit_with_max(obs_rate_limiter, MAX_OBS_REQUESTS)` → validation ([[src-tauri/src/integrations/codex.rs#is_supported_hook_event|the Codex known-event set]] plus Claude StopFailure, ISO-8601 timestamp parse, length caps on `tool_name`/`hook_matcher`/`agent_id`) → background insert before returning `202 Accepted`, preserving the fast-ack contract observed by `src-tauri/codex-integration/scripts/hook-observe.cjs`. The endpoint holds no mutable live registry; accepted root terminal fires become advisory Sessions evidence while transcript activity remains authoritative for reopening.

### Endpoints

The HTTP API exposes 16 endpoints for token ingestion, context savings, learning observations, session indexing, hook telemetry, and Pi extension tracking.

| Method | Route | Purpose |
| -------- | ------- | --------- |
| GET | `/api/v1/health` | Health check |
| POST | `/api/v1/tokens` | Record token usage from hook scripts |
| POST | `/api/v1/context-savings/events` | Store context savings events from hooks and MCP tools |
| POST | `/api/v1/learning/observations` | Store tool-use observations |
| GET | `/api/v1/learning/observations` | Retrieve unanalyzed observations |
| GET | `/api/v1/learning/status` | Learning system status |
| POST | `/api/v1/learning/runs` | Record a learning analysis run |
| GET | `/api/v1/learning/runs` | Retrieve learning run history |
| POST | `/api/v1/learning/rules` | Store discovered behavioral rules |
| POST | `/api/v1/sessions/notify` | Notify of new session JSONL file |
| POST | `/api/v1/sessions/messages` | Ingest session messages for indexing |
| POST | `/api/v1/pi/track` | Ingest versioned Pi lifecycle events |
| GET | `/api/v1/sessions/search` | Full-text search sessions |
| GET | `/api/v1/sessions/context` | Get surrounding messages |
| GET | `/api/v1/sessions/facets` | Get search facets |
| POST | `/api/v1/hooks/observed` | Record observed hook fires from Codex for audit history (Claude side reads from transcripts) |

Each endpoint validates input (length limits, range checks, type validation) before processing. Provider-aware payloads default legacy callers to `claude`, while new Claude and Codex hooks send explicit provider tags for telemetry and session ingestion. Hook-facing observation and session-ingest POSTs acknowledge after validation and finish SQLite/Tantivy work on background blocking tasks so CLI hooks do not wait on local indexing. Local hook scripts treat receipt of response headers as the success boundary and use a short 1.5-second local timeout, which keeps the CLI path tolerant of slow response teardown without waiting on background indexing.

#### Remote session evidence wire

`POST /api/v1/sessions/messages` is an additive, opt-in remote-sync wire.

Older clients omit `custom_type`, `details_json`, `is_error`, and
`result_image_count` and persist NULL tool evidence. A `custom_message` row
carries 10 KiB-bounded content and optional bounded `custom_type`; it indexes
with that role and metadata but creates no runtime event. A flattened tool row
with exactly one `tools_used` name persists object-only 10 KiB `details_json`,
nullable error state, and image count in `tool_actions`; `tool_detail` keeps
its existing payload carve-out while retaining error and image evidence.
Malformed, oversized, ambiguous, or negative row values reject before any
mutation. Non-Pi remote writes remain source-less; Pi retains its existing
host-qualified live source.

These fields are intentionally included only when the user has enabled the
existing remote-sync path. They are additional off-device payload content, so
remote-sync remains the user-controlled opt-in transmission boundary required
by constitution P11; local transcript parsing remains authoritative on the
originating machine. `server::observed_subagent_tests::remote_session_message_evidence_is_bounded_and_durable`
pins the envelope, storage, and old-client behavior.

`/api/v1/pi/track` uses its own 4,000-request sliding window after shared bearer auth, the 1 MiB body bound, the integration-enabled gate, that window, and demo-mode gating. It accepts only transactional protocol-2 lifecycle envelopes, treats reporter/build/capability metadata as descriptive, commits before live mutation, and returns typed `400`, `401`, `409`, `429`, and `503` outcomes. Older protocol-2 providers therefore continue after desktop upgrades without reinstall or reload. Demo mode and bad auth ingest nothing. Pi session files supply model, usage, activity, agent rails, and source-owned response times through persisted reconciliation; `/sessions/messages` no longer receives Pi runtime acceleration and carries no Pi lifecycle disposition; same-process liveness proof rides on hook telemetry instead.

### Maintenance quiesce

[[src-tauri/src/lib.rs#begin_ingest_quiesce]] gives maintenance exclusive access to SQLite while HTTP token ingest returns retriable `503 Service Unavailable` responses and retained-model backfill waits to persist its next mutation.

The gate is process-wide and reader/writer based: maintenance obtains the writer side before setting its visible quiesce flag, while each guarded ingest or backfill mutation obtains a reader permit. A write already admitted completes before maintenance begins; a write that races after admission waits until the lease is released, so the system never drops history because of a transient maintenance lock. The `write_arriving_during_quiesce_lands_after_unquiesce` regression test proves that a blocked write remains absent during the active window and lands once maintenance ends.

[[src-tauri/src/lib.rs#try_begin_ingest_quiesce]] is the non-blocking variant,
and it exists because `begin_ingest_quiesce` is a bare `RwLock::write()`: a
second caller does not fail, it waits unboundedly. With Compact on one button
and Prune on another in the same settings section, a user who clicks both would
get a frozen second command, no feedback, and a doubled quiesce window. The
retention path therefore acquires through `try_write()` and reports a structured
skip. `MAINTENANCE_IN_PROGRESS` is set only on success, so a refused attempt
cannot make the HTTP surface start returning 503s for a lease it does not hold.
`compact_database` deliberately keeps the blocking acquire — the frontend's
shared busy state, not a backend change, is what stops the two from stacking.

#### Maintenance Quiesce Test Specs

These specs prove maintenance excludes writes without turning a transient
database operation into lost ingest history.

##### Deferred Ingest Is Preserved

An ingest write admitted while maintenance owns the writer gate must stay
pending for the entire quiesce window, then execute after the guard releases.

## Database

[[src-tauri/src/storage.rs]] manages a SQLite database with WAL mode and 5-second busy timeout. The largest backend module.

Writes and maintenance use one mutex-protected primary connection. Widget analytics reads instead open disposable read-only connections with the same timeout, allowing WAL concurrency while each multi-statement response retains one deferred snapshot; [[backend#Backend#Database#View Query Reader Connections]] inventories the migrated commands.

### Location

The SQLite database file path varies by operating system.

- Linux: `~/.local/share/com.quilltoolkit.app/usage.db`
- macOS: `~/Library/Application Support/com.quilltoolkit.app/usage.db`

### VACUUM maintenance evidence

The frozen measurement in `specs/013-analytics-query-perf/vacuum-spike.md` records compaction cost and the ingest-quiesce behavior that production maintenance preserves.

### Provider/source index plan evidence

The frozen proof in `specs/014-retention-pruning/eqp-index-drop-proof.md` established that SQLite uses the partial source-owned unique index after a redundant plain provider/source index is removed.

Current regression tests extend that proof across all five transcript analytics tables and the bundled SQLite version. Each source-owned delete must report its `uidx_*_owned` seek and no table scan.

### Redundant provider/source index drop

[[src-tauri/src/storage.rs#ensure_startup_indexes]] drops `idx_session_events_provider_source(provider, source_key)` on every open, because the partial `uidx_se_owned` already serves every statement that index existed for.

The drop lives in a function whose name says "ensure" rather than in a
migration, and that is deliberate: `ensure_startup_indexes` is idempotent, runs
on every open, and never created this index — only migration 30 did, and only
for databases below v30. Putting the drop there needs no schema-version bump
and so cannot cause a `SCHEMA_TOO_NEW` lockout; an older build that reopens the
file simply finds one fewer index. Because the function's name now describes
only half of what it does, the second responsibility is written down on the
function itself.

Correctness rests on `source_key = ?` implying `source_key IS NOT NULL`, which
keeps the partial `uidx_se_owned(provider, source_key, event_key) WHERE
source_key IS NOT NULL` usable for all three source-owned delete sites. That
implication is SQLite-version-dependent, so it was proved by the
[[backend#Backend#Database#Provider/source index plan evidence]] before the drop
shipped and is pinned permanently by the test specs below. Retention drops
exactly this one index and no other — `idx_se_timestamp_chain` is recreated in
the same function precisely because `get_llm_runtime_stats` pins it with
`INDEXED BY`.

#### Provider Source Index Drop Test Specs

These specs keep the drop honest in both directions: the redundant index must
really be gone, and nothing else may go with it or regress to a scan.

##### Redundant Index Gone After Open

A fresh open must leave no `idx_session_events_provider_source` in
`sqlite_master`, while `idx_se_timestamp_chain` survives and the query pinning
it with `INDEXED BY` still prepares.

Reopening the already-dropped database must then be a silent no-op rather than
an error, which is what makes the drop safe to run on every open.

##### Owned Deletes Keep Their Index Seek

All three `(provider, source_key)` `session_events` delete statements must
still report a search through `uidx_se_owned` and never a `SCAN`, so a future
query change cannot silently trade the drop for a full table scan.

### Provider/source index footprint evidence

The frozen measurement in `specs/014-retention-pruning/index-drop-measurement.md` records the storage benefit and maintenance cost of removing a redundant provider/source index.

On the measured 7.55 GB database, the drop took 416 ms, dirtied 471 KiB of WAL, and reclaimed 727 MB after VACUUM. Production keeps the proven index removal; the one-off corpus utility is no longer shipped.

### Retention timing spike

The frozen measurement in `specs/014-retention-pruning/retention-timing-spike.md` supplies the numeric budgets used by the retention delete engine and preflight.

The measurement used the same fixture retained by acceptance tests. Against a
2M-row, 1.29 GB database it swept five chunk sizes and fixed: a
**25,000-row chunk** (the largest whose p95 transaction hold stays under one
second — the visible-progress threshold for a background job, not the
instantaneous-response one), **789 WAL bytes per row**, **11 TEMP bytes per
doomed row**, a **3-chunk** free-space re-check interval, and Counting-phase,
stale-preview and total wall-time budgets at three times the measured value.

Three results shape the engine beyond the constants. `PRAGMA temp_store` is
pinned to `MEMORY`: both settings build the same 7.4 MB doomed-rowid b-tree at
identical wall time, so the only question is whether those bytes land in RSS
or on a temp filesystem the disk preflight may not have measured.
`PRAGMA wal_checkpoint(TRUNCATE)` after each chunk holds post-checkpoint WAL at
**zero bytes** at every chunk size, so WAL really is bounded by one chunk
rather than by the run. And the Counting phase is **6.4%** of the run, which
settles the design question the plan reserved for this spike: the second scan
is cheap enough that `run_retention_maintenance` keeps rescanning under its own
lease instead of `preview_retention` holding the lease across the user's
confirmation dialog.

Two incidental findings are recorded rather than acted on: `tool_actions` does
not table-scan for the doomed set — the planner walks the partial unique index
`uidx_ta_owned` — and `idx_se_timestamp` makes the `session_events` scan 2.37×
*slower* than the `idx_se_timestamp_chain` plan SQLite falls back to without
it, measured against a same-corpus control that cancels page-cache bias.
Full numbers live in `specs/014-retention-pruning/retention-timing-spike.md`.

### Widget query benchmark corpus

Feature 020's frozen evidence records production-scale query timings, planner audits, and corrected rollup volume without keeping corpus tooling in the application crate.

The immutable protocols and results remain in `specs/020-widget-query-perf/timing-measurement.md`. They established the current read-only connection settings, bounded planner analysis, raw/hybrid overview parity, and a conservative 1.856 GB annual model-rollup envelope.

### Database compaction

[[src-tauri/src/lib.rs#compact_database]] exposes user-triggered SQLite compaction with observable progress and a structured, safe skip result.

The command acquires [[src-tauri/src/lib.rs#begin_ingest_quiesce]] before it
checks free disk space and runs [[src-tauri/src/storage.rs#Storage#vacuum_database]]
on a dedicated SQLite connection. Its result reports the before/after database
footprint on success, or a reason with unchanged size when preflight or VACUUM
cannot proceed. It emits `compact-database-progress` for the disk-space and
VACUUM phases, then emits `compact-database-finished` with the structured result
after all successful maintenance and the ingest-quiesce lease are complete.

#### Bounded Query Planner Analysis

Successful manual compaction refreshes SQLite planner statistics without adding startup work or changing retention semantics.

After VACUUM, [[src-tauri/src/storage.rs#Storage#run_bounded_database_analysis]]
opens a dedicated writer, applies `PRAGMA analysis_limit=1000`, runs `ANALYZE`
inside one immediate transaction, requires `sqlite_stat1`, refreshes the
long-lived writer's planner state, then performs a TRUNCATE checkpoint before
the compaction lease can release. Any SQL,
verification, or checkpoint fault propagates with its operation named.

The long-lived writer reloads `sqlite_stat1` and flushes cached prepared
statements before the final checkpoint. View readers are already disposable
and load the new statistics on open. Result caches remain valid because planner
statistics cannot change query semantics. Skipped preflight/VACUUM paths and
retention-triggered compaction do not run ANALYZE.

Frozen planner and timing evidence remains in `specs/020-widget-query-perf/`. Production keeps the verified bounded ANALYZE path without shipping its one-off trace and corpus audit machinery.

#### Database Compaction Test Specs

These specs pin the user-triggered maintenance result contract without needing
an application window or a production-sized database.

##### Completed Footprint Report

A successful preflight followed by VACUUM must report `completed`, preserve an
empty skip reason, and return the actual before/after database footprint.

### Retention pruning

Feature 014's opt-in age window: the user picks a preset, previews, confirms, and Quill deletes source-owned rows older than the cutoff from `tool_actions` and `session_events` only, then compacts. Nothing is scheduled.

This section is the map. Each part is documented where it lives — the durable
grammar in [[backend#Backend#Database#Retention policy primitive]], the
destructive core in [[backend#Backend#Database#Retention delete engine]], the
durability half in [[backend#Backend#Database#Insert-time watermark filtering]],
the push surface in [[backend#Backend#Database#Retention maintenance events]],
the completion step in
[[backend#Backend#Database#Analytics cache invalidation on prune]], the command
boundary in [[backend#Backend#Tauri IPC Commands#Retention policy commands]],
[[backend#Backend#Tauri IPC Commands#Retention preview command]] and
[[backend#Backend#Tauri IPC Commands#Composite retention command]], and the
reader-side honesty treatment in
[[frontend#Frontend#Components#Retention Degradation]].

**The data model is three rows of `settings`, not a table.**
`retention.window_days` (a preset from `{30, 90, 180, 365}`),
`retention.watermark` (a conforming 24-character `Z` timestamp) and
`retention.last_run` (the JSON audit record) are independently absent-able, and
absent on all three is the default state of every database that exists today.
There is no migration and no schema-version bump, which is exactly what makes an
older build's reopen a non-event, and it is why disabling retention *deletes*
`retention.window_days` instead of writing a sentinel — one "never" state, not
two. The 30-day floor is a guarantee rather than a suggestion: `range_to_duration`
caps every range-based reader at 30 days, so a shorter window would silently
starve `get_code_stats`, `get_code_stats_history` and `get_llm_runtime_stats`.

**The watermark is the whole durability argument, and its timing is part of it.**
It only ever moves forward — `max(existing, cutoff)`, applied with the read and
the write inside one transaction — and it reaches the run's cutoff **before the
first chunk transaction opens**, never at the end of the run and never after
VACUUM. Rows deleted at a stricter cutoff must stay deleted even if the process
dies mid-run, so a committed chunk leaves the watermark permanently advanced
through a `"partial"` outcome, a skipped VACUUM or a failed one. The mirror rule
is that a run which skips at the delete-phase preflight must **not** advance it:
nothing was deleted, so suppressing future inserts would take away history the
user never consented to lose.

**Exactly one index is dropped, and it is not a retention index.** Phase 1
removes `idx_session_events_provider_source` and nothing else — see
[[backend#Backend#Database#Redundant provider/source index drop]].
`idx_se_timestamp_chain` is recreated in the same startup function because
`get_llm_runtime_stats` pins it with `INDEXED BY`, and no `idx_se_timestamp` is
added for retention's benefit: the
[[backend#Backend#Database#Retention timing spike]] measured that index making
the `session_events` scan 2.37× slower than the plan SQLite picks without it.

**Three statuses, and `"partial"` is a real one.** A run reports `completed`,
`skipped` or `partial`. `partial` exists rather than `completed` plus an
`interrupted` flag because its whole job is to say what went wrong, so the audit
record refuses to validate a `partial` with no `error_reason`. Compaction
reports separately: a run that removed rows but could not VACUUM is a completed
prune with a skipped compaction, which is the legitimate "rows are gone, bytes
are not back yet" outcome the UI has to state rather than hide.

**Four commands and two events.** `get_retention_policy` and
`set_retention_policy` read and write the window; `preview_retention` counts and
mints the cutoff the user consents to; `run_retention_maintenance` takes that
confirmed cutoff, deletes, compacts, and invalidates the analytics caches.
`retention-maintenance-progress` and `retention-maintenance-finished` are the
only two events, shared by preview and run so the frontend keeps one listener
pair, and no third event enters the IPC surface for cache invalidation — that
reuses `transcript-analytics-updated`.

**Retention has no learning stakeholder, and here is when that expires.**
[[src-tauri/src/learning.rs#analyze_sessions_stream]] builds its session digests
by reading transcript JSONL through
[[src-tauri/src/sessions.rs#extract_messages_from_jsonl]] and never touches
`tool_actions`, so pruning cannot starve rule learning. That is a fact about
today's code, not a design guarantee: **a future learning pipeline that sources
observations from `tool_actions` becomes a retention stakeholder, and this entire
analysis must be redone at that point.**

### Retention fixture

[[src-tauri/src/retention_fixture.rs#build_retention_fixture]] builds the test-only frozen synthetic corpus used by every retention acceptance test.

The builder sets `QUILL_DEMO_MODE` and `QUILL_DATA_DIR` to a fresh temp
directory and creates the database through `Storage::init`, so the schema comes
from real migrations and startup index cleanup. That env block is
process-global, so **every consuming test must be annotated `#[serial]`**. The
overrides remain set afterwards, matching the `init_storage_in` harness, so a
consumer's own `Storage::init()` lands on the same database.

Rows sit in fixed 30-day buckets counted back from an anchor instant, bucket 0
being the most recent. Each bucket carries, per table, a known number of
source-owned conforming rows, a known number of live `source_key IS NULL` rows,
and — for the two retention target tables only — one row per
[[src-tauri/src/retention_fixture.rs#NonConformingShape]]: a `+00:00` offset, a
seconds-precision `Z`, and a 24-character `+0000` form. The three shapes fail
the `length(timestamp) = 24 AND timestamp LIKE '%Z'` guard in different halves,
so a guard implemented with only one half still fails a test. Every row instant
is derived arithmetically from its bucket, table and population, which keeps
per-month counts exact and guarantees no row ever lands on a cutoff produced by
[[src-tauri/src/retention_fixture.rs#RetentionFixturePlan#boundary]]. Consumers
assert against [[src-tauri/src/retention_fixture.rs#RetentionFixturePlan]]
rather than hand-copied literals, so "the run deleted exactly the pre-cutoff
rows and no others" is an exact equality.

#### Retention Fixture Test Specs

These specs pin the corpus contract the whole retention epic depends on: exact
counts, a clean cutoff split, and a schema that really came from `Storage::init`.

##### Exact Per-Month Counts

Every table and population must hold exactly the number of rows the plan
declares, and the three sibling tables must hold no planted non-conformance, so
a later run can be proved to have left them alone without a caveat.

##### Boundary Row Split

For every retained-month count from zero through the full corpus, the owned
conforming rows older than that boundary must equal the plan's own figure —
this is the equality every delete-engine acceptance assertion is built on.

##### Guard Straddling Rows

Live rows must exist on both sides of a cutoff and non-conforming rows must be
present in both target tables, so a filter that leaked into the live path or a
guard missing one half cannot pass unnoticed.

##### Migrated Schema And Reopen

The fixture database must carry both migration-30 indexes and the startup-only
`idx_se_timestamp_chain`, and a fresh `Storage::init()` must reopen the same
database, proving the env-override contract rather than assuming it.

##### Spec Validation

A zero-valued spec field and a per-month row count that would push rows outside
their own bucket must both be rejected with their specific error variants, not
silently produce a corpus whose boundary math no longer holds.

### Retention policy primitive

[[src-tauri/src/retention.rs]] owns everything durable about retention: three rows of the existing `settings` table, their value grammars, the two serialized shapes, cutoff derivation, and the monotonic watermark rule. There is no schema migration and no schema-version bump.

The keys follow the backend-only dotted convention used by other settings.
`retention.window_days` holds the configured window as a
decimal integer; `retention.watermark` holds the insert-time cutoff as a
conforming 24-character timestamp; `retention.last_run` holds the JSON
[[src-tauri/src/retention.rs#RetentionAuditRecord]]. Every row is
independently absent-able, and absent on all three is the default state of every
existing and new database — which is why disabling retention *deletes*
`retention.window_days` rather than writing a literal: there is one "never"
state, not two. Storing these in `settings` rather than in a new table is what
makes an older build's reopen a non-event: it reads the table normally, does not
know the keys, and opens without complaint.

[[src-tauri/src/retention.rs#derive_retention_cutoff]] renders
`now - window_days` as a 24-character millisecond-precision `Z` timestamp, so the
scan, the deletes and the insert filter can all use a plain byte comparison
against stored timestamps. It re-validates the window against
[[src-tauri/src/retention.rs#RETENTION_WINDOW_PRESETS]] because the 30-day floor
is the guarantee that `get_code_stats`, `get_code_stats_history` and
`get_llm_runtime_stats` — all capped at 30 days by `range_to_duration` — can
never ask for pruned data. A window that bypassed that floor at any boundary
would silently revoke the guarantee, so it is rejected on write, on read, and
again here.

[[src-tauri/src/retention.rs#advanced_watermark]] is `max(existing, cutoff)` and
returns a new value rather than mutating one.
[[src-tauri/src/storage.rs#Storage#advance_retention_watermark]] applies it with
the read and the write in a single transaction, so two callers cannot interleave
into a retreat. Monotonicity is the whole durability argument: rows deleted at a
stricter cutoff must stay deleted, so narrowing the configured window later — or
clearing it to never — must never let the watermark move back and resurrect them
on the next reparse.

Reads are tolerant because these rows survive downgrades, hand edits and
interrupted writes, and none of them may be able to block a run. A
`retention.window_days` outside the preset set parses as "never" rather than as
itself; a non-conforming `retention.watermark` is treated as absent so a value
SQLite cannot order never becomes a filter; an unparseable or unknown-schema
`retention.last_run` parses as `None`. All three log at `warn` and none returns
an error. Writes are strict by contrast:
[[src-tauri/src/retention.rs#RetentionAuditRecord#validate]] refuses a
`"partial"` record with no `error_reason`, because the only reason `partial`
exists as a third status — rather than `completed` plus an `interrupted` flag —
is that it says what went wrong.

#### Retention Policy Primitive Test Specs

These specs pin the invariants at the layer that owns them, so a monotonicity or
parsing bug fails here instead of surfacing as a baffling end-to-end failure.

##### Watermark Monotonicity

Advancing to a 90-day cutoff and then calling the advance helper with an earlier
365-day cutoff must not retreat the watermark, and clearing the window to never
must leave it in place — the two ways a resurrection bug would enter.

##### Audit Record Round Trip

A record written through the helper must read back through `get_retention_policy`
with its cutoff, timestamp, status, error reason and per-table counts intact, and
must survive a reopen.

The record's entire purpose is to answer "what happened" long after the toast is
gone, so a field that does not survive the round trip is a field that is not
really there.

##### Corrupted Audit Value

An unparseable `retention.last_run` must read as absent and must not block a
subsequent write, so a truncated or hand-edited value degrades the audit trail
rather than wedging retention.

### Analytics cache invalidation on prune

[[src-tauri/src/lib.rs#invalidate_analytics_after_retention]] is the single step every retention run ends on: it drains all five in-process analytics caches and emits `transcript-analytics-updated` so no reader keeps serving pre-prune counts.

The in-process half exists because a prune is invisible to the cache's own
freshness check. [[backend#Backend#Database#Schema#Model Analytics Evidence#Analytics Cache Primitive]]
validates an entry against max-only high-water markers, and a DELETE never
advances one, so a payload built before the prune still matches the post-prune
database and the 45-second TTL is the only thing that would retire it.
[[src-tauri/src/storage.rs#Storage#clear_analytics_caches]] therefore drops
every entry unconditionally rather than reasoning about which command could
have been affected. Neither `tool_actions` nor `session_events` is a
`CacheTable` today, so the blast radius is currently zero — that is exactly why
the drain is cheap, and why it is written now instead of being left as a trap
for whichever command gets cached next.

The frontend half reuses the event `useCodeStats`, `useBreakdownData`,
`useLlmRuntimeStats` and `useCodeInsights` already listen for, so a prune
revalidates those hooks through the same channel an ingest does and no new
push event enters the IPC surface.

The emitter is a closure rather than a `tauri::AppHandle` so the contract is
provable without an application window;
[[src-tauri/src/lib.rs#emit_retention_analytics_invalidation]] is the closure
the composite command passes. Nothing here returns an error: invalidation runs
after the run's outcome is already decided, and a failed notification must
never turn a completed prune into a failed one.

#### Analytics Cache Invalidation Test Specs

This spec pins the contract at the layer that owns it, so a missed cache or a
missing emission fails here rather than as an unexplained stale count in the UI.

##### All Caches Drained And Event Emitted

With all three caches warmed through their real read paths, the completion path
must leave every one of them empty and must emit exactly
`transcript-analytics-updated`.

A drain that misses one cache and a drain that forgets to notify are the same
defect to a user — a stale count — so both halves are asserted in one test.
Warming through the real commands rather than by hand-inserting entries is what
makes the emptiness assertion mean something.

### Retention maintenance events

[[src-tauri/src/lib.rs#emit_retention_maintenance_progress]] and [[src-tauri/src/lib.rs#emit_retention_maintenance_finished]] are the only writers of the two retention events, so the event names and the phase vocabulary have one definition.

The pair mirrors database compaction deliberately:
[[src-tauri/src/lib.rs#RetentionMaintenanceProgress]] has the same
`{ phase, pct }` shape as `DatabaseCompactionProgress`, so the Settings UI
renders both maintenance paths with one component. The scaffolding ships ahead
of the commands that emit through it because *two* commands do — preview reuses
[[src-tauri/src/lib.rs#RETENTION_MAINTENANCE_PROGRESS_EVENT]] for its counting
phase rather than owning a third event, which is what lets the frontend keep a
single listener pair for "previewing" and "running".

The phase vocabulary is a fixed set — `Counting rows`, `Checking disk space`,
`Removing old rows`, `Compacting database` — and `phase` is typed `&'static str`
so a caller passes a member of that set instead of an ad-hoc string; the phases
a user can observe stay enumerable from one place. Counting is a single
`CREATE TEMP TABLE … AS SELECT` with no natural progress signal, so its `pct`
comes from a wall-clock heartbeat instead of sitting at zero; the delete phase
advances per chunk so a several-hundred-thousand-row run visibly moves.

[[src-tauri/src/lib.rs#emit_retention_maintenance_finished]] is generic over its
payload so the event name could land before the preview and maintenance result
types exist. Both emitters log a failed emit and return: the run has already
happened and its outcome is durable in `retention.last_run`, so a dropped event
must not turn into a failed maintenance run.

### Insert-time watermark filtering

[[src-tauri/src/storage.rs#Storage#replace_transcript_analytics_snapshot]] reads `retention.watermark` inside its own transaction and filters the `session_events` and `tool_actions` insert loops against it. This — not the delete — is what makes a retention run durable.

Resurrection is a normal-path behaviour, not an edge case. The replacement
unconditionally deletes and reinserts a source's whole parse whenever its
mtime, size or content hash changes, so one `--resume` append to a months-old
transcript would restore that source's entire pre-cutoff history, and the
`transcript_analytics_reingest_pending` marker would do it for every retained
source at once. Reading the watermark beside the generation key costs one more
primary-key lookup on a transaction that already reads a `settings` row, and it
turns reconciliation from a threat into an ally: because the replace already
deleted the source's rows, a filtered reinsert also prunes that source's stale
pre-cutoff rows as a side effect.

[[src-tauri/src/retention.rs#retention_insert_verdict]] is the delete guard
inverted in effect: a row is suppressed exactly when
`length(timestamp) = 24 AND timestamp LIKE '%Z' AND timestamp < watermark`
holds — the predicate the delete phase uses. A non-conforming timestamp is
therefore **always inserted**, never suppressed, because it is also never
deleted. The two guards must agree or a row could be suppressed on reinsert
while its original was retained, which is silent data loss with no delete to
account for it. The three outcomes are an enum rather than a boolean so the
pass-through case cannot be collapsed into "not suppressed" by accident.

Scope is deliberately narrow, and only for the retained snapshot writer.
`response_times`, `skill_usages`, `hook_invocations`, and
`session_setting_events` are inserted unfiltered there and keep full history —
they are not retention targets, and
the "All time" Breakdown toggles read two of them.
[[src-tauri/src/storage.rs#Storage#replace_pi_transcript_tool_rows]] shares
the same insert helpers but filters its `skill_usages` rows against the
watermark before calling them, preserving the pre-cutoff suppression Pi's
replacement already had — so `skill_usages` is unfiltered only on the
retained path, never on Pi's. The `transcript_analytics_sources` registry row
is written exactly as an unfiltered replacement writes it, so the source
stays registered and reconcilable; a per-source `retained_through` column is
ruled out because `prune_transcript_analytics_sources_for_root` deletes the
registry row it would live on. Live rows never reach this path at all: every
other insert site (`store_live_session_analytics`, including
`server.rs::persist_remote_session_analytics`) hard-codes `source_key NULL`, and
live rows are excluded from retention.

[[src-tauri/src/storage.rs#RetentionInsertFilterCounts]] rides back on
`TranscriptAnalyticsReplacement::Replaced` and keeps the two figures separate,
because they mean opposite things: suppressed rows are retention working, while
non-conforming pass-throughs are rows retention cannot act on in either
direction. `commit_transcript_snapshot` logs both whenever either is non-zero,
so "suppressed 412, passed 3 non-conforming" appears in the reconciliation log
rather than being inferred from a row count that changed.

#### Insert-Time Watermark Test Specs

These specs pin the durability argument end to end: the filter's blast radius,
its conformance guard, and the two paths through which a pruned row could come
back.

##### Watermark Filters Snapshot Inserts

Under an active watermark, only post-cutoff `session_events` and `tool_actions`
rows may land, while every sibling-table row lands unfiltered and the registry
row is written unchanged.

The siblings are `response_times`, `skill_usages`, `hook_invocations`, and
`session_setting_events`; the registry assertion covers its fingerprint,
nullable session name, status, and generation. Surviving tool rows retain their
nullable error, details, image-count, and duration evidence exactly; suppressed
rows leave none of those columns behind.

This is the blast-radius spec: a filter that reached one table too far would
silently delete history retention never promised to touch, and one that skipped
the registry row would strand the source outside reconciliation.

##### Pi Replacement Filters Both Owned Tables

Under the same active watermark, `replace_pi_transcript_tool_rows` must
suppress pre-cutoff rows in both `tool_actions` and `skill_usages`, unlike the
retained snapshot writer's unfiltered `skill_usages` insert.

Pi's replacement shares the snapshot writer's insert helpers but filters its
`skill_usages` rows at the call site before handing them to the shared helper,
so this spec pins the one place that suppression could silently regress to
unfiltered.

##### Conformance Guard Pass-Through

Non-conforming pre-cutoff rows must all land, only conforming pre-cutoff rows may
be suppressed, and the replacement summary must report the suppressed and
non-conforming counts separately.

The three planted shapes fail the guard in different halves — a `+00:00` offset,
a seconds-precision `Z`, and a 24-character `+0000` form — so a guard written
with only one half still fails here.

##### Changed Source Does Not Resurrect

After a prune, changing a source's fingerprint and re-driving reconciliation must
not return the pruned rows, and the post-cutoff rows must be present exactly
once.

This is the normal path — an appended transcript — and the reason the watermark
exists rather than a one-off delete.

##### Forced Reparse Does Not Resurrect

Setting `transcript_analytics_reingest_pending` and running startup
reconciliation must produce the same result, because that marker bypasses every
freshness short-circuit and reparses each retained source in full.

It is the widest resurrection window in the system, so it gets its own spec
rather than being assumed to follow from the changed-source case.

##### Live Rows Ignore The Watermark

`store_live_session_analytics` must insert its `source_key IS NULL` rows on both
sides of the cutoff, and every one must land.

Live rows are outside retention's scope by design, so a watermark leaking into
either live path would delete data the user was never asked about.

### tool_detail payload carve-out

The same `tool_actions` insert loop binds NULL for `full_input`, `full_output`,
and migration-48 `details_json` whenever the row's category is
[[src-tauri/src/storage.rs#TOOL_DETAIL_CATEGORY]]. This is retention's second
footprint lever: bytes no reader ever asks for, dropped at the bind.

The grep behind the original payloads is closed. The only SQL readers of `full_input` or `full_output` are
`get_code_stats`, `get_code_stats_history` and `get_batch_session_code_stats`,
and all three are gated on `category = 'code_change'`; the Tantivy
`tool_details` field is built from `action.summary`, not from these columns; the
MCP server never selects from `tool_actions` at all; and no frontend file
references either name. A `tool_detail` row therefore carries up to 10KB of
`full_input` plus 10KB of `full_output` that nothing in the product reads back.

The row itself stays. `get_session_breakdown` scans and `COUNT(*)`
`tool_actions` with **no** category filter, so dropping `tool_detail` rows
would deflate per-agent tool-call counts. Omitting the three payload columns keeps every
row-shaped invariant — row count, `action_key` uniqueness, `agent_id`,
`message_id`, timestamps, and nullable error/image/duration evidence — and costs only the dead bytes.

Scope is the SQL bind and nothing else. `ToolAction.full_input` must keep being
populated by the parser, because
`sessions.rs::extract_skill_accesses_from_tool_action` reads it **in memory**
for `Read`, `exec_command` and `Skill` — all three of which classify as
`tool_detail` — while building `skill_usages`, a table retention never prunes.
That reader consumes the parsed action, never the table, so it is unaffected by
what the bind writes. `code_change` keeps its payloads because the code-stats
queries re-parse them for legacy rows, and `command` — the largest bucket — is
deliberately left alone; this decision does not widen to it.

The policy is forward-only. Existing rows keep their payloads and are never
retroactively NULLed: `full_input IS NOT NULL` is load-bearing in all three
code-stats queries, which read the column as a non-optional string.

#### Tool Detail Payload Test Specs

This spec pins the carve-out's two halves, since neither is visible in a row
count: the three payloads that must vanish and the row plus non-payload evidence
that must not.

##### Tool Detail Rows Land Without Payloads

A `tool_detail` row remains present while its three payload columns read back NULL.

Given one `tool_detail`, one `code_change` and one `command` row that all carry
payloads, the other two keep their values. `is_error`, `result_image_count`, and
`duration_ms` remain bound on every category.

The row's presence is asserted alongside the NULLs because dropping the row
would also satisfy a NULL-only check, and the category-agnostic subagent
readers depend on it existing. `storage::tests::tool_detail_rows_store_no_payload_while_siblings_keep_theirs` reads all seven fields back, pinning NULL payloads and retained `is_error`/`result_image_count` evidence.

### Retention delete engine

[[src-tauri/src/retention_engine.rs#run_retention_delete_phase]] runs retention's bounded, audit-backed destructive phase.

It uses a dedicated connection, one-pass scan, optional pre-delete JSONL
archive, disk preflight, and chunked delete with a monotonic watermark. Model
observations use normalized integer timestamps against the confirmed cutoff.

It owns no policy — the grammars, the cutoff and the monotonic rule live in the
[[backend#Backend#Database#Retention policy primitive]] — and no UI. Every
numeric constant it uses comes from the
[[backend#Backend#Database#Retention timing spike]]; none was chosen here.

#### Why a dedicated connection

[[src-tauri/src/retention_engine.rs#open_maintenance_connection]] opens the database itself rather than borrowing `Storage`'s primary connection, and pins `PRAGMA temp_store = MEMORY`.

The primary connection is a single process-wide mutex, so a scan-and-delete on
it would block every read IPC — the always-on-top widget included — for the whole
run. On its own WAL connection readers keep reading, and only writes are gated,
by the quiesce lease the caller already holds. `temp_store` is pinned rather than
inherited because the spike measured the same doomed-rowid b-tree under both
settings at identical wall time: the only question is whether those bytes land in
RSS or on a temp filesystem the disk preflight may never have measured, and under
10 MB of RSS is the cheaper answer for a desktop app.

The connection owns both `retention_doomed_*` `TEMP TABLE`s and is dropped before
[[src-tauri/src/retention_engine.rs#run_retention_delete_phase]] returns, because
`vacuum_database` rebuilds the whole file on its own connection and does not
tolerate another one holding schema-visible temp state.

#### The doomed-rowid scan

[[src-tauri/src/retention_engine.rs#scan_doomed_rows]] materializes all three target tables' doomed rowids in one pass each, counts the rows the conformance guard kept, and drives a wall-clock heartbeat while it runs.

`tool_actions` has no index leading with `timestamp`, so a per-chunk
`WHERE timestamp < ?` would rescan the table on every chunk. The single pass
yields the exact preview count for free, makes every chunk a rowid seek, and
freezes the delete set so the result reported is the set that was previewed.

Its two guards are both load-bearing. `source_key IS NOT NULL` excludes live rows,
which no retention path may ever touch. `length(timestamp) = 24 AND timestamp
LIKE '%Z'` excludes timestamps that are not byte-comparable — a `+00:00` form's
`+` sorts before `.` and would mis-compare at the boundary. That second guard is
the delete side of a symmetry with the insert-time filter: a row this scan
refuses to delete is a row the filter must refuse to suppress, or a row could be
dropped on reinsert with no delete to account for it. Guard-failing pre-cutoff
rows are counted and reported as `skipped_nonconforming` instead, a *report*
computed by a byte comparison the guard has already declared unreliable — no row
is ever removed on its basis.

The scan is one opaque `CREATE TEMP TABLE … AS SELECT` that emits no rows and
runs for most of a second on a production corpus, so
[[src-tauri/src/retention_engine.rs#install_scan_heartbeat]] registers a rusqlite
`progress_handler` and nudges the percentage on wall time. It never returns
`true` — that would abort the scan — and never climbs past a ceiling short of
100, because a liveness signal that claims completion it cannot observe is worse
than none. The handler is uninstalled before the delete phase, which has real
per-chunk progress. This is the reason the crate enables rusqlite's `hooks`
feature.

#### Archive before deletion

[[src-tauri/src/retention_engine.rs#write_retention_archive]] streams a complete JSONL sidecar under the same quiesce lease and maintenance connection, then atomically publishes it before any delete transaction opens.

The manifest records schema version, cutoff, window, deletion-candidate counts
and non-conforming counts for all three target tables. Each following line
names its source table, classification and full SQLite row, including `rowid`,
so the sidecar preserves every field instead of projecting an analytics view.
Transcript rows use the preview's source-owned byte-order partition, including
non-conforming rows it reports but keeps. Model observations use the preview's
normalized `observed_at_ms` predicate and are deletion candidates.

The writer checks its per-table totals against the scan before publishing,
flushes and syncs a private temporary file, and uses a no-clobber atomic persist
under `retention-archives/` beside `usage.db`. Any write, serialization, count,
sync or publish failure becomes a structured skip with no watermark advance and
no deleted row. The delete preflight runs after a successful archive so the
sidecar's disk consumption is included in the free-space decision; a refusal
keeps the completed archive and reports its path.

#### The chunk boundary is a value

[[src-tauri/src/retention_engine.rs#drain_target]] materializes one `:max` rowid per chunk transaction and drives both the target delete and the bookkeeping delete from it, then checkpoints the WAL after the commit.

Two independent unordered `SELECT … LIMIT` scans over the same temp table carry
no guarantee of agreeing on row order, so a single scalar boundary is what makes
divergence impossible: no doomed rowid leaves the temp table without its row
being deleted, and no row is deleted that the temp table still claims. The bound
also keeps each `DELETE` a bounded rowid range rather than a full `IN`-subquery
materialization. `DELETE … LIMIT` is not an option at all —
`SQLITE_ENABLE_UPDATE_DELETE_LIMIT` is not compiled into the vendored build.

Each chunk is its own transaction, so an interrupted run leaves committed chunks
committed and no partial row written; the next run simply recomputes its doomed
set. Deleting one row rewrites its entry in every surviving index, so WAL churn
is index-dominated — `PRAGMA wal_checkpoint(TRUNCATE)` after each commit bounds
WAL by one chunk rather than by the run, measured at zero post-checkpoint bytes
at every swept chunk size.

Before the watermark moves, the engine verifies that every affected model group
and finalized runtime source equals its hourly refold. Missing or divergent
coverage refuses the whole prune. Before each chunk deletes detail rows,
[[src-tauri/src/retention_engine.rs#drain_target]] promotes covered hourly rows
to `raw_pruned=1`, clamps the runtime bookmark, and upserts transcript daily
counters into [[backend#Database#Schema#Retention aggregates]] inside the same
SQLite transaction. A committed prune therefore leaves hourly authority plus a
compact session/code-stat view; runtime reads consume only the hourly side, so
daily event counters cannot double-count runtime. A failed chunk leaves raw,
rollups, bookmark, and daily aggregate unchanged. Live rows and a partial or
unrealized trailing runtime turn remain outside the doomed set; a fully doomed
turn is sealed into `runtime_turns` first.

#### Preflight, and what it is not

[[src-tauri/src/retention_engine.rs#preflight_delete_phase]] requires free disk for one chunk's WAL plus both doomed-rowid temp tables, doubled. Failing it is a skip with a reason, not an error, and it removes no rows and leaves the watermark alone.

This is emphatically **not** the VACUUM preflight and does not subsume it: VACUUM
needs twice the whole file, while the delete phase needs tens of megabytes. A
database can comfortably pass this and fail that, which is the legitimate "rows
removed, bytes not yet reclaimed" outcome the composite command reports as a
completed run with a skipped compaction.
[[src-tauri/src/retention_engine.rs#RetentionDeleteBudget#estimate]] keeps the
TEMP term in the *disk* requirement even though `temp_store` is `MEMORY` and
those bytes are really RSS: at 11.05 B per doomed row the term is a rounding
error beside the WAL term, and carrying it keeps the requirement correct if the
pinned `temp_store` is ever revisited.

A preflight that passed at chunk 0 says nothing about chunk 400, so the loop
re-checks free space every [[src-tauri/src/retention_engine.rs#RETENTION_FREE_SPACE_RECHECK_CHUNKS]]
chunks — a 3.16 µs `statvfs` against a mean chunk hold of 417.7 ms. On failure
the run does not panic and does not continue: it stops at the last committed
chunk and reports `Partial` with the reason.

#### Watermark advance and the audit write

The watermark reaches the run's cutoff **before the first chunk transaction opens**, and the audit record is written on the completed, partial *and* skipped paths.

Advancing it there rather than at the end of the run is what makes an interrupted
destructive run durable: the rows are gone, and a later reparse must not restore
them. It cannot move *inside* the chunk transaction, because the watermark rides
[[src-tauri/src/storage.rs#Storage#advance_retention_watermark]] on the primary
connection, WAL permits exactly one writer, and a primary-connection write issued
while the maintenance connection holds an `IMMEDIATE` transaction would deadlock
the run against itself until `busy_timeout` expired. Advancing just before the
commit rather than just after also closes the only window in which rows could be
gone while the watermark still permitted their reinsertion.

The mirror rule is that a run which **skips at the preflight** must not advance
it: nothing was deleted, so advancing would suppress inserts the user never
consented to lose. Once a chunk commits the watermark stays where it is
regardless of what happens next — a partial run, a skipped VACUUM, a failed one.

The audit record's `bytes_after` equals `bytes_before` here, which is not a
placeholder but the truth: deletes free no filesystem bytes, and only the VACUUM
that may follow changes the file's size. Writing it on the error path too is the
point — a run the user cannot account for afterwards is the failure the record
exists to prevent, and the record must survive a process that never reaches
compaction.

#### Retention Delete Engine Test Specs

These specs pin the destructive invariants: exact deletions, a database that is
consistent at every interruption point, and a watermark that moves exactly when
it should and never when it should not.

##### Chunk Correctness And Idempotency

A chunk size smaller than the doomed set must delete exactly the planned rows and
no others, and drain each `retention_doomed_*` table in lockstep with its target
under the shared `:max` bound.

A row whose timestamp equals the cutoff must be retained — the predicate is
strict `<` — and all three sibling tables must be untouched. An immediate re-run
must then delete nothing and report a skip with a structured reason, because a
second prune that quietly redid work would mean the first one had not finished.

##### Interrupted Run Stays Consistent

Stopping between chunks must leave every committed chunk deleted and no partial
row behind, and the next run must finish the job with no special handling — it
rescans, finds what is left, and drains it.

##### Watermark Advances At First Chunk

Stopping after the first chunk must leave `retention.watermark` already equal to
the run's cutoff, with every removed row strictly older than that value, so an
insert filter honouring the watermark cannot resurrect them.

##### Preflight Skip Leaves The Watermark

A failing delete-phase disk check must remove no row and leave the stored
watermark byte-identical, because advancing it with nothing deleted is
consent-free insert suppression — the one failure mode this design must not have.

##### Mid Run Failure Reports Partial

A free-space re-check that fails after some chunks have committed must stop
cleanly with `partial`, a populated `error_reason`, an empty skip `reason`, and
deleted counts matching what actually committed.

The audit record must be persisted on that error path with unchanged before/after
bytes, and the watermark, advanced at the first chunk, must still be advanced.

##### Non Conforming Rows Retained

Owned pre-cutoff rows whose timestamps fail the conformance guard must survive
the run and be reported in the result and the audit record, so a guard that
silently discarded them could not pass.

##### Delete And Vacuum Budgets Are Distinct

The delete budget must be satisfiable at a free-space figure the VACUUM 2× budget
rejects, proving the two checks are genuinely separate rather than one check
spelled twice.

Running at exactly that figure must complete with rows deleted and before/after
bytes unchanged — the "rows removed, bytes not yet reclaimed" outcome.

##### Live Rows Are Never Doomed

`source_key IS NULL` rows on both sides of the cutoff must be absent from the
scan's doomed set and present in full after the run, which is the delete-side
half of the live-rows invariant.

### View Query Reader Connections

Widget analytics reads use independent, disposable SQLite connections so read IPC does not serialize on the ingest writer mutex.

[[src-tauri/src/storage.rs#Storage#open_view_reader]] opens the resolved database path with `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX`, intentionally omitting URI interpretation, and retains the established 5-second busy timeout plus WAL-compatible transient-memory pragmas. Each reader closes after one response so WAL checkpoints and compaction are not starved.

The migrated view slice is [[src-tauri/src/storage.rs#Storage#get_context_savings_analytics]], [[src-tauri/src/storage.rs#Storage#get_token_history]], [[src-tauri/src/storage.rs#Storage#get_host_breakdown]], [[src-tauri/src/storage.rs#Storage#get_project_breakdown]], [[src-tauri/src/storage.rs#Storage#get_skill_breakdown]], [[src-tauri/src/storage.rs#Storage#get_hook_breakdown]], [[src-tauri/src/storage.rs#Storage#get_session_breakdown]], [[src-tauri/src/storage.rs#Storage#get_code_stats]], [[src-tauri/src/storage.rs#Storage#get_code_stats_history]], and [[src-tauri/src/storage.rs#Storage#get_llm_runtime_stats]]. Models aggregate, overview, history, and session reads use the same helper.

Multi-statement reads run in deferred transactions, giving one response a stable WAL snapshot while ingest commits concurrently. Cache probes and cache misses share that snapshot. SQL rows are fully materialized before parsing, project merging, downsampling, runtime turn walking, or history bucketing begins, shortening reader lifetime as well as removing writer-mutex contention.

[[view-reader-tests#View Reader Contention Tests]] pins the five-second slow-reader acceptance boundary under fast view queries and concurrent ingest.

Code-stat readers keep that close-before-shaping boundary while avoiding payload
allocation for migrated rows: SQL conditionally projects `full_input` only when
either stored line counter is NULL. On the frozen feature-020 corpus, the 30-day
history path measured 88.407 ms p95 across six release-harness samples against
its 300 ms budget; the protocol and integrity record live in
`specs/020-widget-query-perf/timing-measurement.md`.

### Schema

The database schema is versioned through migration 51 and includes usage, token, model analytics, context savings, learning, rule governance, session indexing, memory optimizer, code, runtime, retention aggregates, and metadata tables.

#### Usage Tracking

Tables for recording and aggregating provider-aware live usage bucket utilization over time.

- **usage_snapshots** — Raw live usage snapshots keyed by provider plus bucket key, with nullable source and account identity for CPA-managed credentials.
- **usage_hourly** — Hourly aggregates keyed by provider plus bucket key (avg/max/min utilization, sample_count). Unique on (hour, provider, bucket_key).

Live usage ingestion stores native and CPA-sourced buckets in the same tables. Migration 36 adds nullable `source`, `account_id`, and `account_label` columns; legacy NULL sources read as direct. Native cache reads exclude CPA rows, while CPA reads use provider, account, and bucket identity. CPA bucket keys use `cpa/{account}/{window}`, preserving hourly uniqueness and enabling complete CPA deletion from snapshots and aggregates.

Codex `rate_limits.resets_at` values are normalized from transcript epoch timestamps into RFC3339 strings before storage so the live pane can show the same reset countdown semantics as Claude. Migration 14 backfills older Claude-only rows by deriving stable bucket keys from legacy labels, and startup creates provider-only indexes after migrations so older databases can still boot before those columns exist. The generic `settings` table also stores Claude live-usage fetch metadata such as the last attempted poll time, any active 429 cooldown, and the configured indicator primary-provider preference used by the tray and indicator window.

The startup path restores recent live buckets from `usage_snapshots` through [[src-tauri/src/storage.rs#Storage#get_latest_usage_buckets]]. That lookup now uses a grouped latest-timestamp join instead of a correlated subquery because the older form could take tens of seconds once `usage_snapshots` grew large, which left the live pane stuck on `Loading…` during app startup. It returns only the keys stored at the provider's newest snapshot timestamp: every bucket of one fetch shares that timestamp, so an older key is a window the provider stopped reporting (the per-model weekly keys Anthropic moved into `limits[]`, or the `five_hour` window a verified Claude Ultra account no longer has) and must not resurface as a live tile.

##### Usage Snapshot Source Test Specs

Migration and persistence tests protect the source boundary between native and CPA usage data.

###### Migration 36 Account Dimension

Migration 36 must preserve legacy snapshots as direct usage, reopen idempotently, isolate CPA cache reads, and purge CPA rows from raw and hourly storage without deleting native rows.

The legacy fixture row is stamped relative to the test clock, because a production `Storage::init` runs the 30-day usage retention sweep after migrating and a fixed date would eventually age out of that window before the migration was measured.

#### Token Tracking

Tables for recording per-session token consumption and hourly host-level aggregates with provider provenance.

- **token_snapshots** — Raw token usage per provider/session (provider, session_id, hostname, timestamp, input/output/cache tokens, cwd, observation kind). Migration 48 adds `observation_kind IN ('turn','summary')` with legacy/default rows fixed to `turn`. Indexed on provider-aware timestamp, session, and cwd paths.
- **token_hourly** — Hourly aggregates per provider/host (total tokens, turn_count). Summary tokens enter totals while only `turn` snapshots increment `turn_count`. Unique on (hour, hostname, provider).
- Analytics session history, compact token stats, and delete-session cleanup all treat sessions as `(provider, session_id)` pairs so Claude and Codex ids cannot collide.

Migration 20 added `is_sidechain`, `agent_id`, and `parent_uuid` to `token_snapshots` for provider-agnostic sub-agent attribution; the [[backend#Tauri IPC Commands#Usage and Token Commands (17)]] `get_session_breakdown` rollup aggregates across all sidechain rows by `session_id` so a sub-agent's tokens count toward its parent session row. Hook-reported snapshots written before migration 20 stay tagged `is_sidechain=0` (a future CLI repair utility is documented as a TODO in [[src-tauri/src/storage.rs]]).

Pushed Pi usage writes `turn` snapshots for known lifecycle origins, gated once by model-observation event UUID. Retained Pi reconciliation also writes assistant and summary snapshots under one canonical source replacement; summary rows contribute spend to token history, provider totals, and cleanup aggregates but never fabricate turns in token stats or host/project breakdowns.

#### Model Analytics Evidence

Migration 28 stores replayable transcript evidence and source ownership for provider-qualified model analytics without a model catalog.

The source lifecycle and graph-resolution path is documented in [[data-flow#Model Observation Reconciliation]].

- **model_usage_observations** — Normalized turn, token, and summary facts with exact raw model identity, a nullable indexed `derived_model_id` attribution column, nullable token dimensions, resolved session/chain ownership, and source-local ordering. Pi assistant rows store the validated upstream `provider/model`, nullable reasoning tokens, normalized-or-bounded stop reason, and measured error presence. Pi `compaction` and `branch_summary` rows use stable `pi_summary_v1` source identity, direct token evidence, nullable compaction `tokens_before`, and missing model evidence unless the entry explicitly supplies a valid provider/model pair; reasoning stays an informational dimension and is never added to token or cost totals. Migration 43 adds nullable Pi event UUID and native input/output/cache-read/cache-write/total cost fields plus a Pi-only partial unique event index. Migration 48 transactionally rebuilds the table to extend `observation_kind` to `turn`/`token`/`summary`, preserves every row and named index, and adds nullable `reasoning_tokens`, `stop_reason`, `had_error`, `tokens_before`, and `reasoning_duration_ms`.
- **model_observation_sources** — Retained source inventory, fingerprints, activity bounds, display-only agent nickname, reconciliation status, and durable deletion suppression.
- **model_backfill_state** — Singleton progress and completeness state used to distinguish final empty claims from provisional recovered data.

Backfill lifecycle writes are transactional and state-guarded. Interrupted and explicit retry initialization advance the inventory generation, clear only run-local counters, and preserve evidence; pending work alone can become running. Root outcomes precede an explicit source-total publication marker, which distinguishes an authoritative empty inventory from work not yet inventoried. Batch counters cannot exceed remaining work, and only a failure-free resolved inventory with at least one configured root and a published source total can finish complete. Partial and failed states persist inventory completeness independently, so unreadable sources and unreadable roots remain distinguishable. Persisted diagnostics use the bounded `ModelBackfillDiagnostic` value rather than raw filesystem errors.

[[src-tauri/src/model_usage.rs#run_retained_model_history_backfill]] owns one retained-history pass under the shared process permit. It inventories each provider root off the async executor and commits its cumulative outcome before starting the next, then prepares stable generation-owned work before publishing the plan's validated source total. Bounded source batches commit and record progress between yields, source failures retain last-good rows, and only completed root proofs prune child rows before parents. Terminal `partial` versus `failed` reflects useful committed work, while inventory completeness depends only on resolved roots and attempted discovered sources.

Retention deletes source-owned model observations older than its confirmed cutoff, including active host-qualified Pi detail. The owner stays active and registered, while every later Pi usage insert checks the durable watermark before restoring raw evidence. Each source inventory row survives so reconciliation, revision detection, and cursor progress remain valid. [[src-tauri/src/storage.rs#Storage#replace_model_source]] re-reads the same watermark in its replacement transaction and filters pre-cutoff `observed_at_ms` rows before inserting. `usage_snapshots` and `token_snapshots` remain outside this policy because their bounded cleanup lifecycles are independent.

[[src-tauri/src/lib.rs#run]] resets an interrupted running pass to a fresh `startup_resume` generation after storage initialization and reserves one nonblocking worker for migration-pending or resumed work. The reservation waits for live reconciliation to release the shared process permit instead of discarding historical work.

Migration 29 adds the `derived_model_id` column plus its index and re-arms `model_backfill_state` to pending under a bumped generation with a `migration` trigger, so existing installs re-attribute retained evidence on the next startup pass. Because attribution is computed only during parsing, the migration also nulls `mtime_ns` and `content_sha256` on active `ok` sources so [[src-tauri/src/storage.rs#classify_model_source_change]] cannot short-circuit them to fast/content-unchanged; the re-armed pass therefore genuinely re-parses pre-upgrade transcripts and stamps `derived_model_id` instead of leaving it null forever. [[src-tauri/src/model_usage.rs#apply_carry_forward_attribution]] stamps every parsed observation with its chain's running model — the last non-null, non-`<synthetic>` raw turn id; synthetic turns never update the running model, and rows before any model evidence stay null — while `raw_model_id` remains untouched replayable evidence. Overview, session paging, and session detail key attribution on `derived_model_id`; segment and switch semantics stay on raw turn evidence.

Attributed coverage uses one token-bearing observation population: rows with derived attribution form the numerator, and rows still null after carry-forward form the unattributed remainder. A zero-token denominator stays unavailable. Tokenless turns still contribute model, session, first/last-seen, primary-model, and switch evidence.

Codex `turn_context.payload.model` is retained as tokenless per-turn evidence by the model adapter, not Session Search. Live agent model resolution uses it only when an unresolved Codex agent exactly matches a retained child `chain_id` under the same provider and analytics root; missing exact matches stay unknown.

The overview and paged-session commands each open a short-lived read-only connection through [[src-tauri/src/storage.rs#Storage#open_view_reader]] and start their deferred transaction there, so neither waits on the primary storage mutex or serializes behind ingestion writes. The reader uses `SQLITE_OPEN_READ_ONLY`, in-memory temp storage, mmap, and a larger cache; it omits `query_only` because the overview needs temp tables.

##### Analytics Cache Primitive

The in-process analytics cache shares typed results only while every source table still has the version observed at insertion.

[[src-tauri/src/storage.rs#CacheKey]] identifies command-specific request dimensions and a 30-second wall-clock bucket so sliding windows naturally expire at a bucket boundary. [[src-tauri/src/storage.rs#get_or_compute]] checks the 45-second TTL and a [[src-tauri/src/storage.rs#TableVersions]] fingerprint made from indexed high-water markers. Model overview also fingerprints `rollup_meta.rollup_generation`; bucket and context commands keep their own probes. Every access evicts entries older than 45 seconds before probing, including failed-probe paths. Insertion retains at most 64 request variants per typed cache, evicting the oldest inserted variant when needed. A failed probe bypasses the cache and computes fresh. Each [[src-tauri/src/storage.rs#Storage]] owns its typed caches.

[[src-tauri/src/storage.rs#Storage#get_model_usage_overview]] serves the Models-page and Usage-chart overview from one read-only deferred-transaction snapshot as a [[src-tauri/src/models.rs#ModelUsageOverviewResponse]]. During rollup build it preserves the established raw temp-table path. After completion, `scoped_overview` contains aggregate-grain closed UTC hours plus raw leading/current-hour rows, so it never rematerializes the full closed observation range; provider filtering remains sargable. The response carries range totals with input/output/cache dimensions, a `summary_usage` bucket (count and token total of unattributed summary-kind observations, read from raw rows in both rollup modes because hourly rows cannot split token amounts by kind — summaries whose raw rows were retention-pruned stay in totals but leave the bucket), per-model reach rows, a running-now entry per provider, fixed-bucket per-model session and token activity, model-less token activity by CLI provider, project × model session data, model combinations, and parent-versus-subagent token totals. The Usage view re-groups those token buckets by recorded CLI, Pi upstream prefix, or exact provider-qualified model without changing the total. Exact facet routing and non-decomposable exceptions are inventoried in [[backend#Backend#Database#Schema#Hourly Analytics Rollups]].

[[src-tauri/src/storage.rs#Storage#get_model_sessions]] pages sessions for one exact provider-qualified raw model without a catalog. Its checksummed opaque cursor fixes the half-open range, records the persisted model-data revision, and seeks by last activity descending, then binary provider/session identity ascending. Observation replacement, source pruning/failure visibility, deletion suppression, and model cwd changes advance that revision in their own commit; a later page rejects a stale cursor instead of mixing totals with unreachable rows. Each page derives selected-model usage, latest project/host context, range-scoped primary model, distinct models, independent chains, and turn-only within-chain switches from unsuppressed evidence.

[[src-tauri/src/storage.rs#Storage#get_session_model_history]] reads one provider/session over the same half-open range and unsuppressed source ownership. It returns coverage totals from every token-bearing observation, but only ordered turns create segments: repeated models compress, null-model turns compress into gaps and reset adjacency, and token/summary rows neither create segments nor reset switches. Parent and subagent chain metadata must remain consistent, chains order parent first then first activity and binary chain ID, segment endpoints are the inclusive first/last turn timestamps, and primary-model ties use attributed tokens, turn count, then binary provider/raw ID. A session with no retained in-range observations returns a distinct storage-level not-found outcome for stale-row IPC handling.

Existing session, project, and host deletion transactions select model evidence through retained source ownership, delete observation children first, and leave each matching source suppressed at its last committed content hash. Session deletion matches the provider-qualified analytics/root session so parent and subagent sources are removed together. Project deletion selects a source when its retained `cwd` or any child observation `cwd` matches, then deletes every child of that source to preserve atomic replacement. Unchanged retries remain suppressed; only an atomic changed-content replacement restores evidence. Project rename updates exact-matching source and observation `cwd` fields independently in one transaction, preserving per-record cwd differences. Tauri wrappers perform snapshot reads and mutations off the async command worker, then emit `model-analytics-updated` only after commit. Model evidence has no independent TTL and is not coupled to token-hourly cleanup.

#### Model Analytics Test Specs

Behavior specs for the model-analytics parse and query paths, each covered by exactly one `// @lat:` reference at its representative test.

These unit specs exercise the current working-tree parsers and storage queries directly, without a live Tauri app. They complement the lifecycle prose above by pinning the exact edge-case counters, reconstructed token numbers, and suppression exclusions that the reconciliation and read paths must preserve.

##### Claude Transcript Adapter Edge Cases

[[src-tauri/src/model_usage.rs#parse_claude_model_usage_jsonl]] never lets one bad record abort a source; each edge case degrades to a counter or a null field instead.

Covers a truncated final line that preserves prior observations, sidechain turns missing an agent id, negative epoch timestamps, missing or non-string `type`, invalid token dimensions that still emit an unavailable-token observation, and model-id whitespace trimming where blank or missing ids stay null with no `unknown` synthesis.

##### Codex Cumulative Delta Reconstruction

[[src-tauri/src/model_usage.rs#parse_codex_model_usage_jsonl]] rebuilds per-turn deltas from cumulative `token_count` totals without underflowing or inventing identity.

Asserts exact input and cache-read decomposition across three monotonic turns, a decreasing counter that resets its baseline and emits the reset diagnostic, a trailing `session_meta` that still attributes earlier records under the two-pass invariant, and `turn_context` model evidence kept separate from token-only deltas.

##### Model Source Nickname Persistence

Codex agent nicknames persist as nullable source display metadata without changing source identity.

Replacing one `(provider, source_key)` row with a new nickname updates that label in place and leaves exactly one source row; nickname never joins any observation or source key.

##### Usage Graph Dimensions

The Usage graph must preserve every model-evidence token while it groups by CLI, upstream provider, or exact model.

A Pi fixture with two `cliproxyapi/*` models, a direct Codex model, and model-less Pi activity verifies dimensions, buckets, footer fields, and the invariant that plotted plus unattributed token buckets equal the overview total.

##### Model Sessions Cursor Codec

[[src-tauri/src/storage.rs#encode_model_sessions_cursor]] and its decoder round-trip every cursor field and reject tampered cursors.

A flipped checksum nibble and a truncated envelope both decode to an [[src-tauri/src/storage.rs#ModelSessionsQueryError]] invalid-cursor error rather than a mismatched or partial page.

##### Model Hourly Ingest Fold Exactness

The model replacement transaction must leave its unpruned hourly rollup exactly equal to a raw source group-by and must roll every fold mutation back on failure.

Seeded observations span UTC hours, model identities, missing and invalid attribution, explicit zeroes, and absent token dimensions. Replacement refolds rather than doubles counts and advances `rollup_generation` once. Forced metadata failure and SQLite integer overflow both roll raw rows, rollups, source metadata, and generation back atomically.

##### Model Hourly Ingest Fold Burst Budget

The model ingest fold must add no more than 10% p95 latency to representative burst-shaped source replacement batches.

The ignored release-mode benchmark times 25 replacements of one 6,000-row batch with production folding against the same transaction with only folding disabled. Parsing, fingerprinting, initialization, and warm-up remain outside the measured region.

##### Cache Probe Cross-Connection and Cost Spike

The model cache probe records an absolute high-water timestamp, so it observes
commits from independent SQLite connections without a connection-local counter.

The normal test proves an independent writer's committed insert changes the
probe. The ignored 250,000-row diagnostic measures both count-plus-max and
max-only probes against a representative guarded aggregate. Count-plus-max
exceeds the 5% budget, so the selected max-only probe must remain below it;
deletes are bounded by the cache TTL.

##### Rollup Generation Cache Invalidation

Rollup-dependent cache fingerprints must change when an existing hourly row is updated without advancing any raw-table or rollup-row maximum.

The regression warms a model cache entry, commits an independent-connection UPSERT plus generation bump, proves raw COUNT/MAX and rollup COUNT/MAX stay fixed, and requires the next probe to recompute.

##### Hybrid Model Overview Parity

Completed model-rollup reads must equal the established raw computation across overview facets, while incomplete states remain on raw evidence.

The seeded comparison pins an unaligned endpoint and covers closed and open hours, missing and explicit-zero evidence, suppression, raw-pruned authority, and completed-empty `buildingIndex` state.

##### Bounded Completed Model Raw Seeks

Completed rollup reads must seek only exact raw boundary intervals and scoped sessions instead of scanning the full observation window.

SQLite 3.45 plan checks require activity residual ranges, project prefix/tie lookups, and paged running-turn reads to use bounded indexes without raw scans or temporary ordering.

##### Running Model Pagination Parity

Paged running-model reads must preserve the complete turn order across page boundaries and cannot stop until each represented provider finds a predecessor or exhausts its range.

More than 1,024 same-prefix turns put decisive ordinal and binary-key ties on the second SQL page, while an interleaved provider with one model verifies exhaustion, oldest `runningSinceAt`, and a NULL predecessor.

#### Hourly Analytics Rollups

Migration 37 creates source-keyed rollup storage for bounded model and runtime reads while preserving raw evidence.

- **model_usage_hourly** — One row per UTC hour, provider, derived model, and source. It denormalizes analytics session identity; stores observation, turn, token, sidechain, and NULL-aware token-dimension counts and sums; retains first/last evidence bounds and a `raw_pruned` marker. [[src-tauri/src/storage.rs#Storage#replace_model_source]] inserts retained raw evidence, then groups it into this table with one SQLite `INSERT SELECT` in the same replacement transaction. A non-colliding empty derived-model key represents raw NULL attribution because normalized provider model ids cannot be empty.
- **runtime_turns** — Migration 37 created it as `runtime_hourly`; migration 52 renamed it and its `hour_utc` key to `turn_start_ms`. Each row is one closed logical turn of one source: session identity, turn count 1, runtime seconds, exact start/end bounds, and a `raw_pruned` marker, with indexes on `(provider, source_key)` and on `last_turn_end_ms` for window seeks. Pruned rows written before migration 52 remain whole-hour aggregates, which window reads spread evenly over their recorded bounds. [[src-tauri/src/storage.rs#runtime_turn_end_between]] is the one gap rule every fold shares: gaps within 5 minutes continue a turn and longer ones close it at the prior event; an `asst_tool_use` followed by `user_tool_result` continues up to the 3-hour cap and a longer wait is credited exactly the cap; an `asst_agent_wait` always closes the turn at the call, because the sub-agent's own chain carries that time; an `asst_human_wait` follows the ordinary idle rule.
- **runtime_turn_state** — One row per provider/source bookmark. Transcript rows keep the highest finalized raw rowid, open start, and the open turn's last event time and kind; live rows instead persist the processed rowid plus open start, last time/kind, and retention conformance, whose presence selects the compact seal. Open turns are not folded into `runtime_turns`.
- **rollup_meta** — Singleton generation plus independent model/runtime backfill status and resumable bookmarks.

Both hourly tables lead their unique key with `hour_utc` for bounded range reads and carry a `(provider, source_key)` index for exact source invalidation. Model replacement deletes that source's prior `raw_pruned=0` rows before refolding and preserves NULL-aware token evidence; a conflict with `raw_pruned=1` is never updated because that whole bucket is already authoritative. Transcript replacement likewise deletes only unpruned runtime rows plus state and refolds from newly persisted events. Explicit project, host, session, and completed-root deletion removes every matching hourly row and runtime state beside raw detail; suppression alone remains a read-time source join. Each mutation shares one raw transaction, so a later failure rolls raw, rollup, state, source metadata, and generation back together. Migration 37 itself initializes only the metadata singleton; it performs no raw-table fold or backfill. Recording v37 is a one-way door because older builds refuse it through `SCHEMA_TOO_NEW`, but the additive DDL preserves every pre-upgrade row.

After runtime backfill completes, the Runtime card combines source-owned hourly rows, compact active host-qualified Pi open-turn state, and a provider-agnostic fold of source-less live events over the same window. Sessions reads the same Pi state per selected session, so active runtime and current-turn rate remain measured without raw-tail scans. Each accepted in-order Pi event advances state and adds newly closed turns to hourly authority; a late event refolds retained rows once for exact replay. Closing Pi seals state directly. The global transcript backfill preserves live rollups and state because live rowids may interleave with its transcript-only contiguous blocks.

Retention prevalidates every doomed model group against its full raw group-by and every doomed runtime source against the deterministic refold before advancing the watermark. A mismatch refuses the run without deletion. Each delete chunk promotes covered hourly rows to `raw_pruned=1` in the same transaction as raw deletion. Runtime selects finalized events at or below the persisted bookmark. A trailing turn stays raw unless every event is doomed and any tool wait is fully realized before the cutoff; only then is it sealed into hourly authority. The bookmark clamps past removed rowids. Runtime stats never merge `retention_daily_aggregates`; those daily event counters remain available only to transcript/code views.

Completed model reads use hourly rows for decomposable facets: represented providers; scoped sessions/evidence; turn, token, and distinct-model totals; per-session/model reach, turns, tokens, primary model, combinations, and pairs; active days and first/last evidence; delegation totals; and history sums. Every row joins active `model_observation_sources` during the read, so suppression is immediate, and the empty model sentinel returns to NULL attribution before aggregation.

Three facets need narrower handling because migration 37 omits their full grain. Activity/history use a rollup hour only when that whole UTC hour fits one existing response bucket; explicit half-open raw intervals seek only bucket-crossing hours. Completed overview scope and provider discovery express leading and trailing raw edges as separate bounded `UNION ALL` branches, never one full-window range with an `OR` edge filter. Project labels seek descending time/ordinal prefixes per scoped chain, fetch exact-prefix cwd ties without SQL sorting, and compare full binary suffixes in Rust while retaining source-cwd fallback and older-prefix continuation. Active source cwd and any pruned-authority keys are materialized once per read. Running-now pages the observed-time index, retains complete timestamp/provider groups across pages, applies the remaining order in Rust, and stops after each represented provider finds its first differing model or the range is exhausted. Each page after the first binds its exclusive upper bound to the cursor millisecond plus one, because the keyset `OR` chain alone cannot bound the index seek and a 90d walk would otherwise rescan already-consumed rows on every page. These exceptions do not rematerialize closed historical observations in the overview temp table.

##### Chunked Rollup Backfill Framework

[[src-tauri/src/rollup_backfill.rs#run_rollup_backfill]] safely drives target-specific model and runtime folds without owning either rollup's SQL or exposing a command surface.

Each chunk receives a 250 ms advisory deadline and row limit, runs its fold plus durable bookmark update in one immediate transaction under the shared ingest permit, then releases the permit before `wal_checkpoint(TRUNCATE)`. The transaction deadline starts only after that permit is acquired, so a maintenance lease never consumes the fold budget. A disk preflight precedes every chunk.

Checkpoint failure and unreadable or insufficient disk space stop as typed terminal errors. A busy checkpoint is not one: a concurrent reader or checkpointer only blocks resetting the WAL after the passive copy-back, so the run logs it and retries on the next chunk instead of durably marking the target `failed` and gating its consumers forever. A committed bookmark remains resumable if its following checkpoint fails; unexpected target SQL and invariant failures bubble to the caller and emit a generic failure detail instead of claiming a checkpoint fault.

The runtime target prepares one source-keyed `session_events` block at a time outside the ingest permit, sorting and folding it in memory. Current source replacement writes one contiguous rowid block; the compact transaction revalidates its bounds, count, identity, content hash, and generation before replacing only unpruned rollup/state rows and advancing the source-end bookmark. Preparation can exceed the row target without extending the immediate transaction. Because source replacement cannot publish a partial fold, a compact commit that outlasts the advisory deadline finishes atomically, then releases the permit before the next source. `raw_pruned=1` rows remain authoritative, the first commit reconciles live folds, and empty databases complete with a null terminal bookmark. Startup always schedules runtime backfill, so a durable `failed` status resumes from its last committed source bookmark after update or restart.

The model target selects a row-budgeted half-open UTC-hour range before admission, then re-reads current raw evidence inside the permit transaction. It replaces only that range's `raw_pruned=0` groups and atomically stores the inclusive end-of-hour bookmark; live replacement refolds old hours directly, so rows arriving behind the bookmark remain exact. Empty databases commit `complete` immediately.

[[src-tauri/src/lib.rs#spawn_model_rollup_backfill]] schedules incomplete model state after startup. [[src-tauri/src/lib.rs#rebuild_model_rollup]] reserves one target run, refuses active or queued maintenance without waiting, clears only raw-backed rows and bookmark state, then uses the same runner. Per-run progress and finished events are emitted only after their lifecycle transaction commits; run ids prevent delayed events from an older rebuild replacing current UI state.

[[rollup-concurrency-tests#Rollup Backfill Concurrency Test Specs]] exercises concrete model and runtime targets across maintenance deferral, live ingest, exact resume, and real WAL truncation boundaries.

###### Backfill Interrupt And Exact Resume

An interruption after a committed chunk must resume strictly after its atomic bookmark, producing every source row exactly once without a duplicate or gap.

###### Maintenance Lease Acquires Between Chunks

A queued maintenance writer must acquire the fair ingest gate within one 250 ms chunk bound, and the backfill must remain yielded until that lease releases.

###### Disk And Checkpoint Failures Stop Safely

Disk refusal must advance no bookmark and checkpoint failure must stop with a typed terminal preserving its committed bookmark for exact resume, while an always-busy checkpoint must keep folding to completion.

##### Rollup Migration Test Specs

Migration tests pin the additive schema boundary before fold and backfill behavior lands.

###### Migration 37 Additive Schema

Fresh and v36 databases must gain every rollup table and invalidation index, preserve seeded raw evidence, leave both hourly tables empty, initialize pending bookmarks, and reopen with one v37 record.

#### Learning System

Tables for the behavioral learning pipeline: observations, summaries, analysis runs, and discovered rules.

- **observations** — Tool-use observations (provider, session_id, hook_phase, tool_name, tool_input/output, cwd). Indexed on session_id, timestamp, created_at, and provider cleanup paths.
- **observation_summaries** — Per-period/provider/project summaries (tool_counts JSON, error_count, total). Unique on (period, provider, project). Feature 005 (US5 T062, M-1) makes this formerly write-only table readable via `Storage::get_observation_summaries` and folds it into `get_observation_sparkline` as the post-retention historical tail so the trend survives observation pruning; the same change tightens the summary `error_count` from a bare `%error%` substring to a structured-failure-marker predicate (JSON `is_error`/error/status keys, leading `Error:`, runtime panic/traceback banners).
- **learning_runs** — Analysis run records (trigger_mode, observations_analyzed, rules created/updated, duration, status, error, inference_metadata). Feature 005 (US5 T058, H-6) decodes `inference_metadata` tolerantly in `get_learning_runs` into the derived `RunInferenceSummary` rollup on `LearningRun` (no migration — column added by migration 24); NULL/parse-error/empty ⇒ `None`.
- **learned_rules** — Discovered patterns (name unique, domain, confidence, observation_count, file_path, content, state, is_anti_pattern, source). The `content` column (migration 11) stores sanitized rule text for manual promotion. Migration 25 (feature 005) adds governance columns `lifecycle` (persisted lifecycle state, distinct from the read-derived `state` quality label), `origin_run_id`/`origin_model`/`origin_at` (provenance), `current_version`, and `superseded_by`.

Migration 25 also adds six rule-governance tables for the hardened learning loop: **rule_versions** (append-only content history enabling rollback), **rule_evidence_citations** (retention-proof denormalized evidence snapshots grounding a rule), **rule_tombstones** (name-keyed durable suppression that survives re-extraction), **operator_feedback** (per-rule maintainer accept/reject/bad — the primary outcome signal), **evaluation_results** (counterfactual replay verdicts linked to rule + run), and **reviewer_overrides** (audited approval of a regressing rule).

Observation retention (`cleanup_old_observations`) is feature-005-hardened (US5 T061, M-2 / SC-010): the delete cutoff is `MIN(analyzed_watermark, now - 30d)` where `analyzed_watermark = MAX(created_at) FROM learning_runs WHERE status IN ('completed','degraded')`. Observations newer than the watermark have not had an analysis opportunity and are never deleted; with zero completed/degraded runs nothing is deleted at all; the 30-day safety floor only ever adds retention. The summarize-then-delete pair runs in one transaction so a failed summary write rolls back the delete (no more best-effort `.ok()` then unconditional delete).

Startup also creates covering observation indexes for `(created_at, tool_name)` and `(provider, created_at, tool_name)` so learning UI queries such as `get_top_tools` can stay on exact raw-observation windows without paying extra table scans. The same startup pass adds `tool_actions` indexes for `(category, timestamp)` and `(category, provider, session_id)` so ordered code-history lookups and per-session code aggregations avoid broad category scans.

#### Session Indexing

Stores detailed tool invocation and response-time data extracted from transcripts, which backs the in-app code and session analytics.

Neither table backs session *search*: search is Tantivy over indexed session
messages ([[backend#Backend#Session Indexing]]), and the HTTP `/api/v1/sessions/search`
path the MCP server calls never reads `tool_actions`. The distinction matters
because retention prunes these two tables and leaves the full-text index alone —
a search hit therefore survives the deletion of the rows behind its code stats,
which is precisely the degradation
[[frontend#Frontend#Components#Retention Degradation]] exists to state.

- **tool_actions** — Tool invocation details behind `get_code_stats`, `get_batch_session_code_stats` and sub-agent discovery (provider, message_id, session_id, tool_name, category, file_path, summary, full_input/output, plus `is_sidechain`, `agent_id`, and `parent_uuid` from migration 20, nullable `lines_added`/`lines_removed` from migration 33, and nullable `is_error`, `details_json`, `result_image_count`, and `duration_ms` from migration 48). Indexed on provider/session, message_id, file_path, category, and the provider+session+sidechain / provider+session+agent pairs. `full_input` is truncated to 10KB, so the `lines_added`/`lines_removed` counts for `code_change` rows are computed at ingest from the untruncated input. The code-stats queries select those persisted counters directly and conditionally project `full_input` only when either counter is NULL; these legacy rows keep the tolerant parser while migrated rows never materialize the payload. Retained transcript rows are committed through source-owned snapshot replacement, and Pi's through the narrower notify writer that stands in for it; rows written either way with `category = 'tool_detail'` carry NULL in `full_input`, `full_output`, and `details_json`, while error/image/duration evidence survives the carve-out — see [[backend#Backend#Database#tool_detail payload carve-out]]. The Pi retained parser fills `is_error`, `details_json`, and `result_image_count` from the matching `toolResult` entry ([[src-tauri/src/sessions.rs#extract_pi_session]]) and `duration_ms` from `tool_span` receipts ([[src-tauri/src/transcript_analytics.rs#pi_span_durations]]); Claude and Codex producers leave all four NULL.
- **response_times** — Assistant response latency per provider/session turn (provider, session_id, timestamp, response_secs, idle_secs, plus the same migration-20 `is_sidechain`/`agent_id`/`parent_uuid` triple). Unique on (provider, session_id, timestamp).

#### Retention aggregates

Migration 35 preserves queryable shape after source-owned transcript detail is pruned.

- **retention_daily_aggregates** — Per-provider/source/session/day counters for
  tool calls, session events, code changes, added/removed lines, agent identity,
  and changed-file path. Its primary key merges one pruning chunk with another
  without retaining payloads, event keys, or message bodies.

The delete engine writes this table before deleting each chunk, in the same
transaction. Code-stat range/history and per-session reads merge its counters
with surviving raw rows, while session breakdown/tree reads use its agent and
tool-call counts. Source suppression and root pruning delete matching aggregate
rows with their source-owned detail; snapshot replacement leaves already-pruned
history intact because the retention watermark prevents an old replay from
resurrecting raw rows.

Migration 35 creates the table and indexes idempotently so a schema-version
rewind can record version 35 without colliding with already-current objects.

#### Skill Usages

Observed skill loads derived from retained transcripts, keyed for analytics drilldowns by skill, provider, project, and host. A load records supplied instructions, not proof that the model followed them.

- **skill_usages** — One row per recognized skill load (provider, session_id, message_id, skill_name, skill_path, timestamp, tool_name, cwd, hostname). Unique on (provider, session_id, message_id, skill_name, skill_path, timestamp). Indexed on provider+timestamp, provider+session, skill+timestamp, and the migration-22 skill+cwd pair that powers per-project drilldowns. Migration 23 set `skill_usage_reingest_pending` for the extractor of its day; that marker and its siblings from migrations 20, 21, 22, 26, 27, 39, and 41 are inert settings rows now, because the Session Search sweep no longer derives analytics rows and retained reconciliation owns replay through its own `transcript_analytics_reingest_pending` marker.

[[src-tauri/src/sessions.rs#extract_skill_accesses_from_tool_action]] retains legacy detection for Codex `exec_command` calls reading `SKILL.md`, Claude `Read` and `Skill` calls, and Pi's lowercase `read` and `bash` equivalents. The `Skill` arm normalizes the identifier via [[src-tauri/src/sessions.rs#skill_access_from_skill_tool_input]], stripping any `plugin:` prefix for aggregation and preserving the raw identifier as a `skill://` path.

Pi also extracts confirmed loads through [[src-tauri/src/pi_session/skills.rs#extract_skill_loads]] before tool payload truncation. Successful `skill_context` results prefer resolved `details.skills` name/location pairs; results without that field can supply complete leading skill envelopes. Failed or unconfirmed results and list output contribute nothing. Native `/skill` user envelopes and exact `proper-base-skill-context` custom load records supply explicit invocation evidence. Remove/clear records, quoted examples, summaries and compaction restoration do not count. Metadata and envelopes retain declared names and locations, including standalone Markdown skills, without consulting today's filesystem.

[[src-tauri/src/sessions.rs#SkillLoad]] carries these events separately from searchable messages and tool actions. [[src-tauri/src/transcript_analytics.rs#owned_tool_rows]] adds source ownership and deduplicates the same event ID plus skill name/path; distinct explicit loads remain distinct. Manual loads never fabricate tool calls or runtime activity. [[pi-skill-load-tests#Pi Skill Load Tests]] pins extraction, truncation boundaries and replay.

`cwd` and `hostname` come from source-owned snapshots: Claude uses each record's `cwd`, Codex threads session-level `cwd` through extracted messages, and Pi uses its persisted session header. Reconciliation supplies the source hostname. Both Pi notify and periodic sweeps use retained-source parsing; HTTP message-ingest alone supplies no skill paths. Migration 50 originally armed `pi_transcript_analytics_reingest_pending`. Migration 51 converts an unfinished marker into cleared fingerprints on unsuppressed retained Pi sources and removes the marker atomically. Existing rows remain visible. Each successful source restores its own fingerprint, so one failed source cannot force every successful source to replay again. Suppressed sources, live-only sources, other providers, and already-completed version-50 replays remain unchanged.

#### Hook Invocations

Hook fires are durable audit history for the Hooks breakdown; Sessions additionally reads root Stop, Claude StopFailure, and SessionEnd rows as advisory terminal evidence, while current open-agent membership remains transcript-derived.

- **hook_invocations** — One row per observed hook fire (provider, session_id, chain_id, parent_chain_id, agent_id, is_sidechain, timestamp, hook_event, hook_matcher, tool_name, hook_identity, script_command_raw, exit_code, duration_ms, cwd, hostname, message_id). Owned hooks are unique on `(provider, source_key, chain_id, timestamp, hook_identity)`; source-less hooks use `(provider, session_id, chain_id, timestamp, hook_identity)`. Live rows carrying an `agent_id` use it as `chain_id`, preserving same-time siblings independently. Migration 30 rebuilds retained Claude rows through source reconciliation while preserving deduplicated source-less observations.

[[src-tauri/src/sessions.rs#extract_hook_invocation_from_attachment]] recognizes records whose `attachment.type` begins `hook_` (covering `hook_success`, `hook_failure`, `hook_timeout`, `hook_blocked`) and maps `hookEvent`, `hookName`, `command`, `exitCode`, and `durationMs` onto the row. The Claude attachment's matcher half of `hookName` (e.g., the `Bash` in `PreToolUse:Bash`) becomes `hook_matcher`, and when the event is `PreToolUse` or `PostToolUse` it also fills `tool_name` so per-tool breakdowns work without a separate column lookup.

[[src-tauri/src/sessions.rs#canonicalize_hook_identity]] forms the aggregation key: paths inside `~/.config/quill/scripts/` or `~/.config/quill/codex/scripts/` collapse to `quill:<basename>` so Quill-managed rows have stable per-machine identities, `${CLAUDE_PLUGIN_ROOT}/<dir>/<file>` is kept verbatim because the unexpanded env-var prefix is the only stable plugin-scoped identifier the transcript provides, any other absolute path is reduced to its basename, and records with no `command` (older Claude transcripts) fall back to `hookName`. The verbatim command is preserved in `script_command_raw` (truncated to 2048 chars at a UTF-8 boundary) for forensic drilldowns.

Live Codex rows and Claude root terminal rows are inserted by [[src-tauri/src/storage.rs#Storage#store_hook_observation]] from the `POST /api/v1/hooks/observed` background task. Codex identity remains event-scoped (`hook_event` with optional `:tool_name`) because its generic observer cannot identify sibling scripts. Other Claude rows come from transcript attachments. Both live observer paths are gated by the existing `activity_tracking` feature and preserve user-owned hook configuration.

The provider-neutral endpoint accepts Codex's known events plus Claude StopFailure and length-caps identity fields. [[src-tauri/src/models.rs#ObservedHookObservation]] carries only what an audit row stores — provider, session, optional hostname, event, tool, cwd, matcher, agent id, and producer time — and ignores extra fields so older payloads stay audit-compatible. Sessions projects the newest valid root Stop, Claude StopFailure, or SessionEnd per provider, session, and host after retained and observed-only rows merge; this projection does not change activity ordering. An open Claude agent is named from its own transcript by the live fold, so a Sessions read schedules no rescan to resolve one. Retained model reconciliation's committed `model-analytics-updated` event still invalidates Sessions directly.

Rust integration config generation and retained reconciliation share [[src-tauri/src/sessions.rs#SessionIndex#local_hostname]], including environment, platform, file, and command fallbacks. [[src-tauri/src/live_tracker.rs#SessionKey]] keys the live fold by provider, trimmed short-form ASCII-case-folded hostname, and root session, then agents by `agent_id`; retained display hostnames remain unchanged. An agent leaves the fold only when its own closure evidence lands, and [[src-tauri/src/live_tracker.rs#LiveTracker#sweep]] releases a session 15 minutes after its newest transcript byte — five default three-minute usage-poll intervals. An evicted session and a row the fold never covers, such as every remote host, both read as null rather than a false zero.

Known limitation (Claude side): outside managed root-terminal observers, transcript extraction sees only `hook_*` attachments, so a hook that leaves no attachment record is invisible to the Hooks breakdown.

#### Working Context Store

The MCP context store keeps large transient context out of the analytics database.

The Python MCP tools in [[src-tauri/claude-integration/mcp/tools/context.py]] create `~/.config/quill/context/context.db` with `sources`, `chunks`, `executions`, and `fetch_cache` tables. SQLite FTS5 is used when available, with a LIKE fallback so older SQLite builds still search indexed chunks. Context data stays on the machine running the MCP server.

#### Context Savings Events

The main analytics database stores compact context-savings telemetry from local and remote providers.

- **context_savings_events** — Append-only event records keyed by `event_id`, with provider, session, host, cwd, event type, source, decision, **category**, byte counts, approximate token estimates, refs, and bounded metadata.

Every event carries a `category` from a closed taxonomy: `preservation` (content written to the MCP context store and kept out of the LLM transcript), `retrieval` (preserved content read through `quill_get_context_source`), or `routing` (router guidance, search snippets, and bounded `quill_execute` results — transcript cost, not savings). The canonical mapping lives in [[src-tauri/src/context_category.rs#derive_category]] and is mirrored by `deriveCategory` in `src-tauri/claude-integration/scripts/context-telemetry.cjs` and `_derive_category` in [[src-tauri/claude-integration/mcp/tools/context.py]]. Producers set `category` explicitly, the server derives it from `(eventType, decision)` only as a fallback, and [[src-tauri/src/storage.rs#backfill_context_event_categories]] applies the mapping to historical rows. Migration 19 re-runs that backfill and zeroes saved/preserved token fields outside preservation/retrieval.

The HTTP server accepts batches from routing hooks and MCP tools, deduplicates with `INSERT OR IGNORE`, and emits `context-savings-updated`. Analytics queries aggregate by time bucket, provider, category, event type, source, decision, and cwd while leaving large content in the MCP store. `CONTEXT_SAVINGS_AGGREGATES_SQL` sums byte and token-indexed/returned columns across every event, while saved and preserved tokens remain gated to `category IN ('preservation', 'retrieval')`. `CONTEXT_SAVINGS_CATEGORY_TOTALS_SQL` reports preserved, retrieved, and routing totals; `CONTEXT_SAVINGS_RETENTION_SQL` computes `sources_retrieved / sources_preserved` over in-window distinct `source_ref` values.

#### Memory Optimizer

Tables for tracking memory files, optimization runs, and actionable suggestions with lifecycle management.

- **memory_files** — Tracked memory files (project_path, file_path, content_hash, last_scanned_at). Unique on (project_path, file_path).
- **optimization_runs** — Optimization run records (project_path, trigger, memories_scanned, suggestions_created, status, timestamps).
- **optimization_suggestions** — Suggestions with lifecycle (run_id FK, action_type, target_file, reasoning, proposed_content, status, backup_data, group_id). Indexed on run_id, project_path+status, group_id.

#### Source-Owned Transcript Analytics

Migration 30 establishes source and chain identity for transcript-derived analytics while preserving live rows as source-less data.

`session_events`, `response_times`, `tool_actions`, `skill_usages`, and `hook_invocations` carry nullable `source_key`, required resolved-root `session_id`, required native `chain_id`, and nullable `parent_chain_id`. Events and tool actions also carry stable `event_key` and `action_key` identities; missing tool IDs fall back to message/block identity or source-record/block ordinals. Partial unique indexes separate source-owned replay identity from source-less live identity, and each table has a `(provider, source_key)` lookup index. Migration 48 adds narrow `session_setting_events` rows keyed uniquely by `(provider, source_key, setting, source_ordinal)`; they participate in source snapshot replacement and generation pruning but are not age-pruned by the retention engine.

Owned/live identities are respectively: `session_events` `(provider, source_key, event_key)` / `(provider, session_id, event_key)`; `response_times` `(provider, source_key, chain_id, timestamp)` / `(provider, session_id, chain_id, timestamp)`; `tool_actions` `(provider, source_key, action_key)` / `(provider, session_id, action_key)`; `skill_usages` substitutes `source_key` or `session_id` before `(message_id, skill_name, skill_path, timestamp)`; and `hook_invocations` substitutes the same owner before `(chain_id, timestamp, hook_identity)`.

`transcript_analytics_sources` stores canonical transcript ownership plus explicit `source_kind` identity for lifecycle-owned live sources and migration-48 nullable `session_name`. `live_analytics_sessions` stores project, cwd, host, ordered lifecycle time, and closure state. Migration 42 adds Pi's retained `ephemeral` compatibility column; migration 43 adds pushed usage identity and store-only costs. Migration 44 migrates prior Pi NULL-runtime and `pi-push:` evidence to `live:pi:<session-id>`, and migration 45 compacts each existing Pi owner once. Migration 46 rekeys all Pi-owned runtime/model/tool/skill/aggregate rows to the unambiguous `pi:session:v1:<hex-normalized-host>:<hex-session-id>` owner, changes the root to `pi:sessions`, seeds prior open rows as `recovering`, and arms persisted-source reconciliation plus spool cleanup. Migration 48 arms `pi_transcript_analytics_reingest_pending` without setting the global all-provider marker, so new Pi evidence backfills without forcing unchanged Claude or Codex roots.

Before migration-46 DDL, every existing schema 1-45 database is advanced to schema 45 and copied to the exact sibling path `<usage.db>.schema-45.backup` through SQLite `VACUUM INTO`, which includes committed WAL state. Quill verifies `PRAGMA quick_check = ok` and schema version 45, fsyncs the temporary file, atomically renames it from `.building`, and verifies it again. Interrupted `.building` files are discarded; an already verified backup is reused, so restore and migration resume are idempotent. Literal restore/verification commands are pinned in [[pi-model-usage-tests#Pi Model Usage Test Specs#Schema 45 Backup And Ownership Migration]].

Migration 46 creates `pi_session_lifecycle` and `pi_event_receipts`. Persisted open sessions enter lifecycle storage and `live_analytics_sessions` as `recovering`; their own process's hook telemetry reopens them, their own later end closes them, and silence past the idle window closes them as a crash. At server startup [[src-tauri/src/storage.rs#Storage#load_pi_recently_closed_sessions]] selects closed Pi rows no older than [[src-tauri/src/live_tracker.rs#IDLE_AFTER]] and seeds tracker tombstones after recovering rows, preventing still-recent files from reopening the completed occurrence. Migration 47 drops the obsolete reporter-health table and saturation settings. Migration 48 generalizes the backup routines to any exact pre-migration schema, requires twice the database file size in free-space headroom, publishes and verifies `<usage.db>.schema-47.backup`, rebuilds model observations in one transaction with row/index assertions, and leaves failed rebuilds at schema 47 for retry or restore. Exact recovery commands and measured evidence are pinned in [[pi-model-usage-tests#Pi Model Usage Test Specs#Analytics Migration Backup Preflight And Recovery]] and [[pi-model-usage-tests#Pi Model Usage Test Specs#Analytics Migration Measurement]]. The durable `pi_spool_cleanup_pending` marker disables production legacy-spool import while persisted-source reconciliation owns readiness for artifact deletion.

Migration 30 renames the five prior analytics tables to `*_legacy_v30` and rebuilds them around source identity. The archives are **retained**, not dropped: rows with no hostname, and local rows whose transcript Claude has since pruned, are neither provably remote nor guaranteed rebuildable, and retention beats copying a multi-GB database. Nothing queries an archive and no index is kept on one — legacy named indexes are dropped so a retained archive cannot collide with the rebuilt tables' index names. An archive holding no rows at all is dropped immediately, so fresh installs stay clean.

Carry-forward is limited to rows this machine can never rebuild from a local transcript. `hook_invocations` carries forward `provider = 'codex'` (Codex rollouts are never transcript-derived) or any row stamped with a hostname other than the local one, folding v29's `agent_id`-qualified duplicates onto the lowest rowid. `skill_usages` carries forward on the remote-host predicate alone. Only those two tables have a `hostname` column (migrations 22 and 27), so the other three cannot discriminate and retain everything in the archive. Every carried-forward session with a known hostname gets one `live_analytics_sessions` origin row, because project and host deletion reach source-less rows only through recorded live origin.

Migration 31 added `project_path_renames` plus `(provider, chain_id, timestamp)` runtime ordering support. The manage-data rename command and its ingest reader were later removed; migration 38 drops the orphan table without rewriting migration 31 for databases that already recorded it.

Migration 39 adds nullable `model_observation_sources.agent_nickname`, deletes only replayable Codex transcript analytics and model rollups, and sets the now-inert `codex_agent_identity_reingest_pending` marker. Hook observations and retention aggregates remain untouched.

Missing Codex source rows force the independent transcript and model reconciliation passes to rebuild from retained rollouts. The Sessions search sweep invalidates only Codex mtimes, retains the marker across failed or incomplete inventory, clears it after a fully committed pass, and logs elapsed time.

[[src-tauri/src/transcript_watcher.rs#start]] owns startup whole-root reconciliation independently of Session Search or Analytics-window mounting. It folds current live transcripts first, then requests the blocking historical pass on its one retained-scan worker; later recovery and search scans coalesce on that same bounded scheduler, so retained parsing never blocks watcher folds or the unconditional live sweep. An existing empty root proves an empty inventory; a missing, unreadable, or unavailable configured root is incomplete and cannot authorize pruning or marker clearance.

Reconciliation compares canonical source key/path and last-good status before reading content. Matching nanosecond mtime and size skip unchanged sources. Claude/Codex can also skip replacement after an equal-content hash; Pi streams and parses changed versions together. Migration 49 adds separate serialized rejection checkpoints to transcript and model registries, preserving successful fingerprints, identities, digests, and child rows. Legacy failed rows have no current-policy rejection, so they receive one fresh attempt without rewriting existing metadata during migration.

Stable content failures store canonical path, attempted fingerprint, parser policy, and a bounded diagnostic. Matching rejections settle both live and retained work without decoding or rewriting diagnostics. Source changes or a parser-policy increment rearm them. I/O, graph, drift, and storage errors remain retryable and cannot poison a source checkpoint. Global and Pi-scoped reingest markers clear after complete inventory and settled source attempts, including current-policy rejections; transient failures and incomplete roots keep them armed. Rejection is not successful ingestion or deletion suppression.

A whole-root pass therefore writes to `transcript_analytics_sources` only for sources it actually replaced or newly failed. Survival is proved by the enumerated key set the pass hands [[src-tauri/src/storage.rs#Storage#prune_transcript_analytics_sources_for_root]], not by restamping `seen_generation` on every row, so an idle pass over ~9,800 retained sources costs zero registry updates rather than tens of megabytes of WAL.

[[src-tauri/src/storage.rs#Storage#refresh_unchanged_transcript_analytics_sources]] is now reached only by the live single-source path, whose one refresh is already one transaction. It stays batch-shaped for the part callers depend on: it returns the source keys whose rows did not update because the root generation moved under a concurrent run, so a stale-generation verdict remains per source rather than one aggregate. Production calls [[src-tauri/src/storage.rs#Storage#refresh_unchanged_transcript_analytics_source]], which collapses that one-source stale-key set to a boolean; the batch form remains the storage-level test contract.

`replace_transcript_analytics_snapshot` replaces all six owned analytics tables, including `session_setting_events`, and the source registry in one `IMMEDIATE` transaction. Writer admission happens before generation/suppression reads, preventing concurrent WAL writers from causing a non-waiting read-to-write upgrade failure. Pi snapshots extend that same transaction across lifecycle, receipts, turn/summary token snapshots, native model observations, unpruned model rollups, and the model source registry. Summary observations and snapshots are replaced by stable entry identity, enter every token aggregate, and contribute zero to turn counts. Valid empty snapshots remove only that source, while suppression, identity drift, stale generation, or any final insert failure leaves every prior row intact. Owned inserts use `INSERT OR IGNORE` through prepared statements, and generation guards reject stale plans before rows change. The `session_events`, `tool_actions`, and Pi usage inserts obey the retention watermark so delete-and-reinsert cannot resurrect pruned history. Shared tool/skill helpers keep notify and retained keys identical.

[[src-tauri/src/storage.rs#Storage#store_live_session_analytics]] atomically writes runtime or hook rows with durable project, full-cwd, and host origin. It is the sole source-less runtime-event writer. Pi runtime rows use [[src-tauri/src/storage.rs#pi_source_key]] so equal session ids on different hosts never collide; other live rows remain source-less. Origin upserts preserve known fields with `COALESCE`; event rows require unique message UUID identity and use the incoming session as root and chain. Active and closed Pi runtime and response replay obey the retention watermark; accepted closed rows refold without accumulating hourly totals.

Its response pairing reaches back into storage for Pi alone. Pi pushes one message per request, so a turn's prompt and reply arrive in different batches and a call-local pending slot pairs nothing; the reply instead recovers the newest `user_text` event in its chain that no completed turn has consumed, claimed once per batch so one prompt stays one turn.

[[src-tauri/src/storage.rs#Storage#replace_pi_transcript_tool_rows]] remains the notify fast-path writer for `tool_actions` and `skill_usages`. It uses the same canonical host-qualified source key and shared insert helpers as retained reconciliation, so a later authoritative snapshot replaces identical ownership rather than creating a second row family. It deliberately touches no runtime, lifecycle, receipt, token, or model table; the shared coordinator owns those source-complete replacements.

Session, project, host, and completed-root deletion remove every source-owned analytics table, including `session_setting_events`, in the owning transaction. A retained project/host match expands through provider-qualified analytics roots before leaving every sibling source as a suppressed tombstone. Source-less project/host rows use only exact recorded live origin; direct session deletion also catches unmapped legacy live rows. Committed deletions emit `transcript-analytics-updated` only when transcript rows changed.

#### Transcript Analytics Test Specs

Behavior specs for the source-owned transcript pipeline — migrations, snapshot replacement, freshness classification, and identity resolution — each covered by exactly one `// @lat:` reference at its representative test.

These unit specs run against a real migrated SQLite file and real on-disk JSONL fixtures, without a live Tauri app. They pin the invariants the prose above states as guarantees: that a failed write leaves last-known-good rows intact, that a superseded generation cannot overwrite newer data, that carry-forward is limited to unrebuildable rows, and that identity resolution degrades to a counter instead of discarding a source.

##### Owned Snapshot Replacement Atomicity

[[src-tauri/src/storage.rs#Storage#replace_transcript_analytics_snapshot]] is one transaction across all six owned tables plus the registry, so a failure at the last statement must undo every delete and insert before it.

A replacement that violates the registry `CHECK` after the owned tables were already rewritten must restore the prior rows exactly, leave a sibling source of the same root untouched, and leave the registry generation unadvanced. Pi coverage repeats this at the wider boundary: lifecycle, receipts, runtime, response, tool, skill, native usage, token, rollup, and both registry families all roll back together. The positive half asserts the other edge: an empty snapshot is a legal replacement that clears exactly one source and no sibling.

##### Snapshot Generation Guards

A snapshot prepared against generation `G` must never overwrite rows once the root has moved past `G`, however the advance was recorded.

Both paths are covered: the root generation setting advancing under a concurrent run, and a registry row already stamped newer than the replay. Each returns the `StaleGeneration` verdict rather than an error, leaves prior owned rows byte-identical, and does not restamp the registry.

##### Migration 30 Carry-Forward Scope

Migration 30 must carry forward exactly the rows this machine can never rebuild from a local transcript, and nothing else.

Codex hook rows and any row stamped with a foreign hostname survive as source-less data; local Claude rows, and rows with no hostname at all, exist only in the retained `*_legacy_v30` archives. Migration 34 intentionally deletes the dead `tool_actions_legacy_v30` archive, so it is the exception. The test also pins the v29 `agent_id` duplicate fold and the `live_analytics_sessions` origin row registered per carried-forward session, without which project and host deletion could never reach those rows.

##### Migration 30 Idempotence

Reopening a database that already ran migration 30 must skip it rather than renaming the rebuilt tables a second time.

The version-gated loop records exactly one `schema_version` row for the migration and reaches the same final version on a re-open, which is the only thing standing between a normal restart and a second destructive rebuild.

##### Migration 31 Idempotence

Reopening a database that already ran migration 31 must not re-enter it.

Migration 31 creates the rename table and the native-chain runtime index; re-entry must be a no-op that records no second `schema_version` row.

##### Migration 32 Idempotence

Reopening a database that already ran migration 32 must not re-enter it.

Migration 32 only creates the covering runtime index, but the same gate protects it, and a second recorded version row would misreport the schema ceiling.

##### Migration 39 Codex Backfill Scope

Migration 39 deletes only Codex rows that retained transcripts can replay.

Codex rows disappear from session events, response times, tool and skill facts, model observations and hourly rollups, both source registries; Claude rows survive, and hook invocations plus retention daily aggregates remain byte-authoritative.

##### Migration 39 Idempotence

Reopening a database that already ran migration 39 must not repeat its deletes or column addition.

The version gate records one v39 row and leaves the durable reingest marker for the later successful Session Search sweep.

##### Migration 41 Codex Replay Scope

Migration 41 replays only active Codex transcripts through the modern message extractor while preserving last-good analytics until replacement succeeds.

Active `ok` Codex source rows become `stale`, retaining fingerprints and child rows; suppressed, failed, and Claude sources remain unchanged. The provider-scoped Session Search marker is rearmed, and one v41 row makes restart idempotent.

##### Modern Codex Turn Extraction

Modern Codex `response_item` user and assistant messages produce retained response pairs, while mixed-format transcript copies do not inflate turn counts.

User `input_text` and assistant `output_text` become messages and runtime events. Adjacent cross-format messages with equal role and text within 10 ms coalesce in favor of `response_item`; unmatched legacy messages remain authoritative.

##### Codex Identity Reingest Idempotence

A retained spawned Codex rollout rebuilds complete runtime and model attribution without accumulating replay duplicates or retained-history counts.

After whole-root reconciliation, every sidechain event has its native agent id and no `(session, timestamp, kind)` duplicate. Unchanged and grown reparses preserve retention aggregates, honor the watermark, and expose a non-null child id through model history.

##### Empty Legacy Archive Cleanup

A fresh install renames five empty tables and has no history worth keeping, so migration 30 must drop those archives instead of leaving dead tables in every new database.

Retention is a recovery mechanism for existing corpora only; without this the schema of every new install would permanently carry five unqueried tables.

##### Schema Ceiling Refusal

A database written by a newer build cannot be downgraded in place, so `Storage::init` refuses it instead of starting an app that would silently record nothing.

A version at [[src-tauri/src/storage.rs#MAX_SUPPORTED_SCHEMA_VERSION]] still opens; anything above it fails with the machine-readable `SCHEMA_TOO_NEW:` prefix callers match on. The refusal is a hard stop — the refused database's `schema_version` must be unchanged afterwards.

##### Batched Unchanged Source Refresh

[[src-tauri/src/storage.rs#Storage#refresh_unchanged_transcript_analytics_sources]] keeps a batch-shaped storage contract for per-source stale detection, although production now calls it only for one unchanged live source.

The storage-level test passes multiple descriptors to pin the contract: return exactly the keys that did not update, including a row already stamped past the prepared generation, and roll the whole transaction back on a mid-batch failure. Whole-root reconciliation never calls this helper.

##### Unchanged Root Pass Writes Nothing

A whole-root pass over a root whose every source is unchanged must not write to `transcript_analytics_sources` at all.

A reconciled Claude root is restamped with an impossible `last_attempt_at_ms` sentinel; replaying the pass must leave that sentinel and the row's `seen_generation` exactly as they were, and the row must still survive the pass's own prune. The bulk restamp this replaces is what made an idle pass write tens of megabytes of WAL on a real corpus.

##### Content-Deterministic Failure Fingerprints

Only a persisted content-deterministic classification failure whose path and `mtime_ns`/size fingerprint still match must not be re-read, re-parsed, or re-diagnosed on every pass; failures without a fingerprint retry.

Stable invalid UTF-8, resource budgets, native identity, and Pi protocol parse failures are content-deterministic. Metadata I/O, storage, graph, and drift failures have no rejection checkpoint. Live and retained attempts use the same classification.

The fixture marks a cleanly parsing transcript `failed` at its current fingerprint, so an `ok` status after the next pass would prove it was reparsed. The status and diagnostic sentinel must stay untouched. Appending moves the fingerprint and retries in full. A current-policy rejection remains settled during forced reingest; a parser-policy change requires a new attempt.

##### Discovered-Set Prune

[[src-tauri/src/storage.rs#Storage#prune_transcript_analytics_sources_for_root]] deletes exactly the non-suppressed rows the pass did not enumerate, because a stale `seen_generation` no longer means absence.

A discovered source seeded behind the pass generation keeps its row, generation, and all six owned tables; an undiscovered source at the same generation loses all of them. A source stamped past the pass generation — a live commit racing the pass — survives even though the pass never enumerated it.

##### Runtime Totals Across Native Chains

`get_llm_runtime_stats` sums per native chain, so a parent and its sub-agent chains each contribute their own active interval.

Sibling sub-agents whose windows overlap in wall-clock time must not be merged into one interval, and no chain may be counted twice. The same fixture pins the `INDEXED BY idx_se_timestamp_chain` plan for range analytics. Session projection instead reads only listed provider/root/host candidates through retained source, hourly, turn-state, and event indexes. Lifetime family totals stay null until runtime backfill completes and remain independent of the selected token range. An observed agent's exact successfully reconciled source can publish its own runtime while that global historical backfill is incomplete or failed; failed sources and absent chains stay null. The same covered chain loop separately counts distinct sidechains and sums only their runtime; root runtime never enters those agent fields. Root current-turn evidence comes only from the root open tail. At one backend timestamp, root and observed-open sidechains advance under the 5-minute continuity or 3-hour tool-wait cap, and a chain waiting on a sub-agent does not advance. Terminal and timeout cases freeze accrual, while concurrent accruing chains contribute independently.

##### Workflow-Nested Sub-Agent Discovery

[[src-tauri/src/sessions.rs#collect_claude_jsonl_candidates]] recurses the whole `subagents/` subtree, so Workflow-spawned agents nested at `subagents/workflows/wf_<id>/agent-*.jsonl` are discovered alongside flat `subagents/agent-*.jsonl`.

A real projects dir with a parent `<uuid>.jsonl`, a flat sub-agent, and a workflow-nested sub-agent (leaner first record: no `cwd`/`gitBranch`/`version`) returns all three, tags only the two agents `is_subagent`, and excludes a nested `journal.jsonl`. This is the discovery stage the direct-DB runtime test cannot exercise.

##### Claude Identity Anomaly Skipping

[[src-tauri/src/transcript_analytics.rs#resolve_claude_native_identity]] skips a stray record and counts it instead of rejecting the whole source.

A record copied across a fork with its prior `sessionId` is counted into [[src-tauri/src/transcript_analytics.rs#TranscriptRecordDiagnostics]] with the ordinal of the offending line, never adopted as identity, while a later conforming record still backfills a `cwd` the first record omitted.

##### Claude Layout Hint Mismatch

A retained-layout disagreement is one anomalous fact about an otherwise usable source, so it is counted rather than discarding every row.

A parent transcript discovered under the sub-agent layout hint still resolves its parent identity and records one `layout_hint_conflicts`; agreeing parent and sub-agent layouts record none. This replaced the former hard `LayoutConflict` rejection, mirroring `model_usage.rs::accept_claude_native_source`.

##### Claude Source Without Identity

Skipping anomalies must not degrade into accepting a source that has no valid identity at all.

Records with no `sessionId`, and a sidechain record with no `agentId`, are individually skippable — but a source made only of those still fails with `MissingNativeIdentity` rather than being stamped under a guessed root.

##### Freshness Fingerprint Short-Circuits

[[src-tauri/src/transcript_analytics.rs#classify_transcript_source_freshness]] decides reparse without extracting rows, and each short-circuit must fire on exactly its own condition.

Eight cases pin the ladder: identical mtime and size skip the digest entirely (including an in-place rewrite that preserves both, which stays trusted by design); mtime drift falls through to a digest that may match or reparse; and a missing stored digest, a `failed` status, a row with no last-good identity, or a row recorded for another path all refuse the fast path. Every unchanged verdict carries the current generation in a refresh descriptor for the live path; whole-root identity classification drops it and proves survival through the discovered set.

##### Fast Path Avoids Source Reads

The fingerprint short-circuit must return without opening the file, not merely without parsing it.

A sparse fixture larger than [[src-tauri/src/transcript_identity.rs#RETAINED_TRANSCRIPT_MAX_BYTES]] would raise `SourceTooLarge` on any read, so an unchanged verdict is proof the contents were never touched — the property that makes startup reconciliation cheap on a corpus of thousands of unchanged sources.

##### Forced Reparse Bypasses Short-Circuits

`force_full_reparse` threads the durable reingest marker through classification and must bypass both short-circuits, without ever bypassing suppression.

The fingerprint fast path and a matching content digest both yield `Changed` under force while the same fixture short-circuits without it — otherwise the flag would prove nothing. Suppressed status and a suppressed digest marker are honoured under force, because suppression is a user deletion, not a staleness verdict.

##### Forced Reparse Reads The Source

Under force, classification must actually read a source whose fingerprint matches.

An oversized fixture with a matching stored fingerprint raises `SourceTooLarge`, which only an actual read can produce — distinguishing a real bypass from a flag that merely relabels the verdict.

##### Retained Transcript Size Cap

[[src-tauri/src/transcript_identity.rs#read_stable_transcript]] enforces the 256 MiB retained cap from `metadata().len()` before allocating anything.

The guard is what keeps one pathological transcript from exhausting memory during a whole-root pass, and it must reject on apparent length rather than after a partial read.

##### Identity Comparison Excludes Cwd

[[src-tauri/src/transcript_analytics.rs#native_identity_matches]] compares only the fields that decide cross-source root membership.

A differing or absent `cwd` still matches, because `cwd` is descriptive origin and a last-good registry row can legitimately carry a different one than a fresh parse. Chain id, source session id, parent chain id, and agent id each independently break the match.

##### Commit-Time Identity Drift

Because the two reconciliation phases read at different times, a file that changes in between must not be stamped with the root resolved from its old identity.

Committing a source whose parsed identity no longer matches the inventoried one fails with `SourceIdentityDrift`, retaining last-known-good rows instead of silently reparenting them. A source that differs only by `cwd` still commits, so a moved checkout is not mistaken for drift.

##### Codex Identity Restatement And Cycles

[[src-tauri/src/transcript_identity.rs#resolve_codex_native_identity]] keeps the first child identity while tolerating consistent ancestor and spawn restatements and refusing everything else.

Legacy `source.subagent.thread_spawn` and modern top-level `thread_source: "subagent"` both mark a Codex sidechain. Parent precedence is top-level `parent_thread_id`, nested spawn parent, then `forked_from_id`; spawned chains use their own thread id for both `chain_id` and `agent_id`.

`agent_nickname` is first-non-null display metadata. It never participates in identity comparison or row keys. Tests cover both schema eras, user and no-spawn roots, agreeing and conflicting spawn restatements, ancestor chains, dropped parents, unrelated sessions, cycles, and degenerate metadata.

#### Code and Runtime Metrics

Tables for tracking active LLM session time, per-turn response latency, and cached git commit history per project.

- **session_events** — Runtime events carry `(provider, source_key, event_key, session_id, chain_id, parent_chain_id)` plus agent, timestamp, kind, UUID, and sidechain attribution. Migration 30 deduplicates owned rows by `(provider, source_key, event_key)` and source-less rows by `(provider, session_id, event_key)` through separate partial unique indexes.
- **response_times** (legacy for runtime card; still consumed by Sessions breakdown and sub-agent tree) — Per-turn latency carries the same source/root/chain lineage. Owned identity is `(provider, source_key, chain_id, timestamp)`; source-less identity substitutes `session_id` for `source_key`.

Migration 32 adds `idx_se_timestamp_chain(timestamp, provider, chain_id, is_sidechain, kind, session_id)`. The incomplete-backfill raw fallback pins this covering range index so its plan stays safe before optional manual maintenance has created `sqlite_stat1`; [[src-tauri/src/storage.rs#ensure_startup_indexes]] recreates it on every open. Completed hybrid reads instead drive from the small per-source state table and perform one correlated last-event seek through migration 31's `idx_se_provider_chain_timestamp(provider, chain_id, timestamp)`. This avoids materializing 1.5M open-turn rows on the frozen corpus while retaining the per-source finalized-rowid guard.

`get_llm_runtime_stats(range, scope)` uses raw `session_events` while runtime backfill is pending, running, or failed, reading from one tool-wait cap before the window so it finds every turn reaching into it. Once complete, finalized turns come from `runtime_turns` rows whose bounds overlap the window; open tails come from state rows whose recorded last event is at most one cap before the window, so dormant tails are skipped before their last-event seek. Both paths clip every turn to the exact window, count each overlapping turn once, and prorate the seven sparkline buckets by overlap, so a turn that straddles the window start contributes only its share. Closed turns never depend on wall time. [[src-tauri/src/storage.rs#runtime_open_turn_end]] credits a trailing `asst_tool_use` through `min(now, tool_use + 3h)` while it may still be running; once the cap passes with no result nothing shows the call ran, so it is credited nothing, and sealing it into `runtime_turns` keeps that rule. A session close is evidence instead: sealing at close credits a pending call through the close. Ordinary open turns end at their last event. Distinct sessions stay provider-qualified, suppressed sources are filtered at read time, and `parent_only` uses source lineage.

Every parser classifies a record's tool calls with `SessionEventKind::for_tool_calls` in [[src-tauri/src/sessions.rs]]. Calls that only wait for a person (Pi `ask_user_question`/`ask_user`, Claude `AskUserQuestion`, Codex `request_user_input`) become `asst_human_wait`; calls that only wait for another agent chain (pi-subagents `subagent`, `subagent_wait`, `contact_supervisor`, Claude `Task`/`Agent`, Codex `wait_agent`/`wait`) become `asst_agent_wait`; any other tool keeps the record `asst_tool_use`, because that work is counted nowhere else. Pi tool calls on an `error` or `aborted` message never execute, so they emit `asst_text` instead of a tool use that would wait forever. Remote pushes narrow a declared tool use by the message's own tool names the same way.

Codex extraction maps legacy user and agent text, modern user `input_text` and assistant `output_text`, reasoning, function/custom calls, and call outputs into the runtime event kinds. Developer, administrative, and empty message items do not become runtime text events. Stable native identities or source record ordinals keep source replay deterministic.

Claude records may emit multiple ordered runtime events when one content array combines thinking, text, and tool blocks. Stable per-record ordinals distinguish each event. User tool results precede same-record text and assistant tool use follows thinking/text, preserving the tool-wait transition while retaining every semantic marker.

- **git_snapshots** — Cached git history per project (project unique, commit_hash, commit_count, raw_data).

#### Metadata

Key-value configuration and schema migration version tracking.

- **settings** — Key-value config storage.
- **schema_version** — Migration version tracking (currently v52). Migration 20 truncates `response_times` and `tool_actions` (regenerable from transcripts) and sets a `subagent_reingest_pending` flag in `settings`; migration 21 adds `skill_usages` and sets `skill_usage_reingest_pending` so the next [[backend#Session Indexing]] sweep clears `index_state.json` mtimes and re-reads JSONL transcripts to backfill recognized skill-use rows. Migration 22 adds `cwd` and `hostname` columns to `skill_usages` plus the `idx_skill_usages_skill_cwd` index, and re-arms `skill_usage_reingest_pending` so historical rows refill from JSONL transcripts on the next [[backend#Session Indexing]] sweep. Migration 26 adds the `session_events` table with its unique-on-identity index and sets a `runtime_event_reingest_pending` flag so the next [[backend#Session Indexing]] sweep also clears mtimes and refills `session_events` from JSONL transcripts. Migration 27 adds the [[backend#Database#Schema#Hook Invocations]] `hook_invocations` table with one UNIQUE expression index (identity + agent_id COALESCE) plus four secondary indices (provider+timestamp, provider+session, identity+timestamp, identity+cwd), and sets a `hook_invocation_reingest_pending` flag so the same sweep replays the new attachment extractor across every Claude transcript. Migration 28 adds normalized model observations, retained-source ownership, and the singleton state that separates backfill lifecycle, root completeness, source-total publication, and bounded progress counters. Migration 29 adds the nullable indexed `derived_model_id` attribution column to `model_usage_observations`, nulls the `mtime_ns`/`content_sha256` fingerprints on active `ok` sources so their transcripts are treated as changed, and re-arms `model_backfill_state` to pending under a bumped generation with a `migration` trigger so the next startup pass genuinely re-parses and re-attributes existing evidence. Migration 30 adds [[backend#Database#Schema#Source-Owned Transcript Analytics]] and its durable rebuild marker. Migration 31 adds the native-chain runtime index and the project-rename table removed by migration 38. Migration 32 adds the covering runtime-window index described in [[backend#Database#Schema#Code and Runtime Metrics]]. Migration 33 adds the nullable indexed `lines_added`/`lines_removed` columns to `tool_actions` and re-arms the shared `transcript_analytics_reingest_pending` marker (the same durable flag migration 30 uses) so the next source reconciliation re-parses every transcript and backfills real counts computed before the 10KB `full_input` truncation. Migration 34 permanently drops the unused `tool_actions_legacy_v30` archive. It stamps the database at v34, so older builds refuse it and there is no downgrade path; `DROP` alone reclaims no filesystem bytes, which the separate user-triggered compact operation recovers with `VACUUM`. Migration 35 adds [[backend#Database#Schema#Retention aggregates]]. Migration 36 adds nullable source and account identity columns to `usage_snapshots`. Migration 37 adds [[backend#Database#Schema#Hourly Analytics Rollups]] without backfilling them. Migration 38 drops the orphan `project_path_renames` table. Migration 39 adds the nullable model-source nickname and clears only replayable Codex analytics before arming its provider-scoped Session Search sweep. Migration 40 removes retired continuity telemetry. Migration 41 marks active Codex analytics stale and rearms provider-scoped search replay so retained modern messages backfill turn counts without deleting last-good rows first. Migration 42 adds Pi ephemeral-session origin, migration 43 adds deduplicated pushed Pi usage plus store-only native cost fields, migration 44 owns legacy live evidence, migration 45 compacts its runtime tail, migration 46 installs verified backup, host-qualified Pi ownership, lifecycle/receipt tables, and persisted-source replay markers, migration 47 retires reporter-health storage, and migration 48 installs the analytics capture schema, explicit turn/summary token-snapshot identity, generalized backup/preflight recovery, and the Pi-scoped analytics reingest marker. Migration 49 adds rejection checkpoints. Migration 50 rearms Pi analytics replay for confirmed skill-load extraction. Migration 51 converts an unfinished Pi replay marker to per-source fingerprint invalidation, preserving completed work across retries without changing table shapes. Migration 52 renames `runtime_hourly` to the per-turn `runtime_turns` immediately after migration 37 runs, so migrations 44 and 45 already fold into it. It then invalidates every unsuppressed transcript fingerprint once, so all providers re-parse for Pi sub-agent lineage and the wait event kinds. It clears raw-backed runtime rows and bookmarks, refolds live sources and seals them at their recorded close, and resets runtime backfill to pending; pruned legacy rows stay authoritative.

[[src-tauri/src/storage.rs#MAX_SUPPORTED_SCHEMA_VERSION]] is the highest migration this build knows how to apply, and `Storage::init` compares it against the recorded version before running any migration gate. A database written by a newer build fails initialization with a `SCHEMA_TOO_NEW:`-prefixed error rather than silently skipping every unknown migration and then failing every insert against columns it cannot satisfy. No migration gate runs and the refused database's `schema_version` remains unchanged.

## Tauri IPC Commands

The Tauri commands registered in [[src-tauri/src/lib.rs]] are grouped by feature.

### Startup Commands (2)

Two storage-independent commands keep the migration webview responsive before normal managed state exists.

[[src-tauri/src/lib.rs#get_startup_status]] returns the process-local startup snapshot, and `quit_during_startup` exits directly so neither the button nor a native close can persist the hidden main window's unrestored geometry.

### Web UI Commands (4)

The 99 entries in [[src-tauri/src/lib.rs]]'s `tauri::generate_handler!` include four desktop-only Web UI commands: configuration read/write, live listener status, and pairing-code rotation.

`set_web_ui_config` delegates to the serialized listener controller before returning the final config-plus-pairing envelope; status reflects the live listener rather than only the persisted enable flag. Expected validation, bind, rollback, storage, and pairing failures use [[src-tauri/src/web_server/mod.rs#WebUiError]] as one typed display-safe boundary.

### Usage and Token Commands (17)

Live usage and token analytics commands back provider quota, history, breakdown, and context-savings views.

`fetch_usage_data`, `refresh_usage_data`, `get_cached_usage_data`, `use_limit_reset`, `get_usage_history`, `get_snapshot_count`, `get_token_history`, `get_token_stats`, `get_activity_series`, `get_widget_activity_stats`, `get_token_hostnames`, `get_host_breakdown`, `get_session_breakdown`, `get_skill_breakdown`, `get_skill_project_breakdown`, `get_hook_breakdown`, `get_context_savings_analytics`.

[[src-tauri/src/lib.rs#use_limit_reset]] is the one usage command that spends account state: it redeems a banked limit reset for a direct login or a CPA account and returns refreshed usage, as described in [[features#Features#Live Usage View#Limit Resets]]. The browser allowlist denies it by default.

The live-usage commands now treat utilization history as `(provider, bucket_key)` data instead of assuming a single global Claude bucket label.

[[src-tauri/src/lib.rs#get_cached_usage_data]] is the network-free read the web listener uses in place of `fetch_usage_data`. It returns the in-process usage cache the desktop currently displays, falling back to saved provider statuses plus the last stored snapshots when that cache is cold. It never fetches, never stores a snapshot, and emits no event, so browser viewers cannot multiply provider egress or spend quota.

[[src-tauri/src/storage.rs#Storage#get_activity_series]] counts distinct `session_id` and distinct `cwd` per bucket. Those counts are distinct *within* a bucket and deliberately do not sum to a range total — a session spanning three buckets is counted in each — and snapshots with no `cwd` are left out of the project count instead of being folded into an invented "unknown" project. The widget's readout grid no longer draws these two series; the Usage Explorer is their remaining consumer.

[[src-tauri/src/storage.rs#Storage#get_widget_activity_stats]] answers the widget's Tools, Turns, Prompts, and Reasoning readouts as one [[src-tauri/src/models.rs#WidgetActivityStats]] on the same bucket grid, from three grouped reads in one deferred view-reader snapshot. Tool calls count every `tool_actions` row in range with `COUNT(is_error)` as the failure-rate denominator, so a range whose providers record no outcome (Claude and Codex rows currently carry NULL) reads as unmeasured rather than as a 0% failure rate. Prompts count root-chain `user_text` session events (`is_sidechain = 0`), because a subagent's prompt is the agent's message rather than the operator's, with distinct provider-qualified sessions as the per-session denominator. Turns and reasoning read `model_usage_observations` turns under the active-source predicate every other model-evidence aggregate applies; `SUM(reasoning_tokens)` stays `None` when no in-range turn reported the dimension, and the reasoning share's denominator is the output of reporting turns only, never every provider's output. Tool and prompt rows are raw and unaggregated, which is safe because retention's 30-day floor matches the 30-day cap on widget ranges.

Range-scoped reads share one displayed vocabulary — `1h`, `6h`, `24h`, `7d`, `30d`, and (where supported) `all`. `get_token_stats`, `get_host_breakdown`, `get_project_breakdown`, `get_session_breakdown`, `get_skill_breakdown`, `get_skill_project_breakdown`, and `get_hook_breakdown` take a `range` string instead of the earlier `days: i32`, so hour-granular selections are not rounded up. [[src-tauri/src/storage.rs#range_to_duration]] also enumerates only four internal comparison ranges: `2h`, `12h`, `2d`, and `14d`. Token, code-history, and runtime readers share that duration helper, making each internal lower bound exactly twice its displayed window without accepting arbitrary range grammar. Code-history bucket widths divide those windows at the current/prior midpoint, while comparison token rows stay intact so downsampling cannot fold evidence across it. `ModelRange` retains its separate public enum and gains no internal comparison variants. Only `learning.rs` still requests one of these (`14d`); the widget dropped its comparison fetch when the readout trend chips were removed, so the remaining three are an accepted grammar with no current caller rather than a live path.

Claude live usage comes from `https://api.anthropic.com/api/oauth/usage?cedar_ember=1` via [[src-tauri/src/fetcher.rs#fetch_claude_usage]] using the local OAuth token and Claude Code's `claude-cli/<version> (external, cli)` user agent from [[src-tauri/src/config.rs#claude_user_agent]], never below the verified reset-capable version floor; the same response carries the banked resets parsed by [[src-tauri/src/fetcher.rs#parse_claude_resets]]. If that native path fails while Pi is enabled, [[src-tauri/src/integrations/pi.rs#oauth_bearer_token]] asks the Pi CLI for an `anthropic` bearer with at least five minutes remaining and retries the same API; Quill never reads or writes Pi's refresh token. [[src-tauri/src/fetcher.rs#parse_buckets]] reads the flat top-level keys — `five_hour` ("5 hours") and `seven_day` ("7 days") still drive the aggregate windows and the tray indicator's short/weekly metrics. The API moved per-model weekly limits out of the flat `seven_day_sonnet`/`_opus`/`_cowork`/`_oauth_apps` keys (now returned as `null`) into a structured `limits` array; [[src-tauri/src/fetcher.rs#parse_scoped_weekly_limits]] reads each `kind: "weekly_scoped"` entry and emits a `UsageBucket` labeled by `scope.model.display_name` (e.g. `Fable` from the codenamed `omelette` slot), keyed `weekly_scoped_<model>` with `sort_order: 1`, deduped by label against the flat buckets. [[src-tauri/src/cpa/quota.rs#parse_claude_usage]] reuses that normalization, account-qualifies each key, and maps the legacy `iguana_necktie` fallback onto `weekly_scoped_fable` so mixed CPA account response shapes still aggregate into one Fable window. The `session` and `weekly_all` limits are skipped because the flat keys already cover them. Because the API returns dropped keys as `null`, their last snapshot would otherwise linger as a ghost tile in the cached live view; [[src-tauri/src/storage.rs#Storage#get_latest_usage_buckets]] prunes any bucket whose newest snapshot is more than an hour older than the provider's most recent fetch (buckets from one fetch share a timestamp, so a paused provider prunes nothing), while history and stats queries read snapshots directly and are unaffected.

Codex live usage now comes from `codex app-server` `account/rateLimits/read` instead of transcript-only scraping. The backend normalizes the returned `rateLimitsByLimitId` map into provider buckets so Quill can store both the base Codex windows and model-specific limits such as Codex Spark in the same usage tables, while preserving the legacy base Codex bucket keys for history continuity. Model-specific `limitName` values are abbreviated for display via [[src-tauri/src/fetcher.rs#abbreviate_codex_model]]; Codex Spark limits omit the model version (`GPT-5.3-Codex-Spark` → `Spark`), while other names drop the redundant `GPT-` prefix and `-Codex` infix. The fetcher shares the one-shot stdio helper described in [[infrastructure#Infrastructure#Codex Integration Deployment#App-Server Request Contract]], which resolves the Codex executable path, augments the user's login-shell `PATH` with the launcher and symlink-target directories so Node-backed npm installs still start from desktop-launched Quill, ignores unrelated frames such as the `initialize` response, and deserializes only the matching request id. Usage polling passes a thirty-second deadline because the request round-trips to the ChatGPT backend. If the direct app-server request fails while Pi is enabled, Pi exports a short-lived `openai-codex` bearer and Quill sends it plus the JWT payload's ChatGPT account id to the WHAM usage API, normalizing its primary and secondary windows. If that fallback is unavailable, the fetcher uses transcript `token_count` `rate_limits`. Only the app-server read reports `rateLimitResetCredits`, so [[src-tauri/src/fetcher.rs#fetch_codex_usage]] returns resets as unknown from either fallback and the poller keeps the last reported ones.

MiniMax live usage comes from the coding plan API at `api.minimax.io` via [[src-tauri/src/fetcher.rs#fetch_minimax_usage]]. It reads the API key from the SQLite settings table and parses the `model_remains` array into 5-hour and weekly `UsageBucket` entries, filtering out models with zero quota.

`get_session_breakdown` now accepts optional provider and limit arguments so Codex live views can request a provider-scoped active set without being crowded out by Claude sessions.

`get_session_breakdown` remains provider-agnostic at the row level and rolls up parent plus subagent token and response rows. The retained base query initializes family and agent runtime totals plus `observed_agents` to null with `observed_only: false`. The Tauri command passes the live tracker's folded identities into retained selection, then overlays that fold by exact provider and root session plus trimmed short-form ASCII-case-folded hostname. Matching retained rows gain exact open-agent membership and valid current-process activity without changing their display hostname, including rows outside the initial SQL limit and rows without cwd; only roots with no retained row require a range-matching folded session with validated root cwd to synthesize, carrying `observed_only: true`. The newest valid root Stop, Claude StopFailure, or SessionEnd is projected afterward, followed by lifetime runtime from completed hourly rollups plus open tails. Family runtime sums every native chain; agent count and runtime include retained sidechains only; each observed agent receives only its exact successfully reconciled chain runtime and accrual bit even if unrelated historical runtime backfill is incomplete or failed. Failed or absent observed chains remain unknown. Lifetime aggregates still publish only after runtime backfill completes. Source-less Pi sessions deliberately keep family and agent runtime evidence null rather than reporting zero. Provider, session, and hostname remain isolated; a measured `0` is preserved and missing evidence stays null. Invalid, stale, filtered, or out-of-range roots never synthesize; terminal projection can immediately mark a newly synthesized row inactive. The base SQL contains no live-agent, runtime, retention, or hook-audit enrichment.

The query first materializes range-, provider-, and hostname-scoped token groups and ranks them with a range-bounded indexed response-time maximum. It enriches the requested top-N plus exact retained identities the tracker holds live state for; the overlay then applies live activity, deterministic ordering, and the final limit. That same enrichment phase fills `model_id` with each candidate's ranked primary model from `model_usage_observations` — the token-then-turn-ranked derivation [[backend#Backend#Database#Schema#Model Analytics Evidence]]'s `get_model_sessions` uses, correlated per candidate rather than re-scanning the corpus, so it never touches the ranking stage above it. A retained row keeps this label after aging out of live coverage; the overlay's own live-folded model still outranks it whenever the fold has folded one, since that is newer evidence. After the overlay, [[src-tauri/src/storage.rs#Storage#populate_session_analytics_evidence]] joins two nullable fields onto every final row, live-only rows included: `session_name` from the analytics registry through the same bounded chunked lookup search enrichment uses, and the range-scoped `failed_tool_calls` count from `tool_actions.is_error` — NULL when no in-range tool row carries error evidence, because unmeasured is not zero failures. Historical transcript and analytics storage remain available to their owning readers but do not project current agent or runtime state.

`get_skill_breakdown` returns recognized skill-use counts from the `skill_usages` table for the widget's Skills breakdown mode. It accepts the active range string, optional Claude/Codex provider filter, all-time mode, and a capped limit; the widget always sends `all_time = false`, while other callers may still request all retained skill history. Rows sort by `total_count DESC, skill_name ASC` and include provider sub-counts plus `last_used` and a `project_count` (`COUNT(DISTINCT cwd)`) carried on each row. The widget renders one flat row per skill and has no project drilldown, so `project_count` is informational there.

`get_skill_project_breakdown` returns per-(project, hostname) counts for a single skill within the active analytics scope, retained for the per-skill project drilldown; the widget's compact Skills mode does not call it today. It accepts `skill_name`, the active range string, optional Claude/Codex provider filter, all-time mode, and a capped limit; rows sort by `total_count DESC, last_used DESC, project ASC` after applying [[src-tauri/src/storage.rs#compute_subdir_parent_map]] subdir merge so `/a/b/c` folds into `/a/b` exactly like the Projects breakdown. Rows whose transcripts lack `cwd` are preserved as a null-project bucket so expanded counts sum to the parent skill total.

`get_context_savings_analytics` returns range-scoped summary totals, timeseries buckets, grouped breakdowns, and recent append-only events for the widget's [[features#Widget Views#Context View]]. Token values are approximate `ceil(bytes / 4)` estimates, while byte counts and event counts are exact where producers can measure them.

Cacheable analytics IPC calls emit an info-level `analytics_cmd` timing record
with range, provider, cache state, and elapsed milliseconds. The record is
gated by the info log level, so it adds no elapsed-time calculation when
observability is disabled; before each command's cache map is wired it reports
`cache=miss` and retains the same stable log shape for later cache work.

### Model Analytics Commands (5)

Model analytics IPC exposes overview, outcome-aggregation, paged-session, session-detail, and backfill operations through one structured, user-safe error contract.

[[src-tauri/src/lib.rs#get_model_usage_overview]] validates the fixed time range and optional provider before reading the one-snapshot Models-page overview described in [[backend#Database#Schema#Model Analytics Evidence]] off the async command thread.

[[src-tauri/src/lib.rs#get_turn_outcomes]] validates the same fixed range and optional provider, then aggregates [[src-tauri/src/storage.rs#Storage#get_turn_outcomes]]: turn-kind rows carrying persisted `stop_reason` or `had_error` evidence, partitioned per session, per attributed model (a null model id is the factual pre-attribution bucket), and per fixed overview-width window, each grouping summing back to the response totals. Denominators count only NOT NULL evidence — `stopReasonTurns` for aborted/error/length rates and `errorEvidenceTurns` for the error flag — so providers that do not yet record outcomes are excluded rather than read as success, and windows without evidence are omitted rather than reported as zero rows. Outcome columns exist only on raw observations, so evidence pruned with its raw rows leaves the aggregation.

[[src-tauri/src/lib.rs#get_model_sessions]] validates the fixed range and exact provider-qualified opaque model ID, preserves the storage-owned 20-row null default, and clamps signed numeric limits to 1–100 before platform-independent conversion. Malformed, foreign, or stale opaque cursors return `invalid_cursor` without exposing cursor diagnostics.

[[src-tauri/src/lib.rs#get_session_model_history]] validates provider and range before loading one provider-owned session. Missing in-range retained evidence returns `not_found`, distinct from storage failure.

[[src-tauri/src/lib.rs#retry_model_history_backfill]] reserves scheduling before advancing the durable retry generation, returns current state when that retained pass is already scheduled or running, and treats an unowned persisted `running` row as interrupted work. A live-source owner can release the shared process permit before the pending pass starts.

Storage and blocking-task failures stay in local logs. All four commands return only the bounded serialized model analytics error envelope, and model IDs use shared opaque Unicode validation without a catalog or version allowlist.

### Indicator Commands (2)

`get_indicator_primary_provider` and `set_indicator_primary_provider` keep one backend-owned indicator model shared across the tray title, tray summary rows, and the integrations menu.

`set_indicator_primary_provider` persists the configured provider in the settings table, recomputes the resolved indicator state from the shared usage cache or fallback rows, and emits `indicator-updated` so the tray summary and integrations menu stay synchronized without a second polling path.

A Claude reading with a weekly window and no 5-hour window is complete, not degraded: verified Ultra accounts have no 5-hour limit and the usage API omits it. [[src-tauri/src/indicator.rs#state_is_weekly_only]] identifies that state so the title reads `63% · <weekly reset>` instead of `-- · -- · 63%`, the status stays `ready` with no short-window warning, and the tray summary rows read `Now: no 5-hour limit` and `Resets: <weekly reset>`. Codex and MiniMax always carry a short window, so its absence there remains degraded.

### Project and Session Management (3)

`get_project_tokens`, `get_session_stats`, `get_project_breakdown`.

The manage-data deletion and rename commands (`delete_host_data`, `delete_session_data`, `delete_project_data`, `rename_project`) and their storage helpers were removed; no shipped surface invoked them.

### Integration Commands (15)

Commands for detecting providers and running install/uninstall flows, plus per-provider and global feature toggles.

Provider setup state survives app restarts in the settings table. The downgrade-readable `integration.providers.v1` array contains only Claude, Codex, and MiniMax; `integration.provider.pi.v1` stores Pi separately. Current readers merge both keys, prefer Pi's sidecar over a mixed legacy Pi entry, and parse legacy entries independently so unknown providers cannot discard known choices. The writer updates both keys atomically, which lets a pre-Pi build change legacy providers without erasing Pi. Three global feature flags — `context_preservation.enabled` (default false), `feature.activity_tracking.enabled` (default true), and `feature.context_telemetry.enabled` (default true, gated on context preservation) — drive which optional Quill assets get deployed into Claude Code and Codex.

The `confirm_enable_provider` command accepts an optional `api_key` parameter used by service-only providers like MiniMax and reads the global `IntegrationFeatures` from storage so newly-enabled providers inherit the current feature set automatically. `get_context_preservation_status` also reports whether historical context-savings events exist which the widget Context view uses to distinguish an unconfigured store from an empty range; the view itself is always registered in the switcher.

`rescan_integrations` drops the cached login-shell PATH (see [[src-tauri/src/config.rs#refresh_shell_path]]) and re-runs detection so users who edit their shell config or install a CLI mid-session can pick it up without restarting Quill. Failed CLI detections persist the candidate paths inspected on `ProviderStatus.lastDetectionAttempts` so the integrations menu can show why a provider is "N/A" despite being installed.

`set_minimax_api_key` updates a stored MiniMax API key in place (no disable/re-enable round-trip) and emits `integrations-updated`.

`set_cpa_account_enabled` toggles one account's CPA routing, as described in [[features#Features#Settings Window#CPA Account Controls]].

`set_cpa_connection`, `clear_cpa_connection`, and `get_cpa_connection_status` own the CPA service-source lifecycle. Connect accepts a loopback URL plus management key and returns typed smoke verdicts without returning or logging the key. Status exposes only URL/configured state. Clear removes both connection keys, every `usage.cpa.*` key, CPA raw/hourly rows, and invalidates the usage-cache epoch; all mutations run under the shared integration guard.

`get_integration_features` returns the resolved `IntegrationFeatures` struct. `set_activity_tracking_enabled`, `set_context_telemetry_enabled`, and `set_brevity_enabled` each save their flag, reinstall every currently-enabled provider via [[src-tauri/src/integrations/manager.rs#apply_features_to_enabled_providers]] (which also re-syncs brevity blocks via `sync_brevity_blocks`), and emit `integration-features-updated`. The existing `set_context_preservation_enabled` follows the same path so all four feature toggles share one sync function.

`get_provider_statuses`, `rescan_integrations`, `confirm_enable_provider`, `confirm_disable_provider`, `get_context_preservation_status`, `set_context_preservation_enabled`, `set_minimax_api_key`, `set_cpa_connection`, `set_cpa_account_enabled`, `clear_cpa_connection`, `get_cpa_connection_status`, `get_runtime_settings`, `set_runtime_settings`, `get_integration_features`, `set_activity_tracking_enabled`, `set_context_telemetry_enabled`, and `set_brevity_enabled`.

At startup, [[src-tauri/src/integrations/manager.rs]] verifies enabled, detected Claude and Codex providers against the stored context-preservation setting. Codex verification resolves the install-state home, parses semantic feature/MCP values, and requires `hooks/list` to return every exact Quill handler enabled and trusted; substring matches no longer count as installed. Hook discovery uses a process-only local-provider override, so verification and repair do not initialize model-provider authentication or change the saved provider configuration. Missing or stale assets trigger an idempotent reinstall, while repair failures leave the provider enabled but persist `last_error` and an error setup state. After hook repair, the retirement pass removes obsolete session-context artifacts and rows while preserving the working-context store and unrelated analytics; provider-hook cleanup must succeed before data purge begins.

### Runtime Settings Commands (2)

Single IPC pair backing the [[features#Settings Window]]'s Performance, General (always-on-top), and Learning (rule watcher) tabs.

`get_runtime_settings` returns the resolved `RuntimeSettings` struct with `live_usage.enabled`, `live_usage.interval_seconds`, `rule_watcher.enabled`, and `always_on_top` clamped to safe ranges (live: 60–600s). `set_runtime_settings` and the tray checkitem share [[src-tauri/src/lib.rs#apply_runtime_settings]]: a nonblocking gate rejects concurrent writers, then the admitted transition derives prior topmost state from persisted settings, requires the main window for a changed topmost value, submits `WebviewWindow::set_always_on_top` before any save, commits all runtime keys through [[src-tauri/src/storage.rs#Storage#set_settings_atomically]], synchronizes the checkitem, and emits `runtime-settings-updated`. The gate cannot block the event-loop tray handler while an async IPC worker waits for menu work marshalled to that thread; a rejected tray event restores its auto-toggled checkmark from the currently committed setting. The native setter reports request submission, not compositor acknowledgement; an API error aborts the transition, while X11/Wayland policy can still delay or ignore a successfully submitted request. Any reported persistence, menu, or emit failure compensates the native state, persisted values, checkmark, and crash-reporting state already changed, returning the primary failure plus rollback failures. The tray uses its captured `CheckMenuItem::is_checked()` value as desired state because muda toggles it before dispatching `MenuEvent`; it never inverts the potentially lagging window getter. Startup uses [[src-tauri/src/lib.rs#load_runtime_settings]] to initialize the main window and tray checkmark. Missing `always_on_top` values resolve to `false` through [[src-tauri/src/models.rs#RuntimeSettings]], while saved preferences remain unchanged. The former `widget_ui_v1` seed is no longer applied.

### Retention policy commands

The read/write pair over [[backend#Backend#Database#Retention policy primitive]], kept out of the wholesale-saved `RuntimeSettings` because a retention window is consented to one value at a time, not saved alongside unrelated toggles.

[[src-tauri/src/lib.rs#get_retention_policy]] returns the three `settings` rows
as one [[src-tauri/src/retention.rs#RetentionPolicy]]. It is cheap settings
reads only — no scan, no quiesce lease, no `spawn_blocking` — so the settings
surface can render the configured window and the last-run audit record without
contending with an in-flight maintenance operation.

[[src-tauri/src/lib.rs#set_retention_policy]] writes `retention.window_days` and
returns the refreshed policy. It never touches `retention.watermark` and never
deletes a row. [[src-tauri/src/lib.rs#apply_retention_policy]] is the testable
core: it validates **before** writing, so only
[[src-tauri/src/retention.rs#RETENTION_WINDOW_PRESETS]] and `None` are accepted
and every other value errors with the stored window untouched. This validation
*is* the 30-day floor. The floor is what makes `get_code_stats`,
`get_code_stats_history` and `get_llm_runtime_stats` provably unaffected by
retention — `range_to_duration` caps every range-based reader at 30 days — so a
`7` slipping through the command boundary would silently revoke that guarantee
rather than merely prune more aggressively. The primitive re-checks the same
list on write and on read; the command boundary is the outermost of the three.

#### Retention Policy Command Test Specs

The command layer owns one spec: that the preset list is a closed set at the
boundary the frontend actually calls, since that is where a user-supplied value
first enters.

##### Preset Rejection

`set_retention_policy` accepts exactly 30, 90, 180, 365 and `None`, and rejects
every other value with an error that leaves `retention.window_days` unchanged.

The rejected set covers 7, 1, 0, -90 and 45, the 29/31 and 366 boundaries
either side of the preset list, and both `i64` extremes.

Asserting the *unchanged* half matters as much as the rejection: a validator
that errors after a partial write would leave the database configured with a
window nobody consented to, which is exactly the failure the floor exists to
prevent.

### Retention preview command

[[src-tauri/src/lib.rs#preview_retention]] is the consent gate: it counts exactly what a prune would remove and mints the `cutoff` token the destructive run demands, which is what makes a run backend-side unreachable without a preview.

The guarantee is structural rather than procedural. `run_retention_maintenance`
accepts only a `confirmed_cutoff`, and this command is the only thing that
produces one, so a UI that forgot to ask cannot prune — the backend refuses on
its own. [[src-tauri/src/retention.rs#derive_retention_cutoff]] is called
**once**, here, and the value travels to the run verbatim; a cutoff re-derived
inside the run would sit later than the one the user approved and delete rows
this preview never counted.

The counts are exact, not estimated, because the preview runs the *same*
[[src-tauri/src/retention_engine.rs#scan_doomed_rows]] pass the run does, under
the same ingest quiesce lease — taken through
[[src-tauri/src/lib.rs#try_begin_ingest_quiesce]], so a preview fired while
another maintenance operation holds it returns the shared busy skip rather than
freezing — and the same `spawn_blocking` treatment as `compact_database`. Consenting to this payload is therefore consenting to the
set the run deletes, which is the whole point of the counting being shared
rather than approximated by a cheaper query.

#### Why the counting phase is where progress matters most

The preview is *nothing but* the counting phase, so a bar pinned at zero is not a cosmetic flaw here — it is the entire visible behaviour of the command.

Percentages go out through [[src-tauri/src/lib.rs#emit_retention_maintenance_progress]]
under [[src-tauri/src/lib.rs#RETENTION_PHASE_COUNTING_ROWS]] — the run's emitter
and the run's phase vocabulary, not a third event — so the Settings UI keeps one
listener pair for "previewing" and "running".
[[src-tauri/src/lib.rs#build_retention_preview]] emits one tick before the scan
opens so the phase is on screen from the first frame, and the scan's own
wall-clock heartbeat plus its per-table completion nudges carry it to 100.

#### Telling two zeroes apart

A preview that counts nothing is a skip, and *which* skip is a different sentence to the user: an empty database has no history, while a populated one simply has none old enough yet.

[[src-tauri/src/retention_engine.rs#count_owned_rows]] is what separates them. It
also closes the partition the scan opens — owned rows are exactly the doomed set,
plus the pre-cutoff rows the conformance guard kept, plus everything at or after
the cutoff — so `everything_older` falls out by subtraction instead of a third
full pass over both tables. `everything_older` is the flag that drives the blunt
"this removes all of it" confirmation copy rather than the ordinary
"older than N days" copy.

The skip vocabulary is [[src-tauri/src/lib.rs#RETENTION_DISABLED_REASON]] (no
window configured — the one case with no cutoff to return at all),
[[src-tauri/src/lib.rs#RETENTION_FRESH_INSTALL_REASON]], the run's own
[[src-tauri/src/retention_engine.rs#RETENTION_NOTHING_OLDER_REASON]], and the
shared [[src-tauri/src/lib.rs#RETENTION_BUSY_REASON]]. Operational
failures a user can act on — a database that will not open, a file that cannot be
stat'd — are structured skips too, matching the run; a SQL failure mid-scan is
not, because it means the database is in a state neither the command nor the user
can reason about.

#### Consent to a capability, not to a row count

[[src-tauri/src/lib.rs#RETENTION_AFFECTED_SURFACES]] rides on the ready payload because "delete 689,441 rows" is not something anybody has an intuition for.

The three surfaces named — session drilldowns, subagent trees, batch session code
stats — are the only readers a window at the 30-day floor can starve, since
`range_to_duration` caps every range-based reader at 30 days. The list ships from
the backend rather than living in the frontend so the copy and the cutoff that
justifies it always arrive together. A skip carries an empty list: nothing is
being removed, so nothing is being lost.

#### Retention Preview Command Test Specs

These specs pin the property the consent gate exists for — that the number a user
approves is the number the run removes — and the three edge states where the
honest answer is "nothing to do" or "all of it".

##### Preview Accuracy

The preview's exact counts must equal the run's deleted counts on a quiesced
fixture with no interleaved writes, with the run driven by the preview's *own*
cutoff rather than a re-derived one.

The cutoff must land on the fixture's 90-day boundary, the per-table counts must
match the plan's arithmetic for both doomed and non-conforming rows, and the
counting phase must open at 0, pass through each table's half of the bar, and
close at 100 without ever going backwards.

##### Fresh Install Previews Nothing

A database with no source-owned rows at all must preview zero and skip with the
fresh-install reason, never with "nothing older than the cutoff" — a user with an
empty database is not being told their history is too young.

The cutoff such a preview still mints must drive a run that also skips, deleting
nothing.

##### Nothing Older Previews Nothing

A populated database whose rows are all newer than the cutoff must preview zero
and skip with the nothing-older reason, and the run driven by that cutoff must
skip as well.

The distinction from the fresh-install case is the assertion: the same zero
counts must carry a different, correct explanation.

##### Everything Older Is Reported As Total

A cutoff newer than every source-owned row must set `everything_older`, report
the whole owned corpus per table, and leave the run free to proceed to a
completed delete of exactly those rows.

This is the case that needs the blunt confirmation copy, so a preview that
reported it as an ordinary partial prune would understate what the user is
agreeing to.

### Composite retention command

[[src-tauri/src/lib.rs#run_retention_maintenance]] is the only destructive retention entry point: one quiesce lease held across scan, delete-phase preflight, chunked deletes, VACUUM, audit write and cache invalidation, driven by a cutoff the user already confirmed.

[[src-tauri/src/lib.rs#execute_retention_maintenance]] is the testable core; the
command is a thin `run_blocking` wrapper that supplies `Utc::now()`, the two
[[backend#Backend#Database#Retention maintenance events]] emitters, and the
spike's chunk size. The SQL is synchronous, so running it on the async runtime
would stall every other IPC for the whole lease — the same reason
`compact_database` uses `run_blocking`.

#### The confirmation is the consent

The two parameters bind the run to a preview: a `confirmed_cutoff` and the
`confirmed_window_days` it was derived under.

A parameterless run would recompute `now - window` at invocation, which deletes
strictly *more* than was previewed — including rows that aged past the boundary
while the confirm step was on screen. Small in seconds, unbounded if the dialog
sits open overnight, and a consent violation in every case, because the user
approved a specific boundary date. The confirmed token is therefore used
verbatim for the scan, the deletes, the watermark advance and the audit record,
and is never re-derived.

[[src-tauri/src/lib.rs#retention_confirmation_is_fresh]] refuses on either of
two independent staleness conditions: the stored `retention.window_days` no
longer equals `confirmed_window_days` (the user changed the preset after
previewing), or the confirmation trails a freshly derived cutoff by more than
[[src-tauri/src/lib.rs#RETENTION_STALE_PREVIEW_TOLERANCE_MS]] — one Counting
phase from the [[backend#Backend#Database#Retention timing spike]], the point at
which a preview costs more to trust than to redo. A cutoff that cannot be parsed
is refused the same way, because a token nothing can compare is a token nothing
may delete on. The skip reason is the machine token `stale_preview` rather than
a sentence: it is the one skip whose remedy is an action the UI takes
(re-preview) instead of copy it renders.

This also closes a hole UI discipline alone cannot. The only source of a valid
`confirmed_cutoff` is a preview, so no caller — a stray `invoke`, a future
automation, a bug in the confirm flow — can prune without having produced the
numbers the user was shown.

#### Order of operations

Validation happens **before** the lease is taken, and the lease is held until
the function returns.

Validating first means a refused confirmation never holds the gate for a moment,
and it is what makes "a refusal mutates nothing" provable rather than hoped for:
the only database work a refused run performs is the policy read. Holding the
lease to the end means the VACUUM that turns freed pages into freed bytes runs
inside the same quiesce window the deletes did, so no ingest write lands between
the two halves of one maintenance operation.

Between those two points the sequence is fixed: scan → optional atomic JSONL
archive → delete preflight → chunked deletes → **close the maintenance
connection** → VACUUM preflight → VACUUM → audit rewrite → cache clear. The
connection close is not incidental —
[[backend#Backend#Database#Retention delete engine]] owns two `TEMP TABLE`s and
`vacuum_database` will not rebuild the file underneath another connection
holding schema-visible temp state.

#### Two statuses, not one

`compaction_status` is reported separately from `status`, and the phase is only
announced on the path that actually reaches VACUUM.

S2 requires that a failed VACUUM preflight still reports the rows that were
removed, so `status: "completed"` with `compaction_status: "skipped"` and
`bytes_after == bytes_before` has to stay expressible — "rows removed, bytes not
yet reclaimed" is a legitimate outcome, not a failure. A `partial` run does not
attempt compaction at all and says so; a run that deleted nothing has nothing to
reclaim and says that instead. Because the delete engine writes its record with
`bytes_after == bytes_before` (true at the time — deletes free no filesystem
bytes), a VACUUM that reclaims bytes rewrites the record with the figure the user
is actually shown. A failed rewrite downgrades to a warning: the durable record
is already correct about what was deleted.

`Err` is reserved for faults that leave the outcome indeterminate — a chunk-level
SQL failure, a stalled chunk loop, an audit write that did not land. The three
[[src-tauri/src/retention_engine.rs#RetentionDeleteError]] variants that fail
before any chunk transaction opens (`MalformedCutoff`, `Connection`,
`WatermarkAdvance`) become structured skips instead, because the database is
provably untouched and a maintenance operation that reports "error" when it
simply had nothing to do teaches people to ignore it.

#### Composite Retention Command Test Specs

These specs pin what the composite layer alone owns: the consent binding, the
lease's two-sided contract, and the fact that retention is invoked and never
scheduled.

##### Deferred Ingest Survives The Retention Lease

An ingest write fired into an active retention window must stay pending for the
whole window and land once the lease releases — never dropped, never rejected as
a hard error.

The retention lease is acquired differently from the compaction one, so the
guarantee users depend on has to be re-proved against it rather than inherited.

##### A Held Lease Is A Skip Not A Wait

With the gate already held, the composite command must return promptly with the
structured busy skip and mutate nothing — no rows, no watermark, no audit record,
not even a progress tick.

The failure this prevents is a second maintenance command blocking unboundedly on
`RwLock::write()` with no feedback. Both leased retention commands acquire
through the same refusable call, so the assertion covers the preview as well as
the run; the policy reads are asserted in the same window because they hold no
lease at all and must stay responsive while a prune runs.

##### Stale Confirmations Are Refused

A changed preset, a confirmation aged past the tolerance, and a cutoff that
cannot be parsed must each yield the `stale_preview` skip with zero rows deleted
and the watermark unmoved.

All three mean the same thing — the token no longer binds the user's consent —
and all three have the same cheap remedy, so all three must refuse identically
rather than one of them silently proceeding.

##### The Confirmed Cutoff Is Used Verbatim

A fresh confirmation must delete exactly the rows older than the confirmed token
and record that exact string as the cutoff and the watermark, with live rows
untouched, the caches invalidated, and the phase vocabulary emitted in order.

Running it from an instant *after* the one that derives the token is what makes
the assertion sharp: a run that re-derived instead of honouring the confirmation
would record a different string and still look plausible.

##### Every Skip Path Leaves The Database Alone

Retention disabled, nothing older than the cutoff, and a refused delete-phase
preflight must each report a structured skip, delete no row, and leave the
watermark exactly where it was.

Advancing the watermark on a path that deleted nothing would suppress inserts the
user never consented to lose — the one failure mode this design must not have.

##### A Partial Run Does Not Compact

A run stopped between chunks must report `partial` with an `error_reason`, count
only what committed, keep the watermark advanced, and neither attempt nor
announce compaction.

Announcing the compaction phase and then not compacting is a worse lie than
skipping it, so the phase emission and the compaction decision are asserted
together.

##### Retention Schedules Nothing

Nothing in the retention path may register a timer, interval or detached task:
retention runs only from an explicit command invocation.

The guard is structural — it reads the bracketed retention command surface plus
the two retention modules, matching call shapes rather than words so a doc
comment cannot trip it — because a scheduler added later is the most likely way
this non-goal gets lost, and no behavioural test would notice.

### Learning Commands (14)

Commands for managing the behavioral learning pipeline settings, rules, and observations.
Read and trigger commands accept an optional provider filter so the UI can request Claude-only, Codex-only, or combined learning views.

`get_learning_settings`, `set_learning_settings`, `get_learning_capability`, `get_learned_rules`, `delete_learned_rule`, `promote_learned_rule`, `submit_rule_feedback`, `get_learning_runs`, `trigger_analysis`, `get_observation_count`, `get_unanalyzed_observation_count`, `get_top_tools`, `get_observation_sparkline`, `read_rule_content`.

State-changing learning commands are authorized (feature 005 US2 — H-4 / FR-011, see `specs/005-learning-system-hardening/contracts/ipc-and-feedback.md`). At startup the backend mints an ephemeral per-process capability token (`OsRng`, held only in Tauri managed state, never persisted). `get_learning_capability` returns it ONLY to the window whose label is `learning`. A single reusable guard runs first on every mutating command — constant-time token compare via the `subtle` crate plus a `learning`-window-label assertion — and is applied to `delete_learned_rule`, `promote_learned_rule`, and `submit_rule_feedback` (each gains a `token` arg). All three `submit_rule_feedback` values (`accept`/`reject`/`bad`) are guarded — `bad` writes a durable tombstone and changes active state, while `accept`/`reject` carry the same trust as promote/delete per the contract (feature 005 US3 — FR-029). The counterfactual evaluation harness and its command surface (`run_rule_evaluation`, `record_reviewer_override`, `rollback_rule`, `reactivate_rule`) were removed; promotion no longer consults evaluation results. Read commands (`get_learned_rules`, `read_rule_content`, `get_learning_runs`, …) stay unauthenticated. The HTTP `POST /api/v1/learning/rules` ingest keeps its bearer auth and is clamped to `lifecycle='candidate'` — its payload carries no lifecycle field and `store_learned_rule` is structurally incapable of producing `awaiting_review`/`active`.

`get_top_tools` intentionally reads exact raw-observation windows instead of reusing `observation_summaries`, because summary rows are keyed by cleanup period rather than original event timestamps. The backend relies on the covering observation indexes above to keep that exact-window query responsive.

### Code and Response Stats (4)

`get_code_stats`, `get_code_stats_history`, `get_batch_session_code_stats`, `get_llm_runtime_stats`.

`get_batch_session_code_stats` fans out one SQL branch per `(provider, session_id)` pair with `UNION ALL` so SQLite can use the `tool_actions` provider/session index instead of falling back to a broad category scan across the entire code-change corpus.

`get_llm_runtime_stats(range, scope)` accepts an optional `scope: "all" | "parent_only"` argument and uses the completed hybrid runtime path described in [[backend#Database#Schema#Code and Runtime Metrics]], falling back to raw evidence until backfill completes. `None` or `"all"` includes every active source; `"parent_only"` filters source lineage. The IPC return shape (`LlmRuntimeStats { total_runtime_secs, turn_count, session_count, avg_per_turn_secs, sparkline }`) is unchanged from migration 25's contract.

### Memory Optimizer Commands (15)

Commands for managing memory files, optimization runs, and suggestion approval workflows.
Most read and trigger commands accept an optional provider filter for Claude, Codex, or combined views.

`get_memory_files`, `trigger_memory_optimization`, `get_optimization_suggestions`, `approve_suggestion`, `deny_suggestion`, `undeny_suggestion`, `undo_suggestion`, `approve_suggestion_group`, `deny_suggestion_group`, `get_optimization_runs`, `get_known_projects`, `add_custom_project`, `remove_custom_project`, `delete_memory_file`, `delete_project_memories`.

### Session Indexing Commands (4)

`search_sessions`, `get_session_context`, `get_search_facets`, and `sync_search_index` all operate on one Claude, Codex, and Pi index. Search and context requests include provider identity so session collisions do not bleed across providers.

`get_session_context` locates the hit's transcript through [[src-tauri/src/sessions.rs#find_session_path]], which reads the analytics source registry for every provider and never walks or parses the corpus; a Pi hit and a Claude sub-agent chain therefore open their own retained file.

`sync_search_index` runs [[src-tauri/src/sessions.rs#SessionIndex#sync]], a fingerprint-based incremental sweep — not a wipe-and-rebuild — so a true rebuild requires deleting the on-disk index dir while the app is closed (or bumping `SCHEMA_VERSION` in [[src-tauri/src/sessions.rs]]).

### UI Commands (4)

`hide_window`, `quit_app`, `install_app_update`, `get_release_notes`.

[[src-tauri/src/lib.rs#install_app_update]] re-checks the configured updater from Rust, downloads and installs the release, logs the resolved relaunch binary, then schedules a detached relaunch via [[src-tauri/src/lib.rs#spawn_delayed_relaunch]] and exits the primary so the titlebar update button shares the backend-owned install-and-relaunch boundary with the tray updater. The detached relaunch is required because `tauri-plugin-single-instance` would otherwise treat the new process as a duplicate launch (see [[architecture#Architecture#Single Instance]]).

[[src-tauri/src/lib.rs#get_release_notes]] proxies the public GitHub releases API for `sharaf-nassar/quill` via [[src-tauri/src/releases.rs#fetch_release_notes]], drops drafts and prereleases, and returns a normalized `ReleaseNote` list (tag, name, body, html url, published_at) that the [[frontend#Frontend#Components]] release-notes window paginates with Previous/Next. The command takes an optional `limit` (clamped to 1-100, default 30) so the frontend can request a small newest-first window without exposing GitHub pagination details. Unauthenticated requests are used because the repository is public; rate-limit and HTTP errors are surfaced as `Result::Err` strings rather than swallowed.

### Integration Commands (12)

Integration IPC exposes provider detection, manual rescan, provider enablement, the global context-preservation toggle, the global brevity toggle, and the in-place MiniMax API-key update.

CPA adds a masked read command plus guarded connect/disconnect commands. The key is accepted only on connect and never returned; disconnect purges the complete settings and snapshot footprint before the usage-cache epoch advances.

`get_provider_statuses`, `confirm_enable_provider`, `confirm_disable_provider`, and `get_context_preservation_status` expose provider state and the context-preservation setting. `set_context_preservation_enabled` installs or removes local context-preservation assets for currently enabled Claude and Codex providers without deleting historical context data.

`get_provider_statuses` returns the last saved provider statuses from storage rather than re-running detection. Pi's additive status detail derives extension health from `pi_extension.*`: never connected, alive through two minutes, idle through fifteen minutes, then stale, plus typed last error and handshake versions. Fresh detection happens once at startup via the background `startup_refresh` task, which saves results and emits `integrations-updated`. This avoids redundant subprocess calls and eliminates the visible "Checking integrations..." loading state on the main window.

In `QUILL_DEMO_MODE=1`, startup refresh and manual rescan still detect providers
and persist status in the isolated database, but skip interrupted-deployment
recovery and enabled-provider repair so runtime fixtures never mutate real
provider configuration.

`rescan_integrations` is the explicit retry path: it calls [[src-tauri/src/integrations/manager.rs#force_rescan]] (which clears the cached login-shell PATH and dynamic-prefix cache via [[src-tauri/src/config.rs#refresh_shell_path]] and reruns `startup_refresh`), then invalidates and re-warms the usage cache so a previously-N/A provider that just flipped to detected is reflected in the tray indicator without waiting for the next polling cycle. Used by the integrations menu's "Rescan PATH" button when the user has just installed a CLI or edited shell config.

Detection runs via `--version` checks for CLI providers through the shared [[src-tauri/src/config.rs#detect_provider_cli]] helper, which both `claude_setup::detect` and `codex::detect` delegate to so a single fix to PATH augmentation, error handling, or timeouts covers both providers. The shared resolver in [[src-tauri/src/config.rs#resolve_command_path]] layers a login-shell `command -v` lookup with a static fallback list (bun, cargo, deno, volta, npm-global, n, asdf, mise, nodenv, Nix profile, yarn classic, `~/.claude/local/`, Linuxbrew, Homebrew, MacPorts, snap) and dynamic `npm config get prefix` / `bun pm bin -g` / `yarn global bin` queries — covering installs whose dirs only appear in interactive shell config (`~/.zshrc`) which `zsh -lc` does not source. Dynamic-prefix outputs are validated against a trusted-roots allow-list before being added to the candidate list so a malicious `npm config set prefix /tmp/evil` cannot trick Quill into executing an attacker-controlled binary. Failed detections record every path inspected on `ProviderStatus.lastDetectionAttempts` with `$HOME` redacted to `~/...` (and the field skipped from JSON when empty) so the integrations menu can show a per-row diagnostic tooltip without leaking the local username. Service-only providers like MiniMax skip CLI detection and use API key presence instead. Implementation lives in [[src-tauri/src/integrations/mod.rs]], [[src-tauri/src/claude_setup.rs]], [[src-tauri/src/integrations/codex.rs]], and [[src-tauri/src/config.rs]].

## Event System

The backend pushes real-time updates to the frontend via Tauri's emit system.

| Event | Source | Payload | Trigger |
| ------- | -------- | --------- | --------- |
| `tokens-updated` | server.rs | `()` | Token snapshot stored |
| `context-savings-updated` | server.rs | `()` | Context savings events stored |
| `learning-log` | learning.rs | `{run_id, message}` | Real-time analysis progress |
| `learning-updated` | lib.rs | `()` | Rules changed |
| `provider-status-updated` | integrations | `Vec<ProviderStatus>` | Startup provider detection refresh |
| `integrations-updated` | integrations/manager.rs | `ProviderStatus[]` | Startup refresh or provider enable/disable completed |
| `context-preservation-updated` | integrations/manager.rs | `ContextPreservationStatus` | Global context-preservation toggle changed |
| `integration-features-updated` | integrations/manager.rs | `IntegrationFeatures` | Activity tracking or context telemetry toggle changed |
| `runtime-settings-updated` | lib.rs | `RuntimeSettings` | Live-usage / rule-watcher / always-on-top toggle changed |
| `indicator-updated` | lib.rs | `StatusIndicatorState` | Shared usage refresh or primary-provider change recomputed indicator state |
| `transcript-analytics-updated` | lib.rs | `()` | Transcript analytics committed, renamed, or deleted |
| `memory-optimizer-log` | memory_optimizer.rs | `{message}` | Optimization run progress |
| `memory-optimizer-updated` | memory_optimizer.rs | `{run_id, status}` | Run completed |
| `memory-files-updated` | memory_optimizer.rs | `{project_path}` | Memory files changed |

Indicator state payloads use the explicit status vocabulary `ready`, `degraded`, or `unavailable` so the frontend can treat healthy state distinctly from warning and empty-state cases without legacy `ok` handling.

## Session Indexing

[[src-tauri/src/sessions.rs]] provides full-text search over Claude Code, Codex, and Pi transcripts using Tantivy, with provider-safe identity for indexing, search hits, context lookup, and reindex cleanup.

### Index Schema

The Tantivy index stores provider, identity, content, and enrichment fields for shared session search.

Fields include provider, message_id, session_id, content, role, custom_type, project, project_path, host, timestamp, git_branch, tools_used, files_modified, code_changes, commands_run, tool_details, and display text. Provider/project/host support facets, project and host are stored for hit metadata, and project_path keeps exact cwd identity. Pi search admits user, assistant, and `custom_message` documents; Claude and Codex retain intentional provider-native roles. Pi `custom_message` entries index their extension-injected context under a bounded 10 KiB content cap with their `customType` as an exact-match `custom_type` term, regardless of Pi's `display` flag; non-context `custom` entries stay excluded. Pi tool calls attach to assistant enrichment, while matching tool results are capped at 10 KiB in `ToolAction.full_output` and never become documents. Stored at `~/.local/share/com.quilltoolkit.app/session-index/`; schema version 10 adds exact `source_key` ownership and internal checkpoint documents committed atomically with each retained replacement. Upgrades stage and validate a replacement index, close handles, then promote it with deterministic interrupted-rename recovery. Unprovable historical ownership remains `legacy:unattributed`, preserving remote-only history at the cost of possible historical duplicates and unavailable context. It never grants local pruning authority. `index_state.json` is no longer successful ownership authority. See [[pipeline-search-tests]].

Search and context responses carry a nullable `session_name`. Names are not indexed: [[src-tauri/src/sessions.rs#attach_session_names]] joins them from `transcript_analytics_sources` after the index query, one deduplicated batch per response, so a rename costs one registry row instead of a document rewrite.

### Indexing Strategy

Session Search compares nanosecond mtime plus file size across `~/.claude/projects/` and `~/.codex/sessions/**` before loading facets, while hook-driven notify/message ingestion keeps the index fresh during app runtime.

Legacy second-only state forces one refresh. Metadata failures never become cached fingerprints: Quill logs them, processes the source through normal failure handling, and retries it on the next scan.

A complete provider-root scan also removes Tantivy documents and mtime state for vanished supported transcripts; incomplete roots never authorize deletion.

When a transcript is reprocessed, Quill coalesces repeated search `notify` requests per session and applies each Tantivy rewrite under one writer lock with a single commit. One retained-source coordinator separately tracks model and transcript completion under canonical `(provider, source_key)`; transcript replacement still spans all six tables in one transaction. The mtime sweep replaces only the canonical source's documents, even on first sight of a file. Other physical transcripts and host-qualified pushed sessions sharing native session/message ids remain independent.

Migration-armed forced scans clear their active reingest markers only after every discovered transcript extracts and indexes without a per-file retryable error and the Tantivy writer commits. A logged read, delete, or add failure is retryable and keeps the markers set for a full retry on the next scan. A terminal extraction failure — provider identity unresolvable, or a malformed/unsupported record — is deterministic for that file's content, so it never counts toward the markers' failure tally; the file's fingerprint is still cached like any attempted file, so later scans skip it as permanently failed instead of reattempting it every sweep, and its failure logs once instead of every pass.

Skill usage is derived by [[src-tauri/src/sessions.rs#extract_skill_accesses_from_tool_action]], which recognizes read-like loads of a `SKILL.md` file and derives the skill name from that file's parent directory. Retained rows are owned and replayed by canonical source, and the extractor does not infer skills from assistant prose, available-skill lists, or skill-file maintenance edits. Flattened `/sessions/messages` payloads contain no tool-action detail and emit no skill rows.

The shared Claude candidate walker descends through the complete `<projectSlug>/<session-uuid>/subagents/**` subtree in addition to flat parent transcripts. Its permissive search view preserves original paths, project labels, and `is_subagent`; its strict retained view canonicalizes containment and source identity. Both admit only nested `agent-*.jsonl` transcripts, excluding Workflow journals. Claude extraction indexes top-level messages by `sessionId` and sidechain messages by `agentId`, retaining `parentUuid` for message linkage. Context lookup canonicalizes candidates under the Claude root and requires one matching extracted chain identity. Codex preserves the first child `session_meta.id` and resolves `parent_thread_id`, falling back to `forked_from_id`; context lookup checks its provider-qualified transcript registry before the legacy filename suffix and rejects ambiguous matches.

The HTTP API also accepts provider-tagged notify and direct message ingestion. Local Claude full-transcript sync is Stop-scoped, while direct message ingestion still appends atomically for incremental remote updates. Project filters keep display-name facet matching for the UI and accept an exact absolute cwd for MCP callers; exact cwd identity separates same-named directories. BM25 scoring plus snippet generation power the shared search UI with provider filters and badges. The default search response retains full stored content for the desktop UI; `view=compact` omits it, returns snippet-and-identity hits, and stops before the serialized response exceeds 32 KiB for model-facing clients. Plain upper dates include the complete UTC day. Effective page size caps at 100 and offset plus limit at 10,000. Context accepts the hit's `source_key`, never substitutes local context for a pushed or unattributed owner, and caps windows at 20 neighbors per side and responses at 64 KiB. Message and response truncation are explicit; the UI exposes context failures rather than indefinite loading.

[[src-tauri/src/sessions.rs#validate_retained_notify_source]] validates one `notify` path against only its configured provider root, canonical containment, and supported layout without walking transcript history. Quill admits a canonical source once to the provider/source coordinator, whose transcript job shares extraction with Search and keeps failed-consumer retries independent through committed fingerprints. Canonical Pi payload identity must match the persisted header or return HTTP 400 before admission or writes. Small pushed Search display/lineage hints travel with the coordinator revision; they cannot change native analytics ownership. Before canonical admission, optional host and lineage ID/reason fields are capped at 256 bytes, while project, cwd, and git branch accept up to 4096 bytes (Pi sends cwd as project). Oversize fields return HTTP 400 without enqueue or consumer writes; empty values retain existing absent/clear semantics. Legacy Claude/Codex paths that fail the stricter retained-source policy still coalesce for Search only; Pi never uses that fallback. Direct message payloads append Tantivy documents and atomically store source-less runtime rows plus recorded live origin through [[src-tauri/src/storage.rs#Storage#store_live_session_analytics]]. Additive injected-context rows index without runtime events; flattened remote tool rows also store bounded evidence through that transaction.

### Search Scoring

Query parsing applies per-field BM25 boosts so concrete artifacts outrank noisy metadata.

The default-search field weights are: `files_modified` (4.0), `code_changes` (2.5), `commands_run` (2.5), `tool_details` (1.5), `content` (1.0), and `tools_used` (0.5). Without these boosts, equal weighting plus BM25 length-normalization let short fields like `tools_used` (where every session contains tokens like `Edit` and `Bash`) dominate ranking. The derived `display_text` field is kept in the parser at boost 0.1 only so Tantivy's `SnippetGenerator` — which filters terms by field — can highlight matches against it; it is a superset of `content + code_changes + commands_run + tool_details` and would otherwise double-count every term. Query-parser errors from `parse_query_lenient` are logged at debug level instead of being silently discarded.

## Claude Code Inference Client

[[src-tauri/src/cc_client.rs]] is the single inference surface for the app. Every LLM call (learning streams + synthesis, memory optimizer, prose compression) spawns the `claude` CLI in headless one-shot mode rather than making a direct HTTP request to Anthropic.

Public surface: [[src-tauri/src/cc_client.rs#invoke_typed]] for schema-validated structured output and [[src-tauri/src/cc_client.rs#invoke_text]] for free-form prose. Model routing is pinned at the CLI boundary to `claude-sonnet-4-6` for all work — pattern extraction, learning synthesis (single-model since feature 005 US5 T060/H-7; no rolling `sonnet` alias, stable cost attribution), and prose work. `--json-schema` is unreliable (the CLI does not enforce it), so typed calls do not use it. `invoke_typed` instead embeds the JSON Schema in the prompt, grants the headless agent a `Write`-only tool sandboxed to a per-call temp dir, and has it write the result to `out.json`; Quill reads that file and `serde_json::from_str::<T>` is the sole validation (missing/invalid → `SchemaValidationFailed`, no app-side retry). `invoke_text` is unchanged (free-form, total tool isolation).

The `claude` binary is located via [[src-tauri/src/config.rs#resolve_command_path]] — the same cached, login-shell-aware resolver used for provider CLI detection — so it picks up Anthropic's `claude migrate-installer` target and auto-refreshes when the user triggers a PATH rescan. Each invocation runs `claude -p --output-format json --model <alias> --append-system-prompt <preamble> --tools "" --disable-slash-commands --no-session-persistence --setting-sources "" --exclude-dynamic-system-prompt-sections` and pipes the prompt body on stdin, joined with `wait_with_output` in a single future so a large prompt cannot deadlock against the child's stdout. The subprocess is isolated from the user's interactive Claude Code configuration (their hooks, slash commands, plugins, CLAUDE.md auto-discovery, and session history are all suppressed) and runs with `CLAUDE_CODE_*`, `ANTHROPIC_*`, and `NODE_OPTIONS` scrubbed from the inherited environment.

No app-side retry, no `Retry-After` interpretation, no rate-limit backoff. Each invocation has a 300-second hang-detector timeout (via `tokio::time::timeout` + `kill_on_drop`). Errors are categorized into eight stable variants — `ClaudeCodeMissing`, `ClaudeCodeTooOld`, `NotSignedIn`, `RateLimited`, `SchemaValidationFailed`, `TimedOut`, `Spawn`, `BadEnvelope` — each producing a user-facing message that names the cause and the actionable remediation. When `BadEnvelope` fires on a successful exit (status=0, stdout unparseable), the error string is enriched with the exit status and the first 1024 chars of stderr so silent-exit failures (e.g. a sandboxed launcher catching a denied path and `process.exit(0)`-ing without writing the envelope) stay diagnosable from the `learning_runs.error` / `optimization_runs.error` column. See `specs/003-cc-inference-migration/contracts/cc-client.md` for the full contract.

On top of the in-process flag isolation (defense in depth, kept verbatim), the spawned `claude` is wrapped with the best-available OS-level confinement because it processes untrusted captured content. [[src-tauri/src/cc_client.rs#apply_sandbox]] runs as the last step of `build_command`, rewrapping the fully-formed command. Linux is a three-tier chain — **Landlock** (primary; in-process kernel LSM, no user namespaces, no AppArmor entanglement) → **Bwrap** (subprocess fallback for kernels without Landlock or hosts where bwrap is still permitted) → **None** (unconfined, honestly recorded, actionable diagnostic emitted). macOS uses `sandbox-exec` with a deny-by-default SBPL profile (reads scoped to system/runtime prefixes + the resolved claude/node tree, **no** `$HOME`/`~/.claude`/`~/.config`/project access; writes confined to the per-call temp dir); Windows relies on the existing `kill_on_drop` Job Object association (documented best-effort). The Linux primary tier applies a Landlock ruleset built by [[src-tauri/src/cc_client.rs#build_ruleset]] from a [[src-tauri/src/cc_client.rs#LandlockPolicy]] (ABI v3 declared with `CompatLevel::BestEffort` so older Landlock-capable kernels degrade access rights cleanly) via a forked-child pre-spawn hook on the `tokio::process::Command`'s underlying `std::process::Command::pre_exec` — the hook runs `prctl(PR_SET_NO_NEW_PRIVS, 1, …)` then `RulesetCreated::restrict_self()` in the child between `fork` and `execve` so Quill itself stays unrestricted; the ruleset grants RO `path_beneath` rights to `{/usr, /bin, /sbin, /lib, /lib32, /lib64, /etc, /opt, /nix-if-present, /proc, /sys, /dev, /run/systemd/resolve, /run/dbus, claude_install_root, ~/.claude.json, ~/.claude}` and RW rights to `{per-call TempDir, /dev/null}`, with absent optional paths silently skipped (mirrors bwrap's `--ro-bind-try`). The host pseudo-filesystems `/proc`, `/sys`, `/dev` are in the RO set because Landlock has no mount namespace (unlike bwrap's `--proc`/`--dev`/`--tmpfs` which inject fresh ones) — denying them makes the launcher's Bun runtime SIGILL at startup on `readlink(/proc/self/exe)` / `open(/dev/urandom)` / `open(/proc/cpuinfo)`; the trade-off vs bwrap is that `/proc/N/*` exposes other PIDs' cmdline/environ to the subprocess. The `~/.claude.json` + `~/.claude/` RO entries deviate from spec 007's original "no `$HOME` / no `~/.claude`" design — required because claude 2.1.152's Bun launcher reads its config + cached OAuth credentials from those paths during startup and, on EACCES (vs. ENOENT), silently `process.exit(0)`s with empty stdout/stderr (no actionable error). Read-only `path_beneath` lets the launcher authenticate without giving the subprocess write access to session history, hooks, plugins, or the credentials file; the rest of `$HOME`, `~/.config`, and project trees stay denied. The `/run/systemd/resolve` + `/run/dbus` RO entries are required for the spawned child's DNS resolution when Quill spawns from a Tokio runtime (which is always the case in production — Quill is a Tauri/Tokio app): `/etc/resolv.conf` is a symlink to `/run/systemd/resolve/stub-resolv.conf` on systemd-resolved hosts, and the Tokio-context resolver follows it (a std-context resolver happens to succeed without `/run` access — see R-H). Both `/run` paths are tiny transient state, contain no user data, and `path_beneath_rules` silently skips them on hosts without systemd-resolved. See `specs/007-landlock-inference-sandbox/research.md` R-G + R-H for the bisection evidence. [[src-tauri/src/cc_client.rs#build_command]] also exports `TMPDIR=<per-call dir>` and `NODE_COMPILE_CACHE=<per-call dir>` on the typed-call path so the launcher's transient writes route into the already-allowed RW dir instead of `/tmp` (no-op under bwrap, which gives a private tmpfs `/tmp`, and under `None`). The Bwrap fallback's argument construction is byte-for-byte the same as before feature 007 (deny-by-default filesystem, no `$HOME`/`~/.claude`/`~/.config`/project access, a single RW bind of the per-call temp dir); only its *position* in the chain moved from primary to first fallback. The previous `unshare`-based `ProcessOnly` tier introduced by feature 006-A is **retired** — it required the same `CLONE_NEWUSER` capability AppArmor blocks on Ubuntu 24.04+, so it was theatrical on exactly the hosts that broke bwrap, with no FS-confinement value either way. When the chain falls all the way through to `None`, a process-wide one-shot diagnostic ([[src-tauri/src/cc_client.rs#emit_no_confinement_diagnostic]], guarded by `OnceLock<()>`) is emitted to both `log::error!` (visible in the `tauri dev` terminal) and the per-call log channel that lands in `learning_runs.logs` (visible in run-history detail) — two templates: a **generic FR-014** message when neither mechanism is available at detection, and an **AppArmor-specific FR-015** message when bwrap was attempted and failed because of Ubuntu 23.10+'s default `kernel.apparmor_restrict_unprivileged_userns=1` policy (detected by [[src-tauri/src/cc_client.rs#classify_bwrap_failure]] returning [[src-tauri/src/cc_client.rs#BwrapBrokenCause]]`::AppArmorRestrictUserns` after substring-matching bwrap stderr against `"setting up uid map: Permission denied"` or `"loopback: Failed RTM_NEWADDR: Operation not permitted"`); a process-wide `OnceLock<BwrapBrokenCause>` latch prevents re-spawning the same known-broken bwrap on subsequent calls in the same Quill process. Network is deliberately preserved on every branch (no net namespace / `network-outbound` allowed, no Landlock network rules) — the CLI makes the model API call itself. Helper binaries are still resolved via a `std::env::split_paths` PATH scan plus absolute fallbacks; the one new approved dependency is `landlock` 0.4.4 (Apache-2.0/MIT, kernel-feature author's crate, Linux-only target-cfg). Confinement **never fails closed**: if Landlock build/probe errors, the chain falls through to bwrap; if bwrap is absent or latched-broken, the flag-isolated command runs unchanged and inference continues; the reduced state is recorded. See `specs/005-learning-system-hardening/research.md` R-7.6, `specs/006-learning-hardening-followups/research.md` R-A, `specs/007-landlock-inference-sandbox/research.md` R-A..R-F, `specs/007-landlock-inference-sandbox/contracts/landlock-sandbox.md` C-A..C-E, and FR-005/SC-013.

The structured `--output-format json` envelope returned by every call carries per-call metadata (input/output tokens, cache stats, model id, durations, cost, stop reason, permission denials) that is captured into [[src-tauri/src/cc_client.rs#InferenceCallMetadata]] and persisted on the parent run record's `inference_metadata` JSON column for both `learning_runs` and `optimization_runs`. The record also carries a `sandbox` field — one of the closed write vocabulary `{"landlock", "bwrap", "sandbox-exec", "job-object", "none"}` ([[src-tauri/src/cc_client.rs#SandboxKind]]) — recording the applied OS confinement for every call on both the success and `failed_metadata` paths so SC-013 (confinement state recorded for 100% of analysis runs on every platform) is verifiable. The tag is honest about the boundary: [[src-tauri/src/cc_client.rs#sandbox_tag_is_fs_confined]] (single source of truth, keyed on the stable tag) is `true` for `landlock`/`bwrap`/`sandbox-exec` (real deny-by-default filesystem confinement) and `false` for `job-object`/`none`; the classifier stays **tolerant of any legacy tag** including the retired `"process-only"` and pre-feature-006 `"unshare"` (both → `false`) and any unknown future tag (→ `false`), so historical rows decode forever without migration (feature 007 contract C-D). Feature 006 Follow-up A's operator-disclosure plumbing is preserved unchanged: [[src-tauri/src/storage.rs#decode_inference_metadata]] projects a derived `confinement` (`{ sandbox, fs_confined }`) onto each `RunInferenceCall` and an `all_fs_confined` rollup onto `RunInferenceSummary`, and [[src/components/learning/RunHistory.tsx]] renders a distinct amber marker plus the remediation hint for any run that recorded a not-FS-confined call (FS-confined and legacy/no-inference runs render unchanged).

[[src-tauri/src/fetcher.rs]] is the only remaining consumer of the Claude Code OAuth credential in the codebase. It powers the [[features#Live Usage View]] band by polling `api.anthropic.com/api/oauth/usage`, and spends banked limit resets with the same token, and was intentionally not migrated as part of feature 003 (see `specs/003-cc-inference-migration/spec.md` FR-015). A 401 from that endpoint is treated as a stale access token (a muted "Paused" state), so the only logged-out warning path runs [[src-tauri/src/config.rs#claude_logged_in]], which spawns `claude auth status --json` UNCONFINED to read the `loggedIn` boolean without touching the credential store — see [[data-flow#Usage Bucket Fetching]] step 8d.

## Git Analysis

[[src-tauri/src/git_analysis.rs]] (343 lines) extracts commit patterns for the [[features#Learning System]].

Collects commit messages, file hotspots (change frequency), co-change patterns (files changed together), and directory structure. Excludes merge commits (>20 files) and minified code. Results cached by project + HEAD commit hash, invalidated on HEAD change. Compressed to 4,500 bytes for LLM context. Commit lines are prefixed with the git `%h` short-hash and the compressed block leads with a `[SNAPSHOT HEAD <hash>]` key (feature 005 US3 T040, H-1) so Stream B can emit resolvable `kind="commit"` evidence refs that [[src-tauri/src/storage.rs#Storage#resolve_evidence_refs]] verifies via `git cat-file` or the `git_snapshots` cache; redaction still runs before compression so the cache stays secret-free.

Every git-derived text field (commit subjects, hotspots, diff stats, folder structure, and per-commit co-change file lists) is passed through [[src-tauri/src/redaction.rs#redact]] before `compress_git_data` truncates and before the result is written to the `git_snapshots.raw_data` cache. The cached value and the prompt value are therefore both redacted, so a cache hit cannot re-leak a secret.

## Concurrency

The backend uses Tokio for async operations with specific patterns:

- `tokio::task::block_in_place()` for sync DB/file operations within async context
- `tokio::spawn()` and `tauri::async_runtime::spawn()` for background tasks
- `std::sync::Mutex<T>` / `std::sync::RwLock<T>` for synchronization, including invalidatable single-writer caches (e.g. the login-shell PATH cache in [[src-tauri/src/config.rs]]); the `parking_lot` dependency was removed
- `Arc<T>` for shared ownership across task boundaries
- `OnceLock<T>` for one-time initialization of globals (STORAGE, HTTP_CLIENT) — used only for caches that never need to be invalidated; invalidatable caches use `std::sync::Mutex<Option<T>>` or `std::sync::RwLock<Option<T>>` instead
- [[src-tauri/src/transcript_watcher.rs#start]] keeps filesystem admission, live folding, and the 120-second recovery sweep on the watcher thread, while one dedicated worker serializes Session Search scans and whole-root analytics reconciliation. A capacity-one wake queue plus an atomic recovery flag coalesce bursts and preserve recovery escalation without stacking one scan per batch.

## Platform-Specific Code

Conditional compilation targets for Unix signal handling, macOS Keychain, and cross-platform paths.

- `#[cfg(unix)]` — Process-group cleanup plus the `setsid` handoff for update-driven relaunch (see [[architecture#Architecture#Single Instance]])
- `#[cfg(target_os = "macos")]` — Keychain integration for credential reading
- Cross-platform path resolution via `dirs` crate

## Error Handling

All IPC commands return `Result<T, String>` for frontend-friendly errors. Internal functions use `.map_err()` chains with context. No panics in public APIs.

`log::error!()` / `log::warn!()` for debugging. Graceful degradation throughout.

Live-usage IPC carries one structured exception to the plain-string contract: `UsageData.provider_errors` is `Vec<UsageProviderError>`, where each entry pairs the provider with a typed [[src-tauri/src/models.rs#ProviderErrorKind]] discriminator (`Network`, `Config`, `Auth`, `Server`, `Paused`, or `Stale`) alongside the human-readable message. A 429 maps to consequence-oriented `Stale` after arming the rate-limit cooldown; no cause-oriented `RateLimit` payload exists. The LIMITS-header sync control ([[src/components/widget/LimitsSection.tsx#LimitsSection]]) collapses `Network`, `Stale`, and `Paused` entries into one degraded state, while provider rows retain `Config`, `Auth`, and `Server` detail. The flow that drives this — rate-limit and transport cooldowns, exponential half-jitter backoff, and the on-success counter clear — is documented under [[data-flow#Data Flow#Usage Bucket Fetching]] steps 8a–8c.

## Data Paths

Key filesystem locations used by the backend for storage, config, and caching.

| Path | Platform | Purpose |
| ------ | ---------- | --------- |
| `~/.local/share/com.quilltoolkit.app/` | Linux | DB, search index, auth secret |
| `~/Library/Application Support/com.quilltoolkit.app/` | macOS | DB, search index, auth secret |
| `~/.config/quill/` | All | Deployed hooks, MCP server, scripts |
| `~/.claude/` | All | Claude Code config, credentials |

The app-data leaf is the active Tauri identifier, not a literal: [[src-tauri/src/data_paths.rs#app_identifier]] is the one source, and [[src-tauri/src/data_paths.rs#default_app_data_dir]] joins it onto the platform base. `usage.db`, the session index, the legacy-rules archive, and the `web_pairing_secret` credential all hang off that one directory, so the identity decides all of them together. `auth_secret` is the exception and resolves through [[src-tauri/src/data_paths.rs#shared_app_data_dir]] instead — it is the credential half of the provider contract, not private state.

### Development path isolation

A dev build's writes must never land in the installed app's data directory.

[[src-tauri/src/lib.rs#run]] records `context.config().identifier` through [[src-tauri/src/data_paths.rs#set_app_identifier]] immediately after `generate_context!()` and before any plugin, storage, auth, or session-index resolution — a later call would leave earlier resolutions pointing at the production install. A process that never records one (unit tests, `quill --init-database`) resolves `PRODUCTION_IDENTIFIER`, so production paths are unchanged. The dev identifier itself comes from config, not `debug_assertions`, so `tauri dev --release` stays isolated; see [[infrastructure#Infrastructure#Build Configuration#Tauri Configuration#Development Identity]].

Transcript source discovery is deliberately untouched: `~/.claude/`, `~/.codex/`, and the Pi session root are the agents' directories, not Quill's, so a dev run still reads the same transcripts.

`only_data_paths_knows_the_production_identifier` scans `src-tauri/src` and fails if any module outside `data_paths.rs` hardcodes the production identifier, because a second copy would silently keep writing to the installed app's directory while everything else relocated.

### Development runtime isolation

A dev run must not corrupt the installed app's data, but it must still be reachable by the providers — and only one Quill at a time can be.

[[src-tauri/src/data_paths.rs#namespace_for]] is the single discriminator — the same recorded identity the data paths use, never a second environment detector — and returns `None` for `PRODUCTION_IDENTIFIER`, so every production default below is byte-identical.

The handshake is machine-global. Every identity listens on 19876/19877, publishes `~/.config/quill/config.json` through [[src-tauri/src/data_paths.rs#shared_config_dir]], and signs it with the one `auth_secret` under [[src-tauri/src/data_paths.rs#shared_app_data_dir]]. A provider resolves that contract from one fixed path — the Pi extension hardcodes it — and cannot know which build wrote it, so a namespaced second copy is a contract nobody reads and a second listener pair only produces providers reporting into a Quill the user is not looking at. `QUILL_PORT` and `QUILL_CONTEXT_PORT` still override the ports, because a maintainer who names a port means it.

The Linux and macOS dev CLI coordinates a graceful production handoff and restores the installed app after dev exits; see [[infrastructure#Build Configuration#Tauri Configuration#Development Handoff]]. Direct binary launches and unsupported platforms still require manual coordination.

One handshake means one process. [[src-tauri/src/server.rs#start_server]] binds before it starts anything else and routes `AddrInUse` to [[src-tauri/src/lib.rs#report_fatal_port_conflict]], which hides the windows, names the conflict in an error dialog, and exits — the same queued-dialog shape as the fatal storage path, since setup cannot block the event loop it needs. A silent log line would present as an app that launched and then did nothing.

Data still relocates. [[src-tauri/src/data_paths.rs#quill_dir_name]] namespaces the `quill` leaf (`quill` → `quill-dev`) and [[src-tauri/src/data_paths.rs#quill_config_dir]] is the one root `claude_setup`, `codex`, `pi`, `retirement`, the context store, and the Pi spool all derive from. `learning.rs` uses the same leaf name under `dirs::config_dir()`, which differs from `~/.config` on macOS and must keep doing so. Tauri's app cache and `usage.db` already hang under the identity-specific app-data root, so the installed app's `context/context.db`, `~/.cache/quill/`, database, and app cache stay untouched.

Provider roots stay production's. `~/.claude/`, `~/.codex/`, and `~/.pi/` belong to the agents, and startup repair rewrites assets there to point at the running Quill — under a dev identity that still redirects the installed app's providers at dev's namespaced hook scripts and context store, even though the listener and contract no longer move. [[src-tauri/src/integrations/manager.rs#development_integration_writes_enabled]] enables current integrations, including the Pi reporter, for every dev launch; `QUILL_DEV_INTEGRATIONS=0` is the explicit read-only opt-out.

Those repairs render feature flags into production's providers, so a dev identity's flags must start as the user's rather than the struct defaults. [[src-tauri/src/integrations/manager.rs#inherit_production_features]] runs inside `load_integration_features`: a namespaced identity whose database holds none of the user-set flags (`context_preservation`, `activity_tracking`, `context_telemetry`; brevity is excluded because its legacy migration persists it on first read) copies production's persisted flags once through the read-only [[src-tauri/src/storage.rs#read_settings_at]]. After that seed the dev database owns its flags like any other identity. Without it a fresh dev launch rendered `context_preservation: false` into the shared Pi extension and every Pi started afterwards lost its tools and router until production redeployed.

`scripts/dev-runtime-isolation.mjs` (`npm run test:dev-isolation`) is the live regression: it builds both identities and runs them together under one throwaway `HOME`, one Xvfb display, and one session bus. Holding both up at once now requires the public port overrides rather than being the default, and it asserts both stay alive on their overridden listeners, share exactly one credential, and keep separate context stores and app cache roots while every production-owned hash and mtime — contract, context store, `~/.cache/quill/`, and provider assets — is unchanged. Focused Rust tests separately pin the published pair, the identity-independent contract roots, and override precedence. It is not in `npm test` because it builds two binaries.

### Demo-mode path override

All call-sites that previously hard-coded the data dir, learned-rules dir, or Claude projects dir now route through [[src-tauri/src/data_paths.rs#resolve_data_dir_with_default]], [[src-tauri/src/data_paths.rs#resolve_rules_dir_with_default]], and [[src-tauri/src/data_paths.rs#resolve_claude_projects_dir_with_default]] so a maintainer can launch a sandboxed Quill instance against dummy data without touching their personal state.

The override is gated by an explicit opt-in: `QUILL_DEMO_MODE=1` is required, and `QUILL_DATA_DIR` / `QUILL_RULES_DIR` / `QUILL_CLAUDE_PROJECTS_DIR` are otherwise ignored even when set. With opt-in active and a per-variable override set, paths are canonicalized via `std::fs::canonicalize` (creating the directory first if missing); a canonicalize failure exits the process with code 2 so the demo never silently falls back to the real data dir under a confused launcher. If a Claude or Codex session-root override is missing in demo mode, its resolver returns an empty temporary placeholder instead of indexing the production transcript root. A one-time `[quill-demo] data_dir=… rules_dir=…` banner prints to stderr on first resolver call so a demo run is impossible to confuse with a real one. With `QUILL_DEMO_MODE` unset, behavior is byte-identical to the production path table above.

Used by the marketing-site screenshot-capture workflow (`scripts/run_quill_demo.sh`); see [[infrastructure#Scripts#Demo Launcher]].
