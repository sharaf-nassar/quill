import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { AppUpdateStatus } from "../types";

/**
 * The backend's update status: the release it found, and whether an install
 * is running. `null` until the first read, and for good if that read fails,
 * so callers render no update affordance.
 */
export function useAppUpdate(): AppUpdateStatus | null {
  const [status, setStatus] = useState<AppUpdateStatus | null>(null);

  useEffect(() => {
    let active = true;
    // An event that lands before the initial read resolves is the newer value.
    let pushed = false;
    const unlisten = listen<AppUpdateStatus>("app-update-status", (event) => {
      pushed = true;
      setStatus(event.payload);
    });
    // Read only once the listener is registered, so no change falls between.
    unlisten
      .then(() => invoke<AppUpdateStatus>("get_app_update_status"))
      .then((value) => {
        if (active && !pushed) setStatus(value);
      })
      .catch((error: unknown) => {
        console.warn("Failed to read update status", error);
      });
    return () => {
      active = false;
      unlisten.then((fn) => fn());
    };
  }, []);

  return status;
}
