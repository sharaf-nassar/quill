import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  ContextPreservationStatus,
  IndicatorPrimaryProvider,
  IntegrationProvider,
  ProviderStatus,
  StatusIndicatorState,
} from "../types";

const PROVIDER_ORDER: IntegrationProvider[] = [
  "claude",
  "codex",
  "pi",
  "google",
  "mini_max",
];

export type ProviderActionErrors = Partial<Record<IntegrationProvider, string>>;

export function updateProviderActionError(
  current: ProviderActionErrors,
  provider: IntegrationProvider,
  message: string | null,
): ProviderActionErrors {
  const next = { ...current };
  if (message === null) delete next[provider];
  else next[provider] = message;
  return next;
}

function sortStatuses(statuses: ProviderStatus[]): ProviderStatus[] {
  return [...statuses].sort(
    (a, b) => PROVIDER_ORDER.indexOf(a.provider) - PROVIDER_ORDER.indexOf(b.provider),
  );
}

function upsertStatus(
  statuses: ProviderStatus[],
  updated: ProviderStatus,
): ProviderStatus[] {
  const existing = statuses.find((status) => status.provider === updated.provider);
  if (!existing) {
    return sortStatuses([...statuses, updated]);
  }
  return statuses.map((status) =>
    status.provider === updated.provider ? updated : status,
  );
}

export interface UseIntegrationsResult {
  statuses: ProviderStatus[];
  indicatorPrimaryProvider: IndicatorPrimaryProvider;
  contextPreservation: ContextPreservationStatus;
  loading: boolean;
  error: string | null;
  providerActionErrors: Readonly<ProviderActionErrors>;
  inFlightProviders: ReadonlySet<IntegrationProvider>;
  contextPreservationInFlight: boolean;
  rescanInFlight: boolean;
  hasEnabledProvider: boolean;
  refresh: () => Promise<void>;
  rescan: () => Promise<void>;
  saveIndicatorPrimaryProvider: (provider: IndicatorPrimaryProvider) => Promise<void>;
  setContextPreservationEnabled: (enabled: boolean) => Promise<ContextPreservationStatus>;
  enableProvider: (provider: IntegrationProvider, apiKey?: string) => Promise<ProviderStatus>;
  disableProvider: (provider: IntegrationProvider) => Promise<ProviderStatus>;
}

export function useIntegrations(): UseIntegrationsResult {
  const [statuses, setStatuses] = useState<ProviderStatus[]>([]);
  const [indicatorPrimaryProvider, setIndicatorPrimaryProviderState] =
    useState<IndicatorPrimaryProvider>(null);
  const [contextPreservation, setContextPreservation] =
    useState<ContextPreservationStatus>({
      enabled: false,
      hasContextSavingsEvents: false,
    });
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [providerActionErrors, setProviderActionErrors] =
    useState<ProviderActionErrors>({});
  const [inFlightProviders, setInFlightProviders] = useState<Set<IntegrationProvider>>(
    new Set(),
  );
  const [contextPreservationInFlight, setContextPreservationInFlight] = useState(false);
  const [rescanInFlight, setRescanInFlight] = useState(false);

  const refresh = useCallback(async () => {
    setLoading(true);
    try {
      const [nextStatuses, nextPrimaryProvider, nextContextPreservation] = await Promise.all([
        invoke<ProviderStatus[]>("get_provider_statuses"),
        invoke<IndicatorPrimaryProvider>("get_indicator_primary_provider"),
        invoke<ContextPreservationStatus>("get_context_preservation_status"),
      ]);
      setStatuses(sortStatuses(nextStatuses));
      setIndicatorPrimaryProviderState(nextPrimaryProvider);
      setContextPreservation(nextContextPreservation);
      setError(null);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    refresh();
  }, [refresh]);

  useEffect(() => {
    const interval = setInterval(() => {
      void invoke<ProviderStatus[]>("get_provider_statuses").then(
        (nextStatuses) => setStatuses(sortStatuses(nextStatuses)),
        () => {},
      );
    }, 60_000);
    return () => clearInterval(interval);
  }, []);

  useEffect(() => {
    const unlisten = listen<ProviderStatus[]>("integrations-updated", (event) => {
      setStatuses(sortStatuses(event.payload));
      setLoading(false);
      setError(null);
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, []);

  useEffect(() => {
    const unlisten = listen<StatusIndicatorState>("indicator-updated", (event) => {
      setIndicatorPrimaryProviderState(event.payload.configuredPrimaryProvider);
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, []);

  useEffect(() => {
    const unlisten = listen<ContextPreservationStatus>(
      "context-preservation-updated",
      (event) => {
        setContextPreservation(event.payload);
        setError(null);
      },
    );
    return () => {
      unlisten.then((fn) => fn());
    };
  }, []);

  useEffect(() => {
    const unlisten = listen("context-savings-updated", () => {
      setContextPreservation((prev) => ({
        ...prev,
        hasContextSavingsEvents: true,
      }));
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, []);

  const runProviderCommand = useCallback(
    async (
      provider: IntegrationProvider,
      command: "confirm_enable_provider" | "confirm_disable_provider",
      extraArgs?: Record<string, unknown>,
    ) => {
      setInFlightProviders((prev) => new Set(prev).add(provider));
      try {
        const updated = await invoke<ProviderStatus>(command, { provider, ...extraArgs });
        setStatuses((prev) => upsertStatus(prev, updated));
        setProviderActionErrors((prev) =>
          updateProviderActionError(prev, provider, null),
        );
        return updated;
      } catch (e) {
        const message = String(e);
        setProviderActionErrors((prev) =>
          updateProviderActionError(prev, provider, message),
        );
        throw new Error(message);
      } finally {
        setInFlightProviders((prev) => {
          const next = new Set(prev);
          next.delete(provider);
          return next;
        });
      }
    },
    [],
  );

  const saveIndicatorPrimaryProvider = useCallback(
    async (provider: IndicatorPrimaryProvider) => {
      try {
        await invoke("set_indicator_primary_provider", { provider });
        setIndicatorPrimaryProviderState(provider);
        setError(null);
      } catch (e) {
        const message = String(e);
        setError(message);
        throw new Error(message);
      }
    },
    [],
  );

  const setContextPreservationEnabled = useCallback(async (enabled: boolean) => {
    setContextPreservationInFlight(true);
    try {
      const updated = await invoke<ContextPreservationStatus>(
        "set_context_preservation_enabled",
        { enabled },
      );
      setContextPreservation(updated);
      setError(null);
      return updated;
    } catch (e) {
      const message = String(e);
      setError(message);
      throw new Error(message);
    } finally {
      setContextPreservationInFlight(false);
    }
  }, []);

  const enableProvider = useCallback(
    async (provider: IntegrationProvider, apiKey?: string) => {
      return runProviderCommand(provider, "confirm_enable_provider", apiKey ? { apiKey } : undefined);
    },
    [runProviderCommand],
  );

  const disableProvider = useCallback(
    async (provider: IntegrationProvider) => {
      return runProviderCommand(provider, "confirm_disable_provider");
    },
    [runProviderCommand],
  );

  const rescan = useCallback(async () => {
    setRescanInFlight(true);
    try {
      // Backend emits `integrations-updated` so the existing event listener
      // updates `statuses`. We still await the IPC so the in-flight indicator
      // covers the full backend round-trip and so we can surface errors.
      const updated = await invoke<ProviderStatus[]>("rescan_integrations");
      setStatuses(sortStatuses(updated));
      setError(null);
    } catch (e) {
      const message = String(e);
      setError(message);
      throw new Error(message);
    } finally {
      setRescanInFlight(false);
    }
  }, []);

  const hasEnabledProvider = useMemo(
    () => statuses.some((status) => status.enabled),
    [statuses],
  );

  return {
    statuses,
    indicatorPrimaryProvider,
    contextPreservation,
    loading,
    error,
    providerActionErrors,
    inFlightProviders,
    contextPreservationInFlight,
    rescanInFlight,
    hasEnabledProvider,
    refresh,
    rescan,
    saveIndicatorPrimaryProvider,
    setContextPreservationEnabled,
    enableProvider,
    disableProvider,
  };
}
