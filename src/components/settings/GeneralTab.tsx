import { useCallback, useEffect, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import { WINDOW_CHROME_OPTIONS } from "../../lib/windowChrome";
import {
  RUNTIME_SETTINGS_DEFAULTS,
  type UseRuntimeSettingsResult,
} from "../../hooks/useRuntimeSettings";
import { useToast } from "../../hooks/useToast";
import { useAppImageIntegration } from "../../hooks/useAppImageIntegration";
import { useAppUpdate } from "../../hooks/useAppUpdate";
import { useAutostart } from "../../hooks/useAutostart";
import SettingRow from "./SettingRow";
import Toggle from "./Toggle";

interface GeneralTabProps {
  runtime: UseRuntimeSettingsResult;
}

function GeneralTab({ runtime }: GeneralTabProps) {
  const { toast } = useToast();
  const appImage = useAppImageIntegration();
  const autostart = useAutostart();
  const appUpdate = useAppUpdate();
  const [version, setVersion] = useState("");

  useEffect(() => {
    let active = true;
    getVersion()
      .then((value) => {
        if (active) setVersion(value);
      })
      .catch((error: unknown) => {
        // Chrome, not data: the row stays usable, but keep the failure context.
        console.warn("Failed to read app version", error);
      });
    return () => {
      active = false;
    };
  }, []);

  const handleAlwaysOnTop = (next: boolean) => {
    void runtime.save({ ...runtime.settings, alwaysOnTop: next });
  };

  const summarize = () => {
    const live = runtime.settings.liveUsageEnabled
      ? `every ${runtime.settings.liveUsageIntervalSeconds}s`
      : "off";
    return `Live polling: ${live}`;
  };

  const handleResetAll = async () => {
    try {
      await runtime.save(RUNTIME_SETTINGS_DEFAULTS);
      toast("info", "Settings reset to defaults");
    } catch (err) {
      toast("error", `Reset failed: ${String(err)}`);
    }
  };

  const handleOpenReleaseNotes = useCallback(async () => {
    const existing = await WebviewWindow.getByLabel("release-notes");
    if (existing) {
      await existing.show();
      await existing.setFocus();
      return;
    }
    new WebviewWindow("release-notes", {
      url: "/?view=release-notes",
      title: "Release Notes",
      width: 560,
      height: 600,
      minWidth: 380,
      minHeight: 360,
      ...WINDOW_CHROME_OPTIONS,
      transparent: true,
      resizable: true,
    });
  }, []);

  return (
    <div className="settings-panel">
      <SettingRow
        label="Always on top"
        description="Pin the main window above other windows."
        control={
          <Toggle
            tone={runtime.settings.alwaysOnTop ? "on" : "off"}
            pressed={runtime.settings.alwaysOnTop}
            disabled={runtime.saving}
            onClick={() => handleAlwaysOnTop(!runtime.settings.alwaysOnTop)}
          />
        }
      />

      {autostart.enabled !== null && (
        <SettingRow
          label="Start on boot"
          description="Launch Quill automatically when you log in to this computer."
          control={
            <Toggle
              tone={autostart.enabled ? "on" : "off"}
              pressed={autostart.enabled}
              disabled={autostart.saving}
              onClick={() => void autostart.toggle()}
            />
          }
        />
      )}

      {appUpdate?.autoInstallSupported && (
        <SettingRow
          label="Update automatically"
          description="Install new Quill releases from GitHub and restart, once no agent session is live and no other Quill window is open. Off, the widget titlebar offers each release as a button."
          control={
            <Toggle
              tone={runtime.settings.autoUpdateEnabled ? "on" : "off"}
              pressed={runtime.settings.autoUpdateEnabled}
              disabled={runtime.saving}
              onClick={() =>
                void runtime
                  .save({
                    ...runtime.settings,
                    autoUpdateEnabled: !runtime.settings.autoUpdateEnabled,
                  })
                  .catch((err: unknown) => toast("error", String(err)))
              }
            />
          }
        />
      )}

      {appImage.isAppImage && (
        <SettingRow
          label="Install to applications menu"
          description="Add Quill to your desktop applications menu with an icon, and keep that entry on the newest version you run."
          control={
            appImage.integrated ? (
              <button type="button" className="settings-button" disabled>
                Installed ✓
              </button>
            ) : (
              <button
                type="button"
                className="settings-button settings-button--primary"
                onClick={() => void appImage.install()}
                disabled={appImage.installing}
              >
                {appImage.installing ? "Installing…" : "Install to applications menu"}
              </button>
            )
          }
        />
      )}

      <div className="settings-section-header">Advanced</div>
      <SettingRow
        label="Current configuration"
        description={summarize()}
        control={null}
      />
      <SettingRow
        label="Reset to defaults"
        description="Restore Quill's runtime preferences to their initial values. Provider integrations, brevity blocks, and analytics history are NOT touched."
        control={
          <button
            type="button"
            className="settings-button settings-button--danger"
            onClick={() => void handleResetAll()}
          >
            Reset
          </button>
        }
      />
      <div className="settings-prose">
        <p>
          For deeper resets — re-running the integration installer, wiping analytics, or
          rebuilding the session search index — disable and re-enable the relevant provider
          from the Integrations tab. Storage cleanup commands are not exposed here.
        </p>
      </div>

      <div className="settings-section-header">Help improve Quill</div>
      <SettingRow
        label="Help improve Quill"
        description="Off until you turn it on: nothing leaves this device while it is off. Enabled, Quill sends anonymized crash reports — all session data, file paths, and prompt text are removed locally before transmission."
        control={
          <Toggle
            tone={runtime.settings.crashReportingEnabled ? "on" : "off"}
            pressed={runtime.settings.crashReportingEnabled}
            disabled={runtime.saving}
            onClick={() =>
              void runtime.save({
                ...runtime.settings,
                crashReportingEnabled: !runtime.settings.crashReportingEnabled,
              })
            }
          />
        }
      />

      <div className="settings-section-header">About</div>
      <SettingRow
        label="Version"
        description={
          version
            ? `Quill v${version} — read the release notes for this and earlier builds.`
            : "Version unavailable — read the release notes for recent builds."
        }
        control={
          <button
            type="button"
            className="settings-button"
            onClick={() => void handleOpenReleaseNotes()}
            title="Open release notes"
          >
            {"What's new"}
          </button>
        }
      />
    </div>
  );
}

export default GeneralTab;
