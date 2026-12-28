import type { IntegrationProvider } from "../types";

export function providerLabel(provider: IntegrationProvider): string {
  if (provider === "claude") return "Claude";
  if (provider === "codex") return "Codex";
  if (provider === "pi") return "Pi";
  if (provider === "google") return "Google";
  return "MiniMax";
}

export function providerTag(provider: string): string {
  if (
    provider === "claude" ||
    provider === "codex" ||
    provider === "pi" ||
    provider === "google" ||
    provider === "mini_max"
  ) {
    return providerLabel(provider).toUpperCase();
  }
  return provider.replace(/_/g, "").toUpperCase();
}

export function providerHue(provider: string): string {
  if (provider === "claude") return "var(--provider-claude)";
  if (provider === "codex") return "var(--provider-codex)";
  if (provider === "pi") return "var(--provider-pi)";
  // DESIGN.md: every additional provider family draws from violet.
  if (provider === "mini_max" || provider === "google") {
    return "var(--provider-minimax)";
  }
  return "var(--provider-agent)";
}
