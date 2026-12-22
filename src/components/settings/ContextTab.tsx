import type { UseIntegrationsResult } from "../../hooks/useIntegrations";
import type { UseIntegrationFeaturesResult } from "../../hooks/useIntegrationFeatures";
import { useToast } from "../../hooks/useToast";
import ContextStoreSettings from "./ContextStoreSettings";
import SettingRow from "./SettingRow";
import Toggle from "./Toggle";

interface ContextTabProps {
  integrations: UseIntegrationsResult;
  features: UseIntegrationFeaturesResult;
}

function ContextTab({ integrations, features }: ContextTabProps) {
  const { toast } = useToast();
  const {
    contextPreservation,
    contextPreservationInFlight,
    setContextPreservationEnabled,
    statuses,
    loading,
  } = integrations;

  const handleContextToggle = async (next: boolean) => {
    try {
      await setContextPreservationEnabled(next);
    } catch (err) {
      toast(
        "error",
        `${next ? "Enable" : "Disable"} failed for context preservation: ${String(err)}`,
      );
    }
  };

  const telemetryDisabled =
    !contextPreservation.enabled || features.saving || features.loading;

  const brevityEnabled = features.features.brevity;
  const canDeployBrevity = statuses.some(({ enabled, provider }) =>
    enabled && (provider === "claude" || provider === "codex"),
  );

  return (
    <div className="settings-panel">
      <SettingRow
        label="Working Context Preservation"
        description="Keep large transient context out of the active LLM transcript."
        control={
          <Toggle
            tone={
              contextPreservationInFlight
                ? "busy"
                : contextPreservation.enabled
                  ? "on"
                  : "off"
            }
            pressed={contextPreservation.enabled}
            disabled={contextPreservationInFlight || loading}
            onClick={() => void handleContextToggle(!contextPreservation.enabled)}
          />
        }
      />
      <SettingRow
        label="Context savings telemetry"
        description={
          contextPreservation.enabled
            ? "Records local-only metadata (event type, byte counts, refs — never the actual content) into the Quill database to power the widget's Context view. When this is off, routing still works but new savings data is not recorded."
            : "Enable Working Context Preservation first. Telemetry rides with context preservation — without it there is nothing to record."
        }
        control={
          <Toggle
            tone={
              features.saving
                ? "busy"
                : !contextPreservation.enabled
                  ? "na"
                  : features.features.contextTelemetry
                    ? "on"
                    : "off"
            }
            label={
              features.saving
                ? "..."
                : !contextPreservation.enabled
                  ? "—"
                  : features.features.contextTelemetry
                    ? "ON"
                    : "OFF"
            }
            pressed={features.features.contextTelemetry}
            disabled={telemetryDisabled}
            onClick={() => {
              void features
                .setContextTelemetry(!features.features.contextTelemetry)
                .catch((e) => toast("error", String(e)));
            }}
          />
        }
      />
      <div className="settings-prose">
        <p>
          Claude Code and Codex receive context-routing hooks and <code>quill_*</code> MCP tools.
          Pi's managed extension routes ordinary text fetches and noisy network output to Quill.
          Run <code>/reload</code> in open Pi sessions after changing context settings. MiniMax is excluded.
        </p>
        <p>
          Stored outputs use <code>source:N</code> and <code>chunk:N</code> references so you can
          retrieve just the parts you need.
        </p>
        <p>
          Disabling removes context assets from the integrations. Stored context remains on disk,
          and the widget's Context view keeps its historical savings data.
        </p>
      </div>

      <ContextStoreSettings />

      <div className="settings-section-header">Brevity profile</div>
      <SettingRow
        label="Brevity profile"
        description={
          canDeployBrevity
            ? "Tells the assistant to compress prose responses (drop articles, hedging, filler) while preserving code, paths, URLs, commands, and other structural content verbatim."
            : "Enable Claude Code or Codex first. The brevity block is written into the enabled provider's managed agent file."
        }
        control={
          <Toggle
            tone={
              features.saving
                ? "busy"
                : !canDeployBrevity
                  ? "na"
                  : brevityEnabled
                    ? "on"
                    : "off"
            }
            label={
              features.saving
                ? "..."
                : !canDeployBrevity
                  ? "—"
                  : brevityEnabled
                    ? "ON"
                    : "OFF"
            }
            pressed={brevityEnabled}
            disabled={loading || features.saving || features.loading || !canDeployBrevity}
            onClick={() => {
              void features
                .setBrevity(!brevityEnabled)
                .catch((e) => toast("error", String(e)));
            }}
          />
        }
      />
      <div className="settings-prose">
        <p>
          Single global toggle. When ON, Quill writes a managed{" "}
          <code>&lt;!-- quill-managed:brevity --&gt;</code> block into{" "}
          <code>~/.claude/CLAUDE.md</code> and <code>~/.codex/AGENTS.md</code> for whichever
          providers are enabled. Newly-enabled providers inherit the current setting; disabling a
          provider strips its block.
        </p>
        <p>
          Disabling globally strips only the managed block; the rest of each file stays intact.
          When <code>AGENTS.md</code> is a symlink to <code>CLAUDE.md</code>, the writer
          canonicalizes the path so a single underlying file is never edited twice. Pi and MiniMax
          are excluded from the brevity profile.
        </p>
      </div>
    </div>
  );
}

export default ContextTab;
