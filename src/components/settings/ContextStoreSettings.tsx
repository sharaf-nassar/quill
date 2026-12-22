import { useEffect, useId, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { formatBytes, formatNumber } from "../../utils/format";
import ConfirmDialog from "../ConfirmDialog";
import SettingRow from "./SettingRow";

interface ContextStoreStats {
  sources: number;
  chunks: number;
  indexedBytes: number;
  executions: number;
  fetchCacheEntries: number;
}

// @lat: [[pi-integrations-ui-tests#Pi Integrations UI Tests#Desktop Context Store Controls]]
function ContextStoreSettings() {
  const headingId = useId();
  const [stats, setStats] = useState<ContextStoreStats | null>(null);
  const [statsRequest, setStatsRequest] = useState(0);
  const [loading, setLoading] = useState(true);
  const [statsError, setStatsError] = useState<string | null>(null);
  const [sourceRefInput, setSourceRefInput] = useState("");
  const [pending, setPending] = useState<{ sourceRef: string | null } | null>(null);
  const [purging, setPurging] = useState(false);
  const [purgeError, setPurgeError] = useState<string | null>(null);
  const [purgeNotice, setPurgeNotice] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    void invoke<ContextStoreStats>("get_context_store_stats").then(
      (result) => {
        if (!active) return;
        setStats(result);
        setLoading(false);
      },
      (error: unknown) => {
        if (!active) return;
        setStatsError(`Could not read the context store: ${String(error)}`);
        setLoading(false);
      },
    );
    return () => { active = false; };
  }, [statsRequest]);

  function refreshStats() {
    setLoading(true);
    setStatsError(null);
    setStatsRequest((request) => request + 1);
  }

  const sourceRef = sourceRefInput.trim();
  const validSource = /^source:[1-9][0-9]*$/.test(sourceRef);
  const busy = loading || purging;

  function requestPurge(sourceRef: string | null) {
    setPurgeNotice(null);
    setPurgeError(null);
    setPending({ sourceRef });
  }

  async function confirmPurge() {
    if (!pending || purging) return;
    const { sourceRef } = pending;
    setPurging(true);
    setPurgeError(null);
    try {
      await invoke<void>("purge_context_store", { confirm: true, sourceRef: sourceRef ?? "all" });
      setPending(null);
      setSourceRefInput("");
      setPurgeNotice(sourceRef ? `${sourceRef} purged.` : "Context store purged.");
      refreshStats();
    } catch (error) {
      setPurgeError(`Could not purge context: ${String(error)}`);
    } finally {
      setPurging(false);
    }
  }

  return (
    <section className="context-store-settings" aria-labelledby={headingId}>
      <h3 className="settings-section-header" id={headingId}>Quill context store</h3>
      <SettingRow
        label="Local index"
        description="Stored working context on this machine. These counts are separate from savings telemetry."
        control={
          <button type="button" className="settings-button" disabled={busy} onClick={refreshStats}>
            Refresh
          </button>
        }
      />
      {loading ? (
        <div className="settings-empty" role="status">Reading context store…</div>
      ) : statsError ? (
        <div className="settings-empty" role="alert">{statsError}</div>
      ) : stats ? (
        <dl className="context-store-figures">
          {[
            ["Sources", formatNumber(stats.sources)],
            ["Chunks", formatNumber(stats.chunks)],
            ["Indexed bytes", formatBytes(stats.indexedBytes)],
            ["Executions", formatNumber(stats.executions)],
            ["Fetch cache entries", formatNumber(stats.fetchCacheEntries)],
          ].map(([label, value]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
      ) : null}
      <form onSubmit={(event) => {
        event.preventDefault();
        if (!busy && validSource) requestPurge(sourceRef);
      }}>
        <SettingRow
          label="Purge one source"
          description="Enter a source:N reference to delete that source and its chunks."
          control={
            <>
              <input
                type="text"
                className="settings-input context-store-source-ref"
                aria-label="Source reference"
                placeholder="source:123"
                value={sourceRefInput}
                onChange={(event) => setSourceRefInput(event.target.value)}
                autoCapitalize="none"
                autoComplete="off"
                spellCheck={false}
                disabled={busy}
              />
              <button type="submit" className="settings-button" disabled={busy || !validSource}>
                Purge source…
              </button>
            </>
          }
        />
      </form>
      <SettingRow
        label="Purge all context"
        description="Clear all stored context, execution records, and cached fetches."
        control={
          <button type="button" className="settings-button" disabled={busy} onClick={() => requestPurge(null)}>
            Purge all…
          </button>
        }
      />
      {purgeNotice && <p className="context-store-notice" role="status">{purgeNotice}</p>}
      {pending && (
        <ConfirmDialog
          open
          title={pending.sourceRef ? `Purge ${pending.sourceRef}?` : "Purge all working context?"}
          description={pending.sourceRef
            ? `This permanently deletes ${pending.sourceRef} and its indexed chunks from Quill. References to them will stop working. Original files, session history, and savings telemetry are kept.`
            : "This permanently deletes all indexed sources, chunks, execution records, and cached fetches from Quill's local context store. Existing context references will stop working. Original files, session history, and savings telemetry are kept."}
          confirmLabel={pending.sourceRef ? "Purge source" : "Purge all context"}
          destructive
          busy={purging}
          onCancel={() => setPending(null)}
          onConfirm={confirmPurge}
        >
          {purgeError && <p className="confirm-dialog-error" role="alert">{purgeError}</p>}
        </ConfirmDialog>
      )}
    </section>
  );
}

export default ContextStoreSettings;
