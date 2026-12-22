---
lat:
  require-code-mention: true
---
# Pi Integrations UI Tests

These tests pin Pi setup controls and analytics presentation without reporter-generation health or Pi subscription limits.

## Pi card states

The Integrations provider row distinguishes a detected Pi CLI, an enabled integration, and a setup error.

For an enabled provider with a setup error, Retry setup opens a repair confirmation and reuses the enable command to reinstall; a separate Disable action opens the removal confirmation.

A detected-but-disabled provider reports itself as off or unconfigured instead of claiming Quill assets are missing; that language appears only when setup state confirms assets are actually absent.

## Executable extension consent

The Pi enable and repair confirmations name the executable `extensions/quill.ts`, the managed `AGENTS.md` block, the default and configured agent directories, and the local Quill configuration.

Quill repairs or updates its managed files and may send a short-lived Pi OAuth token to Anthropic or OpenAI to check limits after a direct Claude or Codex check fails. The same fallback applies to user-requested Claude resets. Pi sign-in is not required for setup.

The disable confirmation names the removal of Quill's extension and instruction block, preserves user data and indexed history, and explains that Pi tracking and OAuth fallback stop. Enable, repair, and disable tell operators to run `/reload` in open Pi sessions.

## Provider breakdown counts

Skill and hook rows render Claude, Codex, and Pi sub-counts from their provider-specific payload fields.

## Excluded settings copy

The Brevity profile settings copy explicitly states that Pi and MiniMax do not receive the managed brevity block. A Pi-only setup leaves the brevity control unavailable.

## Limits omission

The subscription Limits band drops Pi entirely instead of rendering a row, unavailable state, or N/A explanation.

## Desktop Context Store Controls

Desktop Context settings report local sources, chunks, indexed bytes, execution records, and fetch-cache entries even when preservation is off.

The UI uses `get_context_store_stats`, distinguishes a failed read from an empty store, and can refresh the counts.

Purging requires a separate confirmation for an explicit `source:N` reference or for the whole store. Only confirmation calls `purge_context_store` with `confirm: true` and the selected source ref (`"all"` for the whole store). The dialog names the deletion scope and the effect on existing references. Original files, session history, and savings telemetry remain intact. A rejected purge leaves the dialog open with the error; success refreshes diagnostics.
