import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useToast } from "./useToast";

export interface UseAutostartResult {
  /** `null` while unknown or unavailable: the Settings row renders nothing. */
  enabled: boolean | null;
  saving: boolean;
  toggle: () => Promise<void>;
}

export function useAutostart(): UseAutostartResult {
  const { toast } = useToast();
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    let active = true;
    invoke<boolean>("get_autostart_enabled")
      .then((value) => {
        if (active) setEnabled(value);
      })
      .catch((error: unknown) => {
        // Dev builds and the web UI refuse this command; the row stays hidden.
        console.warn("Failed to read start-on-boot status", error);
      });
    return () => {
      active = false;
    };
  }, []);

  const toggle = useCallback(async () => {
    if (enabled === null || saving) return;
    setSaving(true);
    try {
      await invoke("set_autostart_enabled", { enabled: !enabled });
      setEnabled(!enabled);
    } catch (e) {
      toast("error", `Couldn't change start on boot: ${e}`);
    } finally {
      setSaving(false);
    }
  }, [toast, enabled, saving]);

  return { enabled, saving, toggle };
}
