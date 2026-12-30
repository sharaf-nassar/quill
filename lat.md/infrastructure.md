# Infrastructure

Build tooling, CI/CD pipeline, release automation, and code quality enforcement for the Quill desktop application.

## Build Configuration

The frontend uses Vite with the React plugin; the backend uses Cargo with Tauri.

### Frontend Build

Vite serves on port 8181 in dev mode, binds `0.0.0.0`, and sets `allowedHosts: true` so a local `npx tauri dev` accepts network interfaces and arbitrary host headers. It ignores `src-tauri/**` to avoid extra frontend reloads during Rust rebuilds.

One checkout may host only one Vite server per cache directory. `node_modules/.vite` has no cross-process locking: dependency optimization writes `deps_temp_<hash>/` and renames it onto `deps/`, so a second server racing that rename leaves orphaned temporaries and no `deps/` at all. Sources still resolve, so the app runs while dev-injected CSS silently disappears — see `docs/solutions/environment/second-vite-server-strips-dev-css.md`. This is the same single-writer rule the fixed provider ports impose on the app itself.

The dev server also defends against `tauri dev`'s unreliable Ctrl+C cleanup (tauri-apps/tauri #10343): SIGINT fells the intermediate `npm`/`sh` links before the CLI's recursive kill walks its `beforeDevCommand` tree, so the Vite process reparents and survives, holding port 8181 against every later run. `vite.config.ts#tauriParentWatch` activates only when the tauri hook chain spawned the server (`TAURI_ENV_PLATFORM` is exported to hook commands) and polls `process.ppid` every two seconds; a ppid change is precisely the orphan's signature, so the server closes itself and exits. A manual `npm run dev` sets no `TAURI_ENV_*` and is untouched, and Vite's in-process config-change restarts keep the same ppid. See `docs/solutions/environment/second-vite-server-strips-dev-css.md`.

Enforcement is inverted rather than allowlisted, because naming offenders one at a time (first the test runner, then ad-hoc scripts, then screenshot servers) kept regressing. `vite.config.ts#resolveCacheDir` grants the shared `node_modules/.vite` only to the bare `vite` CLI on its configured strict port — the process `npm run dev` and `tauri dev`'s `beforeDevCommand` spawn, recognized by a `process.argv[1]` ending in `vite/bin/vite.js` or the `.bin/vite` shim with backslashes normalized, so no shell prefix is needed on Windows. Every other invocation — the eleven test files calling `createServer()`, `scripts/web-bundle-isolation.test.mjs` calling `build()`, one-off scripts, and any CLI run carrying a `--port` override — lands in a private `<tmpdir>/quill-vite-<pid>` cache. `strictPort` makes a second no-override CLI die at bind, so no process can hold the shared cache against the dev server. The temp dir rather than another `node_modules` folder because these servers set `optimizeDeps.noDiscovery` and never commit a `deps/`, leaving roughly 39MB of temporaries per run that nothing reads twice; misclassification fails safe as an extra re-optimize, never a poisoned dev cache.

Desktop production builds use esbuild minification and generate sourcemaps only
when an authenticated Sentry upload is configured. Other builds omit maps so
native packages cannot expose them. The build then rejects any remaining map
before Tauri can package it. The uncompressed chunk warning limit is 550 kB.
TypeScript uses strict mode, ESNext modules, and bundler resolution. See
`vite.config.ts` and `tsconfig.json`.

`npm run build:web` invokes Vite's `web` mode, emitting an isolated `dist-web/` from `web.html` only. It loads [[src/web-main.tsx]], not `src/main.tsx`, so the emitted browser graph contains neither Manage nor Release Notes chunks and never initializes desktop crash reporting or the updater. Web mode stays outside desktop Sentry upload and sourcemap handling. Tauri runs it before its dev server and desktop bundle builds; `dist-web/` remains generated and ignored.

Web mode writes `dist-web/.vite/manifest.json`. [[src-tauri/src/web_server/assets.rs]] embeds the directory at compile time in release builds and reads it from disk in debug builds, but routes only `/` and `/assets/*`, never the manifest. `scripts/web-bundle-isolation.test.mjs` treats the manifest's transitive `web.html` graph as the served-asset oracle. The folder must exist before every Cargo compile; `README.md`, Tauri lifecycle commands, and CI establish that build order.

#### Crash Transport CSP

Production permits outbound frontend connections only to Tauri IPC and the exact HTTPS origin derived from the crash reporter DSN.

`index.html` names `https://o1373069.ingest.us.sentry.io` in `connect-src` so the browser SDK can post envelopes without widening the policy to every Sentry tenant. The dev-only policy in `vite.config.ts` keeps the same origin alongside its localhost tooling exceptions. `scripts/csp.test.mjs` pins the desktop policy byte-for-byte and keeps its Vite build on the default `index.html` entry.

`web.html` has its own HTTP CSP: `default-src 'self'`, local script/style/image/font sources, and `connect-src 'self'` for the same-origin invoke bridge. It has no Tauri IPC or Sentry origin. `scripts/csp.test.mjs` pins this policy separately and verifies the `web.html` Vite configuration. The web build imports neither the crash reporter nor updater, so the browser client creates no extra outbound telemetry transport; the server-rendered pairing page separately hash-pins its one inline script.

### Backend Build

Rust edition 2024 uses the pinned `rust-toolchain.toml` compiler version. The library uses Cargo's default Rust library output for the desktop binary. `build.rs` calls `tauri_build::build()`.

The `quill` app binary is Cargo's default run target; maintenance spikes under
`src-tauri/src/bin/` remain explicit `cargo run --bin <name>` targets.

The bundled SQLite driver (`rusqlite` with `bundled` feature) avoids system dependency issues. Tauri bundles Claude and Codex integration assets as app resources.

### Tauri Configuration

`src-tauri/tauri.conf.json` defines product identity and the packaged main window.

The main window is borderless and transparent at 360x800px with a 320x200 minimum. A schema upgrade hides it and creates a transient 520x300 `migration` webview at runtime; packaged window configuration remains unchanged.

Bundle targets: macOS app bundle + DMG, Windows NSIS, Linux AppImage. The Linux `.deb` was dropped because Tauri's updater only self-updates AppImages, so deb installs were stranded on their installed version. The `bundle.linux.deb.desktopTemplate` (`desktop-template.desktop`) is deliberately retained even with no `.deb` shipped: the AppImage bundler builds its AppDir via the shared Debian data generator (`appimage`'s `linuxdeploy` calls `debian::generate_data`), so that template still drives the AppImage `.desktop` entry — do not remove it as "unused deb config." Auto-updater uses GitHub releases endpoint with minisign public key verification, and macOS update detection depends on shipping the signed `.app.tar.gz` updater bundle in addition to the DMG installer.

#### Development Identity

A development run claims `com.quilltoolkit.app.dev` so it cannot mutate the installed app's data. It shares the installed app's listener and provider contract — see [[backend#Backend#Data Paths#Development runtime isolation]] — so the two cannot run at the same time.

`src-tauri/tauri.dev.conf.json` overrides `identifier`, the main window's initial `focus` (`false`), and `build.beforeDevCommand` for automatic production handoff. `scripts/tauri.mjs` — the `npm run tauri` entry point — appends `--config src-tauri/tauri.dev.conf.json` when the subcommand is `dev` and the caller passed no `--config`/`-c` of their own. Every development identity repairs enabled provider integrations, including Pi, unless `QUILL_DEV_INTEGRATIONS=0` opts out. `build` and every other subcommand pass through untouched, so release output is byte-identical. The Tauri CLI hands the merged config to the build through `TAURI_CONFIG`, so `tauri::generate_context!()` embeds the dev identifier and the isolation survives `tauri dev --release` — `debug_assertions` deliberately plays no part.

`focus: false` keeps every Rust file-watch rebuild — a brand-new process, not a reload — from stealing OS focus while someone is mid-edit; the production window keeps Tauri's default (focused) since only `tauri.conf.json` ships. Tauri merges `--config` as an RFC 7396 JSON Merge Patch, which replaces arrays wholesale instead of merging them element-wise, so the dev window block restates every field from the release window rather than just adding `focus`.

The identifier is the single identity that Tauri's own per-app directories (log dir, window state), the `tauri-plugin-single-instance` D-Bus name / named mutex, and every Quill-owned data path derive from; see [[backend#Backend#Data Paths#Development path isolation]]. `scripts/tauri-dev-identity.test.mjs` pins the two identifiers, cross-checks that the dev window mirrors the release window in every field except `focus`, and pins the dev/build argument split.

#### Development Handoff

Linux and macOS dev sessions temporarily replace installed Quill and restore it when the Tauri CLI exits. The dev configuration activates the same handoff for npm and direct npx invocations.

`runHandoff` in `scripts/dev-handoff.mjs` builds web assets while production stays available, requests a native graceful quit, waits for the shared listeners to be released, then starts Vite. An atomic directory lease with a unique owner file prevents overlapping sessions across checkouts. PID plus process start time identifies the owning CLI and supervisor; stale leases cannot authorize killing another process.

Tauri 2.11.4 forcibly kills its before-dev hook tree on exit and Ctrl+C. `brokerSupervisor` in `scripts/dev-handoff.mjs` starts a detached supervisor through a short-lived broker, which exits before handoff begins. The original hook remains alive for CLI error reporting, while the reparented supervisor watches the CLI rather than each rebuilt Rust process. Frontend subprocesses have owned process groups for cleanup. A Rust rebuild does not restore production; CLI termination does.

`productionPlan` in `scripts/dev-handoff-platform.mjs` resolves Linux production through its single-instance D-Bus owner, verifies the tray belongs to that PID, and records its enabled Quit action plus actual AppImage path. An inactive install can launch through its desktop entry with `gio`. macOS matches the production bundle identifier, sends its native quit Apple event with `osascript`, and restores the bundle with `open -g`; Automation permission may be required. No forced production kill is used. Missing native quit support fails before stopping production. With no installed app, dev runs with an explicit no-restoration message. Windows retains the original frontend command and manual handoff.

On exit or partial startup failure, the supervisor stops its frontend group, waits for the shared ports, and relaunches production only if it is absent. A fatal frontend failure first interrupts the verified CLI and its current descendants so a still-running dev backend cannot block restoration. Production is never selected by that process-tree cleanup. Production drops inherited dev identity, data, port and loader overrides. Startup confirms production ownership and the main listener. Port-release timeout refuses to overlap another process and reports the failure; no forced kill attempts to hide it. Abrupt supervisor termination or machine shutdown cannot run restoration. Tests use fixture processes, never the user's live window; see [[dev-handoff-tests#Development Handoff Tests]].

## CI/CD Pipeline

GitHub Actions workflow (`.github/workflows/release.yml`) triggers on `v*` tags or manual dispatch.

Manual dispatch must select an existing `v*` tag. The `create-release` job rejects branch refs before checkout or draft creation, so version injection and packaging remain tag-only.

### Backend CI Gate

`.github/workflows/ci.yml` is the cross-platform Rust backend gate that also blocks release on failure.

It triggers on `pull_request`, `push` to `main`, and `workflow_call`, runs in `src-tauri` with `permissions: contents: read`, and pins Rust 1.95.0 plus the Cargo cache. Both Rust jobs install Node 24, run `npm ci`, and build `dist-web/` before their Rust commands, so embedded web assets are present. Linux also runs `npm test` with `@earendil-works/pi-coding-agent@1.11.0` on PATH so the [[pi-extension-tests#Pi Extension Test Specs#Real Pi session|isolated loader]] is mandatory in CI. The Linux job installs Tauri development packages, provisions uv, and runs `cargo test` through the locked MCP Python project so Rust/Python parity tests receive the packaged dependencies; it also enforces `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings`. The `macos-latest` job keeps `cargo check --all-targets` for AppKit-only code and runs the focused `runtime_backfill_` tests against bundled SQLite in the macOS filesystem/runtime environment before merge.

Because the base Tauri config enables `app.macOSPrivateApi`, the `tauri` dependency must keep the matching `macos-private-api` Cargo feature on every target; Tauri rejects config/feature drift before release.

`release.yml` calls it as a reusable workflow (`ci` job using `./.github/workflows/ci.yml`) and makes `create-release` `needs: ci`, so either a Linux gate failure or macOS compile failure blocks the entire build/sign/notarize/publish chain without duplicating release signing.

### Draft Release Pre-Creation

A `create-release` job validates the `v*` tag ref, then runs before all builds to create a single draft release. This prevents branch dispatches from creating releases and prevents parallel `tauri-action` instances from racing into separate drafts.

### Build Matrix

Five parallel builds (fail-fast disabled), all depending on `create-release` so `tauri-action` finds the existing draft.

`tauri-action` runs with `retryAttempts: 3` because its per-build `latest.json` uploads race on the shared release asset (tauri-action#1270); the publish job rebuilds that manifest deterministically regardless (see Release Publishing below).

Platforms: Linux x86_64 (Ubuntu 22.04, AppImage), Linux aarch64 (native `ubuntu-22.04-arm` runner, AppImage; the AppImage tooling cannot cross-build and the runner is free only for public repos), macOS Intel (x86_64), macOS ARM (aarch64), Windows (NSIS, runner pinned to `windows-2025`). Each installs Node.js 24 without an LTS-alias manifest lookup, trusts the runner system CA store for Node-based release clients, and installs the pinned Rust toolchain plus platform-specific system dependencies.

Linux builds then run `.github/scripts/strip-appimage-libs.sh` on the AppImage. The Tauri bundler's pinned linuxdeploy copies the build host's `libwayland-*`, `libxkbcommon`, `libxcb-{randr,render,shm}`, `libXau`, and `libXdmcp` into `usr/lib`, where AppRun loads them ahead of the system copies; on Mesa 25+ WebKitWebProcess then aborts with `EGL_BAD_PARAMETER` and the transparent window stays blank (tauri-apps/tauri#15976). That linuxdeploy predates `LINUXDEPLOY_EXCLUDED_LIBRARIES` and Tauri has no exclude option, so the script deletes those 10 libraries, repacks the squashfs payload behind the original type-2 runtime (offset read from the ELF section header table), rebuilds the single-file `.AppImage.tar.gz` updater bundle, re-signs both with `tauri signer sign`, and the job re-uploads all four assets with `--clobber` before `publish` assembles `latest.json`.

Unix free-space probes normalize `statvfs` counters to `u64` before multiplication because Apple exposes the fields with mixed integer widths; this keeps both macOS release targets compilable without changing overflow checks.

### Version Injection

Parses version from git tag (e.g., `v0.2.1` -> `0.2.1`) and updates `src-tauri/Cargo.toml` via sed before build.

Source builds retain the `0.0.0-injected-by-ci` sentinel. [[src-tauri/src/lib.rs#packaged_version_allows_updates]] disables their updater so newer local schema migrations cannot be replaced by an older published release; tag-injected builds keep normal version ordering.

`package.json` remains a frontend sentinel: Tauri package metadata comes from Cargo because `tauri.conf.json` omits `version`, while frontend crash reporting reads the tag from `VITE_APP_VERSION`. The release gate compares that tag and both Sentry identifiers directly with Cargo's injected version.

The Rust Sentry SDK prefixes Cargo's injected package version with `v`, matching `SENTRY_RELEASE`, `VITE_APP_VERSION`, and the GitHub tag on every release platform.

### macOS Code Signing

Imports APPLE_CERTIFICATE from secrets into a temporary build keychain and extracts CERT_ID for codesigning.

After build, submits DMG to Apple notary service (35-minute timeout), staples the notarization ticket, and re-uploads the notarized DMG to the release.

### Release Publishing

A third job (`publish`) waits for all builds, finds the draft release, and renames assets with platform labels (e.g., `Quill_0.3.1_macOS_amd64.dmg`).

It retries the draft lookup for API eventual consistency, then rebuilds `latest.json` from scratch and publishes the release. Because `tauri-action`'s parallel per-build `latest.json` uploads race on the single shared asset and silently drop platforms (this shipped v0.3.33 with no `linux-x86_64` entry, breaking the updater for Linux), the publish job is the manifest's single writer: after renaming assets it runs `.github/scripts/assemble-latest-json.sh`, which reads each platform's signed `*.sig` asset (distinct names never race) and emits the five base updater keys (`linux-x86_64`, `linux-aarch64`, `darwin-aarch64`, `darwin-x86_64`, `windows-x86_64`). The script fails the release if any base platform is missing, turning a silently broken manifest into a hard failure. The macOS build still verifies that `*.app.tar.gz` plus its `.sig` exist before continuing so the `darwin-*` signatures are present to assemble.

Asset URLs are constructed as `https://github.com/<repo>/releases/download/<tag>/<name>` rather than read from the draft's `browser_download_url`: the API reports draft assets under an ephemeral `untagged-<hash>` path that GitHub invalidates at publish time, which shipped v0.3.34 with dead updater URLs (Install silently no-oped; the manifest was hot-patched in place with corrected URLs).

### Required Secrets

`GITHUB_TOKEN`, `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `KEYCHAIN_PASSWORD`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`, `SENTRY_AUTH_TOKEN`.

### Sentry Source Map Upload

The Vite build uploads frontend source maps to the [[features#Crash Reporting]] Sentry project when `SENTRY_AUTH_TOKEN` is exported on the build step.

`vite.config.ts` reads `SENTRY_AUTH_TOKEN`, `SENTRY_ORG`, `SENTRY_PROJECT`, and `SENTRY_RELEASE` from `process.env` and instantiates `sentryVitePlugin` only when the token is set AND `NODE_ENV === "production"` (which Vite sets for `vite build`); dev runs and unconfigured CI jobs skip upload and map generation. Every release matrix leg receives the token because each runner builds its own frontend and cross-platform bundle equality is not assumed. The plugin injects deterministic debug IDs, uploads that leg's exact JavaScript and maps, then requests deletion of `dist/**/*.map`. Upload and injection failures propagate through its throwing error handler. `npm run build` finally runs `scripts/verify-sentry-output.mjs`, which rejects any remaining map (including a deletion error the plugin logs but swallows) or authenticated script without a debug ID before Tauri packaging starts. A second matrix-wide workflow assertion checks the final output.

All matrix plugins set `release.create`, `release.finalize`, and `release.setCommits` to false, so concurrent artifact uploads cannot race Sentry release management. The runtime event's release value can create the release on first use. The workflow's pre-build gate rejects missing auth or version drift; `SENTRY_RELEASE`, frontend `VITE_APP_VERSION`, and Rust's v-prefixed Cargo version all equal `github.ref_name`. [[crash-reporting-tests#Release matrix symbolication contract]] pins this matrix, plugin, and no-map contract without live Sentry credentials.

### Pages Workflow

`.github/workflows/pages.yml` deploys the marketing site to GitHub Pages using the official `actions/deploy-pages@v4` flow.

Triggers on `push` to `main` with a paths filter on `marketing-site/**` and the workflow file itself, plus `workflow_dispatch` for manual redeploys (useful when only screenshots change). Two-job split: `build` checks out the repo, runs `actions/configure-pages@v5`, and uploads `marketing-site/` verbatim via `actions/upload-pages-artifact@v3` (no build step — the site is plain static HTML/CSS/JS); `deploy` consumes the artifact and runs `actions/deploy-pages@v4` against the `github-pages` environment so the deployed URL surfaces in the Actions UI. Permissions follow the GitHub-recommended least-privilege template: `contents:read`, `pages:write`, `id-token:write`. The `pages` concurrency group is set to `cancel-in-progress: false` to match GitHub's recommendation that an in-flight Pages deploy not be killed mid-flight. Contract: `specs/001-marketing-site/contracts/pages-workflow.md`.

### Marketing Site

The marketing site is a static GitHub Pages deliverable that sells Quill through real product screenshots and stable anchored sections.

`marketing-site/index.html` owns the single-page content and public `#hero`, `#analytics`, `#models`, `#context`, `#search`, `#live`, `#brevity`, `#integrations`, and `#install` fragments. The original six remain the stable contract; the other three are additive. `marketing-site/styles.css` owns the Signal Theater visual system and whole-image spotlight rhythm, with self-hosted Space Grotesk and Geist. `marketing-site/motion.js` adds progressive `IntersectionObserver` reveals; reduced-motion and no-JavaScript clients keep readable content.

The stylesheet link includes a version query so palette changes are not masked by stale browser caches during local preview or GitHub Pages deploys.

The hero is product-led and two-column on desktop: problem-first copy and install/source actions sit beside the whole 480×800 marketing capture of the freely resizable Usage widget. Its trust line states local data, no Quill account, and opt-out scrubbed crash reports. Under 980px it collapses to one centered column. The current marketing composition spotlights Claude Code, Codex, and Pi; MiniMax remains supported in-product but is omitted from these screenshots and lead copy.

The narrative is Usage, Models, Context, Search, Live, Brevity, Integrations, then install/trust. Widget assets are 960×1600 retina captures displayed at 480px so session identities stay readable; Tools assets are 1920×1360. Every image is shown whole except `#live`, whose `.shot-band` clips the shared Usage frame to LIMITS. Copy states evidence gaps, provider scope, and crash-report opt-out.

The visual contract is documented in `marketing-site/README.md` and `specs/001-marketing-site/spec.md`; screenshot assets come from the isolated Docker workflow under [[infrastructure#Scripts#Screenshot Capture]].

## Release Process

`release.sh` automates version bumping, release note generation, and tagging.

### Commands

Available subcommands for the release script.

- `./release.sh [--ai auto|codex|claude] bump <major|minor|patch>` — Bump version, auto-select a release-notes CLI, create annotated git tag, and push to trigger CI
- `./release.sh [--ai auto|codex|claude] retag [version]` — Re-point existing tag to HEAD and optionally regenerate notes with the selected CLI
- `./release.sh latest` — Show current version

### AI Release Notes

Uses `codex` when installed, otherwise falls back to `claude`; `--ai claude` or `--ai codex` overrides the default selection.

The Codex path pins `gpt-5.5`, `model_reasoning_effort="xhigh"`, and `service_tier="fast"` in ephemeral non-interactive mode, forces `-C` to the git repo root, and leaves Claude on its existing inference path.

Codex writes its native execution stream directly to the terminal while `--output-last-message` captures only the final response in a temporary file for the release body. `release.sh` adds no spinner, filtering, panel renderer, polling loop, or duplicate log buffer.

Prompt instructs the model to focus on user-visible features only, omitting refactors, dependency updates, and CI changes. It opens with a short value summary, then uses only the non-empty Highlights, Improvements, Fixes, and Upgrade Notes sections.

## Code Quality

Linting, formatting, and pre-commit enforcement for both frontend and backend code.

### ESLint

Flat config format (v9+) in `eslint.config.js`. Base: `@eslint/js` recommended + `typescript-eslint` strict. Unused vars starting with `_` are allowed. Scope: `src/**/*.{ts,tsx}`. Max warnings: 0 (enforced by pre-commit).

### Pre-Commit Hooks

`.pre-commit-config.yaml` runs on every commit:

| Hook | Scope | Purpose |
| ------ | ------- | --------- |
| trailing-whitespace | All | Strip trailing spaces |
| end-of-file-fixer | All | Ensure newline at EOF |
| check-yaml, check-json | All | Syntax validation |
| check-merge-conflict | All | Detect unresolved conflicts |
| check-added-large-files | All | Flag files >500 KB |
| detect-private-key | All | Catch hardcoded secrets |
| shellcheck | `*.sh` | Shell script linting |
| cargo fmt | `src-tauri/**` | Rust formatting |
| clippy | `src-tauri/**` | Rust linting across all host targets (`-D warnings`) |
| eslint | `src/**/*.{ts,tsx}` | TypeScript linting |
| tsc --noEmit | `src/**/*.{ts,tsx}` | Type checking |

The `clippy` hook runs `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings` directly. Platform-gated code is linted by committers and CI on its matching host.

### Dead-Code Gate

`npm run knip` must report nothing — zero unused files, exports, types, and dependencies across `src/**/*.{ts,tsx}`.

Config lives in `knip.json`: project scope `src/**/*.{ts,tsx}`, `ignoreExportsUsedInFile` on (a symbol consumed only inside its own module is not "unused"), checks limited to files, dependencies, exports, and types. Enum members and duplicate exports are excluded because neither is a reliable deletion signal here.

The gate is absolute, not differential. The widget redesign temporarily carried a `knip-baseline.txt` recording pre-existing debt so the legacy teardown could prove it added no new unused surface; that debt is now gone and the baseline file with it. There is no allowlist to append to — a new report line means the code is dead and must be deleted or wired up.

Two categories of finding recur. A component that exports both `export function X` and `export default X` while every consumer imports the default: drop the named export, keeping the repo's `function X(...)` + `export default X` shape. An npm package whose Rust counterpart is what the app actually uses (`@tauri-apps/plugin-process` and `@tauri-apps/plugin-window-state` were both removed for this reason): drop the JS binding, keep the `src-tauri/Cargo.toml` crate.

## Scripts

Utility scripts for development, testing, and documentation tasks.

`npm test` runs `scripts/*.test.mjs` and `src-tauri/pi-integration/quill.test.mjs` with `--test-concurrency=1` because Vite-backed test files share process-external optimizer/HMR state (the `node_modules/.vite` cache directory and the default HMR port 24678), which concurrent test processes corrupt or contend over. Focused verification can invoke a test file directly with `node --test`.

### Screenshot Capture

`scripts/capture_screenshots_docker.sh` is the publishing entry point: it runs Quill's real React frontend in Browser Mock Mode inside a network-disabled Chromium container, then replaces canonical PNGs only after every capture succeeds.

`Dockerfile.screenshots` contains Node, Chromium, the frontend sources, and the existing mock fixtures. It does not build Rust, launch Tauri, create a database, mount the host display, or read personal state. Vite serves the same `src/main.tsx` entry used by the desktop webview; because the page is dev/non-Tauri, [[frontend#Frontend#Browser Mock Mode]] installs `@tauri-apps/api/mocks` underneath the normal `invoke()` call sites. Production bundles cannot enter this path.

`scripts/capture_browser_screenshots.mjs` launches Vite and headless Chromium, then drives the rendered app through Chrome DevTools Protocol. It sets 480×800 or 960×680 CSS viewports at DPR 2, clicks the real view/range/section/tab controls, types the Session Search query, selects a result, scrolls Context settings, and captures from the browser surface. `?screenshot=marketing` removes the dev badge and selects the Claude/Codex/Pi marketing fixture profile without adding screenshot-only branches to production behavior.

Output is `hero.png` plus its exact `live.png` copy, `models.png`, `analytics-context.png`, `sessions.png`, `settings.png`, and `brevity.png`. Usage is 6H with Model grouping and live Claude/Pi/Codex agent rows; Models is 7D; Context is 6H; Sessions has three provider hits plus selected context; Integrations excludes MiniMax; Brevity is on. Widget PNGs must be 960×1600 and Tools PNGs 1920×1360. The marketing fixture disables the retention watermark and uses a Pi-routed Claude model, so no pruning disclosure or Gemini identity enters the Usage shot.

The Node driver validates PNG headers, dimensions, and the hero/live identity before it exits. The shell wrapper creates the runtime container with `--network none`, copies output into a host temporary directory, checks all seven files again, and only then installs them under `marketing-site/assets/screenshots/`. The README and marketing site share those canonical files; no mirrors are maintained.

`scripts/take_screenshots.sh`, [[infrastructure#Scripts#Demo Launcher]], and [[infrastructure#Scripts#Dummy Data Seeder]] remain lower-level backend/Tauri debugging tools. They are not the marketing screenshot source because their low-level database fixtures can drift from the frontend's maintained Browser Mock Mode and host X11 automation can steal focus.

### Dummy Data Seeder

`scripts/populate_dummy_data.py` seeds deterministic sample data into a database initialized by Quill's current Rust migrations.

By default, checks that Quill is not running before modifying the personal DB, and creates a backup. Sandbox mode accepts isolated data, Claude, and Codex paths. Legacy Claude-only reruns replace regular generated targets but still refuse symlink/junction paths. Complete mode rejects production overlap, marks owned JSONLs, removes only marked prior files, refuses symlink/junction descendants and existing targets, and uses exclusive writes. It declares completion only when runtime discovery equals seeded canonical sources; after a post-core failure it attempts best-effort pending/incomplete recovery, warns if recovery fails, and preserves the original error. Windows source keys restore Rust's verbatim canonical path before UTF-16BE hex encoding. Fixtures include dynamic/unattributed chains and 1,001 generated IDs without a catalog. Full CLI surface in `specs/001-marketing-site/contracts/seeder-cli.md`.

Schema fidelity has one owner. [[src-tauri/src/lib.rs#initialize_database]] opens the requested `usage.db` through `Storage` and applies every production schema migration without starting Tauri or unrelated startup cleanup. The seeder never creates tables or writes `schema_version`; it only clears and inserts fixture data after initialization succeeds.

Reruns preserve migration authority. Legitimate older databases migrate before seeding, newer or inconsistent schemas fail instead of being destructively rebuilt, and the launcher's `--clean` remains the sandbox recovery path. Seeder-owned hourly rows and runtime state are cleared, while `rollup_meta` resets deterministically to pending with null bookmarks so the app rebuilds rollups from the new fixture evidence.

Complete model-fixture mode writes retained sources first: [[scripts/populate_dummy_data.py#populate_session_jsonls]] returns descriptors for Claude parent/subagent JSONLs, and [[scripts/populate_dummy_data.py#populate_codex_session_jsonls]] does the same for Codex root/child rollouts. [[scripts/populate_dummy_data.py#populate_model_analytics]] then re-discovers both configured roots, requires exact equality with those descriptors, hashes and stats the written bytes, derives each DB key through [[scripts/populate_dummy_data.py#canonical_model_source_key]], and persists source rows plus observations from the same record objects. It marks migration-28 backfill complete only after both inventories match, keeping seeded analytics replay-coherent with runtime JSONL discovery.

### Demo Launcher

`scripts/run_quill_demo.sh` (POSIX) launches a sandboxed Quill instance against dummy data without touching the maintainer's personal Quill state; the former PowerShell launcher was removed.

The launcher creates a stable per-user sandbox directory (`/tmp/quill-demo-$USER`), passes the selected Quill executable plus the same Claude and Codex directories to the seeder, then exports the source roots with `QUILL_DEMO_MODE=1`. Runtime discovery therefore reads the exact roots whose canonical sources populated SQLite; neither production session root is read. It also isolates data, runs with `--no-backup --quiet`, then executes that same Quill build. It additionally isolates `HOME` to `$SANDBOX/home` and passes it as `--home-dir`, because the app resolves its own context assets from the home directory rather than from the `QUILL_*` overrides; it launches under `dbus-run-session` when available so the demo owns a private session bus and therefore its own single-instance lock, and runs a bounded watcher that deletes `<home>/.claude/CLAUDE.md` once the app recreates it. See [[backend#Data Paths#Demo-mode path override]] and `specs/001-marketing-site/contracts/launcher-cli.md`.

### macOS Bootstrap

`scripts/mac.sh` bootstraps a macOS 14+ machine by installing Homebrew with the current official installer, then refreshing Homebrew metadata before installing or upgrading the moving `node` formula and `docker-desktop` cask.

The script exits early on non-macOS hosts and unsupported macOS releases so failures are explicit. It treats Docker as Docker Desktop on macOS because that installs the app/runtime rather than only the standalone `docker` client binary.

## MCP Verification Environment

MCP import verification for Claude and Codex removes inherited `PYTHONHOME`
and `PYTHONPATH`. This isolates `uv run ... python` from packaged-launcher
variables while preserving each provider's normal runtime environment.

## Shared Provider Config Contract

Claude, Codex, and Pi share one local server contract so every provider can be enabled independently without a silent missing-config install.

[[src-tauri/src/integrations/config_contract.rs#write_local_contract]] writes `~/.config/quill/config.json` with `url`, `context_url`, `hostname`, and `secret`, using the same `QUILL_PORT` and `QUILL_CONTEXT_PORT` resolution as [[src-tauri/src/server.rs#start_server]]. Local repair refreshes all owned fields, preserves unknown fields, and leaves deliberate remote URLs untouched. The file is mode `0600` on Unix.

Every Claude, Codex, and Pi enable path calls the shared writer. Pi includes the file in its snapshot transaction and semantic verification, so a Pi-only enable is complete and startup repair heals local port, hostname, or secret drift. [[src-tauri/src/integrations/manager.rs#should_remove_shared_config]] keeps the file until the last enabled Claude, Codex, or Pi provider is disabled; service-only providers do not extend its lifetime.

## Claude Integration Deployment

Claude integration lives directly in [[src-tauri/src/claude_setup.rs]] —
detection plus manifest-aware install/uninstall — while startup orchestration
remains in [[src-tauri/src/integrations/manager.rs]]. The former
`integrations/claude.rs` adapter shim was deleted; callers use `claude_setup`
directly.

[[src-tauri/src/claude_setup.rs#ClaudePaths]] resolves a non-empty `CLAUDE_CONFIG_DIR` as Claude's user directory. Without the variable it uses `~/.claude` and legacy `~/.claude.json`; with it, settings, commands, instructions, hooks, and `.claude.json` all live inside that directory. A versioned state file pins the selected paths so repair and uninstall do not follow a later environment change. Before state exists, a detected legacy Quill install at the default paths wins over a new override so it can be repaired or removed safely.

[[src-tauri/src/claude_setup.rs#preflight_configuration]] parses `settings.json`, its nested hook shape, `.claude.json`, and `mcpServers` before deployment or uninstall mutates anything. Malformed or structurally incompatible JSON returns an error without backup-and-replace behavior. The transaction then snapshots both provider files plus Quill's ownership state.

First install records whether `mcpServers.quill` existed and, if so, its exact prior JSON value. Quill replaces only that key while enabled; [[src-tauri/src/claude_setup.rs#restore_quill_mcp]] restores the captured value on uninstall or removes the key when it was absent, preserving every unrelated MCP server and root metadata field.

### Deployed Assets

Files and directories created during first-launch auto-deployment.

| Target | Content |
| -------- | --------- |
| `~/.config/quill/scripts/` | Base CJS hook scripts for token reporting, session sync, and qbuild edit guarding. `observe.cjs` is added when activity tracking is enabled (default on). Context routing is added when context preservation is enabled, plus `context-telemetry.cjs` when context telemetry is also on (default on, gated on context preservation) |
| `~/.config/quill/mcp/` | Python MCP server for session querying; working-context tools only when context preservation is enabled |
| `<Claude config>/commands/` | Custom CLI commands; `<Claude config>` is `CLAUDE_CONFIG_DIR` or `~/.claude` |
| `<Claude config>/settings.json` | Hook registrations marked with advisory `_source: "quill-setup"` or `quill-context-preservation` metadata |
| `<Claude config>/.claude.json` | MCP server registration when `CLAUDE_CONFIG_DIR` is set; the default installation keeps Claude's legacy `~/.claude.json` location |
| `<Claude config>/CLAUDE.md` | Quill MCP usage instructions injected as one exact managed block between `<!-- quill-managed:claude:start -->` / `<!-- quill-managed:claude:end -->` markers. The base template drops the working-context pointer when context preservation is off |
| `~/.config/quill/claude/integration-state.json` | Mode-`0600` path and ownership state plus the captured prior `mcpServers.quill` value |

Managed CJS files are data files, not executables. Hook entries use Claude's exec form with an absolute Node executable in `command` and the absolute script path in `args`; qbuild receives the resolved Git executable as a second arg. Setup requires Node.js 18+ and Git before mutation. The ownership state is mode `0600` on Unix.

Deployment stamps hash the bundled managed assets and enabled features. Any changed managed asset makes an installation stale; the next [[src-tauri/src/integrations/manager.rs#repair_provider]] reinstalls it and refreshes the stamp without a version bump.

[[src-tauri/src/claude_setup.rs#remove_matching_hook_handlers]] removes only exact Quill command handlers from each matcher group's nested `hooks` array. Third-party siblings, matchers, and unknown group metadata survive; only groups and event keys emptied by owned removal are pruned. Ownership uses exact exec-form command/args identities plus explicit retired shell-form paths, never a serialized-group substring. `_source` remains advisory because Claude may discard unknown fields.

[[src-tauri/src/claude_setup.rs#verify_hook_settings]] requires one exact copy of every expected group and the exact total number of managed handlers, including command, args, matcher, and timeout. Verification also requires the expected MCP object, one current instruction block, complete ownership state, and feature-consistent asset presence before commit.

### Hook Event Matrix

Claude hook coverage is explicit and limited to events that drive Quill behavior.

| Gate | Event / matcher | Handlers and timeout |
| ------ | ----------------- | ---------------------- |
| Always | `PreToolUse` / `Edit\|Write\|NotebookEdit` | `qbuild-guard.cjs` (5s) |
| Always | `Stop` / all | `report-tokens.cjs` (5s), `session-sync.cjs` (10s) |
| Always | `StopFailure` / all | `session-sync.cjs` (10s) |
| Always | `SessionEnd` / all | `session-sync.cjs` (10s) |
| Activity tracking | `Stop`, `StopFailure`, `SessionEnd` / all | `observe.cjs` (3s) |
| Context preservation | `PreToolUse` / `*` | `context-router.cjs` (5s) |

`observe.cjs` handles only the terminal events `Stop`, `StopFailure`, and `SessionEnd`, posting each to `/api/v1/hooks/observed`; no tool-use observer hooks are registered. `src-tauri/claude-integration/scripts/qbuild-guard.cjs` accepts both `file_path` and `notebook_path`, resolves the nearest existing ancestor for new targets, and checks lexical plus canonical containment so `..` and symlink paths cannot escape the main-checkout guard.

`session-sync.cjs` runs only on `Stop`, `StopFailure`, and `SessionEnd`. Its `SyncBudget` caps one hook run at 8 seconds and 18 HTTP attempts: enough to isolate a poisoned first row in a 500-row chunk, acknowledge its valid siblings, and begin another chunk. Remote sync sends successive ≤500-message chunks without splitting a normal user/assistant pair. It checkpoints only contiguous accepted or deliberately dropped segments; retryable and envelope-level failures leave the cursor at its prior acknowledged prefix.

Startup repair in [[src-tauri/src/integrations/manager.rs#repair_provider]] reads the complete `IntegrationFeatures` set and reinstalls every enabled provider with that matrix.

After provider repair, startup runs the one-way retired-session-context cleanup. It first removes old capture handlers from Claude and Codex config, using Quill script-directory ownership so foreign siblings and metadata survive; the Codex no-CLI fallback remaps opaque `hooks.state` entries by source and position. Only after both provider configs are safe does [[src-tauri/src/integrations/retirement.rs#purge_continuity_artifacts_at]] remove the two installed capture scripts, the retired context subtree, two retired tables from an existing context database, and five retired analytics event types. The pass is idempotent, never creates a missing database, and never vacuums unrelated working-context data.

## Codex Integration Deployment

Codex integration lives in [[src-tauri/src/integrations/codex.rs]] and deploys provider-specific assets under `~/.config/quill/codex/` plus Quill-managed entries in the user's Codex home.

### Deployed Assets

Files and config entries created when the Codex provider is enabled.

Deployment is allowlisted to token and sync scripts by default, plus the shared `lib.cjs` helper (config load, local-only guard, and timeout-bounded HTTP POST) they and `hook-observe.cjs` require. `hook-observe.cjs` is added when activity tracking is enabled. Context routing is deployed only when context preservation is enabled, with `context-telemetry.cjs` further gated on the context telemetry flag. The Claude-only `qbuild-guard.sh` is never copied into Codex assets.

| Target | Content |
| -------- | --------- |
| `~/.config/quill/codex/scripts/` | Base hook scripts for token reporting and session sync. `hook-observe.cjs` is added when activity tracking is enabled (default on) and ships hook-fire telemetry for the Now-tab Hooks breakdown via `POST /api/v1/hooks/observed`. Context routing is added when context preservation is enabled, plus `context-telemetry.cjs` when context telemetry is also on |
| `~/.config/quill/codex/mcp/` | Python MCP server copied from the bundled Quill MCP assets; working-context tools only when context preservation is enabled |
| `~/.config/quill/codex/templates/` | Managed AGENTS template block |
| `<Codex home>/config.toml` | `features.hooks = true`, inline `[[hooks.*]]` Quill hook registrations, reconciled Codex `hooks.state` trust hashes, and Quill MCP environment values. Codex home is non-empty `$CODEX_HOME` when set, otherwise `~/.codex` |
| `<Codex home>/AGENTS.md` | Managed Quill session-history guidance block. Kept slightly richer than Claude's by naming key working-context tools because Codex is not guaranteed to surface MCP server `instructions`; the `agents-md-section-base.md` variant (context preservation off) carries only the `search_history` route and the raw-JSONL prohibition |
| `~/.config/quill/codex/integration-state.json` | Versioned uninstall state: selected Codex home, prior `features.hooks` value, whether `mcp_servers.quill` pre-existed, and prior Quill MCP environment values |

Codex install and uninstall remove only Quill-owned `hooks.json` and inline-TOML commands; non-Quill hooks survive. Config mutation uses `toml_edit` table semantics, so standard, dotted, and inline-table spellings resolve to one logical key instead of producing duplicates. First install records the user's prior `features.hooks` and Quill MCP environment values. Uninstall restores those values, removes values that were previously absent, and removes the whole MCP entry only when Quill created it. Ownership of `mcp_servers.quill` is judged structurally by [[src-tauri/src/integrations/codex.rs#mcp_entry_is_quill_owned]]: an entry whose `command` or `args` point into `~/.config/quill/codex/mcp` is Quill's, matching how `command_uses_quill_script_directory` claims hooks. Marker comments cannot carry that judgement because Quill strips them from every config it writes, so an install running without `integration-state.json` — a lost file, or an install wedged before the state write — would otherwise adopt Quill's own entry as user-owned and leave it registered against a directory uninstall deletes. Provider scripts use bounded HTTP waits so a slow widget cannot hold Codex hooks open until the host kills them.

Codex installs SessionStart, UserPromptSubmit, and Stop hooks unconditionally; the unconditional SessionStart group uses no matcher so it covers every session start. When context preservation is enabled, Codex also installs the PreToolUse routing hook. When activity tracking is enabled, the installer additionally registers `hook-observe.cjs` without a matcher on eight observed Codex hook events (`PreToolUse`, `PermissionRequest`, `PostToolUse`, `PreCompact`, `PostCompact`, `UserPromptSubmit`, `SessionEnd`, `Stop`). Stop supplies prompt turn-end timing and SessionEnd remains fallback; [[data-flow#Data Flow#Live Session Tracker|rollout transcripts]] remain authoritative for positive state. Other lifecycle events stay unregistered, while `CODEX_HOOK_EVENTS` still lists all eleven so repair and uninstall prune older registrations.

Codex has shipped hooks default-enabled since Codex 0.124.0, but Quill sets semantic `features.hooks = true` while its managed hooks are installed and restores the prior explicit value or absence on uninstall. The deployed `.cjs` bridges resolve a stable session id through a `session_id || conversation_id || id` fallback chain (`hook-observe.cjs` falls back further to `""`; `session-sync.cjs` still requires both an id and a `transcript_path` before it syncs). `hook-observe.cjs` forwards optional `agent_id` attribution when Codex supplies it and sends `hook_matcher: null` because Codex command-hook stdin does not expose the configured matcher.

The installer calls Codex `hooks/list` before and after hook mutation. It remaps opaque third-party `hooks.state` records by source, event, current hash, and duplicate order; removes stale Quill state; then writes each live Quill key with Codex's returned hash. Verification parses the resulting TOML and requires the exact expected Quill handlers to be enabled and trusted in a fresh `hooks/list` response.

Initial install honors a non-empty `$CODEX_HOME` and otherwise uses `~/.codex`; an empty value or a path occupied by a non-directory is rejected. The selected home is persisted in `integration-state.json`, so reinstall, verification, and uninstall keep targeting the original configuration even if the environment later changes. Legacy installs without state uninstall from `~/.codex`. Every spawned app-server receives the selected home through `CODEX_HOME`.

Quill resolves the Codex CLI before running provider checks or `codex app-server`, then augments the child process `PATH` with launcher and symlink-target directories so Homebrew and npm installs work from macOS app launches with stripped inherited environments.

### App-Server Request Contract

[[src-tauri/src/integrations/codex.rs#run_app_server_request]] is the single one-shot `codex app-server` path. Hook registration and usage polling differ in feature, identity, `CODEX_HOME`, provider isolation, and deadline.

Hook discovery selects the built-in `ollama` provider through a process-only config override. This prevents `hooks/list` from refreshing unrelated model-provider auth without changing the user's `model_provider`, `model_providers`, bearer token, base URL, or auth settings. Usage polling applies no provider override because `account/rateLimits/read` needs the configured OpenAI account; spending a banked reset through `account/rateLimitResetCredit/consume` follows the same rule and deadline.

Each call spawns the CLI, sends `initialize`, `initialized`, and one request at id 2, then reads stdout until that id answers or the caller's deadline expires. Hook work uses ten seconds because it runs at startup holding the process-wide mutation guard; usage polling uses thirty because the child round-trips to the ChatGPT backend.

Teardown is the load-bearing part. The `codex` entry point is typically an npm wrapper that re-execs the platform binary as a grandchild, so signalling only the direct child orphans a process that still holds the stdout pipe open. [[src-tauri/src/integrations/codex.rs#ReapedChild#spawn]] therefore puts the child in its own process group and [[src-tauri/src/integrations/codex.rs#ReapedChild#terminate]] signals that group before reaping — signalling first, because `wait` frees the pid for reuse.

The reader thread is deliberately never joined. Group termination closes the pipe, so it ends on its own; the only case a join would cover is a child that escaped the group, and that is precisely the case where joining blocks the caller — and the mutation guard it holds — instead of returning the timeout already computed. A leaked reader is bounded; a wedged startup repair silently freezes every later provider mutation.

Process groups are a `#[cfg(unix)]` mechanism. Windows is not a supported target, and the unconditional deadline plus non-blocking teardown keep the failure there bounded to a leaked child rather than a wedge.

## Pi Integration Deployment

[[src-tauri/src/integrations/pi.rs]] owns Pi detection, extension deployment, managed instructions, transactional removal, and startup repair.

Pi must resolve through the shared login-shell, launcher, and symlink-aware PATH logic and report version 0.84.0 or newer. A resolved CLI with old or unparseable output, invalid persisted paths, or a non-writable extensions directory produces an error status with `last_error`; saved status merging preserves that fresh failure.

Both the version probe and async OAuth token export use the host-command environment described in [[infrastructure#Infrastructure#Provider CLI Detection]]. Linux AppImage library overrides cannot leak into Pi's Node runtime; Quill's own bundled-library environment remains unchanged.

The selected `$PI_CODING_AGENT_DIR` and `$PI_CODING_AGENT_SESSION_DIR`, or their `~/.pi/agent` defaults, are captured in `~/.config/quill/pi/integration-state.json` with the detected Pi version. Later repair and removal use those persisted paths even if the environment changes.

Installation copies the bundled `quill.ts` to `<Pi config>/extensions/quill.ts` and maintains one Quill block in `<Pi config>/AGENTS.md`. Only the known `quill.ts` path with the exact managed header is eligible for replacement or removal. Sibling files, even those quoting a marker, are never scanned or deleted. Invalid saved state stops removal instead of switching profiles. Shared instruction symlinks are resolved to regular files and unrelated bytes are preserved. Disable removes the managed block, extension and deployment artifacts, gates ingestion, and leaves indexed sessions, analytics and any old spool files alone.

Pi uses [[src-tauri/src/integrations/deploy.rs#FileSnapshots]] as a configuration-only transaction over individual files, including the shared provider contract. The same transaction snapshots and restores context-listener and lifecycle-ingestion settings, so config, database gates, deployed bytes, instruction/state files, and stamp roll back together. It never stages or renames the extensions directory, so sibling extensions cannot enter Quill's backup. The global mutation guard invokes Pi recovery before every provider mutation. Failed rollback blocks shared writes. Once recovery succeeds, unreadable Pi state or an unsafe extension path closes both Pi gates and reports a Pi setup error without blocking other providers.

On startup and rescan, [[src-tauri/src/integrations/pi.rs#retire_obsolete_files]] removes the retired `pi-extension.log` and old `context/markers/pi-<session>/tainted.json` files matching the previous writer's path-list format. It skips links and unrelated files and removes only empty marker directories. This runs again because an open Pi process can recreate markers until `/reload`.

Startup repair takes the same fast path as Codex: a deployment is current only when its bundled-source stamp matches and semantic verification passes. An old stamp therefore triggers the idempotent install path and replaces the owned extension with current bundled bytes without user action. Verification checks exact extension bytes, payload ownership, the current AGENTS block, four-field integration state, and local shared config. Tauri bundles only `pi-integration/quill.ts` and `pi-integration/agents-md-section.md`, and [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Packaged Assets]] pins that resource input.

Quill is the only Pi extension installer and lifecycle owner. It repairs and removes only its marked managed file. Protocol 2 remains the lifecycle wire boundary, while non-empty reporter/build/capability metadata is descriptive and older protocol-2 providers remain accepted across desktop upgrades.

### Extension Tools and Telemetry

The single-file Pi extension is Pi's production tracking reporter and exposes Quill's local history and working-context APIs.

Install renders `context_preservation`, `activity_tracking`, and `context_telemetry` into the owned payload and deployment stamp. [[src-tauri/src/integrations/pi.rs#features_declaration]] locates the payload's `const FEATURES` declaration by its bounds rather than by exact bytes, and rendering always emits the one-line form. The payload is formatter-owned, so an exact-byte marker made install fail closed on a pure reformat and silently strand the previously deployed extension. Root sessions always register `quill_search_history`. Preservation adds `quill_execute`, `quill_fetch_and_index`, `quill_search_context`, `quill_get_context_source` and selective routing. The managed instruction block follows the same gate. It directs plain public text to Quill first and points subsequent reads at the returned source reference. `PI_SUBAGENT_CHILD=1` registers tracking only. The protocol fixture generator lives in `src-tauri/pi-integration/protocol-v2-fixture.mjs` outside the shipped extension.

On shared global `AGENTS.md` files, [[src-tauri/pi-integration/quill.ts#filterSharedInstructions]] removes paired Claude and Codex blocks from Pi's root prompt in memory. It recognizes both the original Pi marker and `start:appended`, which owns the separator newline added during installation. Ambiguous or unpaired blocks stay intact. Filtering never edits the shared file.

Persistent session start resolves lineage from one bounded parent-header read, appends compact `quill-tracking` lifecycle/direct-lineage data through Pi, then sends the same event UUID in a protocol-v2 envelope to `/api/v1/pi/track`. Pi buffers pre-assistant entries until the native session JSONL flushes. A missing session file means intentional no-session mode: no tracking entry, request, spool, or log. Notify still defers until the named transcript exists.

Every lifecycle and telemetry request uses the shared 1500 ms timeout. Timeout, `429`, and `503` retry once; `401` reloads config once; `409 unknown_session` reannounces the last persisted start once before one lifecycle replay. The folded sweep recovers local sessions, so no 30-second lifecycle reannounce runs. Hot handlers defer work and never await requests; only shutdown awaits its bounded lifecycle send. Process-instance identity and lifecycle sequence survive extension reload inside one Pi process.

Besides lifecycle, the extension appends persisted-only `tool_span`/`thinking_span` receipts described in [[data-flow#Session Indexing Pipeline#Pi Span Receipts]]; they are never sent live.

Tracking failure never creates a second journal. Pi's own session file is the durable local lifecycle/lineage source, while `pi_session_lifecycle` and `pi_event_receipts` remain for remote-host lifecycle, ordering, idempotency, and transactional lineage that local disk folding cannot supply. Expected transport and contained protocol-delivery failures are silent unless `QUILL_DEBUG` is set. Invalid config creates no artifact and prints one notice before remaining inert.

[[src-tauri/pi-integration/quill.ts#routeToolCall]] redirects plain public text requests and simple stdout dumps only when both Quill fetch and search are active. A failed, non-cancelled public text fetch permits one native retry. The extension keeps the last 32 distinct failure hashes keyed by session and URL, ignoring only the fragment. Success clears the matching retry. A text batch consumes all matching retries together or none; a blocked batch identifies which URLs to index and which to retry separately. Malformed path escapes, specialized fetches and later file reads pass through. Routing telemetry contains no URL or shell rewrite. Turning preservation off omits the router after `/reload`.

Tool requests use the main local URL for session history and the separate context origin for `/api/v1/context/*`. Both require exact loopback hostnames. Each tool carries its own time budget: `quill_execute` waits the requested `timeout_ms` (default 30 s, capped at the 120 s schema maximum) plus a 5 s reaping margin, `quill_fetch_and_index` waits 35 s to cover the server's 30 s remote hop, and history plus local context reads get a 10 s tool budget (FTS over a large store outgrew the 1500 ms lifecycle budget, which telemetry keeps); Pi's own abort signal is joined to every budget so cancellation stays immediate. A tool failure names its cause in bounded text under the one `quill_unavailable` error type: the time budget, the context-preservation gate on `403`, the server's own `error` reason on any other non-2xx that carries one (whitespace-collapsed and capped at 300 characters, so an upstream `404 Not Found` on a guessed URL reads as a rejection to correct rather than a dead Quill), or an unreachable Quill when no reason is available. History requests select the server's compact view and re-compact older oversized responses under the same 32 KiB ceiling. Every successful tool keeps its payload only in text content and returns `{ ok: true }` details so Pi does not persist a duplicate copy. Hook telemetry uses tool-execution start/end as its sole `PreToolUse`/`PostToolUse` pair, root settlement as `Stop`, and configured-child agent boundaries exclusively as `SubagentStart`/`SubagentStop`. Hook and routing requests carry lifecycle identity metadata; non-2xx and unavailable-server failures never change Pi behavior and log only under `QUILL_DEBUG`. Context telemetry remains dependent on context preservation and posts Pi routing events with all routing token estimates set to zero.

The file transaction sets `context_http.enabled` only for a deployed Pi extension with preservation on. Removal clears it. Recovery derives it from the restored extension. [[src-tauri/src/server.rs#sync_context_listener]] serializes listener changes with the saved preference, including startup repair and live settings updates. [[pi-extension-tests]] and [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Context HTTP Setting]] pin these boundaries.

## Provider CLI Detection

Claude, Codex, and Pi CLI detection runs through [[src-tauri/src/config.rs#resolve_command_path]] with an invalidatable login-shell PATH cache so the integrations menu's "Rescan PATH" action can pick up new installs without restarting Quill.

Detection layers a login-shell `command -v` lookup with a static fallback list and dynamic per-package-manager prefix queries. The cache lives in an `RwLock` and is cleared via [[src-tauri/src/config.rs#refresh_shell_path]] when the UI calls [[src-tauri/src/integrations/manager.rs#force_rescan]].

The static fallback list covers per-user package managers that frequently aren't in the login-shell PATH because users add them only to interactive shell config (`~/.zshrc`, `~/.bashrc`) which `zsh -lc` does not source: `~/.bun/bin`, `~/.cargo/bin`, `~/.deno/bin`, `~/.volta/bin`, `~/.local/bin`, `~/.local/share/pnpm`, `~/.npm-global/bin`, `~/n/bin`, `~/.yarn/bin`, `~/.config/yarn/global/node_modules/.bin`, `~/.nix-profile/bin`, `~/.asdf/shims`, `~/.nodenv/shims`, `~/.local/share/mise/shims`, plus Anthropic's `claude migrate-installer` target `~/.claude/local/{,node_modules/.bin/}` and the symmetric `~/.codex/local/{,bin/}`. macOS additionally checks `~/Library/pnpm` (the macOS pnpm default), `/opt/homebrew/bin`, `/usr/local/bin`, and `/opt/local/bin` (MacPorts); Linux additionally checks `/usr/local/bin`, `/home/linuxbrew/.linuxbrew/bin`, `/opt/homebrew/bin`, `/snap/bin`, `/run/current-system/sw/bin` (NixOS system profile), and `/nix/var/nix/profiles/default/bin` (multi-user Nix).

Version-managed Node installers can't be matched by a single static path, so [[src-tauri/src/config.rs#versioned_node_bin_candidates]] walks `~/.nvm/versions/node/*/bin/` (NVM), `~/.local/share/fnm/node-versions/*/installation/bin/` (fnm), and `~/.nodenv/versions/*/bin/` (nodenv) at detection time and emits one candidate per installed version. Without this, version-manager users get a false N/A because their init scripts only run from `~/.zshrc`/`~/.bashrc`.

Windows is not covered: detection assumes a Unix shell (`bash -lc`/`zsh -lc`) and POSIX file extensions, so on Windows the login-shell lookup returns nothing and the static-path checks miss `.exe`/`.cmd`/`.ps1` shims. Provider CLI integration on Windows is intentionally unsupported until the architecture grows a Windows-native code path.

After the static list, `resolve_command_path_with_attempts` queries `npm config get prefix`, `bun pm bin -g`, and `yarn global bin` through the login shell to pick up custom global-install prefixes. Results are cached and invalidated alongside the shell PATH. Returned bin dirs are validated against a trusted-roots allow-list (`$HOME`, `/usr`, `/opt`, `/Library`, `/snap`, `/nix`, `/run/current-system`, Linuxbrew, flatpak); a malicious npm/bun config that points the prefix elsewhere is dropped before Quill could later execute the binary as a trusted CLI. Failed detections record every path inspected on `ProviderStatus.lastDetectionAttempts` (omitted from JSON when empty) with the user's home directory redacted to `~/...` so the persisted/emitted blob does not leak the local username; the integrations menu's per-row diagnostic tooltip renders the redacted paths as inline `<code>` so they read distinctly from the surrounding prose.

Claude and Codex detection share [[src-tauri/src/config.rs#detect_provider_cli]]. Pi uses the same resolver and `path_for_resolved_command` augmentation but parses the returned version to enforce its 0.84.0 floor.

Host commands use [[src-tauri/src/config.rs#external_command]]. On Linux with `APPIMAGE` set, it removes `LD_LIBRARY_PATH` from the child only: bundled libraries can be incompatible with host Node, so inheriting the AppImage override can break even `pi --version`. This covers login-shell and package-manager lookup, provider probes and authentication, Codex app-server, MCP verification, Claude inference, and host utilities. Tokio commands retain the same environment through conversion from the standard command; sandbox wrappers replay its removals. Ordinary launches preserve the caller's library path. Quill's environment and updater relaunch remain untouched; context execution already clears its environment independently. [[provider-cli-tests]] pins the child boundary.

## Shared Outbound HTTP Client

[[src-tauri/src/config.rs#http_client]] is the single `reqwest::Client` instance shared by every outbound HTTP call the app makes: live usage polling against the Anthropic OAuth, ChatGPT WHAM, Google per-user-quota, and MiniMax coding-plan APIs in [[src-tauri/src/fetcher.rs]], and GitHub release lookups in [[src-tauri/src/releases.rs]].

Direct Claude limit-reset claims in [[src-tauri/src/fetcher.rs#claim_claude_reset]] use the same client for their profile read and claim, so a dead network fails them on the same deadlines.

The client is built with `connect_timeout(5s)` and `timeout(15s)`. Without these explicit timeouts `reqwest::Client::new()` has no upper bound on connect time and can block the `tokio` runtime indefinitely on a dead network or captive portal (see seanmonstar/reqwest#1256). The 5-second connect timeout is also the signal the poller uses to enter offline cooldown — see [[features#Features#Live Usage View]] and [[src-tauri/src/lib.rs#compute_network_backoff]].

The client is lazily initialized in a `OnceLock`, so the timeout configuration applies process-wide on first use and is reused across every poll.

## Dependencies

Key runtime and dev dependencies for both frontend and backend.

### Frontend Runtime

React 19, React DOM, Tauri API v2, Sentry React 10, DOMPurify 3.4, and Marked 18.

Recharts was removed with the widget redesign — all visualization is the internal SVG kit. The process JS binding and Rust plugin were removed together; the window-state and updater JS bindings are gone while their Rust plugins remain.

### Frontend Dev

TypeScript 5.9, Vite 6.0, ESLint 9.39, @vitejs/plugin-react.

### Backend

Rust crate dependencies grouped by role. Full list in `src-tauri/Cargo.toml`.

**Core runtime**: Tauri 2, Axum 0.8, Tokio 1, rusqlite 0.31 (bundled), Tantivy 0.25, and reqwest 0.13.

**Tauri plugins**: tauri-plugin-dialog 2, tauri-plugin-single-instance 2, tauri-plugin-window-state 2, tauri-plugin-updater 2, tauri-plugin-log 2, tauri-plugin-opener 2, tauri-plugin-clipboard-manager 2. The last two keep their JS bindings (`@tauri-apps/plugin-opener`, `@tauri-apps/plugin-clipboard-manager`) because the frontend is what initiates opening a URL or copying a value — see [[architecture#Architecture#Communication Layers#External Link Opening]].

`@tauri-apps/api` and `@tauri-apps/cli` are pinned to their minor (`~2.11.x`) rather than carried on a caret. Tauri refuses to start when the npm API and the Rust crate differ on major/minor, so a caret range is a trap: any unrelated `npm install` can resolve the API forward while `Cargo.lock` stays put, and the next `tauri dev` fails with a version-mismatch error that names no cause. Installing `tauri-plugin-opener`'s JS binding — which requires `@tauri-apps/api ^2.11.0` — did exactly that against a 2.10.3 crate. The three move together deliberately: bump the crate with `cargo update -p tauri --precise`, then the two npm pins to match.

**Utilities**: serde/serde_json, chrono, base64, sha2, similar 2, regex, walkdir, dirs, nix (unix only), sentry 0.34 (default-features off, with `backtrace`/`contexts`/`panic`/`reqwest`/`rustls`) for the [[features#Crash Reporting]] backend half. auto-launch 0.6 writes the login autostart entry for [[features#Features#Start on Boot]].

**Dev-only**: serial_test 3 — used by [[src-tauri/src/data_paths.rs]] tests to serialize global env-var mutation across the three behavioral cases for each resolver (data dir, Claude projects dir, Codex sessions dir) so concurrent test threads don't race.

**macOS-only**: objc2-app-kit 0.3, objc2-foundation 0.3, block2 0.6 — used by [[src-tauri/src/tray_keepalive.rs]] for the workaround that rebuilds the tray after sleep/wake and screen-parameter changes.
