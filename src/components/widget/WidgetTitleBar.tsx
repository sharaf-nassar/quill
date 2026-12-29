// WidgetTitleBar — the 360px widget's chrome contract.
//
// Everything the old `TitleBar` carried for the app lifecycle survives here in
// widget form: the update affordance (centered, and only when the backend's
// update check found something), the close control (which hides to tray, it
// never quits), and the settings entry into the Manage workspace. New to the
// widget: the always-on-top toggle, which reads and writes the single
// persisted `always_on_top` setting so the tray checkitem and Settings stay in
// sync through `runtime-settings-updated`. Beside the update affordance sits
// the Google sign-in warning, shown only once the sign-in is close to its
// 7-day end and starting a new one when clicked.
//
// See specs/018-widget-ui-redesign/plan.md#Affected Components.

import { useCallback, useEffect, useState } from "react";
import { openManageWindow } from "../../lib/manageWindow";
import { useRuntimeSettings } from "../../hooks/useRuntimeSettings";
import { useToast } from "../../hooks/useToast";
import { formatCountdown } from "./LimitsSection";

/** Pi's Google sign-in as the titlebar warning needs it. */
export interface TitleBarGoogleSignIn {
  /** When the sign-in ends, or null while that is not tracked. */
  expiresAt: string | null;
  busy: boolean;
  onSignIn: () => void;
}

const HOUR_MS = 3_600_000;
const CLOCK_TICK_MS = 30_000;

export interface WidgetTitleBarProps {
  /** Non-null once the update check finds a release; shows the update button. */
  updateVersion: string | null;
  /** True while an install is running, requested here or automatic. */
  updating: boolean;
  onUpdate: () => void;
  /** Close-to-tray. The widget never exits from the titlebar. */
  onClose: () => void;
  /** Null unless the Google provider is enabled and signed in. */
  googleSignIn?: TitleBarGoogleSignIn | null;
}

const SVG_PROPS = {
  viewBox: "0 0 10 10",
  width: 11,
  height: 11,
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.1,
  strokeLinecap: "round" as const,
  strokeLinejoin: "round" as const,
  "aria-hidden": true,
  focusable: false,
};

const PinIcon = () => (
  <svg {...SVG_PROPS}>
    <path d="M3.2 1h3.6M5 1v5.4M2.6 6.4h4.8M5 6.4V9" />
  </svg>
);

const SettingsIcon = () => (
  <svg {...SVG_PROPS}>
    <path d="M1 2.6h8M1 5h8M1 7.4h8" />
    <circle cx="6.4" cy="2.6" r="1.1" fill="var(--surface)" />
    <circle cx="3.4" cy="5" r="1.1" fill="var(--surface)" />
    <circle cx="7" cy="7.4" r="1.1" fill="var(--surface)" />
  </svg>
);

const ClockIcon = () => (
  <svg {...SVG_PROPS}>
    <circle cx="5" cy="5" r="4" />
    <path d="M5 2.8V5l1.5 1" />
  </svg>
);

/**
 * The Google sign-in warning: amber because it is an actionable setup state,
 * and silent until the sign-in is inside the configured warning window. Once
 * the sign-in has ended the widget says nothing: Settings carries that
 * warning. Beside a pending update it folds to its icon, since the
 * 360px bar cannot hold both labels.
 */
// @lat: [[frontend#Frontend#Main Window Layout#Component Tree#Google Sign-in Warning]]
function GoogleSignInWarning({
  signIn,
  warningHours,
  compact,
}: {
  signIn: TitleBarGoogleSignIn;
  warningHours: number;
  compact: boolean;
}) {
  const [nowMs, setNowMs] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNowMs(Date.now()), CLOCK_TICK_MS);
    return () => clearInterval(timer);
  }, []);

  const expiresMs = signIn.expiresAt ? Date.parse(signIn.expiresAt) : NaN;
  const remainingMs = expiresMs - nowMs;
  // An untracked expiry is NaN, which is never inside the window.
  if (!(remainingMs <= warningHours * HOUR_MS)) return null;

  const left = formatCountdown(remainingMs);
  const when = new Date(expiresMs).toLocaleString(undefined, {
    dateStyle: "medium",
    timeStyle: "short",
  });
  const label = signIn.busy ? "Signing in…" : `Sign-in ${left}`;
  const detail = signIn.busy
    ? "Finish signing in to Google in your browser."
    : `Pi's Google sign-in ends in ${left}, ${when}. Click to sign in again.`;

  return (
    <button
      type="button"
      className="wg-tb-warn"
      data-compact={compact || undefined}
      onClick={signIn.onSignIn}
      disabled={signIn.busy}
      aria-label={detail}
      title={detail}
    >
      <ClockIcon />
      {!compact && <span>{label}</span>}
    </button>
  );
}

const CloseIcon = () => (
  <svg {...SVG_PROPS}>
    <path d="M2.6 2.6l4.8 4.8M7.4 2.6L2.6 7.4" />
  </svg>
);

function WidgetTitleBar({
  updateVersion,
  updating,
  onUpdate,
  onClose,
  googleSignIn = null,
}: WidgetTitleBarProps) {
  const { toast } = useToast();
  const { settings, loading, saving, save } = useRuntimeSettings();

  const handleToggleOnTop = useCallback(async () => {
    const next = { ...settings, alwaysOnTop: !settings.alwaysOnTop };
    try {
      await save(next);
    } catch (e) {
      // The setting is the single source of truth for tray and Settings, so a
      // failed write must surface rather than leave the button lying.
      toast("error", `Always-on-top change failed: ${e instanceof Error ? e.message : String(e)}`);
    }
  }, [settings, save, toast]);

  return (
    <div className="wg-tb" data-tauri-drag-region>
      <div className="wg-tb-brand" data-tauri-drag-region>
        <span className="wg-glyph" aria-hidden="true" />
        <span className="wg-wordmark" data-tauri-drag-region>
          Quill
        </span>
      </div>

      <div className="wg-tb-center">
        {googleSignIn && (
          <GoogleSignInWarning
            signIn={googleSignIn}
            warningHours={settings.googleSignInWarningHours}
            compact={updateVersion !== null}
          />
        )}
        {updateVersion && (
          <button
            type="button"
            className="wg-update"
            onClick={onUpdate}
            disabled={updating}
            title={`Install Quill ${updateVersion} and restart`}
          >
            {updating ? "Updating…" : `Update ${updateVersion}`}
          </button>
        )}
      </div>

      <div className="wg-tb-right">
        <button
          type="button"
          className="wg-key"
          aria-pressed={settings.alwaysOnTop}
          aria-label="Always on top"
          title="Always on top"
          disabled={loading || saving}
          onClick={() => void handleToggleOnTop()}
        >
          <PinIcon />
        </button>

        <button
          type="button"
          className="wg-key"
          aria-label="Open settings"
          title="Settings"
          onClick={() => void openManageWindow("settings")}
        >
          <SettingsIcon />
        </button>

        <button
          type="button"
          className="wg-key"
          aria-label="Hide widget to tray"
          title="Hide to tray"
          onClick={onClose}
        >
          <CloseIcon />
        </button>
      </div>
    </div>
  );
}

export default WidgetTitleBar;
