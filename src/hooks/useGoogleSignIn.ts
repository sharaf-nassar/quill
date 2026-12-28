import { useCallback, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useToast } from "./useToast";

/** One Google sign-in shared by every widget control that can start it. */
export interface GoogleSignInActions {
  busy: boolean;
  /** Pi's message from the last failed sign-in; cleared by the next start. */
  error: string | null;
  start: () => void;
  cancel: () => void;
}

/**
 * Runs Pi's Google AI Ultra sign-in for the widget. The titlebar warning and
 * the Limits row both start it, so its busy and error state live above them.
 */
export function useGoogleSignIn(): GoogleSignInActions {
  const { toast } = useToast();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const running = useRef(false);

  const start = useCallback(() => {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setError(null);
    invoke("google_sign_in")
      .then(
        () => toast("info", "Google AI Ultra plan connected"),
        (reason: unknown) => {
          const message =
            typeof reason === "string" ? reason : "Google sign-in failed.";
          if (message === "Sign-in cancelled.") return;
          setError(message);
          toast("error", `Google sign-in failed: ${message}`);
        },
      )
      .finally(() => {
        running.current = false;
        setBusy(false);
      });
  }, [toast]);

  const cancel = useCallback(() => {
    void invoke("cancel_google_sign_in");
  }, []);

  return { busy, error, start, cancel };
}
