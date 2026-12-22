---
lat:
  require-code-mention: true
---
# Pi Lifecycle Test Specs

These tests pin Pi detection, transactional file ownership, repair verification, and manager wiring.

## Full Shared Config Contract

The shared provider writer creates `config.json` with the main URL, context URL, hostname, and trimmed authentication secret required by every local integration.

## Local Config Drift

Rewriting a local contract heals port, hostname, and secret drift while retaining fields owned by newer or external consumers.

## Remote Config Preservation

A deliberately remote main URL remains byte-for-byte unchanged when a local provider is enabled or repaired.

## Shared Config Contract

A Pi-only install provisions all four shared config fields, and semantic verification makes stale local ports, hostname, or secret trigger repair.

## Shared Config Lifetime

Pi uninstall keeps the shared config while another local provider needs it and removes it when Pi is the last local provider.

## Shared Config Consumer Set

The last-provider decision counts Claude, Codex, and Pi but ignores service-only providers that never consume `config.json`.

## Version Gate

Pi 0.84.0 and newer pass detection, while older, unknown, and malformed versions produce an explicit error status.

## Transactional Round Trip

Install and uninstall preserve existing AGENTS.md bytes, including foreign provider sections in a shared instruction file, and leave unrelated Pi extensions alone. Only Quill’s known lifecycle files and extension log are removed.

## Transactional repair rollback

A repair failure after config, extension bytes, and database gates change restores exact prior config, extension, instruction/state bytes, and lifecycle-ingestion/listener settings through [[src-tauri/src/integrations/pi.rs#restore_reporter_settings]].

## Crash Recovery

The next guarded mutation restores extension, instruction, and state bytes left half-written by an interrupted Pi transaction before reading the saved state.

The listener gate follows the context preservation flag in the restored owned payload. A directory that replaces a captured file blocks recovery without deleting its contents.

## Semantic Verification

Verification rejects a stale stamp, changed extension payload, missing managed instruction block, or invalid state file. Malformed state also blocks install and uninstall without falling back to other Pi paths.

## Upgrade In Place

Startup repair detects an old deployment stamp and replaces its owned Pi extension with the current production payload without user action.

For manual upgrade verification, start with the previous extension and instruction template in an isolated profile. Check both preservation settings. Repair must replace the old instructions, preserve the shared file and its symlink, and leave the matching listener state. Restarting with the same bundle must leave the deployment stamp and payload untouched.

## Owned File Boundaries

Only `<Pi config>/extensions/quill.ts` with the exact first-line Quill header can be replaced or removed. Siblings, nested files, symlinks, lookalike markers, and directories occupying known file paths never authorize deletion of their contents.

## Writable Extension Directory

Detection reports a typed error when Pi's extension directory cannot accept managed files.

## Packaged Assets

Tauri's resource manifest lists exactly `pi-integration/quill.ts` and `pi-integration/agents-md-section.md`; both exist at build time and retain the `pi-integration/` resource prefix.

## Manager Wiring

Enabled Pi installs participate in startup repair and feature-triggered lifecycle synchronization.

## Typed Detection Errors

Saved enablement cannot hide a fresh version, path, or writability error reported by Pi detection.

## Context HTTP Setting

An installed Pi extension enables the setting-gated loopback context listener only with context preservation enabled.

Turning the feature off or uninstalling persists the listener setting false; toggling context preservation does not disable Pi reporter ingestion. These settings share the recoverable deployment transaction.

## Disable status

Disable immediately gates lifecycle ingestion and removes Quill-owned files without generation-health remediation.

## Feature-gated Payload

Deployment renders Pi's context preservation, activity tracking, and context telemetry flags into `quill.ts`; changing any flag invalidates the payload stamp until reinstall.

The Pi instruction block always names `quill_search_history` and adds the four working-context tools only when context preservation is enabled.

The payload is formatter-owned, so rendering and bundle verification locate the `const FEATURES` declaration by its bounds and always emit the one-line form: a rewrapped declaration still deploys instead of failing closed and stranding the previously installed extension.
