import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import type {
  CpaAccountHealth,
  CpaPoolAggregate,
  GoogleSignIn,
  IntegrationProvider,
  LimitReset,
  ProviderStatus,
  UsageBucket,
  UsageData,
  UsageProviderError,
  UsageSource,
} from "../../types";
import type { GoogleSignInActions } from "../../hooks/useGoogleSignIn";
import { providerLabel } from "../../utils/providers";
import ConfirmDialog from "../ConfirmDialog";

/**
 * LIMITS — one authoritative row per provider.
 *
 * A CPA pool replaces its matching direct row while preserving account detail
 * behind disclosure. Without a pool, the direct row remains the provider's
 * readout so the 360px widget never repeats one identity.
 *
 * Severity rules follow [[lat.md/features#Features#Live Usage View]]: amber at
 * 50%, red at 80%, and any bucket whose reset elapsed renders neutral.
 */

type Severity = "nominal" | "caution" | "critical" | "stale";
type RowState = "ready" | "pending" | "setup" | "unavailable";
type CpaProvider = Extract<IntegrationProvider, "claude" | "codex">;
type AccountState = "ready" | "disabled" | "unavailable" | "cooling";
type LimitWindowKind = "five-hour" | "seven-day" | "fable";
type LimitsSyncState = "live" | "offline" | "paused" | "cached" | "idle";

const TICK_MS = 10_000;
const DAY_MS = 86_400_000;
const LEAVE_GRACE_MS = 150;
// Google ends this plan's sign-in seven days after consent; the backend adds
// the same span to the start it tracked.
const GOOGLE_SIGN_IN_MS = 7 * DAY_MS;
const MAX_VISIBLE_ACCOUNTS = 6;
const CPA_PROVIDERS: readonly CpaProvider[] = ["claude", "codex"];
const PRIMARY_MINIMAX_MODELS = ["M*", "coding-plan-search", "coding-plan-vlm"];
const SYNC_SENTENCE: Record<LimitsSyncState, string> = {
  live: "Live data",
  offline: "Offline — showing cached data",
  paused: "Live polling paused",
  cached: "Showing cached data",
  idle: "No live provider",
};
const SYNC_BADGE: Partial<Record<LimitsSyncState, string>> = {
  offline: "Offline",
  paused: "Paused",
  cached: "Cached",
};
const DEGRADED_SYNC_PRECEDENCE = ["offline", "cached", "paused"] as const;

interface WindowDefinition {
  key: string;
  fullLabel: string;
  shortLabel: string;
  sortOrder: number;
}

interface LimitCell extends WindowDefinition {
  percent: number | null;
  fraction: number;
  severity: Severity;
  remainingMs: number | null;
}

interface LimitsRow {
  provider: IntegrationProvider;
  state: RowState;
  cells: LimitCell[];
  resetText: string | null;
  resetSeverity: Severity;
  detail: string | null;
  resets: LimitReset[];
}

interface CpaAccountRow {
  id: string;
  label: string;
  statusMessage: string | null;
  state: AccountState;
  disabled: boolean;
  unavailable: boolean;
  cells: LimitCell[];
  resets: LimitReset[];
}

/** A reset the operator picked; spending it waits for confirmation. */
interface ResetRequest {
  provider: IntegrationProvider;
  /** CPA auth index, or null for the direct login. */
  accountId: string | null;
  owner: string;
  reset: LimitReset;
  /** Uses this identity holds, so the dialog can say "1 of N". */
  total: number;
}

type RequestReset = (request: ResetRequest) => void;
type UseReset = (
  provider: IntegrationProvider,
  accountId: string | null,
  resetId: string,
) => Promise<void>;

interface CpaLimitsRow extends LimitsRow {
  provider: CpaProvider;
  healthy: number | null;
  total: number | null;
  accounts: CpaAccountRow[];
}

interface CpaResetReadout {
  key: string;
  fullLabel: string;
  remainingMs: number | null;
  resetText: string;
  severity: Severity;
}

function syncStateForSource(
  errors: UsageProviderError[],
  source: UsageSource,
): Exclude<LimitsSyncState, "idle"> {
  const kinds = errors
    .filter((error) => (error.source ?? "direct") === source)
    .map((error) => error.kind);
  if (kinds.includes("network")) return "offline";
  if (kinds.includes("stale")) return "cached";
  if (kinds.includes("paused") || kinds.includes("auth")) return "paused";
  return kinds.length > 0 ? "cached" : "live";
}

function syncStateFor(
  providerErrors: UsageProviderError[] | null,
  hasUsageSource: boolean,
): LimitsSyncState {
  if (providerErrors === null) return "idle";

  const sourceStates = [
    syncStateForSource(providerErrors, "direct"),
    syncStateForSource(providerErrors, "cpa"),
  ];
  const degradedState = DEGRADED_SYNC_PRECEDENCE.find((state) =>
    sourceStates.includes(state),
  );
  if (degradedState) return degradedState;
  return hasUsageSource ? "live" : "idle";
}

function formatElapsed(lastSyncAt: number | null, now: number): string {
  if (lastSyncAt === null) return "—";
  const seconds = Math.max(0, Math.floor((now - lastSyncAt) / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h`;
  return `${Math.floor(hours / 24)}d`;
}

function limitWindowKind(key: string): LimitWindowKind | null {
  if (key === "weekly_scoped_fable") return "fable";
  if (
    key === "five_hour" ||
    /(?:^|_)300m$/.test(key) ||
    /(?:^|_)5h$/.test(key)
  ) {
    return "five-hour";
  }
  if (
    key === "seven_day" ||
    /(?:^|_)10080m$/.test(key) ||
    /_(?:week|weekly)$/.test(key)
  ) {
    return "seven-day";
  }
  return null;
}

function isPrimaryMinimaxBucket(bucket: UsageBucket): boolean {
  return PRIMARY_MINIMAX_MODELS.some(
    (model) => bucket.label.startsWith(`${model} `) || bucket.label === model,
  );
}

function severityFor(utilization: number): Severity {
  if (utilization < 50) return "nominal";
  if (utilization < 80) return "caution";
  return "critical";
}

function msUntil(resetsAt: string | null, nowMs: number): number | null {
  if (!resetsAt) return null;
  const parsed = Date.parse(resetsAt);
  if (Number.isNaN(parsed)) return null;
  return parsed - nowMs;
}

export function formatCountdown(remainingMs: number): string {
  const totalSeconds = Math.floor(remainingMs / 1000);
  if (totalSeconds <= 0) return "now";
  const days = Math.floor(totalSeconds / 86_400);
  const hours = Math.floor((totalSeconds % 86_400) / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  if (days > 0) return `${days}d ${String(hours).padStart(2, "0")}h`;
  if (hours > 0) return `${hours}h ${String(minutes).padStart(2, "0")}m`;
  return `${minutes}m`;
}

function shortBucketLabel(
  label: string,
  provider: IntegrationProvider,
): string {
  const tail = label.split("·").pop()?.trim() ?? "";
  const base = tail.length > 0 ? tail : label.trim();
  const withoutProvider = base
    .replace(new RegExp(`^${providerLabel(provider)}\\s+`, "i"), "")
    .trim();
  return (withoutProvider.length > 0 ? withoutProvider : base).toUpperCase();
}

function cpaWindowKey(
  provider: CpaProvider,
  bucket: UsageBucket,
): string {
  const parts = bucket.key.split("/");
  const key = parts[0] === "cpa" && parts.length >= 3
    ? parts.slice(2).join("/")
    : bucket.key;
  if (provider === "codex") {
    const duration = key.match(/^codex_(?:(?:primary|secondary)_)?(\d+)m$/)?.[1];
    if (duration) return `codex_${duration}m`;
  }
  return key;
}

function numericCell(
  provider: IntegrationProvider,
  bucket: UsageBucket,
  nowMs: number,
  key = bucket.key,
): LimitCell {
  const remainingMs = msUntil(bucket.resets_at, nowMs);
  const stale = remainingMs !== null && remainingMs <= 0;
  return {
    key,
    fullLabel: bucket.label,
    shortLabel: shortBucketLabel(bucket.label, provider),
    sortOrder: bucket.sort_order ?? 0,
    percent: Math.round(bucket.utilization),
    fraction: Math.max(0, Math.min(bucket.utilization / 100, 1)),
    severity: stale ? "stale" : severityFor(bucket.utilization),
    remainingMs,
  };
}

function directCells(
  provider: IntegrationProvider,
  buckets: UsageBucket[],
  nowMs: number,
): LimitCell[] {
  const direct = buckets.filter(
    (bucket) =>
      bucket.provider === provider && (bucket.source ?? "direct") === "direct",
  );
  const primary =
    provider === "mini_max" ? direct.filter(isPrimaryMinimaxBucket) : direct;
  return [...primary]
    .sort((left, right) => (left.sort_order ?? 0) - (right.sort_order ?? 0))
    .map((bucket) => numericCell(provider, bucket, nowMs));
}

/**
 * Claude always has a weekly window, so its absence is explicit missing data.
 * The 5-hour window is not seeded: verified Ultra accounts have no 5-hour
 * limit and the usage API omits it, so it joins the schema only when a pool
 * or account actually returns it.
 */
function seededWindows(provider: CpaProvider): WindowDefinition[] {
  if (provider !== "claude") return [];
  return [
    {
      key: "seven_day",
      fullLabel: "7 days",
      shortLabel: "7 DAYS",
      sortOrder: 0,
    },
  ];
}

function cpaWindowDefinitions(
  provider: CpaProvider,
  aggregateBuckets: UsageBucket[],
  accountBuckets: UsageBucket[],
): WindowDefinition[] {
  const definitions = new Map(
    seededWindows(provider).map((definition) => [
      definition.key,
      definition,
    ]),
  );
  for (const bucket of [...aggregateBuckets, ...accountBuckets]) {
    const key = cpaWindowKey(provider, bucket);
    if (definitions.has(key)) continue;
    definitions.set(key, {
      key,
      fullLabel: bucket.label,
      shortLabel: key.startsWith("codex_scope_") ? bucket.label : shortBucketLabel(bucket.label, provider),
      sortOrder: bucket.sort_order ?? 0,
    });
  }
  const windows = [...definitions.values()].sort(
    (left, right) =>
      left.sortOrder - right.sortOrder ||
      left.fullLabel.localeCompare(right.fullLabel) ||
      left.key.localeCompare(right.key),
  );
  return windows;
}

function cpaCells(
  provider: CpaProvider,
  definitions: WindowDefinition[],
  buckets: UsageBucket[],
  nowMs: number,
): LimitCell[] {
  const byWindow = new Map(
    buckets.map((bucket) => [cpaWindowKey(provider, bucket), bucket] as const),
  );
  return definitions.map((definition) => {
    const bucket = byWindow.get(definition.key);
    if (bucket) return { ...numericCell(provider, bucket, nowMs, definition.key), shortLabel: definition.shortLabel };
    return {
      ...definition,
      percent: null,
      fraction: 0,
      severity: "stale",
      remainingMs: null,
    };
  });
}

function rowTiming(cells: LimitCell[]): Pick<
  LimitsRow,
  "resetText" | "resetSeverity"
> {
  const nearest = cells.reduce<{ cell: LimitCell; ms: number } | null>(
    (best, cell) => {
      const ms = cell.remainingMs;
      if (ms === null || ms <= 0) return best;
      return best === null || ms < best.ms ? { cell, ms } : best;
    },
    null,
  );
  const anyDated = cells.some((cell) => cell.remainingMs !== null);
  return {
    resetText:
      nearest !== null
        ? formatCountdown(nearest.ms)
        : anyDated
          ? "now"
          : null,
    resetSeverity: nearest?.cell.severity ?? "nominal",
  };
}

function isCanonicalResetWindow(key: string): boolean {
  return (
    key === "five_hour" ||
    key === "codex_300m" ||
    key === "seven_day" ||
    key === "codex_10080m"
  );
}

function cpaResetReadouts(cells: LimitCell[]): CpaResetReadout[] {
  return cells.map((cell) => {
    const remainingMs = cell?.remainingMs ?? null;
    const live = remainingMs !== null && remainingMs > 0;
    return {
      key: cell.key,
      fullLabel: cell.fullLabel,
      remainingMs,
      resetText:
        remainingMs === null
          ? "—"
          : live
            ? formatCountdown(remainingMs)
            : "now",
      severity: live ? cell.severity : "stale",
    };
  });
}

function cpaAggregateResetReadouts(cells: LimitCell[]): CpaResetReadout[] {
  return cpaResetReadouts(
    cells.filter((cell) => isCanonicalResetWindow(cell.key)),
  );
}

/** Resets past their expiry are gone upstream; a missing expiry never lapses. */
function liveResets(resets: LimitReset[], nowMs: number): LimitReset[] {
  return resets.filter((reset) => (msUntil(reset.expires_at, nowMs) ?? 1) > 0);
}

function expiryMs(reset: LimitReset): number | null {
  const ms = reset.expires_at ? Date.parse(reset.expires_at) : Number.NaN;
  return Number.isNaN(ms) ? null : ms;
}

function formatExpiry(ms: number) {
  const date = new Date(ms);
  return {
    day: date.toLocaleDateString(undefined, { month: "short", day: "numeric" }),
    time: date.toLocaleString(undefined, {
      month: "short",
      day: "numeric",
      hour: "numeric",
      minute: "2-digit",
    }),
    full: date.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }),
  };
}

/** One line of an identity's reset list. */
interface ResetGroup {
  /** The reset a Use on this line spends. */
  reset: LimitReset;
  /** Uses left across every reset folded into the line. */
  count: number;
  expiresMs: number | null;
}

/**
 * Soonest expiry first, undated last. Resets that match on label, expiry, and
 * usability fold into one line, so same-day Codex credits (one entry each)
 * read as a count instead of repeated identical lines.
 */
function resetGroups(resets: LimitReset[]): ResetGroup[] {
  const groups = new Map<string, ResetGroup>();
  for (const reset of resets) {
    const key = JSON.stringify([reset.label, reset.expires_at, reset.usable_now]);
    const group = groups.get(key);
    if (group) group.count += reset.count;
    else groups.set(key, { reset, count: reset.count, expiresMs: expiryMs(reset) });
  }
  return [...groups.values()].sort(
    (left, right) =>
      (left.expiresMs ?? Infinity) - (right.expiresMs ?? Infinity) || 0,
  );
}

function resetDialogTitle({ provider, total }: ResetRequest): string {
  const name = providerLabel(provider);
  return total > 1 ? `Use 1 of ${total} ${name} resets?` : `Use ${name} reset?`;
}

function resetDescription({ provider, accountId, owner, reset }: ResetRequest): string {
  const target = accountId === null ? `your ${owner}` : `${owner}'s`;
  const ms = expiryMs(reset);
  const expiry = ms === null ? "no expiry" : `expires ${formatExpiry(ms).full}`;
  const cost =
    provider === "codex"
      ? "It is spent only if a limit actually resets."
      : "This can't be undone.";
  return `${reset.label ?? "Limit reset"}, ${expiry}. Refills ${target} limits now. ${cost}`;
}

function accessibleCountdown(remainingMs: number): string {
  const totalMinutes = Math.max(0, Math.floor(remainingMs / 60_000));
  const days = Math.floor(totalMinutes / 1_440);
  const hours = Math.floor((totalMinutes % 1_440) / 60);
  const minutes = totalMinutes % 60;
  const parts: string[] = [];
  if (days > 0) parts.push(`${days} ${days === 1 ? "day" : "days"}`);
  if (hours > 0) parts.push(`${hours} ${hours === 1 ? "hour" : "hours"}`);
  if (days === 0 && minutes > 0) {
    parts.push(`${minutes} ${minutes === 1 ? "minute" : "minutes"}`);
  }
  return parts.length > 0 ? parts.join(" ") : "less than one minute";
}

function emptyRowState(
  status: ProviderStatus,
  errorKind: string | null,
  loaded: boolean,
): RowState {
  if (errorKind === "config" || errorKind === "auth") return "setup";
  if (
    status.setupState === "missing" ||
    status.setupState === "error" ||
    status.setupState === "not_installed" ||
    status.setupState === "installing"
  ) {
    return "setup";
  }
  if (!loaded && errorKind === null) return "pending";
  return "unavailable";
}

function directRows(
  statuses: ProviderStatus[],
  data: UsageData | null,
  nowMs: number,
): LimitsRow[] {
  const loaded = data !== null;
  return statuses
    .filter(
      (status) =>
        status.enabled &&
        status.provider !== "pi" &&
        // Signed out of Google in Pi is a setting to finish, which Settings
        // reports; the band shows no row for it.
        !(status.provider === "google" && data?.google_signed_out),
    )
    .map((status) => {
      const cells = directCells(status.provider, data?.buckets ?? [], nowMs);
      const providerError =
        data?.provider_errors.find(
          (error) =>
            error.provider === status.provider &&
            (error.source ?? "direct") === "direct",
        ) ?? null;
      return {
        provider: status.provider,
        state:
          cells.length > 0
            ? "ready"
            : emptyRowState(status, providerError?.kind ?? null, loaded),
        cells,
        ...rowTiming(cells),
        detail: providerError?.message ?? status.lastError ?? null,
        resets: liveResets(
          (data?.provider_resets ?? []).filter(
            (reset) => reset.provider === status.provider,
          ),
          nowMs,
        ),
      };
    });
}

function asCpaProvider(provider: string): CpaProvider | null {
  const normalized = provider.trim().toLowerCase();
  return normalized === "claude" || normalized === "codex"
    ? normalized
    : null;
}

function accountState(account: CpaAccountHealth): AccountState {
  if (account.disabled) return "disabled";
  if (account.unavailable) return "unavailable";
  if (account.status !== "ready") return "cooling";
  return "ready";
}

function cpaRows(data: UsageData | null, nowMs: number): CpaLimitsRow[] {
  if (!data) return [];

  const pools = new Map<CpaProvider, CpaPoolAggregate>();
  for (const pool of data.cpa_pools ?? []) {
    if (pool.provider === "claude" || pool.provider === "codex") {
      pools.set(pool.provider, pool);
    }
  }

  const accounts = new Map<CpaProvider, CpaAccountHealth[]>();
  for (const account of data.cpa_accounts ?? []) {
    const provider = asCpaProvider(account.provider);
    if (!provider) continue;
    const group = accounts.get(provider) ?? [];
    group.push(account);
    accounts.set(provider, group);
  }

  const allCpaBuckets = (data.buckets ?? []).filter(
    (bucket) => bucket.source === "cpa" && bucket.account_id,
  );

  return CPA_PROVIDERS.flatMap((provider) => {
    const pool = pools.get(provider);
    const providerAccounts = [...(accounts.get(provider) ?? [])].sort(
      (left, right) =>
        left.label.localeCompare(right.label) ||
        left.auth_index.localeCompare(right.auth_index),
    );
    const providerError =
      data.provider_errors.find(
        (error) => error.provider === provider && error.source === "cpa",
      ) ?? null;
    if (!pool && providerAccounts.length === 0 && !providerError) return [];

    const providerBuckets = allCpaBuckets.filter(
      (bucket) => bucket.provider === provider,
    );
    const definitions = cpaWindowDefinitions(
      provider,
      pool?.buckets ?? [],
      providerBuckets,
    );
    const cells = cpaCells(provider, definitions, pool?.buckets ?? [], nowMs);
    const hasInventory = pool !== undefined || providerAccounts.length > 0;
    const health = providerAccounts.filter(
      (account) => accountState(account) === "ready",
    ).length;

    return [
      {
        provider,
        state: hasInventory
          ? "ready"
          : providerError?.kind === "config" || providerError?.kind === "auth"
            ? "setup"
            : "unavailable",
        cells: hasInventory ? cells : [],
        ...rowTiming(hasInventory ? cells : []),
        detail: providerError?.message ?? null,
        resets: [],
        healthy: pool?.healthy ?? (hasInventory ? health : null),
        total: pool?.total ?? (hasInventory ? providerAccounts.length : null),
        accounts: providerAccounts.map((account) => {
          const accountBuckets = providerBuckets.filter(
            (bucket) => bucket.account_id === account.auth_index,
          );
          return {
            id: account.auth_index,
            label:
              account.label.trim() ||
              accountBuckets[0]?.account_label?.trim() ||
              account.auth_index,
            statusMessage: account.status_message?.trim() || null,
            state: accountState(account),
            disabled: account.disabled,
            unavailable: account.unavailable,
            cells: cpaCells(provider, definitions, accountBuckets, nowMs),
            resets: liveResets(account.quota?.resets ?? [], nowMs),
          };
        }),
      },
    ];
  });
}

function CpaChevron() {
  return (
    <svg
      className="wg-cpa-chevron"
      width="8"
      height="8"
      viewBox="0 0 8 8"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.3}
      strokeLinecap="round"
      aria-hidden="true"
      focusable={false}
    >
      <path d="M1.5 3l2.5 2.5L6.5 3" />
    </svg>
  );
}

function WindowCells({
  cells,
  ownerLabel,
  resetReadouts = [],
}: {
  cells: LimitCell[];
  ownerLabel: string;
  resetReadouts?: CpaResetReadout[];
}) {
  const resetsByWindow = new Map(
    resetReadouts.map((reset) => [reset.key, reset] as const),
  );

  return (
    <div className="wg-limits-cells">
      {cells.map((cell) => {
        const reset = resetsByWindow.get(cell.key);
        return (
          <div
            className="wg-limits-bucket"
            data-placeholder={cell.percent === null ? "true" : undefined}
            key={cell.key}
          >
            <div className="wg-limits-bucket-top">
              <span
                className="wg-limits-window"
                data-window-kind={limitWindowKind(cell.key) ?? undefined}
                title={cell.fullLabel}
              >
                {cell.shortLabel}
              </span>
              <span className="wg-limits-pct" data-severity={cell.severity}>
                {cell.percent === null ? "—" : `${cell.percent}%`}
              </span>
            </div>
            {cell.percent === null ? (
              <div
                className="wg-bar"
                data-severity="stale"
                aria-label={`${ownerLabel} ${cell.fullLabel} utilization unavailable`}
              />
            ) : (
              <div
                className="wg-bar"
                data-severity={cell.severity}
                role="progressbar"
                aria-valuenow={cell.percent}
                aria-valuemin={0}
                aria-valuemax={100}
                aria-label={`${ownerLabel} ${cell.fullLabel} utilization`}
              >
                <div
                  className="wg-bar-fill"
                  style={{ width: `${cell.fraction * 100}%` }}
                />
              </div>
            )}
            {reset && (
              <span
                className="wg-limits-cell-reset"
                data-severity={reset.severity}
                title={`${reset.fullLabel} reset: ${reset.resetText}`}
                role="group"
                aria-label={
                  reset.remainingMs === null
                    ? `${ownerLabel} ${reset.fullLabel} quota reset unavailable`
                    : reset.remainingMs <= 0
                      ? `${ownerLabel} ${reset.fullLabel} quota reset is due now`
                      : `${ownerLabel} ${reset.fullLabel} quota resets in ${accessibleCountdown(reset.remainingMs)}`
                }
              >
                <span className="wg-limits-cell-reset-value" aria-hidden="true">
                  {reset.resetText}
                </span>
              </span>
            )}
          </div>
        );
      })}
    </div>
  );
}

function ResetGlyph() {
  return (
    <svg
      width="9"
      height="9"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2.2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable={false}
    >
      <path d="M3 12a9 9 0 1 0 2.6-6.4L3 8" />
      <path d="M3 3v5h5" />
    </svg>
  );
}

/**
 * An identity's banked limit resets in the empty space under its name: total
 * uses and the earliest expiry. Clicking them floats a list of every reset,
 * each usable one with its own Use, and every spend passes through the
 * confirmation dialog. Without `onUse` (the browser monitor) the list is
 * read-only.
 */
// @lat: [[frontend#Frontend#Components#Widget Limits Band#Reset Summary]]
function ResetSummary({
  resets = [],
  ownerLabel,
  onUse,
}: {
  resets?: LimitReset[];
  ownerLabel: string;
  onUse?: (reset: LimitReset, total: number) => void;
}) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const listId = useId();

  // The list floats over the meters, so interaction anywhere else closes it.
  useEffect(() => {
    if (!open) return;
    listRef.current?.scrollIntoView({ block: "nearest" });
    const dismiss = (event: Event) => {
      if (!rootRef.current?.contains(event.target as Node)) setOpen(false);
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      setOpen(false);
      triggerRef.current?.focus();
    };
    document.addEventListener("mousedown", dismiss);
    document.addEventListener("focusin", dismiss);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("mousedown", dismiss);
      document.removeEventListener("focusin", dismiss);
      document.removeEventListener("keydown", escape);
    };
  }, [open]);

  const groups = resetGroups(resets);
  if (groups.length === 0) return null;

  const total = groups.reduce((sum, group) => sum + group.count, 0);
  const first = groups[0];
  const noun = total === 1 ? "reset" : "resets";
  const firstExpiry = first.expiresMs === null ? null : formatExpiry(first.expiresMs);
  const sentence =
    firstExpiry === null
      ? `${total} ${noun}, no expiry`
      : groups.every((group) => group.expiresMs === first.expiresMs)
        ? `${total} ${noun} ${total === 1 ? "expires" : "expire"} ${firstExpiry.full}`
        : `${total} ${noun}, first expires ${firstExpiry.full}`;

  return (
    <div className="wg-resets" ref={rootRef}>
      <button
        ref={triggerRef}
        type="button"
        className="wg-resets-line"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        aria-label={`${ownerLabel} resets: ${sentence}`}
        title={sentence}
        onClick={() => setOpen((current) => !current)}
      >
        <ResetGlyph />
        <span className="wg-resets-figures">
          <span className="wg-resets-count">{total}</span>
          {firstExpiry && (
            <>
              <span className="wg-resets-sep"> · </span>
              {firstExpiry.day}
            </>
          )}
        </span>
      </button>
      {open && (
        <ul
          ref={listRef}
          className="wg-resets-pop"
          id={listId}
          aria-label={`${ownerLabel} resets`}
        >
          {groups.map((group) => {
            const label = group.reset.label ?? "Limit reset";
            const expiry =
              group.expiresMs === null ? null : formatExpiry(group.expiresMs);
            const detail = `${label}${
              group.count > 1 ? `, ${group.count} uses` : ""
            }, ${expiry ? `expires ${expiry.full}` : "no expiry"}`;
            return (
              <li key={group.reset.id} className="wg-resets-item" title={detail}>
                <span className="wg-resets-item-label">
                  <span className="wg-resets-item-name">{label}</span>
                  {group.count > 1 && (
                    <span className="wg-resets-item-count">×{group.count}</span>
                  )}
                </span>
                <span className="wg-resets-item-expiry">
                  {expiry?.time ?? "No expiry"}
                </span>
                {onUse &&
                  (group.reset.usable_now ? (
                    <button
                      type="button"
                      className="wg-resets-key wg-resets-item-act"
                      aria-label={`Use ${ownerLabel} reset: ${detail}`}
                      onClick={() => {
                        setOpen(false);
                        onUse(group.reset, total);
                      }}
                    >
                      Use
                    </button>
                  ) : (
                    // Claude spends only its next grant, even when a queued
                    // one expires first.
                    <span
                      className="wg-resets-item-wait wg-resets-item-act"
                      title="Not usable yet"
                    >
                      Not yet
                    </span>
                  ))}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}

/** The Google sign-in as the Limits band drives it. */
interface GoogleSignInControl {
  expiry: GoogleSignIn | null;
  busy: boolean;
  error: string | null;
  /** Absent on the read-only browser monitor. */
  start?: () => void;
  cancel?: () => void;
}

/**
 * The key at the end of Google's Pi line: hovering or focusing it shows when
 * Pi's sign-in lapses and offers a new one. Resets sit under their meters. Only a new
 * browser consent extends the sign-in, so that is what the key starts.
 */
// @lat: [[frontend#Frontend#Components#Widget Limits Band#Google Sign-in Key]]
function GoogleSignInKey({
  control,
  nowMs,
}: {
  control: GoogleSignInControl;
  nowMs: number;
}) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLSpanElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const leaveTimer = useRef<number | undefined>(undefined);
  const popId = useId();

  useEffect(() => () => window.clearTimeout(leaveTimer.current), []);

  // Touch has no hover to end, and Escape must work wherever focus sits.
  useEffect(() => {
    if (!open) return;
    const dismiss = (event: Event) => {
      if (!rootRef.current?.contains(event.target as Node)) setOpen(false);
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      // Move focus off the popover before it unmounts, and only when the
      // popover held it: a focus arriving from outside reopens the popover.
      if (rootRef.current?.contains(document.activeElement)) {
        triggerRef.current?.focus();
      }
      setOpen(false);
    };
    document.addEventListener("pointerdown", dismiss);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", dismiss);
      document.removeEventListener("keydown", escape);
    };
  }, [open]);

  const expiresMs = control.expiry ? Date.parse(control.expiry.expires_at) : NaN;
  const remainingMs = expiresMs - nowMs;
  const exact = control.expiry?.exact ?? false;

  // The card is a meter for the sign-in, built like the row above it: a
  // label and a figure, a bar of the 7 days spent, then the date and the one
  // action. A word stands in for the figure when there is no time to show.
  let figure: ReactNode = null;
  let word = "Not tracked";
  let caption = "Sign in again to start the clock";
  let sentence = "Sign-in expiry not tracked.";
  let spent = 0;
  let urgent = false;
  if (remainingMs > 0) {
    figure = (
      <>
        {!exact && <span className="wg-signin-unit">up to </span>}
        {formatCountdown(remainingMs)}
        <span className="wg-signin-unit"> left</span>
      </>
    );
    caption = `Expires ${exact ? "" : "by "}${formatExpiry(expiresMs).time}`;
    sentence = `Sign-in expires ${exact ? "" : "by "}${formatExpiry(expiresMs).full}, ${
      exact ? "" : "up to "
    }${accessibleCountdown(remainingMs)} left.`;
    spent = Math.max(0, Math.min(1 - remainingMs / GOOGLE_SIGN_IN_MS, 1));
    urgent = remainingMs < DAY_MS;
  }
  if (control.busy) {
    figure = null;
    word = "Waiting";
    caption = "Finish in your browser";
    sentence = "Waiting for you to finish signing in to Google in your browser.";
  }
  const failed = !control.busy && control.error !== null;

  return (
    <span
      className="wg-signin"
      ref={rootRef}
      onPointerEnter={(event) => {
        if (event.pointerType !== "mouse") return;
        window.clearTimeout(leaveTimer.current);
        setOpen(true);
      }}
      onPointerLeave={(event) => {
        if (event.pointerType !== "mouse") return;
        // Opening is instant; closing waits a beat so a diagonal move from
        // the narrow key to the popover does not drop it on the way.
        window.clearTimeout(leaveTimer.current);
        leaveTimer.current = window.setTimeout(() => setOpen(false), LEAVE_GRACE_MS);
      }}
      onBlur={(event) => {
        if (!rootRef.current?.contains(event.relatedTarget)) setOpen(false);
      }}
    >
      <button
        ref={triggerRef}
        type="button"
        className="wg-limits-reset wg-signin-key"
        data-severity={urgent ? "caution" : "nominal"}
        aria-expanded={open}
        aria-controls={open ? popId : undefined}
        aria-label={`Pi's Google sign-in. ${sentence}`}
        onFocus={(event) => {
          if (!rootRef.current?.contains(event.relatedTarget)) setOpen(true);
        }}
        onClick={() => setOpen(true)}
      >
        Sign-in
      </button>
      {open && (
        <span className="wg-signin-pop" id={popId} role="group" aria-label="Pi's Google sign-in">
          <span className="wg-signin-head">
            <span className="wg-signin-eyebrow">Pi sign-in</span>
            {figure ? (
              <span className="wg-signin-figure" data-urgent={urgent || undefined}>
                {figure}
              </span>
            ) : (
              <span className="wg-signin-word" data-urgent={urgent || undefined}>
                {word}
              </span>
            )}
          </span>
          <span
            className="wg-bar"
            data-severity={urgent ? "caution" : undefined}
            aria-hidden="true"
          >
            <span className="wg-bar-fill" style={{ width: `${spent * 100}%` }} />
          </span>
          <span className="wg-signin-foot">
            {failed ? (
              <span className="wg-signin-caption" role="alert">
                {control.error}
              </span>
            ) : (
              <span className="wg-signin-caption">{caption}</span>
            )}
            {control.start && (
              <button
                type="button"
                className="wg-signin-act"
                onClick={control.busy ? control.cancel : control.start}
              >
                {control.busy ? "Cancel" : "Sign in again"}
              </button>
            )}
          </span>
        </span>
      )}
    </span>
  );
}

/** One agy model group: its 5-hour and weekly limits. */
interface AgyGroup {
  /** As agy names it. */
  name: string;
  cells: LimitCell[];
  /** Windows kept off the line and read from the group's tooltip. */
  folded: LimitCell[];
}

/**
 * agy reports each model group's limits under one sign-in, so they share one
 * line: Google's own models first with both windows, then the third-party
 * group, which shows only its weekly window so Gemini gets two thirds of the
 * line. Cells take the compact window names.
 */
function agyGroups(cells: LimitCell[]): AgyGroup[] {
  const thirdParty = (group: AgyGroup) =>
    Number(group.cells[0].key.startsWith("agy_3p_"));
  const groups = new Map<string, AgyGroup>();
  for (const cell of cells) {
    // agy labels read `<model group> · <window>`.
    const name = cell.fullLabel.split("·")[0].trim();
    const kind = limitWindowKind(cell.key);
    const compact = {
      ...cell,
      shortLabel:
        kind === "five-hour" ? "5H" : kind === "seven-day" ? "7D" : cell.shortLabel,
    };
    const group = groups.get(name);
    if (group) group.cells.push(compact);
    else groups.set(name, { name, cells: [compact], folded: [] });
  }
  return [...groups.values()]
    .sort(
      (left, right) =>
        thirdParty(left) - thirdParty(right) || left.name.localeCompare(right.name),
    )
    .map((group) => {
      const weekly = group.cells.filter(
        (cell) => limitWindowKind(cell.key) === "seven-day",
      );
      if (!thirdParty(group) || weekly.length === 0) return group;
      return {
        ...group,
        cells: weekly,
        folded: group.cells.filter((cell) => !weekly.includes(cell)),
      };
    });
}

/** A folded window in words, for the group's tooltip: `5 hours: 3% used, resets in 4h 29m`. */
function foldedWindowText(cell: LimitCell): string {
  const window = cell.fullLabel.split("·").pop()?.trim() ?? cell.shortLabel;
  const reset =
    cell.remainingMs !== null && cell.remainingMs > 0
      ? `, resets in ${formatCountdown(cell.remainingMs)}`
      : "";
  return `${window}: ${cell.percent}% used${reset}`;
}

/**
 * Google is fed by two sign-ins with separate quotas, Pi's and the agy CLI's.
 * Each gets one line under the one provider name.
 */
// @lat: [[frontend#Frontend#Components#Widget Limits Band#Google Sign-in Lines]]
function GoogleRows({
  row,
  googleSignIn,
  nowMs,
}: {
  row: LimitsRow;
  googleSignIn: GoogleSignInControl;
  nowMs: number;
}) {
  const pi = row.cells.filter((cell) => !cell.key.startsWith("agy_"));
  const groups = agyGroups(row.cells.filter((cell) => cell.key.startsWith("agy_")));
  const lines = [
    { via: "Pi", cells: pi, source: "Google AI Ultra allowance, read through Pi's sign-in" },
    {
      via: "agy",
      cells: groups.flatMap((group) => group.cells),
      source: "Read from the agy CLI's sign-in",
    },
  ].filter((line) => line.cells.length > 0);

  // Resets sit under the meters, as on the pooled provider rows.
  return lines.map((line, index) => {
    return (
      <div
        className="wg-limits-row"
        data-source="direct"
        data-continued={index > 0 ? "true" : undefined}
        key={line.via}
      >
        <span className="wg-limits-swatch" data-provider="google" aria-hidden="true" />
        <span className="wg-limits-identity">
          {index === 0 && <span className="wg-limits-name">GOOGLE</span>}
          <span className="wg-limits-via" title={line.source}>
            {line.via}
          </span>
        </span>
        {line.via === "Pi" ? (
          <WindowCells
            cells={line.cells}
            ownerLabel="Google Pi"
            resetReadouts={cpaResetReadouts(line.cells)}
          />
        ) : (
          <div
            className="wg-limits-groups"
            // One column per meter. A group that folds a window is the
            // lesser readout: its meters
            // are 2fr to the others' 5fr, a sixth of the line beside Gemini's
            // two.
            style={{
              gridTemplateColumns: groups
                .flatMap((group) =>
                  group.cells.map(() => `minmax(0, ${group.folded.length > 0 ? 2 : 5}fr)`),
                )
                .join(" "),
            }}
          >
            {groups.map((group) => {
              const tip = group.folded.map(foldedWindowText).join(" · ");
              return (
                <div
                  className={`wg-limits-group${tip ? " wg-row-datum" : ""}`}
                  style={{ gridColumn: `span ${group.cells.length}` }}
                  role="group"
                  aria-label={tip ? `${group.name}. ${tip}` : group.name}
                  data-tooltip={tip || undefined}
                  tabIndex={tip ? 0 : undefined}
                  key={group.name}
                >
                  <span className="wg-limits-group-name">
                    {group.name.replace(/\s+models$/i, "").replace(/\s+and\s+/gi, "/")}
                  </span>
                  <WindowCells
                    cells={group.cells}
                    ownerLabel="Google agy"
                    // The folded group is the lesser readout: no countdown.
                    resetReadouts={tip ? [] : cpaResetReadouts(group.cells)}
                  />
                </div>
              );
            })}
          </div>
        )}
        {line.via === "Pi" && <GoogleSignInKey control={googleSignIn} nowMs={nowMs} />}
      </div>
    );
  });
}

function DirectRow({
  row,
  onRequestReset,
  googleSignIn,
  nowMs,
}: {
  row: LimitsRow;
  onRequestReset?: RequestReset;
  googleSignIn: GoogleSignInControl;
  nowMs: number;
}) {
  const name = providerLabel(row.provider);
  if (row.provider === "google" && row.state === "ready") {
    return <GoogleRows row={row} googleSignIn={googleSignIn} nowMs={nowMs} />;
  }
  return (
    <div className="wg-limits-row" data-source="direct">
      <span
        className="wg-limits-swatch"
        data-provider={row.provider}
        aria-hidden="true"
      />
      <span className="wg-limits-identity">
        <span className="wg-limits-name">{name.toUpperCase()}</span>
        <ResetSummary
          resets={row.resets}
          ownerLabel={name}
          onUse={
            onRequestReset &&
            ((reset, total) =>
              onRequestReset({
                provider: row.provider,
                accountId: null,
                owner: name,
                reset,
                total,
              }))
          }
        />
      </span>

      {row.state === "ready" && (
        <WindowCells cells={row.cells} ownerLabel={name} />
      )}
      {row.state === "pending" && (
        <div className="wg-limits-pending" aria-hidden="true">
          <div className="wg-skeleton wg-skeleton-line" />
          <div className="wg-skeleton wg-skeleton-line" />
        </div>
      )}
      {(row.state === "setup" || row.state === "unavailable") && (
        <span
          className="wg-limits-status"
          data-tone={row.state}
          title={row.detail ?? undefined}
        >
          <span className="wg-limits-lamp" aria-hidden="true" />
          {row.state === "setup" ? "SETUP" : "UNAVAILABLE"}
        </span>
      )}

      <span className="wg-limits-reset" data-severity={row.resetSeverity}>
        {row.resetText}
      </span>
    </div>
  );
}

function AccountHealth({ state }: { state: AccountState }) {
  // CPA's unavailable flag stays in row state and pool math, not on screen.
  if (state === "ready" || state === "unavailable") return null;
  return (
    <span className="wg-cpa-account-state" data-state={state}>
      {state === "cooling" && (
        <span className="wg-limits-lamp" aria-hidden="true" />
      )}
      {state === "disabled" ? "DISABLED" : "COOLING"}
    </span>
  );
}

type SetAccountEnabled = (
  provider: CpaProvider,
  authIndex: string,
  enabled: boolean,
) => Promise<void>;

function CpaAccount({
  account,
  provider,
  onSetAccountEnabled,
  onRequestReset,
}: {
  account: CpaAccountRow;
  provider: CpaProvider;
  onSetAccountEnabled?: SetAccountEnabled;
  onRequestReset?: RequestReset;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const errorId = useId();
  const changeEnabled = async () => {
    if (busy || !onSetAccountEnabled) return;
    setBusy(true);
    setError(null);
    try {
      await onSetAccountEnabled(provider, account.id, account.disabled);
    } catch (error) {
      setError(typeof error === "string" ? error : "Could not change CPA account. Refresh Limits and retry.");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      className="wg-cpa-account-row"
      data-state={account.state}
      title={account.statusMessage ?? undefined}
    >
      <span className="wg-cpa-account-identity">
        {onSetAccountEnabled && (
          <button
            type="button"
            role="switch"
            className="wg-cpa-account-toggle"
            aria-label={`Enable ${providerLabel(provider)} account ${account.label}`}
            aria-checked={!account.disabled}
            aria-busy={busy}
            aria-describedby={error ? errorId : undefined}
            disabled={busy}
            title={busy ? "Saving account state…" : `${account.disabled ? "Enable" : "Disable"} this account in CPA`}
            onClick={() => void changeEnabled()}
          >
            <svg
              width="10"
              height="10"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.8"
              strokeLinecap="round"
              aria-hidden="true"
            >
              <path d="M18.4 5.6a9 9 0 1 1-12.8 0M12 2v10" />
            </svg>
          </button>
        )}
        <span className="wg-cpa-account-name" title={account.label}>
          {account.label}
        </span>
        <ResetSummary
          resets={account.resets}
          ownerLabel={`${providerLabel(provider)} account ${account.label}`}
          onUse={
            onRequestReset &&
            ((reset, total) =>
              onRequestReset({
                provider,
                accountId: account.id,
                owner: account.label,
                reset,
                total,
              }))
          }
        />
        <AccountHealth state={
          onSetAccountEnabled && account.disabled ? "ready" : account.state
        } />
        {error && (
          <span id={errorId} className="wg-cpa-account-error" role="alert">
            {error}
          </span>
        )}
      </span>
      <WindowCells
        cells={account.cells}
        ownerLabel={`${providerLabel(provider)} account ${account.label}`}
        resetReadouts={cpaResetReadouts(account.cells)}
      />
    </div>
  );
}

function CpaRow({
  row,
  expanded,
  controlsId,
  onToggle,
  onSetAccountEnabled,
  onRequestReset,
}: {
  row: CpaLimitsRow;
  expanded: boolean;
  controlsId: string;
  onToggle: () => void;
  onSetAccountEnabled?: SetAccountEnabled;
  onRequestReset?: RequestReset;
}) {
  const name = providerLabel(row.provider);
  const visibleAccounts = row.accounts.slice(0, MAX_VISIBLE_ACCOUNTS);
  const hiddenCount = Math.max(0, row.accounts.length - visibleAccounts.length);
  const allCooling =
    row.accounts.length > 0 &&
    row.accounts.every((account) => account.state === "cooling");
  const healthText =
    row.healthy === null || row.total === null
      ? "—/—"
      : `${row.healthy}/${row.total}`;
  const healthLabel =
    row.healthy === null || row.total === null
      ? `${name} CPA health count unavailable`
      : `${row.healthy} healthy of ${row.total} ${name} CPA accounts`;
  const resetReadouts = cpaAggregateResetReadouts(row.cells);

  return (
    <div
      className="wg-cpa-group"
      data-open={expanded ? "true" : undefined}
      role="group"
      aria-label={`${name} CPA pool`}
    >
      <div className="wg-limits-row" data-source="cpa">
        {row.accounts.length > 0 ? (
          <button
            type="button"
            className="wg-cpa-toggle"
            aria-label={`${expanded ? "Collapse" : "Expand"} ${name} CPA accounts`}
            aria-expanded={expanded}
            aria-controls={controlsId}
            onClick={onToggle}
          >
            <CpaChevron />
          </button>
        ) : (
          <span className="wg-cpa-toggle-space" aria-hidden="true" />
        )}
        <span
          className="wg-limits-swatch"
          data-provider={row.provider}
          aria-hidden="true"
        />
        <span className="wg-cpa-identity">
          <span className="wg-cpa-identity-line">
            <span className="wg-limits-name">{name.toUpperCase()}</span>
            <span className="wg-cpa-health" aria-label={healthLabel}>
              {healthText}
            </span>
          </span>
          {!expanded && allCooling && (
            <span className="wg-cpa-pool-state">COOLING</span>
          )}
        </span>

        {row.state === "ready" && (
          <WindowCells
            cells={row.cells}
            ownerLabel={`${name} CPA pool`}
            resetReadouts={resetReadouts}
          />
        )}
        {(row.state === "setup" || row.state === "unavailable") && (
          <span
            className="wg-limits-status"
            data-tone={row.state}
            title={row.detail ?? undefined}
          >
            <span className="wg-limits-lamp" aria-hidden="true" />
            {row.state === "setup" ? "SETUP" : "UNAVAILABLE"}
          </span>
        )}
      </div>

      {row.accounts.length > 0 && (
        <div
          className="wg-cpa-accounts"
          id={controlsId}
          hidden={!expanded}
        >
          {visibleAccounts.map((account) => (
            <CpaAccount
              key={account.id}
              account={account}
              provider={row.provider}
              onSetAccountEnabled={onSetAccountEnabled}
              onRequestReset={onRequestReset}
            />
          ))}
          {hiddenCount > 0 && (
            <div className="wg-cpa-more">…and {hiddenCount} more</div>
          )}
        </div>
      )}
    </div>
  );
}

interface LimitsSectionProps {
  data: UsageData | null;
  statuses: ProviderStatus[];
  providerErrors: UsageProviderError[] | null;
  hasUsageSource: boolean;
  lastSyncAt: number | null;
  onRefresh: () => Promise<void>;
  onSetAccountEnabled?: SetAccountEnabled;
  onUseReset?: UseReset;
  /** The widget's shared sign-in; absent on the read-only browser monitor. */
  googleSignIn?: GoogleSignInActions;
  webSurface?: boolean;
}

// @lat: [[frontend#Frontend#Components#Widget Limits Band]]
function LimitsSection({
  data,
  statuses,
  providerErrors,
  hasUsageSource,
  lastSyncAt,
  onRefresh,
  onSetAccountEnabled,
  onUseReset,
  googleSignIn,
  webSurface = false,
}: LimitsSectionProps) {
  const [nowMs, setNowMs] = useState(() => Date.now());
  const [expanded, setExpanded] = useState<Set<CpaProvider>>(() => new Set());
  const [elapsed, setElapsed] = useState(() => formatElapsed(lastSyncAt, Date.now()));
  const [refreshing, setRefreshing] = useState(false);
  const [resetRequest, setResetRequest] = useState<ResetRequest | null>(null);
  const [resetBusy, setResetBusy] = useState(false);
  const [resetError, setResetError] = useState<string | null>(null);
  const disclosurePrefix = useId().replace(/\W/g, "");
  // The browser monitor stays read-only: it shows resets but cannot spend them.
  const requestReset: RequestReset | undefined =
    !webSurface && onUseReset
      ? (request) => {
          setResetError(null);
          setResetRequest(request);
        }
      : undefined;

  // Sign-in state lives above the band, so it outlasts the hover card and
  // is shared with the titlebar warning.
  const googleSignInControl: GoogleSignInControl = {
    expiry: data?.google_sign_in ?? null,
    busy: googleSignIn?.busy ?? false,
    error: googleSignIn?.error ?? null,
    start: webSurface ? undefined : googleSignIn?.start,
    cancel: googleSignIn?.cancel,
  };

  const closeReset = () => {
    if (resetBusy) return;
    setResetRequest(null);
    setResetError(null);
  };

  const confirmReset = async () => {
    if (!resetRequest || !onUseReset || resetBusy) return;
    setResetBusy(true);
    setResetError(null);
    try {
      await onUseReset(
        resetRequest.provider,
        resetRequest.accountId,
        resetRequest.reset.id,
      );
      setResetRequest(null);
    } catch (error) {
      setResetError(
        typeof error === "string"
          ? error
          : "Could not use the reset. Refresh Limits and retry.",
      );
    } finally {
      setResetBusy(false);
    }
  };

  useEffect(() => {
    const interval = setInterval(() => setNowMs(Date.now()), TICK_MS);
    return () => clearInterval(interval);
  }, []);

  useEffect(() => {
    const apply = () => {
      const next = formatElapsed(lastSyncAt, Date.now());
      setElapsed((previous) => (previous === next ? previous : next));
    };
    apply();
    const timer = setInterval(apply, 1000);
    return () => clearInterval(timer);
  }, [lastSyncAt]);

  const handleRefresh = useCallback(async () => {
    setRefreshing(true);
    try {
      await onRefresh();
    } finally {
      setRefreshing(false);
    }
  }, [onRefresh]);

  const direct = useMemo(
    () => directRows(statuses, data, nowMs),
    [statuses, data, nowMs],
  );
  const cpa = useMemo(() => cpaRows(data, nowMs), [data, nowMs]);
  const directByProvider = new Map(direct.map((row) => [row.provider, row]));
  const cpaByProvider = new Map(cpa.map((row) => [row.provider, row]));
  const cpaPoolProviders = new Set(
    (data?.cpa_pools ?? []).map((pool) => pool.provider),
  );
  const providerOrder = [
    ...new Set<IntegrationProvider>([
      ...statuses.map((status) => status.provider),
      ...cpa.map((row) => row.provider),
    ]),
  ];
  const otherAccountCount = (data?.cpa_accounts ?? []).filter(
    (account) => asCpaProvider(account.provider) === null,
  ).length;
  const syncState = syncStateFor(providerErrors, hasUsageSource);
  const badge = SYNC_BADGE[syncState];
  const sentence = SYNC_SENTENCE[syncState];

  if (direct.length === 0 && cpa.length === 0 && otherAccountCount === 0) {
    return null;
  }

  return (
    <section className="wg-limits wg-num" aria-label="Subscription limits">
      <div className="wg-limits-head">
        <span className="wg-limits-title">Limits</span>
        {!webSurface && (
          <button
            type="button"
            className="wg-pill wg-pill-button"
            data-state={syncState}
            aria-label={`Refresh live data. ${sentence}. Last read ${elapsed} ago.`}
            aria-busy={refreshing}
            disabled={refreshing}
            title={`Click to refresh · Last read ${elapsed} ago`}
            onClick={() => void handleRefresh()}
          >
            <span className="wg-pill-dot" aria-hidden="true" />
            {badge && <span aria-hidden="true">{badge}</span>}
            <span className="wg-num" aria-hidden="true">
              {elapsed}
            </span>
          </button>
        )}
      </div>
      {providerOrder.map((provider) => {
        const directRow = directByProvider.get(provider);
        const cpaProvider = asCpaProvider(provider);
        const cpaRow = cpaProvider
          ? cpaByProvider.get(cpaProvider)
          : undefined;
        const showCpa =
          cpaRow !== undefined &&
          (cpaPoolProviders.has(cpaRow.provider) || directRow === undefined);

        if (!showCpa) {
          return directRow ? (
            <DirectRow
              key={provider}
              row={directRow}
              onRequestReset={requestReset}
              googleSignIn={googleSignInControl}
              nowMs={nowMs}
            />
          ) : null;
        }

        return (
          <CpaRow
            key={provider}
            row={cpaRow}
            expanded={expanded.has(cpaRow.provider)}
            controlsId={`${disclosurePrefix}-${cpaRow.provider}-accounts`}
            onSetAccountEnabled={webSurface ? undefined : onSetAccountEnabled}
            onRequestReset={requestReset}
            onToggle={() =>
              setExpanded((current) => {
                const next = new Set(current);
                if (next.has(cpaRow.provider)) next.delete(cpaRow.provider);
                else next.add(cpaRow.provider);
                return next;
              })
            }
          />
        );
      })}
      {otherAccountCount > 0 && (
        <div className="wg-cpa-other">+{otherAccountCount} other accounts</div>
      )}
      <ConfirmDialog
        open={resetRequest !== null}
        title={resetRequest ? resetDialogTitle(resetRequest) : ""}
        description={resetRequest ? resetDescription(resetRequest) : ""}
        confirmLabel="Use reset"
        busy={resetBusy}
        onCancel={closeReset}
        onConfirm={confirmReset}
      >
        {resetError && (
          <p className="confirm-dialog-error" role="alert">
            {resetError}
          </p>
        )}
      </ConfirmDialog>
    </section>
  );
}

export default LimitsSection;
