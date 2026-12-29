use crate::integrations::IntegrationProvider;
use serde::{Deserialize, Serialize};
pub type ProviderStatus = crate::integrations::ProviderStatus;

fn default_provider() -> IntegrationProvider {
    IntegrationProvider::Claude
}

// Payload received from hook scripts via HTTP API
#[derive(Deserialize, Clone, Debug)]
pub struct TokenReportPayload {
    pub event_id: Option<String>,
    pub observed_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default = "default_provider")]
    pub provider: IntegrationProvider,
    pub session_id: String,
    pub hostname: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_creation_input_tokens: i64,
    pub cache_read_input_tokens: i64,
    #[serde(default)]
    pub cwd: Option<String>,
    /// Optional sub-agent attribution. Hook clients that don't know about
    /// sub-agents simply omit these; the snapshot is treated as top-level
    /// (is_sidechain=0, agent_id/parent_uuid NULL). Claude Code's hook
    /// runner can pass these when it forwards a sub-agent's token tally.
    #[serde(default)]
    pub is_sidechain: bool,
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub parent_uuid: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PiLineage {
    Root,
    Linked { parent_session_id: String },
    Agent { parent_session_id: String },
    Unresolved { reason: String },
}

pub const PI_PROTOCOL_V2: u32 = 2;
pub const PI_PROTOCOL_V2_REPORTER_VERSION: &str = "0.3.0";
pub const PI_PROTOCOL_V2_QUILL_BUILD: &str = env!("CARGO_PKG_VERSION");
pub const PI_PROTOCOL_V2_TRACKING_SCHEMA: u32 = 2;
pub const PI_PROTOCOL_V2_CAPABILITIES: [&str; 5] = [
    "direct-lineage",
    "lifecycle-occurrence",
    "persisted-session-entry",
    "typed-outcomes",
    "span-receipts",
];
pub const PI_PROTOCOL_V2_CAPABILITY_DIGEST: &str =
    "21201a853ffb2f89ed362d6924b9198783cdea3c130b46732cad179535025279";

/// Shallow compatibility metadata decoded before closed event variants.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PiProtocolV2OpenEnvelope {
    pub protocol: u32,
    pub reporter_version: String,
    pub quill_build: String,
    pub capability_digest: String,
    pub events: Vec<serde_json::Value>,
}

/// Exact protocol-v2 envelope accepted after compatibility checks.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PiProtocolV2Envelope {
    pub protocol: u32,
    pub reporter_version: String,
    pub quill_build: String,
    pub capability_digest: String,
    pub events: Vec<PiProtocolV2Event>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PiProtocolV2Provider {
    Pi,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PiProtocolV2DeliverySource {
    Live,
    Reconciliation,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PiProtocolV2StartReason {
    Startup,
    Reload,
    New,
    Resume,
    Fork,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PiProtocolV2EndReason {
    Quit,
    Reload,
    New,
    Resume,
    Fork,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PiProtocolV2Lineage {
    Root,
    Linked { parent_session_id: String },
    Agent { parent_session_id: String },
    Unresolved { reason: String },
}

/// Canonical identity and lifecycle occurrence shared by live and persisted v2
/// tracking records. Variant-specific fields are flattened onto the wire.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PiProtocolV2Event {
    pub event_uuid: String,
    pub provider: PiProtocolV2Provider,
    pub normalized_host: String,
    pub session_id: String,
    pub process_instance_id: String,
    pub sequence: u64,
    pub origin_at: String,
    pub occurred_at: String,
    pub delivery_source: PiProtocolV2DeliverySource,
    #[serde(flatten)]
    pub kind: PiProtocolV2EventKind,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum PiProtocolV2EventKind {
    SessionStart {
        reason: PiProtocolV2StartReason,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        previous_session_id: Option<String>,
        lineage: PiProtocolV2Lineage,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_role: Option<String>,
    },
    SessionEnd {
        reason: PiProtocolV2EndReason,
    },
    Lineage {
        lineage: PiProtocolV2Lineage,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_role: Option<String>,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PiProtocolV2Reporter {
    pub protocol: u32,
    pub version: String,
    pub quill_build: String,
    pub capability_digest: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PiProtocolV2TrackingData {
    pub schema: u32,
    #[serde(flatten)]
    pub event: PiProtocolV2Event,
    pub reporter: PiProtocolV2Reporter,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PiProtocolV2TrackingEntry {
    #[serde(rename = "type")]
    pub entry_type: String,
    #[serde(rename = "customType")]
    pub custom_type: String,
    pub data: PiProtocolV2TrackingData,
}

/// Persisted-only wall-clock span receipt. The extension appends one per
/// finalized tool call or thinking block; the retained fold consumes it into
/// `tool_actions.duration_ms` or per-message `reasoning_duration_ms`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum PiProtocolV2SpanKind {
    ToolSpan {
        tool_call_id: String,
    },
    ThinkingSpan {
        message_id: String,
        content_index: u64,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PiProtocolV2SpanReceipt {
    pub session_id: String,
    #[serde(flatten)]
    pub kind: PiProtocolV2SpanKind,
    pub started_at_ms: i64,
    pub ended_at_ms: i64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PiProtocolV2Outcome {
    Applied,
    Duplicate,
    Stale,
    UnknownSession,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PiProtocolV2ErrorCode {
    MalformedJson,
    InvalidEnvelope,
    InvalidEvent,
    InvalidEntry,
    TrackingSchemaMismatch,
    ProtocolMismatch,
    Unauthorized,
    UnknownSession,
    ReannounceRequired,
    RateLimited,
    SourceNotPersisted,
    Unavailable,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PiProtocolV2Generation {
    pub protocol: u32,
    pub reporter_version: String,
    pub quill_build: String,
    pub capability_digest: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum PiProtocolV2Response {
    Accepted {
        quill_build: String,
        protocol: u32,
        reporter_version: String,
        capability_digest: String,
        outcomes: Vec<PiProtocolV2Outcome>,
    },
    Error {
        code: PiProtocolV2ErrorCode,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        required: Option<PiProtocolV2Generation>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_after_ms: Option<u64>,
    },
}

/// Durable Pi process evidence reloaded without claiming current liveness.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PiRecoveringSession {
    pub normalized_host: String,
    pub session_id: String,
    pub process_instance_id: String,
    pub sequence: u64,
    pub origin_at_ms: i64,
    pub occurred_at_ms: i64,
    pub cwd: Option<String>,
    pub lineage: PiLineage,
    pub agent_role: Option<String>,
}

// Time-series point for token charts
#[derive(Serialize, Clone, Debug)]
pub struct TokenDataPoint {
    pub timestamp: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_creation_input_tokens: i64,
    pub cache_read_input_tokens: i64,
    pub total_tokens: i64,
}

// Aggregate stats for token stats panel
#[derive(Serialize, Clone, Debug)]
pub struct TokenStats {
    pub total_input: i64,
    pub total_output: i64,
    pub total_cache_creation: i64,
    pub total_cache_read: i64,
    pub total_tokens: i64,
    pub turn_count: i64,
    pub avg_input_per_turn: f64,
    pub avg_output_per_turn: f64,
}

/// Per-bucket distinct session and project counts over the same bucket grid.
///
/// Counts are distinct *within* a bucket, so they do not sum to a range total:
/// a session spanning three buckets is counted in each. Snapshots with no
/// `cwd` are excluded from `project_counts` rather than counted as one unknown
/// project.
#[derive(Serialize, Clone, Debug)]
pub struct ActivitySeriesResponse {
    pub range: String,
    pub bucket_secs: i64,
    pub timestamps: Vec<String>,
    pub session_counts: Vec<i64>,
    pub project_counts: Vec<i64>,
}

/// Range totals and per-bucket series for the widget's activity readouts:
/// tool calls with their failure evidence, LLM turns, user prompts, and
/// reasoning tokens. One bucket grid shared with [`ActivitySeriesResponse`].
///
/// Every optional figure is a measurement, never a default: `tool_error_*`
/// count only rows carrying `is_error` evidence, so a range whose providers
/// record no outcome reads as unmeasured rather than as a 0% failure rate,
/// and `reasoning_tokens` is `None` when no turn in range reported the
/// dimension.
#[derive(Serialize, Clone, Debug)]
pub struct WidgetActivityStats {
    pub range: String,
    pub bucket_secs: i64,
    pub timestamps: Vec<String>,
    /// Every `tool_actions` row in range, any category.
    pub tool_calls: i64,
    /// Rows carrying an `is_error` flag: the denominator for the error rate.
    pub tool_error_evidence: i64,
    /// Rows with `is_error = 1`.
    pub tool_errors: i64,
    pub tool_call_counts: Vec<i64>,
    /// Turn observations under active model sources: one per assistant
    /// message, every chain. The same population the Models view counts.
    pub turns: i64,
    pub turn_counts: Vec<i64>,
    /// Root-chain `user_text` events: what the operator typed.
    pub prompts: i64,
    /// Distinct sessions with at least one prompt in range.
    pub prompt_sessions: i64,
    pub prompt_counts: Vec<i64>,
    /// Sum of reported reasoning tokens over turn observations, or `None`
    /// when no in-range turn reported the dimension.
    pub reasoning_tokens: Option<i64>,
    /// Output tokens over the same turns that reported reasoning, so the
    /// share never compares a Pi numerator against every provider's output.
    pub reasoning_output_tokens: i64,
    pub reasoning_counts: Vec<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UsageBucket {
    pub provider: IntegrationProvider,
    pub key: String,
    pub label: String,
    pub utilization: f64,
    pub resets_at: Option<String>,
    #[serde(default)]
    pub sort_order: u32,
    #[serde(default)]
    pub source: UsageSource,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub account_label: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UsageSource {
    #[default]
    Direct,
    Cpa,
}

impl UsageSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Cpa => "cpa",
        }
    }
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderErrorKind {
    // Transport failure: DNS, connect refused, or request timed out before a
    // response. The poller treats this as "effectively offline" and applies a
    // jittered exponential cooldown; the UI collapses these into a single
    // offline pill (see [[lat.md/features#Features#Live Usage View]]).
    Network,
    // Auth credentials are missing or never configured (e.g. no MiniMax key,
    // no Claude OAuth login).
    Config,
    // The provider rejected the credentials we sent (401 Unauthorized).
    Auth,
    // Provider responded but with a non-success status or unparseable body.
    Server,
    // Live polling is temporarily paused for a transient, non-failure reason —
    // a stale Claude OAuth access token returned a 401 but the user is still
    // logged in (no local credentials missing, or `claude auth status` reports
    // `loggedIn: true`/inconclusive). The UI renders a muted "Paused" badge
    // with cached rows still shown, NOT a red login prompt. See
    // [[lat.md/data-flow#Usage Bucket Fetching]].
    Paused,
    // Live rows are being served from the last-persisted snapshot because the
    // provider is in a rate-limit cooldown — a 429 armed it, or a fresh 429 just
    // landed. The snapshot can be arbitrarily old (the user's real limits may
    // reset while the cooldown holds), so the UI shows a muted "showing cached
    // data" pill (slate, never red or a meter color) instead of presenting a
    // stale snapshot as live. Consequence-oriented on purpose; the cause (429)
    // is not named. Like `Paused`, excluded from the top-level `error` in
    // [[src-tauri/src/lib.rs#build_usage_data]] so a first-run 429 with no cache
    // shows the pill, not a red failure. See
    // [[lat.md/data-flow#Usage Bucket Fetching]].
    Stale,
}

#[derive(Serialize, Clone, Debug)]
pub struct UsageProviderError {
    pub provider: IntegrationProvider,
    #[serde(default)]
    pub source: UsageSource,
    pub kind: ProviderErrorKind,
    pub message: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct ProviderCredits {
    pub provider: IntegrationProvider,
    pub balance: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CpaQuotaState {
    #[default]
    Unknown,
    Live,
    Cached,
    Paused,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct CpaCredits {
    pub balance: Option<String>,
    pub has_credits: Option<bool>,
    pub unlimited: Option<bool>,
    pub reset_available: Option<u64>,
}

/// A banked usage-limit reset the account can spend on demand: a Claude
/// `cedar_ember` grant or a Codex rate-limit reset credit.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LimitReset {
    pub provider: IntegrationProvider,
    pub id: String,
    pub label: Option<String>,
    pub expires_at: Option<String>,
    pub count: u32,
    pub usable_now: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CpaModelAvailability {
    pub model: String,
    pub available: bool,
    pub available_at: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct CpaQuotaHealth {
    pub state: CpaQuotaState,
    pub observed_at: Option<String>,
    pub retry_at: Option<String>,
    pub message: Option<String>,
    pub credits: Option<CpaCredits>,
    pub models: Vec<CpaModelAvailability>,
    #[serde(default)]
    pub resets: Vec<LimitReset>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct CpaAccountHealth {
    pub provider: String,
    pub auth_index: String,
    pub label: String,
    pub status: String,
    pub status_message: Option<String>,
    pub disabled: bool,
    pub unavailable: bool,
    pub runtime_only: bool,
    #[serde(default)]
    pub quota: CpaQuotaHealth,
}

#[derive(Serialize, Clone, Debug)]
pub struct CpaPoolAggregate {
    pub provider: IntegrationProvider,
    pub healthy: usize,
    pub total: usize,
    pub buckets: Vec<UsageBucket>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct UsageData {
    pub buckets: Vec<UsageBucket>,
    /// Event time when displayed Codex buckets come from a transcript instead of a live read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codex_transcript_measured_at: Option<String>,
    pub provider_errors: Vec<UsageProviderError>,
    pub provider_credits: Vec<ProviderCredits>,
    /// Direct-source resets; CPA accounts carry theirs in `quota.resets`.
    pub provider_resets: Vec<LimitReset>,
    #[serde(default)]
    pub cpa_accounts: Vec<CpaAccountHealth>,
    #[serde(default)]
    pub cpa_pools: Vec<CpaPoolAggregate>,
    /// Present while the Google provider is enabled and a sign-in is tracked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub google_sign_in: Option<GoogleSignIn>,
    /// The last live read found the Google provider enabled but neither Pi nor
    /// agy holding a sign-in. The widget then shows no Google row; Settings warns.
    pub google_signed_out: bool,
    pub error: Option<String>,
}

/// When Pi's Google AI Ultra sign-in lapses. `exact` is false when Quill only
/// observed a working token: the sign-in began earlier, outside Quill, so the
/// time bounds the expiry from above.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct GoogleSignIn {
    pub expires_at: String,
    pub exact: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DataPoint {
    pub timestamp: String,
    pub utilization: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct IndicatorMetric {
    pub provider: IntegrationProvider,
    pub key: String,
    pub label: String,
    pub model_label: Option<String>,
    pub utilization: f64,
    pub resets_at: Option<String>,
    pub display_reset_time: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StatusIndicatorState {
    pub configured_primary_provider: Option<IntegrationProvider>,
    pub resolved_primary_provider: Option<IntegrationProvider>,
    pub status: String,
    pub title_text: String,
    pub warning: Option<String>,
    pub updated_at: Option<String>,
    pub short_window: Option<IndicatorMetric>,
    pub weekly_window: Option<IndicatorMetric>,
}

// Host-level token breakdown
#[derive(Serialize, Clone, Debug)]
pub struct HostBreakdown {
    pub hostname: String,
    pub total_tokens: i64,
    pub turn_count: i64,
    pub last_active: String,
}

// Per-project token totals (grouped by session cwd)
#[derive(Serialize, Clone, Debug)]
pub struct ProjectTokens {
    pub project: String,
    pub total_tokens: i64,
    pub session_count: i64,
}

// Aggregate session stats (unlimited, for analytics)
#[derive(Serialize, Clone, Debug)]
pub struct SessionStats {
    pub avg_duration_seconds: f64,
    pub avg_tokens: f64,
    pub session_count: i64,
    pub total_tokens: i64,
}

// Session-level token breakdown
//
// Totals include rows from both the parent transcript and any sub-agent chains
// (`is_sidechain=1`) belonging to the same `(provider, session_id)` pair.
#[derive(Serialize, Clone, Debug)]
pub struct SessionBreakdown {
    pub provider: String,
    pub session_id: String,
    /// Extension-proven Pi parent header id. Null for other providers and
    /// root or unresolved Pi sessions.
    pub parent_session_id: Option<String>,
    /// Pushed Pi lineage proof. `None` means no extension proof exists.
    pub pi_lineage: Option<PiLineage>,
    /// True when Pi intentionally created no transcript file.
    pub ephemeral: bool,
    pub hostname: String,
    pub total_tokens: i64,
    pub turn_count: i64,
    pub first_seen: String,
    pub last_active: String,
    /// Newest valid root Stop, Claude StopFailure, or SessionEnd hook.
    /// Activity newer than this terminal marker reopens the session.
    pub ended_at: Option<String>,
    pub project: Option<String>,
    /// Display name the provider gave this session, joined from the
    /// analytics registry. Null when no name was ever recorded.
    pub session_name: Option<String>,
    /// Range-scoped failed tool calls (`is_error = 1`). Null when no tool
    /// row in range carries error evidence — unmeasured, not zero.
    pub failed_tool_calls: Option<i64>,
    /// The session's own model: the retained primary model ranked from its
    /// recorded usage, replaced by the live fold's own model when the fold
    /// knows one (newer evidence). Null when neither source names a model.
    pub model_id: Option<String>,
    /// Lifetime active runtime summed across every native chain. Null means
    /// retained runtime coverage cannot support a claim.
    pub active_runtime_secs: Option<f64>,
    /// Distinct retained sidechains plus current explicit Pi subagent processes.
    /// Null means neither retained nor pushed live coverage supports a count.
    pub agent_count: Option<i64>,
    /// Sidechain active runtime plus current explicit Pi subagent runtime. Null
    /// means neither retained nor pushed live coverage supports a claim.
    pub agent_runtime_secs: Option<f64>,
    /// Active runtime of the root session's current open turn. Null means no
    /// covered root open-tail evidence exists.
    pub current_turn_runtime_secs: Option<f64>,
    /// Whether the covered root current turn is still accruing.
    pub current_turn_runtime_active: bool,
    /// Backend clock used to materialize active runtime and extrapolate it
    /// until the next Sessions refresh.
    pub runtime_as_of_ms: Option<i64>,
    /// Seconds added per wall-clock second by covered, currently accruing
    /// native chains. Concurrent chains intentionally sum.
    pub active_runtime_rate: f64,
    /// Current open native agents or explicitly marked Pi subagent processes.
    /// Null is unknown; an empty vector is covered with none open.
    pub observed_agents: Option<Vec<ObservedSessionAgent>>,
    /// Concurrent generic Pi children whose pushed lineage links to this
    /// session. Explicit Pi subagent processes use `observed_agents` instead.
    pub live_linked_sessions: Option<Vec<ObservedLinkedSession>>,
    /// True when current-process hook evidence supplied the row before the
    /// first retained token snapshot made its metrics available.
    pub observed_only: bool,
    /// True while the live fold sees a pi-background-tasks launch with no
    /// terminal notification yet, so an idle session still has work running.
    pub background_tasks_running: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ObservedSessionAgent {
    pub agent_id: String,
    pub model_id: Option<String>,
    pub agent_type: Option<String>,
    pub runtime_secs: Option<f64>,
    pub runtime_active: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ObservedLinkedSession {
    pub session_id: String,
    pub model_id: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct SkillBreakdown {
    pub skill_name: String,
    pub total_count: i64,
    pub claude_count: i64,
    pub codex_count: i64,
    pub pi_count: i64,
    pub project_count: i64,
    pub last_used: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct SkillProjectBreakdown {
    pub skill_name: String,
    pub project: Option<String>,
    pub hostname: Option<String>,
    pub total_count: i64,
    pub claude_count: i64,
    pub codex_count: i64,
    pub pi_count: i64,
    pub last_used: String,
}

/// One row of the Now-tab Hooks breakdown (feature 009). Aggregates
/// `hook_invocations` rows by canonicalized `hook_identity` over the
/// active timeframe (or all indexed history when `all_time = true`),
/// with per-provider sub-counts so the All / Codex / Claude filter
/// strip can display the appropriate column. `is_quill` is derived
/// from the `quill:` identity prefix for Quill-managed row
/// classification. See
/// specs/009-hooks-breakdown-tab/contracts/hook-breakdown-ipc.md.
#[derive(Serialize, Clone, Debug)]
pub struct HookBreakdown {
    pub hook_identity: String,
    pub hook_event: String,
    pub tool_name: Option<String>,
    pub is_quill: bool,
    pub codex_count: i64,
    pub claude_count: i64,
    pub pi_count: i64,
    pub total_count: i64,
    pub last_fired_at: String,
}

/// Provider hook fire observation submitted via
/// `POST /api/v1/hooks/observed`. The server validates this payload,
/// fast-acks `202 Accepted`, and persists it on a background blocking
/// task via `Storage::store_hook_observation`. Mirrors the wire
/// contract in
/// specs/009-hooks-breakdown-tab/contracts/hooks-observed-endpoint.md.
#[derive(Deserialize, Clone, Debug)]
pub struct ObservedHookObservation {
    pub provider: IntegrationProvider,
    pub session_id: String,
    #[serde(default)]
    pub hostname: Option<String>,
    pub hook_event: String,
    #[serde(default)]
    pub tool_name: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    pub ts: String,
    #[serde(default)]
    pub hook_matcher: Option<String>,
    #[serde(default)]
    pub agent_id: Option<String>,
}

// --- Context savings telemetry models ---

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ContextSavingsEventPayload {
    pub event_id: String,
    pub schema_version: i64,
    pub provider: IntegrationProvider,
    #[serde(default)]
    pub session_id: Option<String>,
    pub hostname: String,
    #[serde(default)]
    pub cwd: Option<String>,
    pub timestamp: String,
    pub event_type: String,
    pub source: String,
    pub decision: String,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    pub delivered: bool,
    #[serde(default)]
    pub indexed_bytes: Option<i64>,
    #[serde(default)]
    pub returned_bytes: Option<i64>,
    #[serde(default)]
    pub input_bytes: Option<i64>,
    #[serde(default)]
    pub tokens_indexed_est: Option<i64>,
    #[serde(default)]
    pub tokens_returned_est: Option<i64>,
    #[serde(default)]
    pub tokens_saved_est: Option<i64>,
    #[serde(default)]
    pub tokens_preserved_est: Option<i64>,
    #[serde(default)]
    pub estimate_method: Option<String>,
    #[serde(default)]
    pub estimate_confidence: Option<f64>,
    #[serde(default)]
    pub source_ref: Option<String>,
    #[serde(default, alias = "metadata")]
    pub metadata_json: Option<serde_json::Value>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ContextSavingsEventsBatchPayload {
    #[serde(default)]
    pub events: Vec<ContextSavingsEventPayload>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ContextSavingsInsertResult {
    pub inserted: i64,
    pub ignored: i64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ContextSavingsSummary {
    pub event_count: i64,
    pub delivered_count: i64,
    pub indexed_bytes: i64,
    pub returned_bytes: i64,
    pub input_bytes: i64,
    pub tokens_indexed_est: i64,
    pub tokens_returned_est: i64,
    pub tokens_saved_est: i64,
    pub tokens_preserved_est: i64,
    /// Tokens written to the context store by `category = 'preservation'` events.
    #[serde(default)]
    pub tokens_preserved: i64,
    /// Tokens pulled back into the transcript via `quill_get_context_source`.
    #[serde(default)]
    pub tokens_retrieved: i64,
    /// Transcript-cost tokens injected by router guidance and search snippets.
    #[serde(default)]
    pub tokens_routing: i64,
    /// Count of events whose `category` is `routing` (router guidance,
    /// router denials, search snippets, bounded `mcp.execute` results).
    /// Distinct from `routerEventCount`, which the frontend derives by
    /// string-matching `router.*` event types and therefore undercounts.
    #[serde(default)]
    pub routing_event_count: i64,
    /// Distinct `source_ref` values written by preservation events in the range.
    #[serde(default)]
    pub sources_preserved: i64,
    /// Subset of `sources_preserved` that were also retrieved in the range.
    #[serde(default)]
    pub sources_retrieved: i64,
    /// `sources_retrieved / sources_preserved`, clamped to `[0, 1]`. Zero when
    /// nothing was preserved in-window.
    #[serde(default)]
    pub retention_ratio: f64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ContextSavingsTimeseriesPoint {
    pub timestamp: String,
    pub event_count: i64,
    pub delivered_count: i64,
    pub indexed_bytes: i64,
    pub returned_bytes: i64,
    pub input_bytes: i64,
    pub tokens_indexed_est: i64,
    pub tokens_returned_est: i64,
    pub tokens_saved_est: i64,
    pub tokens_preserved_est: i64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ContextSavingsBreakdownItem {
    pub key: String,
    pub event_count: i64,
    pub delivered_count: i64,
    pub indexed_bytes: i64,
    pub returned_bytes: i64,
    pub input_bytes: i64,
    pub tokens_indexed_est: i64,
    pub tokens_returned_est: i64,
    pub tokens_saved_est: i64,
    pub tokens_preserved_est: i64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ContextSavingsBreakdowns {
    pub by_provider: Vec<ContextSavingsBreakdownItem>,
    pub by_event_type: Vec<ContextSavingsBreakdownItem>,
    pub by_source: Vec<ContextSavingsBreakdownItem>,
    pub by_decision: Vec<ContextSavingsBreakdownItem>,
    pub by_cwd: Vec<ContextSavingsBreakdownItem>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ContextSavingsEvent {
    pub event_id: String,
    pub schema_version: i64,
    pub provider: IntegrationProvider,
    pub session_id: Option<String>,
    pub hostname: String,
    pub cwd: Option<String>,
    pub timestamp: String,
    pub event_type: String,
    pub source: String,
    pub decision: String,
    pub category: String,
    pub reason: Option<String>,
    pub delivered: bool,
    pub indexed_bytes: Option<i64>,
    pub returned_bytes: Option<i64>,
    pub input_bytes: Option<i64>,
    pub tokens_indexed_est: Option<i64>,
    pub tokens_returned_est: Option<i64>,
    pub tokens_saved_est: Option<i64>,
    pub tokens_preserved_est: Option<i64>,
    pub estimate_method: Option<String>,
    pub estimate_confidence: Option<f64>,
    pub source_ref: Option<String>,
    pub metadata_json: Option<serde_json::Value>,
    pub created_at: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ContextSavingsAnalytics {
    pub summary: ContextSavingsSummary,
    pub timeseries: Vec<ContextSavingsTimeseriesPoint>,
    pub breakdowns: ContextSavingsBreakdowns,
    pub recent_events: Vec<ContextSavingsEvent>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ContextPreservationStatus {
    pub enabled: bool,
    pub has_context_savings_events: bool,
}

// Project-level token breakdown (grouped by cwd + hostname)
#[derive(Serialize, Clone, Debug)]
pub struct ProjectBreakdown {
    pub project: String,
    pub hostname: String,
    pub total_tokens: i64,
    pub turn_count: i64,
    pub session_count: i64,
    pub last_active: String,
}

// Per-installation feature toggles that decide which optional Quill assets
// get deployed into Claude Code and Codex when those providers are enabled.
// Defaults preserve pre-Settings-window behavior: context preservation OFF
// (the user has to opt in), activity tracking and context telemetry ON,
// brevity OFF (caveman compression is opt-in).
#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationFeatures {
    pub context_preservation: bool,
    pub activity_tracking: bool,
    pub context_telemetry: bool,
    pub brevity: bool,
}

impl Default for IntegrationFeatures {
    fn default() -> Self {
        Self {
            context_preservation: false,
            activity_tracking: true,
            context_telemetry: true,
            brevity: false,
        }
    }
}

// Runtime feature toggles for currently always-on background tasks.
// Defaults preserve pre-Settings-window behavior (everything on), except
// crash reporting: it leaves the device, so it stays off until the user
// turns it on (constitution P11).
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSettings {
    pub live_usage_enabled: bool,
    pub live_usage_interval_seconds: i64,
    pub always_on_top: bool,
    pub crash_reporting_enabled: bool,
    /// Install found releases unattended. Opt-in: it restarts Quill on its own.
    pub auto_update_enabled: bool,
    /// How long before Pi's Google sign-in ends the titlebar starts warning.
    pub google_sign_in_warning_hours: i64,
}

impl Default for RuntimeSettings {
    fn default() -> Self {
        Self {
            live_usage_enabled: true,
            live_usage_interval_seconds: 180,
            always_on_top: false,
            crash_reporting_enabled: false,
            auto_update_enabled: false,
            google_sign_in_warning_hours: 24,
        }
    }
}

// --- Session indexing HTTP payloads ---

/// Notify that a session JSONL file has been created/updated
#[derive(Deserialize, Clone)]
pub struct SessionNotifyPayload {
    #[serde(default = "default_provider")]
    pub provider: IntegrationProvider,
    pub session_id: String,
    pub jsonl_path: String,
    pub host: Option<String>,
    #[serde(default)]
    pub process_instance_id: Option<String>,
    pub cwd: Option<String>,
    pub project: Option<String>,
    pub git_branch: Option<String>,
    /// Pi's in-process parent proof, resolved once by the extension.
    #[serde(default)]
    pub lineage: Option<PiLineage>,
}

/// A single message pushed via the HTTP API
#[derive(Clone, Deserialize)]
pub struct SessionMessagePayload {
    pub uuid: String,
    #[serde(rename = "type")]
    #[serde(default)]
    pub msg_type: String,
    pub timestamp: String,
    pub content: String,
    pub role: String,
    #[serde(default)]
    pub tools_used: Vec<String>,
    #[serde(default)]
    pub files_modified: Vec<String>,
    /// Ordered runtime roles emitted by this original provider record.
    /// Empty preserves the legacy one-event heuristic for older clients.
    #[serde(default)]
    pub event_kinds: Vec<String>,
    /// Provider-native chain identity. Older bridge payloads omit these
    /// fields and are treated as top-level messages in `session_id`.
    #[serde(default)]
    pub chain_id: Option<String>,
    #[serde(default)]
    pub parent_chain_id: Option<String>,
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub is_sidechain: Option<bool>,
    #[serde(default)]
    pub parent_uuid: Option<String>,
    /// Pi's injected-context type for `role: "custom_message"`.
    #[serde(default)]
    pub custom_type: Option<String>,
    /// Bounded result metadata from the originating tool action.
    #[serde(default)]
    pub details_json: Option<String>,
    #[serde(default)]
    pub is_error: Option<bool>,
    #[serde(default)]
    pub result_image_count: Option<i64>,
}

/// Batch of messages pushed via the HTTP API
#[derive(Clone, Deserialize)]
pub struct SessionMessagesPayload {
    #[serde(default = "default_provider")]
    pub provider: IntegrationProvider,
    pub host: String,
    pub session_id: String,
    #[serde(default)]
    pub process_instance_id: Option<String>,
    pub project: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub git_branch: Option<String>,
    pub messages: Vec<SessionMessagePayload>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SessionRef {
    pub provider: IntegrationProvider,
    pub session_id: String,
}

// --- Session model analytics models ---

#[derive(Serialize, Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum ModelRange {
    #[serde(rename = "1h")]
    OneHour,
    #[serde(rename = "6h")]
    SixHours,
    #[serde(rename = "24h")]
    TwentyFourHours,
    #[serde(rename = "7d")]
    SevenDays,
    #[serde(rename = "30d")]
    ThirtyDays,
    #[serde(rename = "90d")]
    NinetyDays,
}

impl ModelRange {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OneHour => "1h",
            Self::SixHours => "6h",
            Self::TwentyFourHours => "24h",
            Self::SevenDays => "7d",
            Self::ThirtyDays => "30d",
            Self::NinetyDays => "90d",
        }
    }
}

impl TryFrom<&str> for ModelRange {
    type Error = ModelAnalyticsError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "1h" => Ok(Self::OneHour),
            "6h" => Ok(Self::SixHours),
            "24h" => Ok(Self::TwentyFourHours),
            "7d" => Ok(Self::SevenDays),
            "30d" => Ok(Self::ThirtyDays),
            "90d" => Ok(Self::NinetyDays),
            _ => Err(ModelAnalyticsError::new(
                ModelAnalyticsErrorCode::InvalidRange,
                "Range must be one of 1h, 6h, 24h, 7d, 30d, or 90d.",
            )),
        }
    }
}

impl std::str::FromStr for ModelRange {
    type Err = ModelAnalyticsError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_from(value)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelIdentity {
    pub provider: String,
    pub model_id: String,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ModelBackfillTrigger {
    Migration,
    StartupResume,
    Retry,
    Reconcile,
}

impl ModelBackfillTrigger {
    pub const MIGRATION: &'static str = "migration";
    pub const STARTUP_RESUME: &'static str = "startup_resume";
    pub const RETRY: &'static str = "retry";
    pub const RECONCILE: &'static str = "reconcile";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseModelBackfillTriggerError;

impl std::fmt::Display for ParseModelBackfillTriggerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("invalid model backfill trigger")
    }
}

impl std::error::Error for ParseModelBackfillTriggerError {}

impl TryFrom<&str> for ModelBackfillTrigger {
    type Error = ParseModelBackfillTriggerError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            Self::MIGRATION => Ok(Self::Migration),
            Self::STARTUP_RESUME => Ok(Self::StartupResume),
            Self::RETRY => Ok(Self::Retry),
            Self::RECONCILE => Ok(Self::Reconcile),
            _ => Err(ParseModelBackfillTriggerError),
        }
    }
}

impl std::str::FromStr for ModelBackfillTrigger {
    type Err = ParseModelBackfillTriggerError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_from(value)
    }
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ModelBackfillState {
    Pending,
    Running,
    Complete,
    Partial,
    Failed,
}

impl ModelBackfillState {
    pub const PENDING: &'static str = "pending";
    pub const RUNNING: &'static str = "running";
    pub const COMPLETE: &'static str = "complete";
    pub const PARTIAL: &'static str = "partial";
    pub const FAILED: &'static str = "failed";

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => Self::PENDING,
            Self::Running => Self::RUNNING,
            Self::Complete => Self::COMPLETE,
            Self::Partial => Self::PARTIAL,
            Self::Failed => Self::FAILED,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseModelBackfillStateError;

impl std::fmt::Display for ParseModelBackfillStateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("invalid model backfill state")
    }
}

impl std::error::Error for ParseModelBackfillStateError {}

impl TryFrom<&str> for ModelBackfillState {
    type Error = ParseModelBackfillStateError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            Self::PENDING => Ok(Self::Pending),
            Self::RUNNING => Ok(Self::Running),
            Self::COMPLETE => Ok(Self::Complete),
            Self::PARTIAL => Ok(Self::Partial),
            Self::FAILED => Ok(Self::Failed),
            _ => Err(ParseModelBackfillStateError),
        }
    }
}

impl std::str::FromStr for ModelBackfillState {
    type Err = ParseModelBackfillStateError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_from(value)
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(transparent)]
pub struct ModelBackfillDiagnostic(String);

impl ModelBackfillDiagnostic {
    pub fn from_user_safe_message(message: impl AsRef<str>) -> Self {
        Self(bounded_model_analytics_message(
            message.as_ref(),
            "Model history backfill encountered an error.",
        ))
    }

    pub fn storage_error() -> Self {
        Self("Some model history could not be processed.".to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ModelBackfillDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelBackfillStatus {
    pub generation: i64,
    pub trigger: ModelBackfillTrigger,
    pub status: ModelBackfillState,
    pub total_roots: i64,
    pub completed_roots: i64,
    pub failed_roots: i64,
    pub inventory_complete: bool,
    pub total_sources: i64,
    pub processed_sources: i64,
    pub failed_sources: i64,
    pub skipped_sources: i64,
    pub remaining_sources: i64,
    pub observations_written: i64,
    pub started_at: Option<String>,
    pub updated_at: String,
    pub finished_at: Option<String>,
    pub last_error: Option<ModelBackfillDiagnostic>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelAnalyticsScope {
    pub global_session_count: i64,
    pub scoped_session_count: i64,
    pub scoped_evidence_count: i64,
    pub inventory_complete: bool,
    pub scope_final: bool,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ModelTokenScope {
    AllBranches,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelSessionRow {
    pub provider: String,
    pub session_id: String,
    pub display_name: String,
    pub cwd: Option<String>,
    pub hostname: Option<String>,
    pub selected_model_tokens: i64,
    pub selected_model_turns: i64,
    pub token_scope: ModelTokenScope,
    pub last_activity_at: String,
    pub primary_model: ModelIdentity,
    pub distinct_models: i64,
    pub has_within_chain_switches: bool,
    pub chain_count: i64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelSessionsResponse {
    pub identity: ModelIdentity,
    pub total: i64,
    pub next_cursor: Option<String>,
    pub sessions: Vec<ModelSessionRow>,
}

// --- Model usage overview (redesigned Models tab) ---

/// Range-scoped reach/frequency totals over every in-range observation.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelOverviewTotals {
    pub sessions: i64,
    pub projects: i64,
    pub turns: i64,
    pub attributed_tokens: i64,
    pub total_tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_creation_tokens: i64,
    pub cache_read_tokens: i64,
    pub coverage_percent: Option<f64>,
    pub distinct_models: i64,
    pub multi_model_sessions: i64,
}

/// Latest contiguous attributed-model run for one represented provider.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelRunningNow {
    pub provider: String,
    pub model_id: String,
    pub last_seen_at: String,
    pub running_since_at: String,
    pub previous_model_id: Option<String>,
}

/// Per-model reach row keyed on carry-forward derived attribution.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelOverviewRow {
    pub identity: ModelIdentity,
    pub sessions: i64,
    pub session_percent: Option<f64>,
    pub projects: i64,
    pub turns: i64,
    pub primary_in: i64,
    pub days_active: i64,
    pub attributed_tokens: i64,
    pub share_percent: Option<f64>,
    pub first_seen: String,
    pub last_seen: String,
}

/// One model's distinct-session counts across the fixed activity buckets.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelOverviewActivitySeries {
    pub identity: ModelIdentity,
    pub sessions_per_bucket: Vec<i64>,
    pub tokens_per_bucket: Vec<i64>,
}

/// Token activity that has no model evidence stays visible rather than being
/// silently excluded from a CLI, LLM, or model chart.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelOverviewUnattributedActivitySeries {
    pub provider: String,
    pub tokens_per_bucket: Vec<i64>,
}

/// Fixed zero-filled UTC bucket axis plus per-model session and token series.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelOverviewActivity {
    pub bucket_seconds: i64,
    pub bucket_starts: Vec<String>,
    pub series: Vec<ModelOverviewActivitySeries>,
    pub unattributed_series: Vec<ModelOverviewUnattributedActivitySeries>,
}

/// Sessions a model reached inside one project.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelOverviewProjectCell {
    pub identity: ModelIdentity,
    pub sessions: i64,
}

/// One top project with its per-model session cells.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelOverviewProjectRow {
    pub project: String,
    pub total_sessions: i64,
    pub cells: Vec<ModelOverviewProjectCell>,
}

/// Unordered model pair co-occurring in shared sessions.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelOverviewPair {
    pub a: ModelIdentity,
    pub b: ModelIdentity,
    pub shared_sessions: i64,
}

/// Per-session distinct-model composition buckets plus top pairs.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelOverviewCombinations {
    pub single: i64,
    pub dual: i64,
    pub three_plus: i64,
    pub top_pairs: Vec<ModelOverviewPair>,
}

/// Dominant model within one delegation group (parent or subagent).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelOverviewDelegationTop {
    pub identity: ModelIdentity,
    pub share_percent: f64,
}

/// Attributed tokens split by owning-source sidechain flag.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelOverviewDelegation {
    pub parent_tokens: i64,
    pub subagent_tokens: i64,
    pub parent_top: Option<ModelOverviewDelegationTop>,
    pub subagent_top: Option<ModelOverviewDelegationTop>,
}

/// Range-scoped compaction/branch-summary spend with no model identity.
/// Rendered as the "Summaries (unattributed)" band entry, never a model row,
/// so per-model figures visibly reconcile against range totals.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelOverviewSummaryUsage {
    pub observations: i64,
    pub total_tokens: i64,
}

/// Complete usage-frequency overview for the redesigned Models tab.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelUsageOverviewResponse {
    pub generated_at: String,
    pub range: ModelRange,
    pub provider: Option<String>,
    pub represented_providers: Vec<String>,
    pub scope: ModelAnalyticsScope,
    pub backfill: ModelBackfillStatus,
    pub building_index: bool,
    pub totals: ModelOverviewTotals,
    pub summary_usage: ModelOverviewSummaryUsage,
    pub running_now: Vec<ModelRunningNow>,
    pub models: Vec<ModelOverviewRow>,
    pub activity: ModelOverviewActivity,
    pub project_matrix: Vec<ModelOverviewProjectRow>,
    pub combinations: ModelOverviewCombinations,
    pub delegation: ModelOverviewDelegation,
}

// --- Turn outcome aggregation (spec 030 story 3) ---

/// Outcome tallies over retained turn observations. Rows without persisted
/// outcome evidence stay out of every figure: `stop_reason_turns` counts only
/// NOT NULL stop reasons and `error_evidence_turns` only NOT NULL error
/// flags, so providers that do not supply the fields never read as success.
#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TurnOutcomeCounts {
    /// Denominator for stop-reason rates: turns with a recorded stop reason.
    pub stop_reason_turns: i64,
    /// Interrupted turns (`stop_reason = 'aborted'`).
    pub aborted_turns: i64,
    /// Provider-error stops (`stop_reason = 'error'`).
    pub error_stop_turns: i64,
    /// Truncated turns (`stop_reason = 'length'`).
    pub truncated_turns: i64,
    /// Denominator for error rates: turns with a measured error flag.
    pub error_evidence_turns: i64,
    /// Turns whose message carried an `errorMessage` (`had_error = 1`).
    pub errored_turns: i64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SessionTurnOutcomes {
    pub provider: String,
    pub session_id: String,
    pub counts: TurnOutcomeCounts,
}

/// Per-attributed-model outcome tallies. `model_id` is `None` for outcome
/// evidence recorded before any model attribution existed — a factual
/// unattributed bucket, never a synthesized identity.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelTurnOutcomes {
    pub provider: String,
    pub model_id: Option<String>,
    pub counts: TurnOutcomeCounts,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WindowTurnOutcomes {
    pub window_start: String,
    pub counts: TurnOutcomeCounts,
}

/// Dedicated outcome aggregation over one range: the same evidence rows
/// partitioned per session, per model, and per fixed time window, so each
/// grouping sums back to `totals`. Windows with no outcome evidence are
/// omitted rather than reported as zero-denominator rows.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TurnOutcomesResponse {
    pub generated_at: String,
    pub range: ModelRange,
    pub provider: Option<String>,
    pub bucket_seconds: i64,
    pub totals: TurnOutcomeCounts,
    pub sessions: Vec<SessionTurnOutcomes>,
    pub models: Vec<ModelTurnOutcomes>,
    pub windows: Vec<WindowTurnOutcomes>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SessionModelChainKind {
    Parent,
    Subagent,
}

#[derive(Serialize, Clone, Debug)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SessionModelSegment {
    Model {
        identity: ModelIdentity,
        started_at: String,
        ended_at: String,
        turn_count: i64,
        attributed_tokens: i64,
    },
    ModelGap {
        started_at: String,
        ended_at: String,
        turn_count: i64,
    },
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SessionModelChain {
    pub chain_id: String,
    pub parent_chain_id: Option<String>,
    pub kind: SessionModelChainKind,
    pub agent_id: Option<String>,
    pub switch_count: i64,
    pub attributed_tokens: i64,
    pub unattributed_tokens: i64,
    pub segments: Vec<SessionModelSegment>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SessionModelHistoryResponse {
    pub provider: String,
    pub session_id: String,
    pub display_name: String,
    pub primary_model: Option<ModelIdentity>,
    pub distinct_models: i64,
    pub switch_count: i64,
    pub token_scope: ModelTokenScope,
    pub attributed_tokens: i64,
    pub unattributed_tokens: i64,
    pub chains: Vec<SessionModelChain>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelAnalyticsUpdatedEvent {
    pub generation: i64,
    pub status: ModelBackfillState,
    pub data_changed: bool,
    pub updated_at: String,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ModelAnalyticsErrorCode {
    InvalidRange,
    InvalidProvider,
    InvalidModelId,
    InvalidCursor,
    NotFound,
    StorageError,
}

impl ModelAnalyticsErrorCode {
    fn default_message(self) -> &'static str {
        match self {
            Self::InvalidRange => "The selected model analytics range is invalid.",
            Self::InvalidProvider => "The selected provider is invalid.",
            Self::InvalidModelId => "The selected model identifier is invalid.",
            Self::InvalidCursor => "The model session cursor is invalid or expired.",
            Self::NotFound => "The requested model analytics record was not found.",
            Self::StorageError => "Model analytics data is temporarily unavailable.",
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelAnalyticsError {
    code: ModelAnalyticsErrorCode,
    message: String,
}

impl ModelAnalyticsError {
    pub fn new(code: ModelAnalyticsErrorCode, message: impl AsRef<str>) -> Self {
        let message = if code == ModelAnalyticsErrorCode::StorageError {
            code.default_message().to_string()
        } else {
            bounded_model_analytics_message(message.as_ref(), code.default_message())
        };

        Self { code, message }
    }

    pub fn storage_error() -> Self {
        Self::new(ModelAnalyticsErrorCode::StorageError, "")
    }
}

impl std::fmt::Display for ModelAnalyticsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ModelAnalyticsError {}

const MODEL_ANALYTICS_MESSAGE_MAX_CHARS: usize = 240;

fn bounded_model_analytics_message(message: &str, fallback: &str) -> String {
    let normalized = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let normalized = if normalized.is_empty() {
        fallback
    } else {
        &normalized
    };

    if normalized.chars().count() <= MODEL_ANALYTICS_MESSAGE_MAX_CHARS {
        normalized.to_string()
    } else {
        let mut bounded = normalized
            .chars()
            .take(MODEL_ANALYTICS_MESSAGE_MAX_CHARS - 1)
            .collect::<String>();
        bounded.push('…');
        bounded
    }
}

// --- Code change stats models ---

/// Aggregate code change stats for a time range
#[derive(Serialize, Clone, Debug)]
pub struct CodeStats {
    pub lines_added: i64,
    pub lines_removed: i64,
    pub net_change: i64,
    pub session_count: i64,
    pub avg_per_session: f64,
    pub by_language: Vec<LanguageBreakdown>,
}

/// Per-language breakdown of code changes
#[derive(Serialize, Clone, Debug)]
pub struct LanguageBreakdown {
    pub language: String,
    pub lines: i64,
    pub percentage: f64,
}

/// Time-bucketed code change data point for charts
#[derive(Serialize, Clone, Debug)]
pub struct CodeStatsHistoryPoint {
    pub timestamp: String,
    pub lines_added: i64,
    pub lines_removed: i64,
    pub total_changed: i64,
}

/// Per-session code change stats
#[derive(Serialize, Clone, Debug)]
pub struct SessionCodeStats {
    pub lines_added: i64,
    pub lines_removed: i64,
    pub net_change: i64,
}

/// Cumulative LLM runtime stats for a time range
#[derive(Serialize, Clone, Debug)]
pub struct LlmRuntimeStats {
    pub total_runtime_secs: f64,
    pub turn_count: i64,
    pub session_count: i64,
    pub avg_per_turn_secs: f64,
    pub sparkline: Vec<f64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    // The frontend's `ProviderErrorKind` union literal in src/types.ts assumes
    // serde lowercases the variant names with `snake_case`. If anyone removes
    // or changes the `#[serde(rename_all)]` attribute, this test catches the
    // resulting silent IPC drift before it ships.
    #[test]
    fn provider_error_kind_serializes_to_snake_case() {
        let cases = [
            (ProviderErrorKind::Network, "\"network\""),
            (ProviderErrorKind::Config, "\"config\""),
            (ProviderErrorKind::Auth, "\"auth\""),
            (ProviderErrorKind::Server, "\"server\""),
            (ProviderErrorKind::Paused, "\"paused\""),
        ];
        for (variant, expected) in cases {
            let actual = serde_json::to_string(&variant).expect("serde serializes variant");
            assert_eq!(actual, expected, "variant {variant:?}");
        }
    }
}
