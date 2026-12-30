# Features

Quill provides live usage monitoring, analytics, session search, and working-context preservation.

## Live Usage View

Live provider-aware rate-limit pressure, rendered as the widget's LIMITS band above everything else.

Each provider gets one identity row whose visible window cells evenly divide the fluid meter region and reflow at their legible minimum. Direct rows show their nearest reset; CPA rows place each visible canonical reset inside its matching meter cell. A CPA pool replaces that provider's direct row while present; without one, the direct row remains. Severity follows the 50/80 thresholds. Component detail lives in [[frontend#Frontend#Components#Widget Limits Band]].

Claude rows show exactly the windows the account's usage data returns; Quill never assumes a 5-hour window exists. Verified Ultra accounts have no 5-hour limit (Anthropic removed it on 2026-10-30, rolling out per account as verification completes), the usage API omits `five_hour` for them, and the row then carries the weekly windows alone with the weekly reset as its countdown. Plan names are never consulted: an unverified Ultra account still has a 5-hour wall and still reports the window.

When a bucket's `resets_at` has passed, the cell renders as stale — muted percentage and a neutral slate bar — so bygone utilization never reads as a live severity. Direct rows exclude it from their nearest reset; a dated CPA window keeps a neutral `now` reset while a missing reset renders a dash.

Without CPA configured, Claude rows come from the Anthropic OAuth usage API, with Pi's short-lived Anthropic bearer as a fallback when Pi is enabled. Codex rows come from `codex app-server` `account/rateLimits/read`, then Pi's short-lived `openai-codex` bearer and the ChatGPT WHAM usage API when Pi is enabled, with transcript `token_count` data as the final compatibility fallback. Transcript measurements trigger the cached-data state, keep the event time for the Codex indicator, and never enter live usage history. MiniMax rows come from the MiniMax coding plan API at `api.minimax.io`. A configured CPA connection becomes the exclusive live usage source for Claude, Codex, and MiniMax, suppressing those native requests until disconnected. The Google row is the [[features#Features#Live Usage View#Google AI Ultra Allowance]], which has no CPA source and keeps its own read. MiniMax is a service-only provider that requires an API key (stored in SQLite) rather than a local CLI; its rows keep the plan-level bucket filter (M\*, coding-plan-search, coding-plan-vlm) because the per-model long tail does not fit a 360px row. The backend can keep serving cached rows for a provider whose live poll fails so other providers do not blank the band. Its in-memory usage cache is keyed only by provider identity and enabled state so transient detection churn does not dislodge a fresh snapshot. Claude reuses recently persisted snapshots across window reopens and app restarts, and a 429 response arms a short-lived rate-limit cooldown so Quill serves the last snapshot without retrying the live endpoint on every remount.

The right end of the widget's LIMITS header carries the manual [[src-tauri/src/lib.rs#refresh_usage_data]] freshness control. It bypasses the process and Claude persisted-snapshot freshness guards so an operator can request current live data, while preserving rate-limit and network cooldowns that protect providers from repeated failed calls.

Because a cached snapshot can go stale while the cooldown holds, degraded reads surface on the LIMITS-header sync control rather than on the rows: "Showing cached data" from the very first 429, "Paused" for a 401 stale token (never a login prompt), and a single consolidated "Offline — showing cached data" for transport failures. All three are slate variants — a degraded read is not an alarm — and offline wins if more than one applies. Claude login guidance ("Run: claude /login") is only surfaced for a confirmed logout — no local credentials AND `claude auth status` reporting `loggedIn: false` — see [[data-flow#Usage Bucket Fetching]].

Transport failures (DNS, connect refused, pre-response timeout) on either Claude or MiniMax write a per-provider network cooldown computed by [[src-tauri/src/lib.rs#compute_network_backoff]] — half-jitter exponential, 60-second base, 30-minute cap, doubled per consecutive failure. While the cooldown is active, the backend short-circuits both polling paths — the frontend `setInterval`-triggered IPC and the backend `tokio` loop — and serves cached rows without making a live HTTP request. (The frontend's `setInterval` keeps firing every 3 minutes regardless; it does not know about the cooldown, but the IPC roundtrip is cheap and returns immediately from cache.) On any successful fetch the cooldown timestamps and consecutive-failure counter clear. The fast offline signal itself comes from the shared [[src-tauri/src/config.rs#http_client]], which sets a 5-second connect timeout and a 15-second overall timeout so reqwest never hangs indefinitely on a dead network.

A provider with no live buckets still gets a row stating why: `SETUP` in amber when the failure is actionable (a `config`/`auth` provider error or an unfinished install) and `UNAVAILABLE` in slate otherwise. Codex reset countdowns are derived from the direct app-server rate-limit response, which also exposes model-specific windows such as Codex Spark; a finite Codex credit balance rides the same row.

### Google AI Ultra Allowance

The Google provider tracks a Google subscription through the sign-ins other tools hold: the AI Ultra monthly allowance through Pi's CLI, and the agy CLI's own quota.

Google approves this plan's sign-in per app, and Quill has no approved client, so [[src-tauri/src/integrations/google.rs]] is a service provider backed by those tools: it is detected when the Pi or the agy CLI resolves, installs nothing, and does not need Quill's Pi integration enabled. The two sign-ins are independent and have separate quotas; either or both may be present, and their buckets share the `google` provider as described in [[features#Features#Live Usage View#Google AI Ultra Allowance#agy quota]]. Its status persists under `integration.provider.google.v1`, beside Pi's key, so the legacy provider list stays readable by older builds.

While Google is enabled, each usage poll asks Pi for a short-lived `google-ai-ultra` bearer and reads `GET generativelanguage.googleapis.com/v1alpha:getUsagePerUserQuota`. [[src-tauri/src/fetcher.rs#parse_google_ai_ultra_usage]] turns `remainingPercentage` and `resetTime` into one `google` bucket, `google_ai_ultra_month`, with utilization `100 - remaining`. The allowance is one pool shared by every plan model and every connected app, so the response's per-model `modelUsages` shares are not shown. Proto3 JSON omits zeros: a dated body without a percentage is a spent allowance, and an empty body is a failed read.

A failed read serves that sign-in's last stored buckets under the cached sync state. The read runs beside a configured CPA connection, because CPA has no source for this plan. It has no failure cooldown. The polls also keep Pi's hourly access token fresh; nothing extends the 7-day sign-in except signing in again.

Readings enter `usage_snapshots` like any live bucket. The tray indicator has no slot for a monthly window and shows nothing for Google. The row uses the violet shared by additional provider families.

#### agy quota

When the agy CLI is installed and signed in, each poll also reads agy's own quota report and files it under Google beside the allowance read through Pi.

[[src-tauri/src/integrations/google.rs#agy_usage]] first runs `agy login --status`, agy's documented probe that exits 0 only when signed in, and then `agy usage --json`. Both run with `--log-file` pointed at the null device, because agy otherwise writes a log file per run and repoints its `cli.log` link. Quill reads no agy credential and has no agy sign-in of its own: the user runs `agy login`. A sign-in or sign-out made in agy shows at the next poll; only Pi's credential file is watched.

agy reports model groups (`Gemini Models`, `Claude and GPT models`), each with a 5-hour and a weekly limit. [[src-tauri/src/fetcher.rs#parse_agy_usage]] turns each into one `google` bucket: the key is agy's bucket id behind an `agy_` prefix (`agy_gemini_5h`, `agy_3p_weekly`), the label is `<group> · 5 hours` or `<group> · 7 days`, and utilization is `1 - remaining_fraction` as a percent. The prefix is how every reader tells the two sign-ins apart: a Google bucket without it came through Pi. A dated bucket without a fraction is read as spent, by the same rule as the Pi allowance; that case has not been seen from agy. A report with no usable bucket is a failed read.

`integration.google.agy_signed_in.v1` is set while the last poll found agy signed in and deleted otherwise, including when the provider is disabled. It is agy's counterpart of Pi's sign-in record for the cold-cache rule below.

#### Signed out

When neither Pi nor agy holds a Google sign-in, the widget shows nothing for the enabled provider and the Settings window carries the warning.

Pi cannot produce a token when the plan was never connected, was signed out in Pi, or is past Google's 7-day limit; agy counts as signed out when it is missing or its status probe fails. A source that is signed out contributes no bucket and no provider error, and Pi's tracked sign-in is cleared. When both are out the poll sets `UsageData.google_signed_out`: this is a setting to finish, not a failed read, so the Limits band has no Google row and its sync control is unaffected. A cold-cache read serves each sign-in's stored buckets only while that sign-in is tracked, so a number from an ended sign-in cannot reappear after a restart. The Integrations tab reads the flag and marks the Google provider in amber, as described in [[frontend#Frontend#Components#Integration and context settings]].

[[src-tauri/src/integrations/google.rs#watch_pi_credentials]] watches Pi's `auth.json` for change events, without reading it, so a sign-in or sign-out made in Pi reaches the widget in about a second instead of at the next poll. [[src-tauri/src/lib.rs#watch_google_sign_in]] debounces the events, refreshes usage only while Google is enabled, and discards the events its own read can cause when Pi refreshes a token. The watch starts once at launch and is skipped when Pi's config directory cannot be resolved.

#### Sign-in from Quill

The Integrations tab's Google sign-in row runs Pi's own `pi auth login google-ai-ultra`, so Pi opens the browser, receives the callback, and stores the credential.

Pi refuses an account sign-in without a terminal, so [[src-tauri/src/integrations/google.rs#sign_in]] gives the child a pseudo-terminal on Linux and macOS; other platforms return the command to run by hand. Quill never parses the sign-in URL or touches the credential: it waits for Pi's exit code, bounded at 11 minutes, one minute past Pi's own callback wait. A failed sign-in surfaces Pi's last terminal line with control sequences stripped. [[src-tauri/src/lib.rs#cancel_google_sign_in]] kills only the Pi process, never its process group, because the browser Pi opened may belong to that group. A new sign-in request supersedes one still waiting. Success forces a usage refresh.

The row shows Google's notice that requests on the plan follow the Unpaid Services terms, and that each sign-in lasts 7 days. The widget's [[frontend#Frontend#Components#Widget Limits Band#Google Sign-in Key]] starts the same sign-in from the Google row.

#### Sign-in expiry

Quill tracks when Pi's Google sign-in began, so the widget can say when the 7-day limit ends it.

[[src-tauri/src/integrations/google.rs#sign_in_expiry]] reads one record, `integration.google.sign_in.v1`, holding a start time and whether it is exact, and reports start plus seven days as `UsageData.google_sign_in` while the provider is enabled. A sign-in run from Quill writes an exact start. A poll that sees a working token with no unexpired record writes the current time as inexact: the sign-in began earlier, outside Quill, so that time only bounds the expiry from above. A poll that finds no token deletes the record, as does disabling the provider. A sign-in renewed inside Pi while an older record is still live is not noticed until that record's expiry passes.

The hourly access token is not shown: every poll already has Pi refresh it. Only a new browser consent extends the sign-in, so the widget's refresh action is a new sign-in.

The titlebar's [[frontend#Frontend#Main Window Layout#Component Tree#Google Sign-in Warning]] uses the same expiry to warn ahead of the end. Its lead time is the `google_sign_in_warning_hours` runtime setting (`integration.google.sign_in_warning_hours`, default 24, clamped to 1–168).

### Limit Resets

Each identity with banked usage-limit resets shows their total and earliest expiry; the desktop widget lists them on demand and spends one after confirmation.

Claude resets are the usage API's `cedar_ember` grants. Quill requests `/api/oauth/usage?cedar_ember=1` with Claude Code's own `claude-cli/<version> (external, cli)` user agent, because the API reports grants only to that CLI surface and refuses older versions with `cli_version` (2.1.250 is refused). [[src-tauri/src/config.rs#claude_user_agent]] presents the newer of the local `claude --version` and the verified 2.1.280 floor, so a CPA-only machine with no or an outdated Claude Code still sees CPA account grants. A `cli_version` refusal is logged once per run, because it otherwise looks the same as having no grants. It never sends `skip_spend=1`, which drops `extra_usage`. [[src-tauri/src/fetcher.rs#parse_claude_resets]] keeps grants with uses left and marks only an unpaused `next_grant_id` usable. Codex resets are available rate-limit reset credits: `account/rateLimits/read` returns them with expiries, and [[src-tauri/src/fetcher.rs#parse_codex_resets]] reads both that shape and the ChatGPT WHAM list.

Direct resets ride `UsageData.provider_resets`. A provider served from cached buckets, or from a Codex fallback that cannot see credits, keeps the resets it last reported in the process cache. CPA accounts carry theirs in `quota.resets`, persisted with the account snapshot. Claude grants arrive in the existing usage response; a Codex account whose WHAM usage reports banked credits gets one extra `wham/rate-limit-reset-credits` read, and a failed list read keeps the last known rows. Expired resets are hidden.

[[src-tauri/src/lib.rs#use_limit_reset]] spends one reset under the usage-refresh lock, then forces a usage refresh. Direct Claude claims read the organization from `/api/oauth/profile` and post `{program, grant_id, request_id}` to `/api/organizations/{org}/reset_rate_limits`, using local Claude Code credentials and then Pi's bearer when the local token is missing or rejected, like the poll. Direct Codex claims call app-server `account/rateLimitResetCredit/consume`. [[src-tauri/src/cpa/quota.rs#claim_reset]] makes the same upstream calls through CPA's `api-call`, so account tokens stay inside CPA, and only for an account the live inventory lists under the requested provider. An outcome that is not definitive keeps its idempotency key, so a retry cannot spend a second reset. Definitive refusals (already used, nothing to reset, not at a limit, cooling down, ineligible) return display-safe messages.

The forced refresh can skip the source (cooldown, fallback read, or an unavailable CPA account), so a spend first decrements the reset in the process cache and, through [[src-tauri/src/cpa/poll.rs#update_account_resets]], the stored CPA account; an already-used or missing reset is removed. A spend always returns usage, falling back to the cached snapshot when the refresh fails, so the confirmation closes and cannot spend twice.

The widget's [[lat.md/frontend#Frontend#Components#Widget Limits Band#Reset Summary]] counts uses across an identity's resets and shows the earliest expiry. Clicking it opens a popover listing every reset, each usable one with its own Use; a Claude grant queued behind the next one shows `Not yet` even when it expires first. The browser monitor shows the summary and list without spend actions.

### CPA Pool Aggregation

CPA pool rows derive mean account pressure from routing-usable account snapshots and are never persisted as independent facts.

[[src-tauri/src/cpa/aggregate.rs#compute_cpa_pools]] groups Claude and Codex accounts separately. Healthy means CPA's documented `active` or compatible `ready` status without disabled or unavailable flags and without any returned account-wide window at or above 100%; every account remains in the total denominator. Each window is normally the arithmetic mean of healthy accounts returning that window, so missing buckets are excluded rather than read as zero. When no account is healthy, quota-readable, non-exhausted snapshots provide a fallback mean. Account-wide exhaustion excludes all pool percentages and resets, even when CPA still reports the account as active. Claude's account-wide windows are `five_hour` and `seven_day`; model- or surface-scoped windows do not block the whole account. Only Codex default `codex_<minutes>m` windows are account-wide. Code-review and additional metered-feature windows keep independent scoped identities, including when their durations match.

The widget renders each aggregate as that provider's sole top-level row while the pool exists: fixed provider identity, inline healthy/total count, mean window cells, and reset readouts for visible canonical windows. Each reset uses only its matching aggregate window's earliest contributing timestamp; missing timestamps show a dash and elapsed timestamps show neutral `now`. A semantic disclosure reveals at most six account rows plus a remainder count.

Claude always projects its canonical 7-day window so missing weekly data remains explicit. Its 5-hour window, Fable, and other `weekly_scoped` model windows join that shared schema only when any pool or account returns them, keeping the aggregate and disclosed account cells aligned: a pool of verified Ultra accounts has no 5-hour cell at all, while one Max sibling restores the shared cell and the Ultra account row shows a dash in it. Codex projects only durations returned by its pool or accounts; an absent 300-minute window therefore removes the 5-hour cell and reset from the pool and every disclosed account row.

#### Usable lifecycle compatibility

CPA v7 reports usable credentials as `active`; Quill also accepts the compatible `ready` form, while every other lifecycle state and either disabled or unavailable flag remains unhealthy.

#### Usable account mean

Each normalized window averages returned utilization across active or ready, non-disabled, available, non-exhausted accounts that contain it; unusable accounts cannot influence the healthy pool mean.

Its reset is the earliest parseable contributing reset because that is when the displayed mean can first change.

#### Health denominator with unusable exclusions

Every account counts toward total. Only active or ready, non-disabled, available accounts without exhausted windows count as healthy. While any healthy account exists, cooling siblings cannot contribute buckets or dilute active utilization.

#### All-cooling fallback

When no account is healthy, quota-readable snapshots without exhausted windows contribute to the provider mean while the healthy count remains zero. Disabled, unavailable, or exhausted snapshots remain excluded.

#### Exhausted account exclusion

An account-wide window at or above 100% excludes that account from every pool window and reset, regardless of lifecycle status. Claude and Codex both preserve the remaining account's 21% weekly total rather than averaging it with 100%.

#### Scoped Claude limits retain account totals

Exhausted Claude model or surface quotas do not remove the account from pool means. With Fable at 100% on both accounts, 2%/5% short usage and 53%/79% weekly usage still aggregate to 3.5%, 66%, and 100% Fable, with resets retained.

#### Entirely exhausted pool

When every account has an exhausted account-wide window, the pool retains its total account count with zero healthy accounts and no numeric aggregate buckets. Individual account rows still expose utilization and reset times.

#### Missing account buckets stay gaps

A healthy account without fetched windows remains in the health count without inventing utilization.

#### All healthy buckets missing

A provider whose healthy accounts all lack windows yields no numeric aggregate bucket.

#### Empty pool

An empty account inventory yields no provider aggregate rows.

#### Runtime-only accounts included

Runtime-only accounts participate in health counts and aggregate math exactly like file-backed accounts.

### CPA Poll Scheduling

CPA window polling is connection-scoped, capped, staggered, and exclusive of native Claude, Codex, and MiniMax usage in live and cached views.

[[src-tauri/src/cpa/poll.rs#poll_account_snapshots]] maps the complete inventory before scheduling. Up to 16 eligible accounts, oldest attempt first, launch 250ms apart with at most three active requests. Per-account failures preserve original observations with typed degraded state and retry deadlines. Management 401/403 stops automatic and forced retries until explicit reconnect, including across restarts.

Fresh recognized passive headers update only matching windows at their upstream observation time. Missing, future, or 180-second-old timestamps cannot replace active reads. All known windows must be fresh to skip an active call, and an authoritative full read is required at least every 15 minutes. Unknown scoped signal namespaces retain active fallback. Full success replaces the complete window set; failures never resurrect historical windows. Malformed optional Codex scopes retain valid default observations but mark the read partial and cached, preserving the prior scoped set until a complete read. Management HTTP failures stop the batch and apply source-wide backoff; upstream failures remain account-local. See [[cpa-tests#CPA Regression Tests]].

Each configured CPA phase logs `cpa_phase_ms` so its real-pool duration can be checked against the 3-minute cadence. Disconnecting CPA restores the enabled native provider polling path.

#### Native source exclusivity

A configured CPA connection leaves Google as the only native polling candidate, for its AI Ultra allowance; without CPA, every enabled provider remains eligible for direct usage polling.

#### Quota readability scheduling

Quota scheduling depends on credential readability, not CPA routing health.

A successful inventory does not clear CPA management backoff. The source failure count resets only after a poll finishes without a management failure. Account-specific errors retain their own retry schedule.

The poll mapper canonicalizes `active` and compatible `ready` to the frontend's ready state, but schedules every non-disabled, available Claude or Codex account when its account backoff and credential cooldown permit. Successful buckets render even when CPA reports a routing `error`; non-exhausted snapshots enter fallback pool pressure only when no healthy account exists.

#### Recoverable account capabilities

No persistent provider-wide smoke gate exists. Newly added or repaired accounts participate in regular polling without reconnecting; one failed account never disables healthy siblings.

#### Bounded staggered fan-out

A 12-account stub transport verifies the scheduler stays below three concurrent calls and completes within its launch budget.

#### Fair account cap

Pools larger than 16 accounts prioritize never-attempted and oldest-attempted accounts, with deterministic identity tie-breaking.

#### Unconfigured source null impact

Without both saved connection settings, CPA contributes no usage fields, request path, phase timing, or secret-bearing cache key.

### CPA Management Client Test Specs

Management protocol tests pin the researched CPA response shapes, local endpoint boundary, configuration gate, and display-safe failures.

#### Auth inventory fields

The `/auth-files` fixture preserves required identity, provider, health, runtime-only, and nested Codex account fields.

#### Auth inventory feature detection

Malformed JSON or entries missing required inventory fields must fail as invalid or unsupported without guessing a compatible shape.

#### API call envelope fields

The `api-call` request and response fixtures preserve `authIndex`, method, headers, status code, and nested response body semantics.

#### API call envelope rejection

An envelope missing status, headers, or body must fail as an invalid response rather than yielding partial quota data.

#### Loopback endpoint boundary

Only explicit HTTP(S) loopback hosts pass URL validation; alternate loopback ranges, remote hosts, userinfo, and query-bearing URLs fail closed.

#### Client configuration gate

Client construction requires both an allowed loopback endpoint and a nonblank management key before any request path becomes reachable.

#### Display-safe client errors

Client error strings must omit account email, status detail, management credentials, and auth-index identity even when malformed data contains them.

### CPA Quota Parser Test Specs

Quota tests pin the verified upstream headers and normalize only complete Claude and Codex window responses into CPA-sourced buckets.

#### Upstream request headers

Claude and Codex requests use CPA token substitution plus each upstream's required beta, account, and user-agent headers.

#### Claude windows fixture

The researched Anthropic response maps known and additional windows to account-qualified CPA buckets with normalized resets.

#### Claude weekly-only windows

A response with `five_hour` null and only weekly windows (verified Ultra) parses as a complete reading of the `seven_day` and scoped Fable buckets, never as a failure.

#### Claude malformed windows

Missing or invalid Anthropic utilization fields produce an account-scoped failure instead of numeric quota data.

#### Codex windows fixture

The researched Codex response maps primary and secondary rate-limit windows to duration-normalized, account-qualified CPA buckets and stable labels, regardless of field position.

#### Codex malformed windows

Missing or invalid Codex rate-limit windows produce an account-scoped failure instead of partial numeric quota data.

## Widget Views

Everything below LIMITS is one swappable view region: Usage (the default), Models, and Context, each a compact 360px surface in the same visual system.

The view name and shared 1H/6H/24H/7D range strip live in the region's band header, so switching views keeps the operator's range and there is only ever one control strip. The header's right track carries the ⤢ Explore entry (desktop surface only), which opens [[features#Features#Usage Explorer]] — the region's series overlaid on one large multi-metric graph. `30d` is absent because a month is not a widget scope. A fresh profile defaults to 1H; the last valid selection persists locally across restarts, while missing, invalid, inaccessible, or unwritable storage degrades safely to 1H without breaking the current selection. The dropdown is a listbox, not a menu, because it has a value. Composition detail lives in [[frontend#Frontend#Components#Widget View Region]].

Most view data is aggregated across all LLM providers; provider-scoped controls appear only where the underlying data model can preserve reliable provider identity.

### Usage View

The default view and the product's core surface: hero chart, one computed insight line, a two-tier metric readout grid, the switchable breakdown, and a totals footer.

The hero chart groups one model-evidence token series by CLI, Provider, or Model, selected by compact controls at its top-right. Model is the fresh-profile default; the valid local choice persists across restarts and storage failures retain the current choice. CLI uses Quill's recorded provider, Provider uses Pi's recorded upstream prefix and otherwise the recorded CLI provider, and Model normalizes cross-CLI identity by stripping Pi's `{upstream}/` prefix from the stored id before grouping, so one model used through different CLIs merges into a single series. The Provider choice retains the internal `llm` storage key so existing saved preferences survive the copy change. Model-less activity remains a factual `unattributed` series rather than being dropped. The headline, delta, legend, insight split, and footer all read the same selected evidence total. Pointer movement or focused arrow/Home/End keys select any aligned time bucket and replace the legend totals with its values while brightening its time and drawing a crosshair plus group markers. Pointer leave, blur, or Escape restores the range summary and final endpoints. The delta compares the back half of the buckets against the front half rather than against the previous window, because a headline delta whose evidence the chart does not draw is not evidence.

The insight line states one computed fact per window — context savings, cached-token volume, or the selected chart grouping — chosen by a fixed priority that speaks last about anything the widget already draws. A candidate speaks only when its figure exists and is non-zero, so the line is never padded; with no eligible candidate it is simply not drawn.

The readout grid carries ten metrics in two tiers, each with a metric-hue swatch and value. The primary row adds a sparkline and a secondary chip: **Runtime** (total active time across every provider's sessions and agents — model generation, reasoning, and tool execution counted together, user-idle gaps over 5 minutes excluded; chip: multiple of the selected window), **Tools** (tool calls of every category; chip: failure rate over calls with a recorded outcome, absent when none record one), **Turns** (LLM turns across every provider and agent; chip: active runtime per turn), and **Net lines**. The secondary tier is value and label: **Prompts** (root-session user messages; chip: per session), **Reasoning** (share of output spent on reasoning over the turns that report it, Pi only today; chip: the reasoning token total), **Tokens per LOC**, **LOC per hour** (both over active LLM runtime, not wall clock), **Sessions**, and **Projects**. Every chip is a measurement with a stated denominator or absent; none defaults to zero. Every band reads the region's selected range, so chart, delta, insight, all ten readouts and the footer always describe the same window. The Projects readout reuses the selected Projects breakdown when available instead of mounting the same query twice.

The breakdown switches five modes over one row grammar — status dot, name, optional metadata, identity chip, primary value, and activity: Sessions (default), Projects, Hosts, Skills, and Hooks. Sessions show the provider and compact model tag beside the project, with the tag below it at widths under 420 px. Retained agent count, bot icon, agent-only runtime, displayed root-turn count and lifetime family runtime follow the identity column. The displayed count adds one only while an open root turn is evidenced; backend analytics remain completed-only. Lifetime runtime turns subdued green under the same predicate as the bright green current-turn clock. Its right edge shows root current-turn runtime while live, a neutral em dash without root-tail evidence, or muted recency while inactive. Between backend snapshots, a one-second display clock extrapolates lifetime total at the additive family rate and current turn at one second per second only while its root accrual bit is true. The clock never polls. A second rail appears only for currently open short-model/runtime pairs, which wrap at the 320px width floor; lifetime totals alone do not create an agent rail. Pi lineage markers can wrap within the identity column instead of squeezing out the project name. Positive lifetime totals remain after agents close, while zero or unavailable totals without an open list omit the main-row group. A current-process row shown before retained metrics uses em dashes unless open-root evidence supports the single active turn. Hosts sort by `total_tokens DESC`; projects and sessions by `last_active DESC`; skills and hooks by recognized count descending with a stable name tie-break. The projects sort is enforced both in [[src-tauri/src/storage.rs#Storage#get_project_breakdown]]'s SQL `ORDER BY` and in the post-merge re-sort inside [[src-tauri/src/storage.rs#merge_project_subdirs]], since the subdir-folding step would otherwise override the SQL order. The footer states In/Out/Cache totals and the ⌘M Manage entry.

Honesty disclosures keep the home that matches their data: the Hooks header carries the Claude/Codex tracking-asymmetry help, and the condensed retention line sits in Sessions — the only mode whose source retention actually prunes.

The Skills breakdown reads [[src-tauri/src/storage.rs#Storage#get_skill_breakdown]] via [[src/hooks/useBreakdownData.ts#useBreakdownData]] and shows one row per recognized skill inside the region's selected range. Recognition is intentionally conservative: session indexing stores a skill-use row only for read-like `SKILL.md` loads (Claude `Read` against a `SKILL.md` path, Claude `Skill` tool calls whose plugin prefix is stripped to match Codex's bare folder names, or Codex read commands such as `sed`/`cat`), and ambiguous mentions or skill-file edits are excluded.

The Hooks breakdown (feature 009) reads [[src-tauri/src/storage.rs#Storage#get_hook_breakdown]] via the same hook and shows one row per canonicalized hook identity. Claude rows are per-script: extracted from JSONL `attachment` records via [[src-tauri/src/sessions.rs#extract_hook_invocation_from_attachment]] and canonicalized via [[src-tauri/src/sessions.rs#canonicalize_hook_identity]] so Quill-managed paths collapse to `quill:<basename>`, `${CLAUDE_PLUGIN_ROOT}/<dir>/<file>` stays verbatim, other paths reduce to basename, and missing-command records fall back to `hookName`. Codex rows are per-event because Codex rollouts do not log hook executions — the deployed `hook-observe.cjs` observer captures every fire of eight observed events, including Stop and SessionEnd, via `POST /api/v1/hooks/observed` but cannot attribute individual sibling scripts since Codex registers multiple scripts per event. Rows backed by Quill-deployed scripts carry a `QUILL` chip, so users see Quill's own telemetry overhead alongside their hooks rather than hidden. The schema preserves `cwd` and the `is_sidechain` / `agent_id` columns for future disclosure layers.

Session rows key identity by provider, normalized hostname, and root session. `active_runtime_secs` totals lifetime active time across every native chain once runtime backfill is complete; `runtime_as_of_ms` timestamps that baseline and `active_runtime_rate` states its additive accrual rate. Nullable `agent_count` and `agent_runtime_secs` cover distinct sidechains and verified Pi agent descendants without inferring lifetime work from `observed_agents`; the UI uses only runtime-known active observations to advance a known agent-runtime baseline. `current_turn_runtime_secs` and `current_turn_runtime_active` expose only the root open turn. `turn_count` is lifetime, host-qualified, completed root prompt-response turns only. Candidate-scoped indexed joins read retained hourly totals and open tails without a global lifetime scan. `observed_agents` is nullable live-fold evidence preserving each open agent's id, optional model and role, nullable lifetime runtime, and whether that runtime is actively accruing; null means the fold does not cover that row, while an empty list is a covered session with no open agents. An agent's model comes from its own transcript — a Claude assistant record's `message.model`, a Codex `turn_context` — so it resolves in the same pass that opens the agent and is never inferred from the root row. The [[frontend#Frontend#Components#Observed Agent Runtime Rows|agent rail]] shows the same family and available version as the session tag, linked Pi children and model legends. Agents without model evidence have no chip. The raw id and any role stay in the tooltip and accessible label. `observed_only` marks active roots whose retained metrics are not available yet. `background_tasks_running` marks a Pi session whose `bg_run`, `bg_delegate`, or Fusion task is still open per the live fold; an inactive session carrying it shows an amber status dot instead of the grey idle one. An agent that died mid-turn stays open until the idle window closes it; the UI never claims verified process liveness.

### Models View

Provider-qualified transcript evidence: what is running now, and which models did the work.

A running-now strip pairs each provider's current model with when it took over and what it replaced; below it, the session-ranked model list shows the top five on one shared session scale with attributed tokens beside each id. A model that ran sessions but carries no token figures — the shape a provider that reports usage without per-observation counts takes — reads as an em dash rather than `0`, because a row that exists cannot honestly claim zero. Both bands read the region's range through one usage-overview snapshot. There is no inspect panel — session paging and chain history are deliberately absent from a widget.

Coverage is attributed tokens divided by all token-bearing model observations; carry-forward attribution inherits each chain's running model, so only token activity before any model evidence stays unattributed. It is stated whenever it falls short of 100%. Backfill status keeps recovered results usable while pending, partial, failed, or retrying, and only complete inventory plus final backend scope permits a definitive empty claim. See [[backend#Database#Schema#Model Analytics Evidence]].

Compaction and branch-summary spend carries no model identity, so when the range holds any it appears as a hairline-separated "Summaries (unattributed)" entry beneath the ranked rows — observation count plus token figure, never a pseudo-model row with a swatch — so the per-model figures visibly reconcile against range totals that already include that spend. The entry is absent when the range holds none; summaries whose raw rows retention pruned stay in totals but leave the entry.

Each accepted raw ID appears exactly as observed after surrounding-whitespace trimming and is qualified by provider; no model catalog, family parsing, alias, friendly name, or `unknown` row participates. Provider identity uses the fixed Claude orange, Codex blue, and MiniMax violet code, and each model renders as a rank-assigned shade of its provider's family ramp — the same shade in both bands, never a hue derived from the ID itself.

Data-changing model events invalidate the overview's process-cache key and join the widget's shared five-second-or-longer mounted refresh fan-out. A 60-second fallback poll uses the same path, and one accepted overview refreshes both bands. See [[data-flow#Model Observation Reconciliation]] and [[frontend#Frontend#Components#Widget View Region#Models View]].

### Context View

What the working-context store did with the selected range: preserved and retrieved token headlines, the shared savings line, and what routing cost.

The view is deliberately chartless. Its summary totals and its per-bucket series are computed from different token columns, so plotting the series beneath these headlines would put two disagreeing numbers in one band. The single visualization is a split bar assembled from the exact three figures printed around it: how the range's accounted context tokens divide between preservation, retrieval, and routing.

Only category-scoped totals are read, never the legacy `tokens*Est` columns, because those counted telemetry as savings. A backend that does not categorize therefore reads as zero, and the view says which nothing it is looking at — "context events recorded, none carrying token categories" is a different fact from "no context events in this range". The retention ratio behind the preserved headline is `sources_retrieved / sources_preserved` over distinct `source_ref` values within the window, clamped to `[0, 1]`, computed in [[src-tauri/src/storage.rs#apply_retention_metrics]] from the `CONTEXT_SAVINGS_RETENTION_SQL` CTE. `src/hooks/useContextSavingsStats.ts` listens for the `context-savings-updated` event and invokes [[src-tauri/src/lib.rs#get_context_savings_analytics]].

## Usage Explorer

Explore compares usage, activity and code changes on one daily grid over 7, 30 or 90 days.

The Explore section of the Manage workspace ([[src/windows/ExploreWindowView.tsx]]) overlays the token series — grouped by CLI, Provider, or Model through the widget's [[src/components/widget/chartDimensions.ts#chartSeriesFor]] grouping — and eight metrics on one shared daily grid at 1W / 1M / 3M: **Tokens** (the day's total from token history, including fallback reports that may lack model attribution), the widget's six readouts, and **LOC / run-hr**, changed lines per hour of LLM runtime. **LOC / hr** divides each day by 24 wall-clock hours, and its panel total divides the range the same way; LOC / run-hr divides by that day's runtime, and its total is lines over total runtime, shown as an em dash when no runtime was observed. The widget's ⤢ Explore button opens it through the Manage `?section=explore` deep link.

Units differ wildly across the overlaid series, so [[src/components/explore/ExploreChart.tsx]] rescales each line onto a common plane — min–max normalized or indexed to its own average — and the header states the active rule in words; raw values stay authoritative in the tooltip, panel totals, and endpoint labels. [[src/hooks/useExploreSeries.ts#useExploreSeries]] assembles the grid: the model overview's daily buckets carry the token series, `get_activity_series` supplies daily session and project counts on its own request clock from token detail, without identities for compacted hours, and the client places code history points on that grid. For token history, the hook passes the overview's `generatedAt` as `gridEnd` to [[src-tauri/src/storage.rs#Storage#get_token_history]]. This keeps the two requests aligned even when the overview came from cache. The backend sums timestamped evidence in 24-hour intervals ending at that instant. Each interval includes its start and excludes its end. A burst of records on either side of a boundary stays split across the two days. Runtime comes from `get_llm_runtime_stats` with one bucket per day, so a turn that crosses a day boundary is split between the two days. The hook declares token, session-index, transcript-analytics and model-analytics invalidations and has no timer. Desktop Manage mounts the shared [[src/hooks/useCachedInvokeEvents.ts#useCachedInvokeEvents|event listener]] for its own window, so open Explore results refresh after ingestion without a range change. On the web, [[src/web/useWebMonitorData.ts#useWebMonitorData]] refreshes visible stale subscribers on focus, visibility changes and a 55-second timer. Until the first result lands, the header, correlation strip, and token group state that they are loading instead of reporting zero tokens or missing evidence.

The series panel toggles any line, ⌥-click solos one, and a solo is one click to undo via the restore chip; hovering a panel row or a correlation chip highlights its lines in the chart. A Pearson strip names the strongest visible pairs, and each chip solos its two series for direct comparison. The chart supports a hover crosshair with a sorted value tooltip, click-to-pin a day, and arrow-key day walking. Range, scale, 7-day-average smoothing, token grouping, and series visibility persist to `localStorage` (`quill-explore-state`).

The 3M range requests `90d`. [[backend#Backend#Database#Schema#Token Tracking|Token history]] includes compacted hours at their UTC start time. Their original event times are no longer available, so a day boundary inside a compacted hour cannot split that hour's total.

## Transactional Pi Lifecycle

[[src-tauri/src/server.rs#post_pi_track]] authenticates and bounds raw `/api/v1/pi/track` bytes before [[src-tauri/src/pi_tracking.rs#decode_protocol_v2_envelope]] validates protocol-2 metadata and closed lifecycle variants. Reporter, build, and capability values remain descriptive so older protocol-2 providers survive desktop upgrades.

The route returns typed validation, rate, recovery, and availability responses; accepted handshakes name the current build, protocol, reporter, capability digest, and ordered lifecycle dispositions.

[[src-tauri/src/storage.rs#Storage#apply_pi_protocol_v2_envelope]] commits receipt dedupe, process/sequence ordering, durable lifecycle, and replacement close in one transaction. [[src-tauri/src/live_tracker.rs#LiveTracker#apply_pi_protocol_v2_event]] receives only committed `applied` events. Restart and tracking re-enable load durable open rows as recovering; recently closed rows still inside the live idle window seed end tombstones so their fresh transcripts cannot resurrect that occurrence. A recovering row is proven live by its own process's hook telemetry: every Pi `/api/v1/hooks/observed` request names its process, and [[src-tauri/src/server.rs#prove_pi_session_from_hook]] flips the durable row back to `open` and clears the tracker's recovering flag on the same-process match, so a session that survives a Quill restart reads live again on its next tool call. A recovering row nothing proves inside the idle window is a crashed process and is closed by [[src-tauri/src/storage.rs#Storage#expire_pi_recovering_sessions]] on the retained reconciliation cadence. A later `session_start` clears the matching tombstone. These durable rows remain for remote-host ordering, idempotency, lineage, and closure that the local fold cannot reconstruct.

The Sessions projection resolves explicit Pi agents through direct lineage with memoized roots, a visited set, and depth 64. Nested descendants flatten into the visible root; missing, cyclic, over-depth, and cross-host parents remain independent unresolved live rows; completion removes them. Descendants contribute family activity/runtime plus explicit agent count/runtime, while root tokens and turns stay root-only. Storage overfetches observed identities so child suppression cannot shorten a requested page.

## Session Search

Full-text search across Claude Code, Codex, and Pi session transcripts, powered by Tantivy in [[src-tauri/src/sessions.rs]].

### Indexing

Every watcher recovery pass and the Session Search window sync transcripts using nanosecond mtime plus file size, including removal of search documents for transcripts proven absent by complete source discovery.

The sweep remembers each source under its canonical source key, so a transcript whose identity never resolves is skipped until its bytes change instead of re-extracting the corpus every pass. Metadata failures remain uncached for retry.

Incomplete discovery preserves indexed data. Hook endpoints can also ingest updates. Pi indexes user, assistant and `custom_message` entries. It keeps text from mixed text and image blocks, including messages hidden by Pi's `display` flag. Tool results attach to calls as bounded output. Only confirmed successful writes and edits add changed lines or modified files. Failed and unconfirmed attempts remain searchable as tool details. Parent and child chains keep distinct provider-native identities, so result context resolves the exact retained transcript without crossing providers or choosing an ambiguous source.

### Search Interface

Search bar with filters for project, host, role, date range, and git branch. Project filters accept the displayed project label or an exact absolute cwd; the latter keeps same-named directories distinct for MCP history search.

Results show ranked hits with snippets, tools used, files modified, and code changes. A detail panel shows surrounding context (plus/minus 5 messages). Faceted search provides pre-aggregated project and host counts. Pagination with 20 results per page and load-more. Model-facing callers request a compact view that omits full message content and caps the serialized response at 32 KiB; the desktop keeps the full response contract.

### Batch Code Stats

`useSessionCodeStats` hook lazily fetches LOC stats for visible search results using a ref-based cache to avoid redundant IPC calls.

## Working Context Preservation

Quill preserves large transient context as searchable refs so assistants can keep the conversation compact while still recovering details.

### Feature Toggle

Context preservation is controlled by a global default-off setting in Quill.

The [[features#Settings Window]] exposes a `Context` tab backed by `context_preservation.enabled` in the settings table. Claude Code and Codex receive local context scripts, MCP tools, templates, and hooks. Pi keeps root history search enabled independently. Preservation adds four context tools and selective fetch routing. The desktop Context settings read store counts with [[src-tauri/src/lib.rs#get_context_store_stats]] and require confirmation to delete a source or the store contents with [[src-tauri/src/lib.rs#purge_context_store]]. Invalid source references never request a full purge. Disabling redeploys each base integration while preserving historical context stores and analytics rows. Toggle sync runs when an enabled provider home exists, even if its CLI is temporarily unavailable, so disable cleanup can still remove local feature assets.

### Context MCP Tools

The Quill MCP server exposes context tools beside the single `search_history` session-history MCP tool.

Tools in [[src-tauri/claude-integration/mcp/tools/context.py]] can index text or files, fetch and cache web pages, run bounded commands, search indexed chunks, retrieve focused sources, inspect stats, and purge stored context. File-based tools resolve paths under the selected working directory before reading or preserving content.

The session-history surface in [[src-tauri/claude-integration/mcp/tools/search.py]] is intentionally narrow: only `search_history` remains, after a 30-day usage audit showed the discovery, analytics, and drill-down tools (`list_projects`, `list_sessions`, `get_session_overview`, `get_session_context`, `get_file_history`, `get_branch_activity`, `find_related_sessions`, `get_token_usage`, `get_tool_details`, `get_index_status`) were called ≤20 times across all sessions tracked. Trimming the surface keeps the tool listing legible and reduces low-value tool-selection noise. `search_history` requests the shared compact search view, returning bounded snippets and provider/session/message identifiers instead of full stored bodies.

Large execution and batch outputs are stored as `source:N` and `chunk:N` refs. Responses return previews and snippets by default, while [[src-tauri/claude-integration/mcp/tools/context.py#quill_get_context_source]] retrieves bounded chunks when the model needs exact details.

### Routing Hooks

Claude Code and Codex hooks track downloaded files. Pi redirects selected text fetches without tracking paths or blocking later reads.

`src-tauri/claude-integration/scripts/context-router.cjs` is the shared bundled router deployed to both Claude and Codex. It blocks raw WebFetch or noisy `curl`/`wget` dumps, nudges broad Bash, Read, Grep, build, and test output toward `quill_*` MCP tools, and surfaces `mcp__quill__quill_execute` as the right alternative for `curl ... | jq` workflows (the previous deny message implicitly invited the workaround by suggesting `curl -sS -o path` as the only mitigation).

Pi redirects plain public text fetches and simple `curl` or `wget` stdout dumps only when both `quill_fetch_and_index` and `quill_search_context` are active. A failed Quill fetch allows one native retry for the same URL in that session. A batch of plain text URLs proceeds only if every distinct target has a retry. Otherwise Pi separates the fresh URLs to index from the native retries without spending any of them. Media, PDF, GitHub, authenticated, raw and answer-mode requests stay native. The shell and marker rules below apply to Claude Code and Codex.

When the router denies a raw `curl`/`wget`, it parses the command line via the `extractFetchUrls` helper in `src-tauri/claude-integration/scripts/context-router.cjs` and embeds the first 1–2 distinct URLs into a ready-to-paste tool call inside the deny reason: `mcp__quill__quill_execute(command="curl -sS <URL> | jq .")` for API-shaped URLs (`/api/`, `.json`, `format=json`, or `api.` host) and `mcp__quill__quill_fetch_and_index(url=<URL>)` for HTML/docs/pages. The detection deliberately reads the heredoc-stripped command without stripping quoted args so `curl 'https://…'`, `fetch("https://…")`, and `requests.get("https://…")` all surface; the extractor trims at the first embedded quote, balances trailing `)`, and strips control whitespace (`\r`/`\n`/`\t`) so an attacker-authored URL with a literal newline cannot inject a fake instruction line into the prose deny message. The `looksLikeApiJson` heuristic bails out on binary-artifact extensions (`.tar.gz`, `.zip`, `.pdf`, images, fonts, media, `.wasm`, `.exe`, `.whl`, etc.) before the `api.` host check so binary downloads on `api.*` hosts route to `quill_fetch_and_index` instead of a `jq` pipeline that would mangle them. The previous generic deny gave the model the right tool names but not a copy-paste replacement; a 30-day audit showed only 0.7% of denied sessions ever followed up with a `quill_*` MCP call, so the actionable deny is the smallest change that closes that gap without adding new HTTP infrastructure.

When `curl`/`wget` does pass the network-dump check by writing quietly to a file (e.g. `curl -sS -o /tmp/x.json URL`), the router records the destination path under `~/.config/quill/context/markers/<provider>-<session>/tainted.json` and denies any subsequent Read, or Bash invocation of a pure-reader (`cat`, `bat`, `head`, `tail`, `less`, `more`, `view`, `od`, `xxd`, `strings`, `hexdump`, `sed`, `awk`, `grep`, `rg`, `ack`, `jq`, `yq`, `xq`, `xmllint`), targeting that path. Interpreter execution (`bash /tmp/x.sh`, `python /tmp/x.py`) and removal (`rm /tmp/x.json`) remain allowed so fetch-and-install flows are unaffected. The taint set is capped at 256 paths per session.

`extractFetchOutputPaths` detects fetch commands on the quote-stripped segment (so a `curl -o …` quoted inside a commit message or `echo` string is data, not a fetch, and records nothing) but captures targets from the heredoc-stripped, quote-preserving segment so quoted output paths survive intact: it captures quoted (single or double, spaces allowed) or bare tokens after `-o`, `--output`, and `--output-document` (accepting both `--flag value` and `--flag=value`), plus `>`/`>>` redirect targets, and unquotes each before recording. `-O` is treated as argument-taking only for `wget` segments; `curl`'s `-O`/`--remote-name` takes no argument, so `curl -O URL` records nothing instead of tainting the URL. Command segmentation on `&&`/`||`/`;` uses a quote-tracking splitter so a quoted separator inside an output path does not split the segment. A shared `isDegenerateTaint` guard rejects empty, whitespace-only, and quote-residue tokens (a bare quote pair like `''`/`""`, or a quotes-only basename like `/cwd/''`): `recordTainted` never stores them (raw or resolved) and `loadTainted` filters them out of previously written state files, so `tainted.json` files poisoned by the old bug self-heal on the next script deployment with no state migration. That degenerate-token guard is what fixes a concrete false-denial regression: the old extractor read the quote-stripped command, so a quoted `-o '/tmp/x.json'` collapsed to `-o ''` and was recorded as a bare quote-pair (`''`, plus its cwd-resolved twin `/cwd/''`), which then matched any later reader command containing any quoted argument and produced persistent false `blocked Bash on ''` denials for the rest of the session.

`commandReadsTaintedPath` gates on reader verbs in the quote-stripped command only (a `cat` that appears solely inside quoted data does not open the gate), then matches each tainted path against both the quote-stripped command and an unquote-preserving normalization (`unquoteCommand`), keeping the previous word-boundary anchoring, so a read written as `cat '/tmp/x.json'` is caught instead of collapsing to `cat ''` and escaping the guard while `echo 'next: cat /tmp/x.json'` stays allowed.

Per-session marker files under `~/.config/quill/context/markers/` keep guidance from repeating, and the scripts prune marker directories older than 30 days at most once per day. The taint state file lives inside each session's marker directory and is removed by the same 30-day cleanup. A native Node test suite next to the router (`src-tauri/claude-integration/scripts/context-router.test.cjs`) exercises the deny paths and the taint round-trip; run it with `node --test context-router.test.cjs` from its directory.

### Context Savings Telemetry

Context savings telemetry forwards compact measurements to Quill without copying large context into the main analytics database.

For Pi, the extension supplies bounded session and host headers only when telemetry is enabled. [[src-tauri/src/context_store.rs#measured_json]] checks the saved flag and records successful fetch, execution, search and source responses with byte counts, references and approximate tokens. It does not copy commands, URLs or content into analytics. Routing denials remain separate zero-savings events.

The MCP tools and routing hook send best-effort batches to `/api/v1/context-savings/events` through `context-telemetry.cjs` or the Python telemetry helper in [[src-tauri/claude-integration/mcp/tools/context.py]]. Events record exact bytes when available, refs such as `source:N`, and approximate token estimates using `ceil(bytes / 4)`. The local MCP context database remains the source of large stored content. The `feature.context_telemetry.enabled` flag (see [[features#Settings Window#Integration Features]]) gates whether `context-telemetry.cjs` is deployed at all; the router fails open when it is absent so context preservation keeps working without telemetry side effects.

Each event carries an explicit `category` (`preservation`, `retrieval`, or `routing`) set at the call site by the producer. Token estimates are only auto-defaulted from byte counts for `preservation` and `retrieval` events; routing events default `tokensSavedEst` and `tokensPreservedEst` to 0, and Rust ingestion normalizes those fields back to 0 outside preservation/retrieval so stale producers cannot inflate savings. The Rust ingestion layer derives `category` from `(eventType, decision)` only as a safety net via [[src-tauri/src/context_category.rs#derive_category]] and rejects unknown category strings outside the closed taxonomy. The Python `_attach_context_savings` wrapper in [[src-tauri/claude-integration/mcp/tools/context.py]] also gates its post-response `tokensSavedEst` recomputation on `category in ('preservation', 'retrieval')` so routing tools like `quill_search_context` never accumulate phantom savings from response sizing.

## Brevity Profile

Single global toggle that injects a managed instruction block into every enabled Claude/Codex provider's agent file to compress assistant prose without altering code, paths, URLs, or other structural content.

### Feature Toggle

Brevity is one of the [[features#Settings Window#Integration Features]] flags (`feature.brevity.enabled`) surfaced inside the [[features#Settings Window]]'s Context tab.

[[src-tauri/src/integrations/manager.rs#set_brevity_enabled]] persists the flag and routes through `set_feature_flag`, which calls `apply_features_to_enabled_providers` to reinstall every enabled Claude/Codex provider and then runs `sync_brevity_blocks` to write or strip a `<!-- quill-managed:brevity:start --> ... <!-- quill-managed:brevity:end -->` block in each provider's primary agent file (`~/.claude/CLAUDE.md` for Claude Code, `~/.codex/AGENTS.md` for Codex). The block describes the caveman compression style and lists what the assistant must preserve verbatim: code blocks, inline code, URLs, file paths, command names, library and proper-noun names, numbers, env vars, and markdown structure. Disabling strips just the managed block while leaving the rest of the file intact. Newly-enabled providers inherit the current global setting through `confirm_enable_with_key`, which calls the same sync helper after install; disabling a provider strips that provider's block via `confirm_disable`. Both sync only when the toggled provider is Claude, Codex, or Pi ([[src-tauri/src/integrations/manager.rs#owns_instruction_files]]): Google and MiniMax deploy nothing, so toggling one never rewrites an instruction file, which would otherwise strip a block written by another Quill profile whose brevity setting differs.

### Migration

Existing installs that used per-provider brevity keys are migrated to the new global flag on first read of `IntegrationFeatures`.

[[src-tauri/src/integrations/manager.rs#load_integration_features]] calls `read_brevity_setting`, which unions the two legacy values (`provider.claude.brevity_enabled`, `provider.codex.brevity_enabled`) — if either was `true`, the new global flag is initialized `true` so the user does not silently lose the setting — then deletes the legacy keys.

### Symlink Awareness

The writer canonicalizes the target path before each write so a single underlying file is never edited twice.

When `AGENTS.md` is a symlink to `CLAUDE.md`, [[src-tauri/src/brevity.rs#apply_block]] takes the list of providers that should keep the block and uses canonical-path comparison so stripping one provider's block does not clobber a shared canonical file another still-enabled provider wants. MiniMax does not have a managed agent file; `apply_block` rejects it with an error before any disk write.

## Settings Window

The Settings section of the [[frontend#Manage Workspace]], opened by the titlebar cog (sliders icon), exposes every user-configurable feature toggle in one comprehensive surface, replacing the previous inline `ProviderMenu` popover.

### Window Routing

Rendered as the `settings` section of the Manage workspace ([[src/windows/ManageWindowView.tsx]]); the titlebar cog opens `manage` at that section (via a `manage:navigate` event when it is already open). The former standalone `?view=settings` window was retired.

Settings is always reachable (the Manage workspace never gates it) so users can manage integrations and runtime preferences before any provider is enabled. The shell lives in [[src/windows/SettingsWindowView.tsx]]; the active tab is owned by the Manage shell and passed in, so a `settings:<tab>` deep link retargets an already-open workspace instead of being ignored by a mounted component's own state; its `.settings-tabs` flex container uses `nowrap` so the five top tabs never collapse onto a second row; if they exceed the content pane at the Manage window's 720px floor, the strip scrolls horizontally rather than wrapping or clipping a tab out of reach — and its own window chrome (titlebar/close) is suppressed via `manage.css` when embedded in the Manage content pane.

### Tab Layout

Top-tabs navigation hosts five panels: General, Integrations, Context, Performance, and Web.

| Tab | Panel | Settings |
| ----- | ------- | ---------- |
| General | [[src/components/settings/GeneralTab.tsx]] | Always-on-top toggle, the [[features#Start on Boot]] and [[features#Automatic Updates]] toggles, an Advanced section with the current-config summary and "Reset to defaults" button covering runtime settings only, a "Help improve Quill" toggle that drives the [[features#Crash Reporting]] opt-out, and an About section described in [[features#Settings Window#Version and Release Notes]] |
| Integrations | [[src/components/settings/IntegrationsTab.tsx]] | Status provider selector, Rescan PATH, Activity tracking master toggle, per-provider enable/disable confirmations (with Pi executable-extension consent and MiniMax API key prompt), in-place MiniMax API-key edit form, and the CPA connection lifecycle |
| Context | [[src/components/settings/ContextTab.tsx]] | Working Context Preservation global toggle, Context savings telemetry sub-toggle (gated on context preservation), and the [[features#Brevity Profile]] global toggle (gated on having any provider enabled), each with descriptive copy explaining what gets installed |
| Performance | [[src/components/settings/PerformanceTab.tsx]] | Live-usage refresh enable + interval (60–600s), model-index rebuild and committed progress from [[frontend#Frontend#Components#Model Rollup Maintenance]], manual database compaction, and the manual retention prune control described in [[frontend#Frontend#Components#Retention Control]] |
| Web | [[src/components/settings/WebTab.tsx]] | The browser listener's enable toggle, port, host policy, pairing code, and listener status, described in [[features#Settings Window#Web UI Section]] |

### Version and Release Notes

The General tab's About section is the settings surface that reports the running app version and opens the release-notes window.

[[src/components/settings/GeneralTab.tsx]] reads the version once on mount through the Tauri `getVersion()` API and renders it in the About row; a failed read is logged and the row falls back to "Version unavailable" rather than disappearing, so the adjacent "What's new" button always works. That button focuses an existing `release-notes` webview when one is open and otherwise creates it at `/?view=release-notes` ([[src/windows/ReleaseNotesWindow.tsx]]), which keeps the release-notes viewer reachable from settings independently of the main-window chrome.

### Web UI Section

The desktop-only control surface for the app-served browser monitor, and the
place P11's informed opt-in is actually carried.

[[src/components/settings/WebTab.tsx]] drives the four Web UI commands through
[[src/hooks/useWebUiSettings.ts#useWebUiSettings]]. The disclosure renders above
the enable toggle and stays visible while the feature is off, so it is read
before enablement rather than after. It is three sentences: what the surface is
and that it is read-only, that a paired browser sees everything the widget shows
including project names and their absolute paths, and that the transport is
unencrypted.

It previously enumerated all sixteen permitted monitor reads. That was accurate
and skipped — thirteen lines of field names is a wall, and a disclosure nobody
finishes discloses nothing. P11 asks for informed opt-in, not exhaustive
recital, so the list collapsed to the claim that covers it ("everything the
widget shows") plus the one item a user would not predict from the widget:
absolute filesystem paths. The full field list stays normative in
`specs/029-web-ui-server.md` and in the server-side command allowlist, which is
where it is enforced rather than merely stated.

The port field holds the user's draft until blur or Enter and then submits it;
`web_config.rs` remains the validator, and the field guards only its own
1024–65535 range because a `u16` command argument cannot carry an out-of-range
value to the backend at all. A rejected candidate leaves the running
configuration in place, so the draft keeps the refused value for correction
while the row shows why it was refused.

Host acceptance is one list, not a mode choice. P11's explicit act is now
adding an entry that names something other than this machine, which is also what
moves the bind off loopback — exposure follows from a specific name the user
typed rather than from a blanket option.
[[src/components/settings/AllowlistEditor.tsx]] is now the fieldset's only
child, named directly by its legend. The radio pair it used to sit beside is
gone: `Accept all hosts` bypassed the allowlist entirely, so one click made the
list decorative — a hole rather than a choice — and with it removed there is
nothing left to choose between.

Its entries are the names this Quill answers to, checked against the request's
`Host`. They are not a list of peers, and the copy says so at the point of
entry: *the host part of the URL you would type, not the device doing the
typing*. The list also decides the bind, so it states that listing anything
beyond this machine serves the listener on the network, and that pairing is
still what decides who gets in — a name check cannot.

Its form submits each unparsed candidate through `set_web_ui_config`, renders
the backend's `invalid_allowlist_entry` and `too_many_allowlist_entries`
failures beside the input, and renders only the canonical sorted list returned
by Rust. The native form and per-row Remove buttons keep adding and removal
keyboard operable. The empty state restates the consequence at the point of use
— this machine only, on loopback — rather than leaving it in the radio
description three rows above. The pairing row shows the code with a Regenerate action and states
that regenerating signs out every paired browser and that the code is never the
credential the agents report with.

The code itself is a button that copies it, because its whole purpose is to be
typed into another device. It keeps the readout's appearance rather than a
control's — the value is still the thing being read — and is disabled while
loading or unavailable. The write goes through `tauri-plugin-clipboard-manager`
rather than `navigator.clipboard`, which fails silently under WebKitGTK on focus
and permission edge cases; a copy that reported success while leaving the
clipboard stale would send the user to the pair page with the wrong value, so a
refusal raises an error toast instead of being swallowed.

Below it, a "Scan to pair" row renders one QR code (`qrcode.react`) per
non-loopback allowlist entry while the listener is running, each captioned with
its `host:port`. The allowlist is the source rather than `reachable_urls`
because the host gate checks the request's `Host` against the list, so a URL
built from an interface IP the user never listed would be refused on arrival.
Each code encodes `http://<entry>:<port>/pair#<pairing code>`: the credential
rides in the fragment, which a browser never sends on the wire, and the pairing
page submits it and strips it from history. The typed code remains beside it
for a phone without a camera scanner or a browser that blocks the fragment
handoff. With no network entry, or no listener, the row says what to turn on
instead of showing nothing.

The listener readout is two facts: State, and the socket Quill actually holds
(`127.0.0.1:<port>` or `0.0.0.0:<port>`). Disabled reads as "no socket is
bound". One "Last error" line shows the last typed command rejection, falling
back to the persisted `web_ui.last_error` so a bind failure recorded at startup
is visible whenever Settings is next opened.

The reachable-URL list that used to sit below it is gone, and the
bound-versus-reachable prose with it. That paragraph existed to qualify the
list — to stop a server-produced URL reading as a promise that another device
can actually get there, which no same-host check can establish. With no list to
qualify, the disclaimer had nothing to disclaim, and a bound socket states only
what Quill holds. The `reachable_urls` status field is still produced by Rust
and no longer rendered; the QR codes derive from the allowlist instead.

The bound address is itself the link, opening in the user's default browser
through [[src/lib/openExternal.ts#handleExternalClick]], because a readout the
user has to retype is not an affordance. The anchor keeps its `href` so hover,
focus, and copy-link behave normally, and the click is intercepted rather than
followed — see
[[architecture#Architecture#Communication Layers#External Link Opening]] for why
a bare `target="_blank"` cannot do this.

A wildcard bind resolves to loopback rather than losing its link. `0.0.0.0` and
`[::]` are socket facts, not hostnames a browser can visit, but the port is
still served on this machine — which is where a click inside the desktop app is
going. So the readout keeps displaying the true socket while the link targets
`http://127.0.0.1:<port>/`. Only a stopped listener, or a `bound_addr` with no
numeric port, renders as plain text.

The link is the bare origin, because noticing that a browser has not paired is
the listener's job rather than the user's to route around: an unpaired
navigation to `/` is redirected to the pairing page, and `/pair` redirects back
once a session exists. One memorable URL therefore works before pairing, after
it, and from a bookmark.

Browser fixtures answer all four commands with the same loopback-versus-wildcard
bind rule and the same typed port rejections, so the surface stays inspectable
outside Tauri.

### Database Compaction

The Performance tab exposes a manual compaction control so operators can reclaim
SQLite space without an automatic maintenance job interrupting active work.

[[src/components/settings/PerformanceTab.tsx#PerformanceTab]] invokes
`compact_database`, disables itself while progress events arrive, and reports the
completed size change or a skipped preflight result inline. Browser fixtures emit
the same event sequence so the settings surface remains inspectable outside Tauri.

### Integration Features

Four global feature flags decide which optional Quill assets get deployed into enabled CLI providers, modeled by the [[src-tauri/src/models.rs#IntegrationFeatures]] struct.

`context_preservation` (default off), `activity_tracking` (default on), `context_telemetry` (default on, gated on `context_preservation`), and `brevity` (default off) are each persisted as `feature.<name>.enabled` keys in the SQLite settings table. The Settings window writes them via `set_context_preservation_enabled`, `set_activity_tracking_enabled`, `set_context_telemetry_enabled`, and `set_brevity_enabled` IPC commands; each setter saves the key, calls [[src-tauri/src/integrations/manager.rs#apply_features_to_enabled_providers]] to reinstall every currently-enabled CLI provider with the merged feature set (and re-sync brevity blocks via `sync_brevity_blocks`), and emits `integration-features-updated` with the full struct so any open Settings window observes the resolved values without a re-fetch. Newly-enabled providers inherit the current feature set automatically. Activity tracking gates observation hooks; context telemetry and context preservation gate context assets and Pi routing telemetry. Pi renders all three applicable flags into its single-file extension and stamp. Brevity remains limited to Claude and Codex in Pi v1, and the Context settings tab names Pi and MiniMax as excluded.

### Cross-Window UI Sync

There is no cross-window UI-preference channel any more: the preferences that needed one were deleted with the split-pane main window.

The former [[frontend#Frontend#Custom Hooks#Settings Hooks|useUiPrefs]] hook wrote layout mode, usage-row time mode, and Live/Analytics panel visibility to `localStorage` and emitted a frontend-side `ui-prefs-updated` Tauri event so other webviews re-applied them without a reload. The widget has no layout to choose, no time-visualization modes, and no panels to hide, so the hook, the `UiPrefs` type, the event, the Settings→General controls, and their branch of "Reset to defaults" were all removed rather than kept as settings that configure nothing. The preferences that genuinely cross windows — always-on-top among them — travel on the backend-owned [[features#Settings Window#Runtime Settings IPC]] path instead, which is what keeps the tray checkitem, the Settings toggle, and the widget titlebar one state.

### Runtime Settings IPC

Always-on background tasks expose enable/interval toggles through a single `RuntimeSettings` IPC pair.

Always-on-top defaults to off on fresh installs and after Reset to defaults. Startup reads the same runtime settings as Settings and the titlebar, preserves saved `true` or `false` values, and initializes the main window and tray checkmark from that result. The old `widget_ui_v1` seed no longer writes an enabled preference.

[[src-tauri/src/lib.rs#get_runtime_settings]] reads `live_usage.enabled`, `live_usage.interval_seconds`, `always_on_top`, `crash_reporting.opt_in`, and `updates.auto_install` from SQLite. [[src-tauri/src/lib.rs#set_runtime_settings]] and the tray's Always-on-Top item both enter [[src-tauri/src/lib.rs#apply_runtime_settings]], whose nonblocking gate admits one writer, requires a live main window for a changed topmost value, applies that native request first, saves every runtime field atomically, synchronizes the tray checkmark, and emits `runtime-settings-updated` so [[src/hooks/useRuntimeSettings.ts#useRuntimeSettings]] mirrors the committed result. Concurrent IPC returns a busy error; a concurrent tray action restores its auto-toggled checkmark from committed settings without blocking the event-loop thread. The tray item's checked value is authoritative intent because it auto-toggles before its event; the backend does not invert a lagging native getter. A reported failure restores prior native, persisted, and checkitem state and emits no desired result. Tauri success does not prove compositor acknowledgement, so a platform window manager may still delay or ignore the request. Toggling `crash_reporting.opt_in` calls [[src-tauri/src/crash_reporting.rs#set_enabled]] immediately; live-usage values are reread each loop.

### MiniMax API Key Update

The Integrations tab can update a stored MiniMax API key without disabling and re-enabling the integration.

[[src-tauri/src/lib.rs#set_minimax_api_key]] delegates to [[src-tauri/src/integrations/manager.rs#set_minimax_api_key]] which trims the key, persists it via [[src-tauri/src/integrations/minimax.rs#save_api_key]], refreshes provider statuses, and emits `integrations-updated`. The frontend renders an inline `Save` / `Cancel` form; the dialog-based first-enable flow stays unchanged.

### CPA Account Controls

Desktop power-icon controls enable or disable individual CPA accounts for routing, not local visibility. Browser monitoring remains read-only.

The [[lat.md/frontend#Frontend#Components#Widget Limits Band]] places a small borderless power icon to the left of each account name, with the account's banked [[features#Features#Live Usage View#Limit Resets]] summarized beneath the name and no unavailable label. Appearance, keyboard access, and pending feedback follow the widget's documented control contract.

[[src-tauri/src/lib.rs#set_cpa_account_enabled]] accepts a Claude or Codex provider, auth index, and requested enabled state. The shared usage-refresh lock serializes changes against polling, reconnect, disconnect, and other toggles. A fresh inventory resolves the actual filename; no display label or caller-supplied path identifies the mutation. [[src-tauri/src/cpa/client.rs#CpaClient#set_account_disabled]] uses `PATCH /v0/management/auth-files/status` with `name`, `auth_index`, and `disabled`, reusing the loopback-only, no-proxy, no-redirect, bounded client.

[[src-tauri/src/cpa/poll.rs#set_account_enabled]] confirms the change with another inventory read before persisting account health. Existing quota observations, timestamps, history, cooldowns, and sibling states survive unchanged. A routing change does not turn live quota into cached quota, promote cached or failed quota to live, or create a new observation. The command patches only the confirmed account health in the endpoint-matched usage snapshot, retains its displayed quota metadata and source errors, and recomputes pool membership from the existing buckets. The cache entry keeps its original refresh timestamp so repeated toggles cannot postpone polling. Only a cold cache uses the persisted cached fallback. The command returns the updated snapshot directly to the widget and emits the updated indicator state, not a quota-refresh event; the widget's last-sync clock does not restart. Cache provenance affects the sync status, never utilization colors: unchanged values keep their severity until reset expiry. Failures retain displayed last-known state and invalidate the in-memory cache for later reconciliation; confirmation failures explicitly ask the user to refresh before retrying. No new browser command is permitted.

### CPA Connection Lifecycle

CPA is an opt-in cross-provider usage source configured from the Integrations tab without becoming a provider status row.

The form defaults to `http://127.0.0.1:8317`, accepts only HTTP(S) loopback URLs, and sends the management key across Tauri only for explicit connect. [[src-tauri/src/integrations/cpa.rs#validate_connection]] validates `/v0/management/auth-files` with distinct URL, hash, network, unauthorized, forbidden, unsupported-version, and malformed-response failures. Connection validation no longer issues provider smoke calls or persists capability gates.

The dedicated reused HTTP client disables proxies and redirects, retains 5-second connect and 15-second request limits, and bounds response bodies to 4 MiB. Management failures stay distinct from upstream account status and Retry-After metadata. Optional observation fields are bounded and sanitized.

#### Exact plaintext key bytes

Nonblank management keys retain every byte from Settings through validation, HTTP authentication, and local persistence because CPA hashes and verifies the exact plaintext rather than a trimmed form.

#### One-way hash rejection

An exact bcrypt hash shape is rejected before any CPA request with safe recovery copy because CPA replaces configured plaintext with a one-way hash that cannot authenticate as the original key.

[[src-tauri/src/lib.rs#get_cpa_connection_status]] returns only URL and configured state, never the key. Connect and [[src-tauri/src/lib.rs#clear_cpa_connection]] hold the shared usage-refresh lock before storage mutations through cache invalidation. URL/key updates and cleanup use one SQLite transaction. Disconnect removes connection settings, all `usage.cpa.*` runtime rows, raw CPA snapshots, and `cpa/%` hourly aggregates without touching direct history. Endpoint replacement purges old CPA history; same-endpoint reconnect preserves analytics but resets runtime/auth suppression.

While CPA is configured, LIMITS uses CPA exclusively for Claude, Codex, and MiniMax and suppresses their direct usage polling. Disconnecting CPA restores polling for every enabled native provider.

#### Typed safe connect failures

Invalid URL, unreachable, unauthorized, forbidden, unsupported-version, and unexpected-response failures keep distinct safe codes without credential names. Forbidden recovery advises checking CPA's IP lockout before reconnecting.

## Crash Reporting

Opt-in crash reporter, off until the user turns it on, that ships scrubbed stack traces to Sentry without exposing any session content. Toggled via the "Help improve Quill" row at the bottom of the General settings tab.

### Production-Only Transport

Development builds never open the transport, whatever the preference says.

`tauri dev` runs a debug binary against a Vite dev server, so both halves would otherwise report under the CI-placeholder release `v0.0.0-injected-by-ci` with no uploaded source maps — unsymbolicated noise in the production project that still pages someone. [[src-tauri/src/crash_reporting.rs#set_enabled]] returns early under `debug_assertions` and [[src/lib/crashReporting.ts#setCrashReportingEnabled]] under `import.meta.env.DEV`, each guarding its own surface's single entry point so every caller — boot, the settings toggle, and its rollback — is covered by one check. Events therefore only ever carry the `production` environment.

### Deny-by-Default Scrubbing

Both surfaces wire a `before_send` hook that strips every dynamic field — messages, exception values, breadcrumbs, request data, user context, extras, and full file paths — before any event leaves the process.

The threat model assumes the entire payload domain is sensitive: panic messages can contain prompts serialized across the Tauri IPC boundary, exception text can interpolate user data, and absolute file paths typically reveal the developer's `$HOME`. Rather than denylist known PII fields, both sides keep only stack-frame structure and the `release`, `environment`, and `runtime` tag allowlist. Rust also clears the hostname-derived `server_name` after SDK integrations run and keeps only `os`, `device`, `rust`, and `app` context keys; Sentry serializes the `rust` entry with context type `runtime`, while release and environment remain top-level SDK metadata. Frontend session replay, browser-tracing, autoSessionTracking, default integrations, and HTTP context capture are all explicitly disabled — the only Sentry features in use are the global error handler and React error boundaries via `reactErrorHandler()`. Rust mirrors the policy with `auto_session_tracking: false`, `max_breadcrumbs: 0`, and a `before_breadcrumb` that drops every breadcrumb. Sentry server-side data scrubbing rules (IP, geolocation, user-agent) remain a follow-up configurable in the project's Sentry settings, not in code.

### Dual-Surface Wiring

Frontend [[src/lib/crashReporting.ts]] and Rust [[src-tauri/src/crash_reporting.rs]] share the same DSN and scrubbing policy.

Both are inert in development per [[features#Crash Reporting#Production-Only Transport]]. The Rust side stores its `ClientInitGuard` in a `OnceLock<Mutex<Option<ClientInitGuard>>>` so [[src-tauri/src/crash_reporting.rs#set_enabled]] can drop the guard on opt-out (which flushes pending events and closes the transport) and re-init on opt-in. The frontend calls `Sentry.close()` and `Sentry.init()` for the same effect; one-shot initialization is gated on the `crash_reporting.opt_in` value returned by the very first `get_runtime_settings` IPC call from [[src/main.tsx]], so the SDK never sends data before the user's stored opt-in is read, and a failed read leaves it off.

### Toggle Lifecycle

Toggling the "Help improve Quill" row in [[src/components/settings/GeneralTab.tsx]] writes through the standard [[features#Settings Window#Runtime Settings IPC]] pipeline and applies immediately on both surfaces.

[[src-tauri/src/lib.rs#set_runtime_settings]] detects a `crash_reporting_enabled` delta and calls [[src-tauri/src/crash_reporting.rs#set_enabled]] directly on the Rust side, then emits `runtime-settings-updated` carrying the resolved `RuntimeSettings`. The frontend `crashReporting` module listens for that event and calls [[src/lib/crashReporting.ts#setCrashReportingEnabled]] so the React-side SDK opens or closes its transport in lock-step. The user-facing copy never mentions Sentry and instead states that nothing leaves the device while the row is off and that session data is removed locally before transmission when it is on.

### Opt-in default

Both the persisted default and the reset-to-defaults value are off, so no transport opens without an affirmative toggle (constitution P11).

The preference moved from `crash_reporting.enabled` to `crash_reporting.opt_in`, and the abandoned key is never read again: [[src-tauri/src/lib.rs#persist_runtime_settings]] writes every runtime field on any save, so a `true` under the old key records the previous default-on behavior rather than a user's decision to transmit. An upgraded install therefore starts off and must opt in again. `RuntimeSettings::default()` ([[src-tauri/src/models.rs]]) and `RUNTIME_SETTINGS_DEFAULTS` ([[src/hooks/useRuntimeSettings.ts]]) both carry `false`, which also keeps the General tab's Reset control from re-enabling reporting.

## Start on Boot

Quill launches when the user logs in, on Linux and macOS, unless they turn off the "Start on boot" toggle in the General settings tab. It is on by default, including for installs that predate the option.

### OS entry

[[src-tauri/src/autostart.rs]] drives the `auto-launch` crate, which owns the entry: `~/.config/autostart/Quill.desktop` on Linux and the `~/Library/LaunchAgents/Quill.plist` LaunchAgent on macOS.

The LaunchAgent mode is pinned because an AppleScript login item triggers a System Events automation prompt. The entry is the only on/off state, so nothing is persisted for it and Reset to defaults leaves it alone. "Enabled" means the entry exists and, on Linux, that [[src-tauri/src/autostart.rs#disabled_in_place]] finds no `Hidden=true` or `*Autostart-enabled=false` flag: XFCE, Cinnamon, and MATE session tools switch an entry off that way instead of deleting it. A background item disabled in macOS System Settings is not detectable and still reads as enabled, and the crate writes to `~/.config/autostart` regardless of `XDG_CONFIG_HOME`.

[[src-tauri/src/autostart.rs#launch_path]] picks the executable: the running binary, or for an AppImage `$APPIMAGE` (its `current_exe` is a per-run mount), preferring the copy at the integration target reported by [[src-tauri/src/appimage_integration.rs#integrated_appimage]] because the integration dialog tells the user the original download can be deleted. That helper checks the file on disk, not the recorded decision, since `install.sh` lands the image there before any decision exists.

### Managed builds

[[src-tauri/src/autostart.rs#manages_entry]] limits the feature to packaged Linux and macOS builds running against the user's real profile; everywhere else both commands error and sync is a no-op.

`tauri::is_dev()` excludes `tauri dev` and plain `cargo build` binaries, which would point the installed app's entry at a build directory. `QUILL_DEMO_MODE=1` is excluded because a demo starts from an empty database and would re-apply the default over an opt-out. Windows is excluded as out of scope: the crate's default mode there tries a machine-wide registry key first.

### Default and path refresh

[[src-tauri/src/autostart.rs#sync]] applies the default once and keeps an enabled entry pointing at the app.

The `autostart.default_applied` setting is absent until the first managed launch. While it is absent a missing entry is created; the marker is written only after that succeeds, so a failure retries on the next launch. The marker is read through `get_settings` because `get_setting` reports a failed read as absent, which would re-apply the default. An enabled entry is rewritten on every sync with the current launch path, healing a moved app bundle or AppImage. An entry that is missing after the marker exists, or that the desktop disabled in place, is left untouched, so an opt-out is never reversed.

Sync runs on the blocking pool from the post-startup task ahead of [[src-tauri/src/lib.rs#maybe_prompt_appimage_integration]], and again at the end of [[src-tauri/src/appimage_integration.rs#integrate]] so an accepted integration repoints the entry from the download to the integrated copy. Failures are logged, never fatal. A process-wide mutex serializes sync with the Settings toggle, so a sync that observed the entry enabled cannot recreate it after the user turns it off.

### Settings control

[[src/hooks/useAutostart.ts#useAutostart]] reads [[src-tauri/src/autostart.rs#get_autostart_enabled]] and toggles through [[src-tauri/src/autostart.rs#set_autostart_enabled]].

The setter writes the marker before touching the entry: an explicit choice settles the default, and if the marker cannot be written the entry is left exactly as the toggle displays it. The hook reports `null`, hiding the row, whenever the status call fails: unmanaged builds, and the web UI, whose allowlist denies both commands. A failed toggle surfaces as a toast and leaves the displayed state unchanged.

## Automatic Updates

Quill installs new releases on its own once the user turns on "Update automatically" in the General settings tab. It is off by default, because the install restarts Quill without being asked.

### One owner

[[src-tauri/src/updater.rs]] owns the release check, the update status, and the only install path, so the webview holds no updater capability and two installs cannot overlap.

[[src-tauri/src/updater.rs#spawn]] checks the feed 15 seconds after startup and every four hours, whether or not the widget is hidden in the tray. A failed check keeps the last known answer. The found version and an `installing` flag form `AppUpdateStatus`, read through `get_app_update_status` and pushed as `app-update-status`. The titlebar button, the tray dialog, and the automatic path all take [[src-tauri/src/updater.rs#InstallGuard]] before downloading; a second caller is refused, and a failed install releases the guard so the button comes back. A tray install that is refused or fails says so in a native dialog.

Every request carries a 30-second connect timeout and a 60-second read-stall timeout, set in [[src-tauri/src/updater.rs#check]] and inherited by the download. Without them a peer that accepts the connection and then goes silent would stop the check loop, or hold the install guard, until Quill restarts. There is no total timeout, so a slow download still completes.

### Idle gate

An automatic install waits until a restart would interrupt nobody, as judged by [[src-tauri/src/updater.rs#is_idle]] once a minute.

A restart closes every Quill window and takes the local server away from running agents for a few seconds. So the gate holds an update back while any window other than the widget is visible, while the widget has focus, while a maintenance run holds the ingest quiesce lease, and while [[src-tauri/src/live_tracker.rs#LiveTracker#has_live_sessions]] reports an agent session with activity inside the 15-minute idle window. A recovering Pi session counts, since its agent may be mid-turn. The widget being visible does not count: that is its resting state. With activity tracking off there are no sessions to consult, and only the window and maintenance conditions apply. A user whose agents never go quiet is never restarted; the titlebar button keeps offering the release.

The automatic path also stays off for the first five minutes after startup. The live tracker's cold sweep has to finish before the gate can see agents that were already running, and a restart seconds after someone opens Quill is an interruption.

The gate is tested twice, before the download and again after it, since a download can outlast the idle window it started in. A release downloaded into a busy moment is dropped and fetched again later.

### Fresh release

[[src-tauri/src/updater.rs#auto_install]] re-checks the feed when the gate opens and installs that answer, the same way the titlebar button does.

The version the loop acts on can be four hours old. Re-checking keeps an unattended install from applying a release that was withdrawn in the meantime, and from restarting twice when a newer one replaced it. The loop reads the shared found version, not a copy of its own, so a release first seen by a tray check is installed too.

### One attempt per version

`updates.auto_install_attempted_version` records a version just before its automatic install, and [[src-tauri/src/updater.rs#auto_install_due]] skips a recorded version.

Without it, a release that installs "successfully" but leaves the old version running would restart Quill on every launch, and one that cannot be installed would retry every four hours. The titlebar button still offers a skipped version, and a manual install reports the error. A failed check or download is not recorded: the automatic path pauses until the next periodic check, four hours later, so a release that keeps failing is not fetched again every minute. The marker is read through `get_settings`, because `get_setting` reports a failed read as absent.

### Supported builds

[[src-tauri/src/updater.rs#unattended_install_supported]] limits the automatic path to builds that can install with nobody at the keyboard.

It excludes `tauri dev` and demo runs, which must never replace the installed app. On Linux it requires an AppImage in a directory the user can write: other builds install a package through `pkexec`, which stops for a password. On macOS it requires that the user can move the app bundle, because the updater plugin otherwise blocks the main thread on an administrator prompt, freezing the widget until someone answers. [[src-tauri/src/updater.rs#user_can_replace]] makes both tests with `access(2)`; the macOS branch has not been run on a Mac. Where the result is false the Settings row is hidden and the manual paths are unchanged.

On Windows the NSIS installer exits Quill and relaunches it itself, so the install call never returns there. A relaunch always shows the widget, including when it was hidden in the tray before the update.

### Settings control

[[src/components/settings/GeneralTab.tsx]] renders the toggle from [[src/hooks/useAppUpdate.ts#useAppUpdate]] and saves it as `autoUpdateEnabled` through the [[features#Settings Window#Runtime Settings IPC]] pair, so Reset to defaults turns it off. A failed save surfaces as a toast.

[[src/components/widget/WidgetTitleBar.tsx]] draws the update button from the same status. With the setting on, the button stays visible while the idle gate holds the release back, and clicking it installs immediately. The hook registers its event listener before it reads the status, so a change between the two is not lost.

## AppImage Desktop Integration

On Linux the AppImage is the only build and has no desktop presence by default. On first launch Quill offers to add itself to the applications menu, with a Settings control to re-run it. Inert on non-AppImage builds.

Detection uses the `APPIMAGE` env var ([[src-tauri/src/appimage_integration.rs#running_as_appimage]]); the pure [[src-tauri/src/appimage_integration.rs#should_prompt]] gate fires the one-time prompt only when running as an AppImage with no decision yet recorded.

### First-run prompt

[[src-tauri/src/lib.rs#maybe_prompt_appimage_integration]] runs async from `.setup()` so it never blocks startup (mirroring the tray update check).

It shows a native `tauri-plugin-dialog` confirmation. **Add** runs the shared integration routine then an info dialog noting the original download can be deleted; **Not now** persists a `declined` decision so the prompt never returns.

### Integration routine

[[src-tauri/src/appimage_integration.rs#integrate]] backs both the prompt and the Settings control, doing all work in user space (no privilege escalation).

It copies `$APPIMAGE` to `~/Applications/Quill.AppImage` (executable), writes `~/.local/share/applications/quill.desktop`, installs an icon extracted from the running AppImage's `$APPDIR` to `~/.local/share/icons/hicolor/256x256/apps/quill.png`, and best-effort refreshes the desktop/icon caches. It is copy-not-move (the running session stays valid, no relaunch), idempotent, and replaces the AppImage through a same-directory temporary file plus atomic rename. State (`appimage.integration` = `done`/`declined` and `appimage.integration_path`) is persisted only after the filesystem work succeeds; a hidden `.Quill.AppImage.version` sidecar beside the integrated copy records its semantic version.

The module is compiled on every target (its two IPC commands are always registered), so the one platform-specific call — setting the executable bit — is `#[cfg(unix)]`-gated to keep the Windows build compiling; integration itself only ever runs on Linux.

### Automatic version refresh

[[src-tauri/src/appimage_integration.rs#refresh_integrated_appimage]] keeps an existing applications-menu install on the newest AppImage the user launches.

Before single-instance handoff, an integrated AppImage records its running package version when `$APPIMAGE` resolves to `~/Applications/Quill.AppImage`. A loose AppImage replaces that target only when its semantic version is newer; equal or older versions do nothing. This ordering also works while an older Quill process is already running: atomic rename changes the next launcher target without changing that process. The first release carrying the sidecar treats a differing legacy target with no version as predating the feature and refreshes it once; byte-identical legacy copies only seed metadata. Malformed or unreadable metadata fails closed.

### Settings control

The General settings tab ([[src/components/settings/GeneralTab.tsx]]) renders an "Install to applications menu" row only when running as an AppImage, via [[src/hooks/useAppImageIntegration.ts]].

The hook calls [[src-tauri/src/appimage_integration.rs#get_appimage_integration_status]] (reports `is_appimage` + `integrated`, never errors) and [[src-tauri/src/appimage_integration.rs#integrate_appimage]]. The row shows an active install button when not integrated and a disabled "Installed ✓" once done — the path back for users who declined the prompt.

### Install script

The `install.sh` script (repo root) is a `curl | sh` one-liner that handles the *pre-launch* step the app cannot — browsers save downloads non-executable.

Before downloading, it installs `fuse3` through apt when neither `fusermount3` nor `fusermount` is on `PATH`: the static AppImage runtime no longer needs `libfuse2`, but still mounts through that helper. It maps `uname -m` (`x86_64` or `aarch64`) to the matching `*_linux_amd64.AppImage` or `*_linux_aarch64.AppImage`, resolves the latest one from the GitHub releases API, downloads it to `~/Applications/Quill.AppImage`, marks it executable, and launches it; first-run integration then adds the menu entry. Because it lands the AppImage directly at the integration target, [[src-tauri/src/appimage_integration.rs#copy_appimage]] skips the copy when the source already resolves to the destination; other installs use an atomic replacement.

### Updater interaction

The updater is unchanged: because the menu launches the integrated `~/Applications/Quill.AppImage`, future updates replace that copy in place.

The pre-launch step (a freshly downloaded file lacks an execute bit) is outside the reach of a not-yet-running app; the install script above covers it.
