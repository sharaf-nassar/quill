# Frontend

The React 19 frontend is a multi-window Tauri application with custom hooks for IPC data fetching, an internal SVG kit for visualization, and pure CSS for styling.

## Entry Point

[[src/main.tsx]] routes to window-specific components based on the `?view=` URL parameter.

Before mounting any storage-dependent route, `StartupGate` reads `get_startup_status` and subscribes to `startup-status`. `ready` mounts the normal routed view; `starting`, `migrating`, and `error` render [[src/components/MigrationView.tsx#MigrationView]] instead, so hooks cannot issue storage IPC while a schema migration is still running. Once the event stream has delivered a value, an older point-read snapshot is ignored; `ready` is terminal for that webview. The `migration` label renders nothing after `ready` while Rust closes it, so it cannot briefly mount widget hooks. Reaching `ready` also re-reads the crash-reporting preference because the module-scope privacy-first read may have run while storage was unavailable.

One root Suspense boundary wraps whichever routed view mounts, and [[src/components/RootErrorBoundary.tsx#RootErrorBoundary]] wraps that in turn. Suspense answers pending, never rejected: with nothing catching, React unmounts the whole tree, so a failed lazy chunk painted a window with the page background and nothing else — no message, no route, nothing to act on. A dev server re-optimizing after a new dependency is enough to cause it. The boundary reports the error text and offers the reload that fixes the common case, because a blank window is never an acceptable failure state.

The sibling dev-only failure — the window renders but every stylesheet rule is silently gone because a Vite restart's re-optimization raced the window's module graph — is covered by a stylesheet watchdog in [[src/main.tsx]]: shortly after startup and after any later change to `<head>`, an empty computed `--surface` token triggers one self-reload. The later check covers Vite pruning a duplicate CSS module, which removes the shared `<style>` with no reload. The reload is latched through `sessionStorage` so a genuinely broken stylesheet cannot loop, and cleared on success so a later drop heals again. `import.meta.env.DEV` keeps it out of production builds. See `docs/solutions/environment/second-vite-server-strips-dev-css.md`.
 Zoom persistence is stored in localStorage from the explicit `?view=` value (`quill-zoom-{view}`) and supports Ctrl+/-, Ctrl+0 with a 0.5-2.0x range via Tauri's native webview zoom API, falling back to CSS `zoom` only outside Tauri; a production migration webview derived only from its label therefore shares the `quill-zoom-main` key. Ctrl+F is blocked to prevent the webview's native find-in-page (no search UI exists). A `ToastProvider` context wraps all views for notifications, [[src/hooks/useIntegrations.ts]] gates provider-dependent secondary windows when no provider is enabled, and [[src/windows/SessionsWindowView.tsx]] refreshes the session index on demand before loading search facets.

The [[features#Settings Window]]'s Web tab is the desktop-only control surface for the browser entry. It discloses the unredacted monitor data and plain-HTTP boundary before enablement, configures port and peer policy, shows the bound-versus-reachable status, and can rotate the pairing credential; [[features#Settings Window#Web UI Section]] owns its detailed interaction contract.

`web.html` loads the separate browser entry, [[src/web-main.tsx]], under the HTTP-only CSP documented in [[infrastructure#Infrastructure#Build Configuration#Frontend Build#Crash Transport CSP]]. The entry installs [[src/web/httpTransport.ts]] before dynamically importing shared monitor code, imports neither the desktop main entry nor its mock fixture path, and does not register desktop find, zoom, or Manage accelerators. The shim posts same-origin invokes, maps their closed response protocol to Tauri-style promises, and implements event plus window/webview plugin calls as client-local no-ops; the server still denies every `plugin:*` command. Crash reporting and the updater are absent, leaving browser-native Ctrl+F and Ctrl+plus/minus/zero behavior intact.

[[src/web/WebShell.tsx]] renders shared Limits and view bands below a header that carries the brand and one control: a top-right switch between the monitor and the [[features#Features#Usage Explorer]], which is lazy-loaded from the same `ExploreWindowView` the desktop Manage workspace mounts. The active surface lives in the URL hash (`/#explore`) so a reload or the back button lands on the same view; the switch only appears once a provider is confirmed, and the no-provider and status-unavailable states are shared by both surfaces. Explore needs no new listener work: its five reads were already in the web allowlist, and the shell's 55-second stale refresh is what keeps it current in a browser that receives no ingest events. While Explore is active the shell drops the widget's 640px measure for 1280px (`data-surface="explore"`), because an overlay graph is not a widget band. There is no other titlebar control, context menu, or desktop management action. Its `wg-shell--web` class squares the widget chrome and sizes the shell against `100dvh` so a phone URL bar never hides the scroll column. Above 640px it becomes a different shape entirely. One density means a wider viewport buys nothing — past roughly 1.8x the 360px design width the limit meters stretch into runways and the readout grid into gaps — so the measure caps at 640px. But a capped column still claiming `100dvh` draws its own edges down through a bordered void under the footer, which reads as a layout that failed rather than one that chose. So past the cap the shell stops claiming height it is not using: `height: auto` with `100dvh` kept only as a ceiling, a full hairline border and 12px radius, and vertical centring from a `grid` rule on `html[data-view="web"] body`. `.wg-scroll` still carries `flex: 1 1 auto; min-height: 0`, so a viewport shorter than the content clamps the panel and scrolls inside it. Below the cap none of this applies — edge-to-edge and full-height is right on a phone, and the squared chrome stands.

`web.html` carries `data-view="web"` as a static attribute rather than setting it from [[src/web-main.tsx]], matching the `data-view` hook [[src/main.tsx]] applies per desktop route; the page-level layout depends on it, so applying it after hydration would flash. Under `(pointer: coarse)` or at 430px-and-narrower viewports, web-only rules in `src/styles/index.css` give every operable control the DESIGN.md 44x44 CSS-pixel touch minimum: strip members grow their real boxes, chart grouping reflows above the chart, and hooks-help plus CPA-disclosure controls expand with transparent `::before` hit areas. The desktop widget has none of these rules; monitor bands reflow without clipping or horizontal scroll from 360px up.

[[src/web/useWebMonitorData.ts]] reads only cached usage, provider status, and CPA status through the shared invoke cache, renders unavailable inputs as gaps, and revalidates stale mounted subscribers every 55 seconds only while visible plus on focus. Its ordinary isolated 20-sample qualification recorded 55.056 seconds p95 against the 60-second budget in `specs/029-web-ui-server.md#final-qualifying-sequence--55-second-poll`. Its no-provider state directs the user to enable a provider on desktop without a browser action.

### Window Routes

Normal operation uses three routed Tauri windows; schema upgrades add one transient migration window.

The main widget, consolidated Manage workspace, and release-notes viewer use the `?view=` URL parameter under the shared root Suspense boundary. An explicit query value takes precedence; otherwise the `migration` label loads plain `index.html` for Windows-safe path handling and the frontend derives the migration view from the current webview label. Browser mock mode uses `?view=migration` because its mocked webview label remains `main`.

| Route / label | Component | Purpose |
|-------|-----------|---------|
| `?view=main` (default) | [[src/App.tsx]] | The monitoring widget: titlebar, LIMITS band, switchable view region |
| `?view=manage` | [[src/windows/ManageWindowView.tsx]] | Rail-navigated Manage workspace; tool UIs (Sessions, Explore, Settings) embedded as sections |
| `?view=release-notes` | `ReleaseNotesWindow` | Browse published GitHub release notes |
| `migration` window label | [[src/components/MigrationView.tsx#MigrationView]] | Transient database-upgrade progress; closes before the hidden main window is revealed |

The former per-tool windows (`sessions`, `settings`) were retired into Manage sections. All three remaining routes are reachable without an enabled provider — the Manage workspace gates each tool section inline (Settings always renders), so the former `BlockedWindow` per-window provider-blocking was removed.

Each normal route mounts [[src/components/WindowResizeHandles.tsx]] as a sibling of its view. It suppresses itself on macOS, where AppKit supplies the resize frame; on Linux and Windows main takes `widget` geometry while `manage` and `release-notes` take `roomy`. The fixed, non-resizable migration webview mounts no resize handles.

## Manage Workspace

`?view=manage` ([[src/windows/ManageWindowView.tsx]]) is the management half of the monitor-vs-manage split: one rail-navigated window holding the former tool windows.

It is opened from the widget titlebar's un-gated settings key and by the app-scoped ⌘M / Ctrl+M accelerator.

The left rail has three flat sections — Sessions, Explore ([[features#Features#Usage Explorer]]), and Settings — with a signal-blue active indicator and a footer "Live" affordance back to the widget. The active section persists to `localStorage` (`quill-manage-section`) and accepts a `?section=` deep-link (the titlebar settings key opens `manage` at Settings). A deep-link value may name a settings tab as `settings:<tab>` — the shell owns the Settings tab state so the same link works whether the workspace is created or already open, which is how the widget's empty state lands users directly on Integrations. It still renders in the pre-widget roomier density on the Graphite Stack — the stated migration exception in DESIGN.md §6 — and converts to the flat plane in its own pass rather than piecemeal. Each section's content reuses the tool's existing window-view component, lazy-loaded and rendered with its own window chrome (titlebar/close) suppressed via `manage.css`; provider-dependent sections (Sessions and Explore) show an inline no-provider state while Settings stays reachable. The standalone tool windows, their `?view=` routes, and capabilities entries have been retired. A rail Search affordance and `⌘K` / `Ctrl K` open the [[src/components/CommandPalette.tsx]] — a substring-filtered list of the sections plus Back-to-Live and Close-Tools actions, navigated with arrow keys and Enter. The titlebar, its launcher button, and the palette's Close action display the label "Tools"; the window label, `?view=manage` route, `manage.css`, and component names are unchanged.

## Browser Mock Mode

In a plain browser during dev (no Tauri runtime), the app installs a mock IPC layer so it renders with fixture data instead of failing every `invoke()`. This is what lets `/impeccable live` drive the real app in a browser.

[[src/main.tsx]] checks `import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)` before any IPC runs and only then dynamically imports [[src/mocks/installBrowserMock.ts#installBrowserMock]]. The dynamic import plus the `DEV` guard keep the mock and its fixtures out of production builds entirely.

[[src/mocks/installBrowserMock.ts#installBrowserMock]] calls `mockWindows` and `mockIPC` from `@tauri-apps/api/mocks`, routing every `invoke()` to [[src/mocks/ipcFixtures.ts#handleInvoke]], and normally adds a fixed `MOCK DATA` badge. `?screenshot=marketing` suppresses only that badge and selects the marketing fixture profile; both controls remain dev-only because the whole mock import is behind `import.meta.env.DEV`. The fixture handler returns provider, usage, token/code, model, session-search, settings, and context data plus benign Tauri plugin defaults. Its `get_startup_status` fixture returns a realistic determinate backup only for `?view=migration`; every other mock route starts `ready`.

Widget fixtures answer per range rather than serving one fixed window. `get_model_usage_overview` includes aligned model token buckets plus model-less rows, so the Usage graph can regroup the same evidence. The marketing profile substitutes five readable Claude/Codex/Pi model series with staggered six-hour peaks, routes Pi through Claude Fable rather than Gemini, and removes MiniMax from statuses, LIMITS errors, and model observations. It also substitutes three all-live root sessions — one per provider — whose explicit agent counts, agent models, runtimes, turns, and token totals fill the Usage Sessions breakdown. Its retention policy has no watermark, so the voluntary-pruning disclosure does not appear in product screenshots. Other range, activity, code, and runtime fixtures keep the normal comparison-window contract.

Model analytics mock handlers validate the same range, provider, and provider-qualified selection arguments as Tauri before applying dev-only failures. `modelFixture` selects lifecycle and exact empty-scope responses; retry keeps that scenario pending until another scenario or reload resets it. `modelFailure` rejects aggregate, history, session-page, session-detail, retry, or all commands through the shared structured envelope, and invalid nonempty controls warn and reject instead of silently falling back. Provider-qualified suppressed sources are removed before global or scoped facts. Opaque IDs remain dynamic evidence, not a support catalog.

Model analytics fixtures cover only `get_model_usage_overview` today; the paged model-session and per-session model-history islands remain deleted. Session Search has three marketing hits, one per Claude/Codex/Pi, with a populated selected context. The marketing feature profile turns Brevity on so every published Tools view is non-empty.

A dev-only Vite plugin in [[vite.config.ts]] (`apply: "serve"`) relaxes the strict production CSP so the browser can load Vite HMR, React Fast Refresh, and the Impeccable live client at `http://localhost:8400`. Because it is serve-only, `vite build` never runs it and the shipped CSP is untouched.

The production web monitor does not use this fixture path. [[src/web/httpTransport.ts]] installs a same-origin `__TAURI_INTERNALS__` shim before shared widget imports, maps the closed invoke envelopes back to Tauri-style promise resolution/rejection, and exports the same success, command-denied, command-error, and pair fixtures as the Rust contract. Event listen/unlisten plus window/webview plugin calls are local no-ops; all other commands cross the server-side exact allowlist.

## Main Window Layout

[[src/App.tsx]] is the widget shell: a freely resizable window holding [[src/components/widget/WidgetTitleBar.tsx]], a hairline, and one scrolling content column. The split-pane layout and its draggable divider were replaced by the widget redesign.

The shell owns only the app-lifecycle work that has no other home: usage polling every 3 minutes via `fetch_usage_data()` while a provider is enabled, the update button's install request, the right-click Refresh/Quit menu, and close-to-tray on both the titlebar control and the window manager's close request. The context-menu Refresh updates integration status; the Limits-header freshness control uses [[src-tauri/src/lib.rs#refresh_usage_data]] to request live usage directly. When no provider is enabled the column shows one shell-level empty state in place of every band: provider-agnostic copy at a legible size (15px title, 12.5px body — the widget's usual 10-11px scale reads as noise for a blocking state) and a single action that opens Manage at `settings:integrations`, where a provider can actually be enabled. The former rescan action was dropped; the right-click Refresh still rescans.

Geometry is the user's, not the shell's. The window drags freely on both axes and `tauri.conf.json` declares floors (320x200) and no ceiling; the earlier content-derived height — a `ResizeObserver` that called `setSize` with the measured height and a fixed 360px width — was deleted rather than gated, because free resize and auto-height cannot both own the geometry and a dormant effect would reclaim the window on the first content change. `.wg-shell` fills the viewport at `height: 100vh`, and only the column below the titlebar scrolls, which is what keeps the widget reachable under webview zoom or when the user drags it shorter than its content.

Deleting the sizer left the config height as the only thing deciding how tall the widget opens, so that height is now measured against this shell rather than left at the sizer's old starting value: 43px of non-scrolling chrome plus the 745px the saturated Usage view renders at 360px wide, rounded to a 800px default and capped to the display on the launch that seeds it — see [[architecture#Multi-Window Design#Window Configuration#Seeded Height Clamp]]. The measurement is a one-off design input, not a runtime behaviour; nothing in the shell reads its own height any more.

Resize follows [[architecture#Multi-Window Design#Window Configuration|the platform chrome policy]]. macOS uses AppKit's native frame; Linux and Windows use [[src/components/WindowResizeHandles.tsx]], mounted in `widget` geometry for main and `roomy` geometry for the other routes.

### Component Tree

The widget nests [[src/components/widget/WidgetTitleBar.tsx#WidgetTitleBar]] above a scrolling content column holding [[src/components/widget/LimitsSection.tsx]] and, below it, the switchable view region ([[lat.md/frontend#Frontend#Components#Widget View Region]]).

`WidgetTitleBar` carries the widget's whole chrome contract in three grid tracks: the brand glyph and `Quill` wordmark on the left, the update button centred on the window (rendered only once [[src/hooks/useAppUpdate.ts#useAppUpdate]] reports a release found by the backend check, wired to `install_app_update`, and disabled while any install runs), and a right cluster of the always-on-top toggle, the settings key, and the close key. The bar and its non-interactive children carry `data-tauri-drag-region`, preserving custom drag behavior under either platform chrome policy. The always-on-top toggle reads and writes the persisted `always_on_top` setting through [[src/hooks/useRuntimeSettings.ts#useRuntimeSettings]], so the tray checkitem, the Settings toggle, and the titlebar are one state; a failed write surfaces as a toast rather than a button that lies. Both the settings key and the ⌘M/Ctrl+M accelerator registered in [[src/main.tsx]] go through [[src/lib/manageWindow.ts#openManageWindow]], which focuses an existing Manage window instead of stacking a second one.

#### Google Sign-in Warning

[[src/components/widget/WidgetTitleBar.tsx#GoogleSignInWarning]] is an amber key in the titlebar's centre track that appears once Pi's Google sign-in is close to its 7-day end, and starts a new sign-in when clicked.

It renders only while the Google provider is enabled, signed in, and the tracked expiry is inside the warning window. Once the sign-in has ended the widget says nothing, per [[features#Features#Live Usage View#Google AI Ultra Allowance#Signed out]]. The window is `googleSignInWarningHours` from [[src/hooks/useRuntimeSettings.ts#useRuntimeSettings]], 24 hours by default; an untracked expiry never warns. It reads `Sign-in 5h 12m` with a clock glyph, and a disabled `Signing in…` while Pi waits for the browser; its tooltip and accessible name carry the full sentence with the date. It wears the update button's geometry in caution amber, since a sign-in about to end is an actionable setup state. Beside a pending update it folds to its 22px icon, because a 360px bar cannot hold both labels.

[[src/App.tsx]] owns one [[src/hooks/useGoogleSignIn.ts#useGoogleSignIn]] and hands it to both this key and the [[frontend#Frontend#Components#Widget Limits Band#Google Sign-in Key]], so they share one busy and error state. The hook toasts success and failure, since a titlebar click has no card to report into.

## Components

Components are organized by feature domain under `src/components/`.

### Core Components

Shared chrome, dialogs, and disclosures that are not owned by a single window.

The widget's own chrome lives under `src/components/widget/` and is described in [[lat.md/frontend#Frontend#Main Window Layout#Component Tree]]; everything below is used by two or more surfaces.

- **ReleaseNotesWindow** (`src/windows/ReleaseNotesWindow.tsx`) — Standalone window that fetches published GitHub releases through the [[src-tauri/src/lib.rs#get_release_notes]] command, shows the latest first, and places Previous/Next navigation plus the selectable release URL in a top toolbar below the titlebar. Centers the release tag between the release counter and publish date, renders release bodies as sanitized GitHub-flavored Markdown that fills the scroll area, surfaces loading, empty, and error states with a Retry control, and supports Escape plus Left/Right arrow keyboard navigation. Its only entry point is the About row in the General settings tab — the widget titlebar carries no version affordance.
- **ConfirmDialog** ([[src/components/ConfirmDialog.tsx]]) — Shared confirmation modal for provider installation, repair and removal, working context deletion, and spending a banked limit reset. Failed purges and reset requests keep the dialog open with the error beneath the description. Built on the native `<dialog>` element via `showModal()`, so Escape dismissal arrives through the `cancel` event and the scrim is `::backdrop` styling rather than a managed overlay. Its author styles restore `margin: auto` after the global reset so the dialog stays centered in its owning webview.
- **CommandPalette** ([[src/components/CommandPalette.tsx]]) — The Manage workspace's `⌘K` / `Ctrl K` substring-filtered navigator over its three sections plus Back-to-Live and Close-Tools actions.
- **WindowResizeHandles** ([[src/components/WindowResizeHandles.tsx]]) — Linux/Windows fallback resize border shared by all three routes: eight pointer-only zones hand left-button gestures to `startResizeDragging`. It renders nothing on macOS, where AppKit provides the frame. `widget` uses 5px edges and 12px corners; `roomy` keeps 5px edges and uses 8px corners for Manage and release-notes. See [[architecture#Multi-Window Design#Window Configuration#Resize Border Geometry]].
- **RetentionBanner** ([[src/components/RetentionBanner.tsx#RetentionBanner]]) — The multi-line retention disclosure, described in [[lat.md/frontend#Frontend#Components#Retention Degradation]]. The widget states the same fact as a condensed one-line variant inside the affected view rather than mounting this banner.

The pre-widget main-window chrome — `TitleBar`, `UsageDisplay`, `UsageRow`, the `live/` modules, and the `ProviderMenu` popover with its legacy `IntegrationsWindow` host — was deleted with the widget redesign. Their responsibilities moved to [[src/components/widget/WidgetTitleBar.tsx#WidgetTitleBar]], [[src/components/widget/LimitsSection.tsx#LimitsSection]], and the Settings surfaces respectively.

### Widget Viz Kit

Two SVG primitives under `src/components/widget/viz/` draw widget history with no charting dependency, so the Flat Polish treatments (surface-faded overlay, hover-only legend, endpoint markers) stay under direct control.

Recharts is hostile to those treatments and costs 3.7 MB for shapes the widget can emit in ~300 lines, so the kit owns all widget visualization. The primitives take plain value arrays and a colour, never a data-frame; scaling and curve construction live in one shared module.

- **Sparkline** — [[src/components/widget/viz/Sparkline.tsx#Sparkline]] renders the 13px trend line under each readout cell: metric-hue stroke at 60% opacity plus a solid endpoint dot, no axes or ticks. Without a `label` prop it is `aria-hidden`, because the adjacent readout already states the number.
- **AreaChart** — [[src/components/widget/viz/AreaChart.tsx#AreaChart]] stacks one smoothed area per provider on a shared scale and keeps the series inside the lower ~62% so the overlaid headline never collides. At rest its top-right hover/focus legend states range totals and its final-point markers remain visible; pointer scrubbing moves the measured legend along both pointer axes, flips it horizontally, clamps it vertically inside the chart, swaps it to one bucket, brightens its time, and draws a crosshair plus active markers. Keyboard scrubbing anchors the same legend beside the selected bucket. Pointer leave, blur, and Escape restore the summary, while a polite live region announces each reading. Gradient ids are derived from `useId()` with punctuation stripped so `url(#…)` stays valid. A range with no values renders the shared empty state at the chart's own height, so nothing below shifts.
- **geometry** — [[src/components/widget/viz/geometry.ts#scalePoints]] maps values into viewBox coordinates and [[src/components/widget/viz/geometry.ts#smoothPath]] builds the catmull-rom-to-bezier curve used by `specs/018-widget-ui-redesign/mockup.tpl.html`, so shipped charts trace the mockup's silhouette. Every helper returns new arrays or strings and never mutates its input.

### Widget Limits Band

[[src/components/widget/LimitsSection.tsx#LimitsSection]] is the subscription readout with one authoritative provider row and optional CPA account detail.

Pi has no subscription-limit source and is omitted entirely, with no row or N/A copy.

The desktop native button retains the elapsed readout, tooltip, disabled `aria-busy` state, and slate degraded vocabulary (`offline` beats `cached` beats `paused`) while it requests live usage through [[src-tauri/src/lib.rs#refresh_usage_data]]. The `webSurface` prop omits that manual-refresh control rather than disabling it. Account routing changes apply their returned usage snapshot without restarting the last-sync clock; only a usage refresh updates that clock. A spent limit reset applies its returned snapshot the same way; the command's forced refresh restarts the clock through `usage-updated` only when that refresh succeeds.

Each row has a fixed identity region and fluid meter region. Every cell places its window label at inline-start and its percent centered in the space remaining after the label, not over the full gauge width. Summary values step up one type size over account values. Window identity is derived from canonical bucket keys: 5-hour labels reuse Runtime light blue, 7-day labels Projects teal, and Fable labels Tokens-per-LOC purple across direct, aggregate, and account rows. These are metric-category tokens, not severity tokens. Raw labels remain visible and other dynamic windows stay neutral, so hue is never the only cue. Each expanded CPA account window with reset metadata repeats the aggregate cell's dedicated footer, centered beneath its matching track with a 10px tabular countdown. Missing countdowns render a dash; elapsed ones render neutral `now`. Direct rows end with their nearest reset, and a CPA pool replaces its matching direct row while present.

CPA provider and account rows share the same 70px identity column, metric start, and 88px minimum wrapping cell layout. Their window tracks therefore align vertically and consume the same full meter width with an 8px horizontal inter-cell gutter, reduced to 6px at the 320–340px narrow floor, and a 6px wrap-row rhythm. Each flex line distributes its available width evenly: multi-cell lines equalize and any lone wrapped CPA cell fills its line. At extreme zoom, the minimum contracts to the meter width rather than overflowing. Dynamic extras reflow rather than clipping. Direct cells retain a 60px minimum grid because they do not carry per-window reset metadata inside the cell. A direct row's 60px identity column stacks the provider name over that login's [[lat.md/frontend#Frontend#Components#Widget Limits Band#Reset Summary]].

Severity is carried on `[data-severity]` and follows the same 50/80 thresholds as [[lat.md/features#Features#Live Usage View]]: amber from 50%, red from 80%. An elapsed bucket is stale and neutral. Direct rows omit it from nearest-reset selection; CPA keeps its matching reset slot and reads `now` without severity color.

A provider with no live buckets still gets a row, stating why in the app's existing pill wording but in the widget's flat dress (a lamp and a word, no box): `SETUP` in amber when the failure is actionable — a `config`/`auth` provider error, or an unfinished install — and `UNAVAILABLE` in slate otherwise, since a degraded read is never an alarm. Before the first usage poll lands the row shows skeleton cells of the same geometry, so the real numbers do not move the rows beneath them. MiniMax rows keep the plan-level bucket filter (M\*, coding-plan-search, coding-plan-vlm) that the deleted `ProviderUsageModule` applied, because the per-model long tail does not fit a 360px row.

A CPA pool's native disclosure button exposes `aria-expanded` and uses the widget chevron convention. Expanded content is capped at six indented account rows followed by `…and N more`; each row repeats the pool's window schema, rendering missing fetches as `—` with a neutral track rather than `0%`. Claude always projects its expected 5-hour and 7-day slots, then appends returned model-scoped weekly windows such as Fable to both the aggregate and account grid. Codex derives its shared schema from full scope-plus-duration identities present anywhere in the pool, so a globally absent 300-minute limit removes both its utilization column and reset while an account-only window keeps the column with gaps for accounts that lack it. On desktop, a borderless 10px power icon sits immediately left of each account name, wired to [[lat.md/features#Features#Settings Window#CPA Account Controls]]. It is vertically centered on the name and occupies the existing indentation gutter, preserving the 70px name column and meter alignment. There is no track, background fill, or visible On/Off text. The icon uses the neutral text token when enabled and faint token when disabled, with a brighter hover state. Its transparent native button retains a 24×24px desktop hit area, global keyboard focus, a stable account-specific accessible name, and `role="switch"` with confirmed `aria-checked` state. The tooltip names Enable or Disable for the current state. While saving, the icon dims, the tooltip reads `Saving account state…`, and `disabled` plus `aria-busy` prevent another activation without changing checked state. The icon does not animate. Banked [[lat.md/features#Features#Live Usage View#Limit Resets]] fill the identity space beneath the account name as its [[lat.md/frontend#Frontend#Components#Widget Limits Band#Reset Summary]]. CPA's unavailable flag is not labeled. Other non-ready enabled accounts show `COOLING` beneath the resets. Failures render inline below account status. Ready accounts need no extra badge. The read-only browser omits switches and Use keys, keeps each reset summary and its View list, and retains muted `DISABLED` labels for disabled accounts. Account status labels have no added letter spacing so labels and lamps fit within the 70px identity column without overlapping meters. When every account is cooling, the collapsed provider identity adds a light-red `COOLING` cue; expansion removes it because the account labels supply the detail. Any ready, disabled, or unavailable account suppresses that aggregate cue. Routing `status_message` remains in the expanded row's title. Rows omit diagnostic paragraphs for observation times, quota state, retries, credits, and model cooldowns. Degraded source state remains in the existing sync control and account status labels; auth/server failures cannot produce a live sync label. Cached account and pool percentages, bars, and reset timers retain utilization-based severity colors. Source errors and quota freshness never override numeric severity; only elapsed resets or missing values produce neutral cells. Scoped Codex labels retain their feature name. CPA `config`/`auth` failures without a snapshot render `SETUP`; configured transport failures render `UNAVAILABLE`. Accounts from unsupported CPA providers become one neutral `+N other accounts` line without a swatch or new identity.

#### Google Sign-in Lines

[[src/components/widget/LimitsSection.tsx#GoogleRows]] draws a ready Google row as one line per sign-in, so the allowance read through Pi and the agy CLI's limits are grouped under one provider but never share a meter.

The lines follow [[features#Features#Live Usage View#Google AI Ultra Allowance#agy quota]]: Pi's first, then agy's. Only the first line carries the swatch and the `GOOGLE` name; the second keeps the swatch's slot empty so its tag sits under the name. Each line's identity column carries a Micro tag naming its sign-in, `PI` or `AGY`, whose title gives the full source. Reset countdowns sit centered under the meters, in the footer the CPA pool rows use, so no line ends in a nearest-reset readout. A source that is signed out has no line. Setup, unavailable, and pending states stay a single ordinary row.

One subscription is never split across lines. The agy line holds every model group side by side through [[src/components/widget/LimitsSection.tsx#agyGroups]]: a Micro group name over that group's windows, Google's own models first and the third-party group (`agy_3p_` keys) last, on one grid with a column per meter. The name is agy's with a trailing `models` dropped and `and` turned into a slash (`GEMINI`, `CLAUDE/GPT`). Cells keep the shared window colors and summary percent size but take the compact names `5H` and `7D`, which never truncate.

Gemini shows both windows and the third-party group only its weekly one. A group that folds a window is the lesser readout: its column is `2fr` to the others' `5fr`, so the third-party meter takes a sixth of the line and Gemini's two the rest. That meter is narrower than its name, so the name hangs from the group's right edge and runs left over free space, and its percent drops to the 10px Meta size on the shared baseline.

The folded group carries no reset countdown at all: only Gemini's meters have one under them, so the line never prints two weekly countdowns.

The third-party group's other windows are folded into an instant tooltip in the shared `wg-row-datum` dress (`5 hours: 3% used, resets in 4h 29m`), shown on hover and on keyboard focus, hung from the group's right edge so it stays inside the widget, and repeated in the group's accessible name. A folded window has no meter on the line, so its reset and severity are read only from the tooltip; the third-party weekly reset is not shown.

#### Google Sign-in Key

[[src/components/widget/LimitsSection.tsx#GoogleSignInKey]] is a borderless `Sign-in` key at the end of the Pi line that shows the expiry of Pi's Google sign-in and starts a new one.

The key wears the end-of-line readout's dress, amber under a day left, and exists only on the Pi line of a ready row: a signed-out Google has no row at all, and the agy line ends with its meters. Pointing at it or focusing it opens a card at once, with no delay. Open, the key becomes the card's tab, as the reset line does for its list: the raised surface and a hairline, open at the bottom and painted over the card's top border, with the card square at the shared corner and right-aligned under it.

The card is a meter for the sign-in in the row's own anatomy. Its head carries a `PI SIGN-IN` eyebrow on the left and the time left at Value size on the right (`6d 23h left`). Under it the shared `wg-bar` shows how much of the 7 days is spent. The foot carries a label-tone date on the left (`Expires Jan 3, 7:00 PM`) and the one action on the right. When the start was only observed, the figure reads `up to 6d 23h left` and the date `Expires by`, as described in [[features#Features#Live Usage View#Google AI Ultra Allowance#Sign-in expiry]]. A word a step smaller replaces the figure when there is no time to show: `Waiting` while Pi waits for the browser, or `Not tracked` with an empty bar. Figure and bar turn amber under a day left, an actionable setup state. A failed sign-in replaces the date with Pi's message in amber.

The action is a hairline key in the Explore key's dress: `Sign in again`, and `Cancel` while waiting. Busy and error state live above the band in [[src/hooks/useGoogleSignIn.ts#useGoogleSignIn]], so they survive the card closing and match the titlebar's [[frontend#Frontend#Main Window Layout#Component Tree#Google Sign-in Warning]].

Opening is instant, but a mouse leaving closes after a 150ms grace, so a diagonal move from the narrow key to the card does not drop it. Moving focus out, pressing Escape, or a pointer press elsewhere closes it at once; Escape returns focus to the key when the card held it. Touch opens it with a tap, and on touch-capable browser viewports the key grows a transparent 44px hit area while closed. The browser monitor shows the card without the action.

#### Reset Summary

[[src/components/widget/LimitsSection.tsx#ResetSummary]] puts an identity's banked resets in the empty space under its name as one clickable line: use count and earliest expiry.

The line reads `↺ 4 · Oct 1`: the count at Text Hi, then the earliest local month-day expiry, with no date when no reset is dated. Its tooltip and accessible name carry the full sentence, such as `4 resets, first expires Oct 1, 2026, 11:00 AM`. In an account row it sits level with the meters' countdown row, so resets never make an account row taller or add a row. A direct row's 60px identity column stacks it under the provider name. No reset takes a severity or provider hue.

The line is a borderless disclosure key (`aria-expanded`) with the widget hover fill. Clicking it opens a popover on the band's raised surface, dropped over the meters and closed by another click, an outside click, focus leaving it, or Escape. While open, the line becomes the popover's tab: same surface and hairline, open at the bottom, with the list hanging flush from its left edge and square at that corner, so the list visibly belongs to the line that opened it. Opening moves nothing, and each reset's label starts on the glyph's edge. It lists resets by expiry, undated last. Resets that share a label, expiry, and usability fold into one line with a `×N` count, so same-day Codex credits read as one line. Each line shows the label, local expiry date and time, and a Use key or a faint `Not yet` for a Claude grant queued behind the next one.

Every Use opens the shared confirmation dialog. Its title counts the identity's uses (`Use 1 of 4 Claude resets?`) and its description names the exact reset and its full expiry. On touch-capable browser viewports the line grows a transparent 44px hit area. The browser monitor keeps the line and popover but has no Use keys.

### Widget View Region

[[src/components/widget/ViewRegion.tsx#ViewRegion]] owns everything below LIMITS: one band header carrying the view name and the shared range strip, then whichever view that name selects.

View and range both live in the region rather than inside a view, so switching views keeps the operator's range and the mockup's single control strip stays single. Only Usage, Models, and Context are registered, so only those options reach the dropdown. The range vocabulary is 1H/6H/24H/7D — `30d` is deliberately absent, because a month is not a widget scope. A fresh profile defaults to 1H, and the last valid selection persists in local storage across restarts. Missing, invalid, inaccessible, or unwritable storage falls back safely without preventing current-session selection. Its optional `webSurface` prop threads to Usage and Models, removing their desktop-only actions without changing desktop defaults.

[[src/components/widget/ViewSwitcher.tsx#ViewSwitcher]] is a listbox rather than a menu, because the control has a value: the trigger is `aria-haspopup="listbox"` with `aria-expanded`, the popup carries exactly one `aria-selected` option, and keyboard movement runs through `aria-activedescendant` so focus never leaves the list. Escape, Tab and an outside click all close it, and Escape returns focus to the trigger.

#### Usage View

[[src/components/widget/views/UsageView.tsx#UsageView]] is the widget's default view and the product's core surface: hero chart, insight line, a two-tier readout grid, the switchable breakdown, and the totals footer.

Every band reads the region's selected range, so chart, delta, insight, all ten readouts, the primary sparklines and the footer always describe the same window — a band quietly using a different window would be a lie about the instrument. The chart's CLI, Provider, and Model controls regroup token buckets from [[src/hooks/useModelAnalytics.ts#useModelAnalytics]] while keeping the same model-evidence total in the headline, legend, insight split, and footer. A compact always-on legend sits left of the toggle, one swatch and label per plotted series, hidden along with the chart whenever the range has no tokens; Model grouping shortens each label to the agent rail's family name (`formatSessionModel` in [[src/utils/format.ts]]) instead of the raw model id, while CLI and Provider keep their existing labels. Provider is the user-facing name for the upstream-provider grouping; its persisted internal value remains `llm` so existing preferences survive the rename. Model is the persisted default; malformed or unavailable local storage falls back to Model without blocking the current selection. Its delta is momentum *inside* the range (the back half of the buckets against the front half) rather than a comparison with the previous window: a headline delta whose evidence the chart does not draw is not evidence.

The readout grid is two tiers of one grammar. The primary row is what moves every minute of a live session, four across: **Runtime**, **Tools** (tool calls), **Turns** (LLM turns), and **Net lines**, each a 15 px value, label, swatch, and sparkline. The secondary tier is the slower context: **Prompts**, **Reasoning**, **Tok / LOC**, **LOC / hr**, **Sessions**, and **Projects**, at a 12 px value and 7 px label with no sparkline. That label is one step under the 8 px type floor, taken deliberately for this tier and recorded as the stated exception in DESIGN.md §3: it holds the tier a clear step below the primary row's 9 px, and it is what lets `REASONING` stay a whole word (53 px against 58 px of content) instead of the `REASON.` abbreviation 8 px forced. Six across needs about 53 px of content per cell for that longest label, which the widget has only from 420 px up, so at its 360 px default and down to the 320 px floor the secondary tier is two rows of three; the primary row stays four across throughout because its labels fit to the floor and it is the row that must read as one line. Both tiers are hairline-ruled regions of the one surface: every cell after the first in a row takes a left rule, and rows past the first take a top rule.

A readout may carry one secondary figure at the right end of its value line: bare 10 px tabular text (9 px in the secondary tier) in the same Text Hi mix as the label, a tier below the value, with no box, because a readout cell is a region of the one surface and a filled capsule inside it would be the grid's first box. Each is a measurement with a stated denominator or absent, never a zeroed default. Runtime carries the total as a multiple of the selected window (`2×` for two hours in a `1h` range, `0.5×` for thirty minutes; rounded to one decimal, `<0.1×` for tiny non-zero totals), because a total above `1×` is the only visible evidence of parallel sessions. Tools carries the failure rate over calls that recorded an outcome, and reads nothing when no provider in range records one, since Claude and Codex rows carry no `is_error` today and a `0%` there would be a lie. Turns carries active runtime per turn, dividing the runtime total by LLM turns rather than by the runtime read's own `turn_count`, which counts idle-split active intervals. Prompts carries prompts per session over sessions that have one. Reasoning reads as the share itself — reasoning tokens over the output of the turns that report the dimension (only Pi does today, which the cell's tooltip states) — because the proportion is what changes with model behaviour while the raw count only grows with volume; the token total is its secondary figure. A share below one percent reads `<1%` rather than `0%`.

The chip sits at the right end of the value line in both tiers, centred on the value, and it is optional where the value and label are not. The value line wraps and clips to its own line height: a chip that fits sits at the right edge; one that does not drops below and out of view rather than overflowing the cell rule, squeezing the value, or shifting the rows out of alignment. Four across at the 360 px default leaves 69 px of content, which holds `385` plus `3%` and `45m` plus `2.1×` but not an hours-long runtime beside its multiple; that chip returns from roughly 420 px up. Colour carries meaning and nothing else: each readout inherits its fixed metric hue across value, label, swatch, secondary figure, and sparkline, binding them into one scannable unit while label text, the swatch, and chart shape preserve non-color cues. Green and red survive only on the chart delta, where they are assigned by *meaning* rather than arrow direction.

Per-metric sources: runtime and its sparkline from [[src/hooks/useLlmRuntimeStats.ts#useLlmRuntimeStats]]; tool calls, turns, prompts, and reasoning with their series from [[src/hooks/useWidgetSeries.ts#useWidgetActivityStats]]; tokens-per-LOC and LOC-per-hour from [[src/hooks/useCodeInsights.ts#useCodeInsights]]; sessions from the runtime read and projects from the breakdown; net lines from [[src/hooks/useCodeStats.ts#useCodeStats]], bucketed as `lines_added − lines_removed`. The footer's In/Out/Cache totals come from the same model-usage overview as the selected chart grouping, so no nearby number can contradict its chart. `webSurface` retains those totals but omits the desktop Manage action.

The insight line carries one computed insight per window, chosen by the rotation rule in [[src/components/widget/views/insightLine.ts#selectInsightLine]] rather than pinned to a single source. Every candidate restates figures the view already read for that same window: context savings from [[src/hooks/useContextSavingsStats.ts#useContextSavingsStats]], the cached-token volume behind the footer's `Cache` percentage, and the selected chart grouping behind the hero chart. A candidate speaks only when its figure exists and is non-zero, so nothing is ever zeroed or padded to keep the line occupied; with no eligible candidate the line is simply not drawn.

Priority is fixed and ordered by how much of the story the rest of the widget does not already tell — savings appears nowhere else, the cached-token volume is only implied by the footer, and the selected chart grouping is already drawn directly above, so it speaks last. The first eligible candidate wins, and a higher-priority candidate whose source has not answered yet holds the line empty rather than letting a lower one appear and be swapped out a moment later; a failed read counts as answered-with-nothing, so one broken source cannot mute the line. Selection is a pure function of the window and its resolved data — no clock and no counter rotates it under the reader, so the same window with the same data always states the same thing.

The breakdown switches five modes over one main-row grammar — status dot, name, optional metadata, identity chip, primary value, activity — filled per mode: Sessions (provider, tokens, live runtime or inactive recency), Projects (session count, tokens), Hosts (turns, tokens), Skills (range-scoped uses, Claude/Codex/Pi counts, last used), Hooks (QUILL chip where Quill-deployed, Claude/Codex/Pi counts, fires, last fired). Sessions add agent totals, turns, and lifetime runtime to that main row; only open agents add a wrapping second rail. Rows without open agents stay 30 px. Session identity pairs shrinkable project text with a reduced-scale unboxed full provider name, both centered against the full row height. Flagged Pi rows add an 8 px neutral EPHEMERAL badge using only the brightness ladder and hairline token, never severity color. Grid-assigned agent, turn, lifetime, token, and activity columns stay aligned across rows and fit the 320 px minimum. A missing optional agent total leaves its deliberate grid slot empty instead of shifting later metrics. The visible Projects readout uses one secondary project request except while Projects is selected, when the selected breakdown result supplies both regions; no command-and-args key mounts twice. The Sessions header summarizes all returned sessions in the selected range, not just the five visible rows: an amber dot and count for inactive sessions with background work running, followed by the existing green dot and active count. Zero counts are omitted; ordinary inactive sessions do not contribute to the amber count. Header counts and row dots share the same liveness predicate, including Pi recovery handling. Tooltips and accessible labels name each count. The count group wraps below the mode controls when needed at narrow widths. The Hooks header retains its Claude/Codex audit-tracking disclosure.

#### Models View

[[src/components/widget/views/ModelsView.tsx#ModelsView]] answers "what am I running, and what did the work" in two bands: a running-now strip, then the session-ranked model list.

Both bands read the region's range through [[src/hooks/useModelAnalytics.ts#useModelAnalytics]], so one usage-overview snapshot serves the whole view. Data-changing model events invalidate its process-cache key and join the shared five-second-or-longer mounted fan-out; the 60-second fallback poll uses the same path. There is no inspect panel: session paging and chain history stay with the full page, so a widget row is deliberately inert.

Identity obeys DESIGN.md's Model-Shade Rule exactly as the full page does. Each model renders as a rank-assigned shade of its provider's family ramp (Claude orange, Codex blue, every other provider violet, rank seven and beyond neutral), assigned once per response from the delivered session-ranked order so both bands agree on a model's shade. A swatch never stands alone — it rides beside the raw id, qualified by a provider chip, and an unrecognized provider keeps a neutral chip rather than borrowing another family's hue. Ids are mono, rendered exactly as observed and ellipsized when they outgrow the column with the full string in `title`; no catalog, alias, or friendly name participates. The ranked list shows the top five models on one shared session scale, each track a real `role="progressbar"`, with attributed tokens beside the id.

A ranked row only exists because its model ran sessions, and a session that ran necessarily burned tokens — so a zero attributed-token figure is the absence of a measurement rather than a measurement of nothing, and it is what a provider whose observations carry no token columns looks like. [[src/components/widget/views/ModelsView.tsx#tokenReading]] therefore prints an em dash with the reason on hover instead of `0`, the same way every panel head states a figure it does not have. Times in both bands are 24-hour, matching the Usage readouts; a 12-hour caption would print `05:39 PM` for the instant another widget readout calls `17:40`, and its meridiem suffix is not a tabular figure.

When the overview's `summaryUsage` reports any compaction/branch-summary observations, a "Summaries (unattributed)" entry renders beneath the ranked rows behind a soft hairline: dim label, faint count, bright tabular token figure, hover copy naming what the spend is. It deliberately has no swatch, no chip, and no progress track — summary spend has no model identity, and dressing it as a model row would fabricate one — but its token figure sits on the ranked rows' shared token column so the band's numbers reconcile against totals that already include that spend. Zero observations render nothing: absence of summaries is not a claim this band needs to make.

Three disclosures keep a compact home here. Coverage states the share of token activity that carries model evidence whenever it is short of 100%, because activity recorded before a chain's first observation stays unattributed instead of being assigned a model. A retained-history line appears only while that source inventory needs attention, carrying its state, processed-source count, and desktop Retry control. `webSurface` retains the status but omits that backfill action. A separate model-index line reads persisted `buildingIndex` on mount and committed [[src/hooks/useRollupBackfill.ts#useRollupBackfill]] events while present; it shows observation counts, raw-evidence fallback, stopped recovery, or the completed refresh. Emptiness is a claim the view has to earn from final backend scope.

#### Context View

[[src/components/widget/views/ContextView.tsx#ContextView]] states what the working-context store did with the selected range: preserved and retrieved token headlines, the shared savings line, and what routing cost.

The view is deliberately chartless. Its `summary` totals and the per-bucket `timeSeries` are computed from different token columns — the category-scoped totals the savings taxonomy introduced versus the legacy per-bucket estimates that also counted telemetry — so plotting the series beneath these headlines would put two disagreeing numbers in one band, and a headline the graphic contradicts is worse than no graphic. The single visualization is a split bar assembled from the exact three figures printed around it: how the range's accounted context tokens divide between preservation, retrieval and routing.

Only category-scoped totals are read, never the legacy `tokens*Est` columns, because those counted telemetry as savings and quoting them here would re-inflate the very headline the taxonomy exists to correct. A backend that does not categorize therefore reads as zero and the view says which nothing it is looking at — "context events recorded, none carrying token categories" is a different fact from "no context events in this range". The guidance-event count follows the same rule: [[src/hooks/useContextSavingsStats.ts#useContextSavingsStats]] normalizes an absent category count to zero, so a zero beside non-zero routing tokens can only mean unreported and falls back to the event-type-scoped `routerEventCount`; with neither count present the clause is dropped rather than printed as a zero that contradicts the value next to it.

The savings sentence comes from [[src/components/widget/views/insightLine.ts#contextSavingsInsight]] — the same builder behind the Usage view's first insight candidate — so the two surfaces cannot word or round one claim differently. Here it is unconditional rather than one candidate among several: on this view the context store is the subject, not one story competing with two others.

### Session Components

Full-text session search UI in `src/components/sessions/` for a shared Claude-plus-Codex index.

All query, filter, sort, and pagination requests pass through one guarded
request path. A newer request invalidates older responses, including during
React Strict Mode cleanup, so stale results cannot replace the latest scope.

- **SearchBar** (42 lines) — Query input with real-time validation.
- **FilterBar** — Multi-select filters for provider, project, host, role, date range, and git branch.
- **ResultCard** — Search hit preview with provider badge, snippet, and per-session code-change pill. Takes the retention cutoff and swaps the line counts for a pruned marker when the hit predates it — see [[frontend#Frontend#Components#Retention Degradation]].
- **DetailPanel** — Context message display with provider badge, match highlighting, and session-local code-change totals, with the same pruned marker as `ResultCard`.

### Integration and context settings

An enabled provider with a setup error has separate Retry setup and Disable actions. Selecting Retry setup opens the repair confirmation.

[[src/components/settings/IntegrationsTab.tsx#providerActionCopy]] identifies the Pi extension, managed instructions, local connection settings and OAuth fallback. For Google it states that Quill sends a short-lived Pi OAuth token to Google on each limits check, runs agy's own usage command, and installs nothing. An enabled Google provider adds, while the Pi CLI is detected, a `Google sign-in through Pi` row whose button runs [[features#Features#Live Usage View#Google AI Ultra Allowance#Sign-in from Quill]] and becomes Cancel while Pi waits for the browser, and a `Sign-in warning (hours)` field, 1 to 168, that sets how early the titlebar warning appears. The field keeps typed digits as a draft and saves on blur or Enter. While `UsageData.google_signed_out` is set, read from `get_cached_usage_data` and `usage-updated`, the enabled Google provider's description turns into an amber notice that neither Pi nor agy is signed in and that the widget hides Google until one is. After setup changes, open Pi sessions need `/reload` to pick up the new tools and instructions.

[[src/components/settings/ContextStoreSettings.tsx]] shows store counts even when preservation is off. Deleting one `source:N` and clearing all context have separate confirmations. The dialog keeps the selected scope during the request. Success refreshes the counts. Failure leaves the scope and error visible for retry. See [[backend#Backend#Tauri IPC Commands#Working context store]].

### Model Rollup Maintenance

The Performance tab exposes model-index rebuild state without changing the legacy Graphite settings density.

[[src/components/settings/PerformanceTab.tsx#PerformanceTab]] reuses `SettingRow` for the rebuild control and [[src/hooks/useRollupBackfill.ts#useRollupBackfill]] for run-scoped events. It enumerates starting, counted progress, lease refusal, recoverable failure with committed counts, and completion while preserving long-text wrapping and tabular figures. The widget uses the same hook but falls back to persisted `buildingIndex` when startup events occurred before mount.

### Retention Control

The Performance tab's prune control (feature 014): a preset selector, a preview step, an explicit second click, and a durable record of the last run — the only place in the product that can delete history.

[[src/components/settings/PerformanceTab.tsx#PerformanceTab]] drives it from one
`RetentionStage` union (`idle` → `previewing` → `confirm` → `running` → `done`,
plus `declined`), so the panel below the row is a function of a single value
rather than of four booleans that can contradict each other. Confirming
**re-previews** before invoking `run_retention_maintenance`: the backend refuses
a confirmation that no longer matches a freshly counted cutoff, so the token the
user consents to is minted at the moment of consent instead of being held open
while the panel sat on screen. Two backend reasons are matched exactly rather
than rendered as prose — `stale_preview` and the lease refusal — because their
remedy is an action (`Count again`), not copy.

[[src/components/settings/PerformanceTab.tsx#RetentionPanel]] is the consent
step and every terminal state. It names the capability loss from the preview's
`affected_surfaces`, flags the case where the cutoff covers *every* transcript
row, and offers `Archive & prune` beside `Prune without archive`. The archive
choice includes the preview-reported non-conforming rows even though SQLite
keeps them, and the terminal state reports its full local JSONL path and counts.
The panel repeats [[src/components/settings/PerformanceTab.tsx#RECLAIM_SENTENCE]]
wherever the rows/bytes distinction could mislead. `partial` gets its own
heading and states that what was removed is gone permanently.

[[src/components/settings/PerformanceTab.tsx#RetentionAudit]] renders the
durable `retention.last_run` record so the outcome survives the toast, and
[[src/components/settings/PerformanceTab.tsx#retentionAgeLine]] is the only
mitigation the no-scheduler decision gets: a window is a plan, not a timer, so
the record states its own age beside the configured window ("last pruned 112
days ago; window 90 days"). A `skipped` record says *attempted*, never *pruned*.

A single `maintenanceBusy` expression disables both Compact and Prune, because
both take the same process-wide ingest quiesce and the backend's non-blocking
acquire turns a double-click into a skip the user would have to read rather than
a button that could not be pressed. Styling stays chrome-grey and hairline-ruled
throughout: `DESIGN.md` reserves green / amber / red for the severity meter, and
a prune the user asked for is not a threshold breach — the weight of the action
is carried by the copy and by the second click, never by a red button.

### Retention Degradation

The consumer-side treatment for retention pruning (feature 014): the surfaces whose data retention can delete state the cutoff and mark pre-cutoff figures, so deleted history never renders as an honest zero.

[[src/hooks/useRetentionCutoff.ts#useRetentionCutoff]] is the read-only cutoff
reader mounted by those surfaces. It reads [[backend#Backend#Tauri IPC Commands#Retention policy commands|get_retention_policy]] and exposes the **watermark**, not the
configured window: the window is a standing intention, the watermark is the
durable fact about what was actually removed, and only the fact may be shown to
a user as a date. It re-reads on `retention-maintenance-finished` so a banner
that appears mid-session states the new cutoff, and a failed read leaves the
cutoff null — degrading to the pre-014 rendering rather than to a banner
asserting a boundary that may not exist. It is deliberately separate from the
Settings control's policy hook, which can also write.

[[src/components/RetentionBanner.tsx#RetentionBanner]] renders the Session
Search cutoff disclosure and returns nothing when the cutoff is null. Its scope
is narrow on purpose: `range_to_duration` caps every range-based reader at 30 days and the
retention preset floor is 30 days, so `get_code_stats`,
`get_code_stats_history` and `get_llm_runtime_stats` provably cannot reach a
pruned row and must **not** carry the banner — claiming loss where there is none
is as dishonest as hiding loss where there is. Only Session Search renders
this banner for `get_batch_session_code_stats`. It mounts the full banner from
[[src/windows/SessionsWindowView.tsx]]; the widget has no room for a
multi-line disclosure, so the Usage Sessions breakdown states the same cutoff
as a condensed one-line variant. Styling is chrome-grey by design:
DESIGN.md reserves green/amber/red for the severity meter, and a boundary the
user opted into is a fact about the instrument, not an alarm.

[[src/utils/retention.ts]] holds the pure helpers.
[[src/utils/retention.ts#isPruned]] checks a single timestamp against the watermark;
[[src/utils/retention.ts#formatRetentionCutoff]] renders the watermark date; and
[[src/utils/retention.ts#PRUNED_PLACEHOLDER]] is the em dash that replaces a
zero which is really absent data. Two conservatisms are deliberate, both erring
towards *not* marking: an unparseable timestamp reports as retained (mirroring
the delete engine's `length(timestamp) = 24 AND timestamp LIKE '%Z'` conformance
guard, which refuses to delete rows it cannot compare), and "pruned" means
*pre-cutoff*, never *provably empty* — live rows and non-conforming timestamps
survive below the watermark, so all copy says "may be incomplete".

The same shape appears in session search from the other direction: the
full-text index is never pruned, so a hit survives after the SQL rows behind its
code stats are gone. That is why the `session-search` footnote says search
itself is unaffected — the result is real, only its drilldown is empty.

#### All-Range Retention Invariant

A forward-looking rule recorded on `RangeType` in [[src/types.ts]] rather than shipped as an edit, because the edit S4 originally asked for would be a lie against today's code.

S4 asked for any `all` range to be relabelled "all retained". Grounded against
the code that is vacuous: `RangeType` is `"1h" | "24h" | "7d" | "30d"` with no
`all` member, and `range_to_duration` has no `all` arm to feed one. The only
"All time" affordances in the product are the two Breakdown toggles, and they
read `skill_usages` and `hook_invocations` — tables retention never prunes — so
relabelling *them* would itself be false. The requirement therefore survives as
an invariant instead of an edit:

> Any future all-time or otherwise unbounded range added to `RangeType` that
> reads `tool_actions` or `session_events` must be labelled "all retained"
> rather than "all time", and must render `RetentionBanner` on every surface
> that draws it.

The 30-day cap is what makes the three range-based readers provably unaffected,
so an unbounded range is precisely the change that breaks the proof.

### Observed Agent Runtime Rows

Sessions separate lifetime work from the active root turn without treating stale transcript evidence as confirmed liveness.

Session rows, agent chips, linked sessions and the Usage and Explore model legends show family plus the version present in the source id (`Opus 5.5`, `Opus 5.6`, `Astra 6.3`). A version can precede or follow the family. Snapshot dates do not count, and a versionless family stays versionless. [[src/utils/format.ts#formatSessionModel]] derives labels from the model id alone, so cross-routed models display identically regardless of which CLI contributes first. Versioned GPT, GLM, `MiniMax-M` and bare M-series ids drop gateway prefixes. MiniMax keeps its M-series version and variant suffix. Other unrecognized ids stay verbatim. Below 420 px the project and provider share the first line with the model beneath. Parent and linked-child markers wrap as needed, allowing the row to grow beyond its 30 px minimum. These display labels never determine chart grouping or change the raw ids in Models view.

[[src/components/widget/views/UsageView.tsx#UsageView]] keeps project plus its compact provider mark and the session's own compact model label, retained agent count plus bot icon and runtime, displayed root-turn count plus lifetime runtime, tokens, and activity on the main rail. The root's model label reuses the agent rail's family shortener (`formatSessionModel` in [[src/utils/format.ts]]) with a neutral label color rather than the rail's live Meter Green, keeps the raw model id in its tooltip and ARIA, and renders nothing only when the row carries no model at all: the live fold's own model when it has folded one, else the retained row's ranked primary model from its recorded usage, so a session keeps its label after aging out of live coverage instead of losing it. The displayed count adds one to completed backend turns only while `live && current_turn_runtime_active` proves a current open root turn; observed-only rows without that evidence stay unavailable. The lifetime runtime uses subdued Meter Green under that same predicate and otherwise stays faint. It shows minutes-only values with a spaced `m` suffix; hour/day colon forms omit leading zero fields, leave the first visible field unpadded, pad later fields to two digits, floor incomplete minutes, and permit days above 99. The turn count sits before runtime without a divider; a message glyph precedes the spaced count. Its ARIA label distinguishes the active turn from completed turns and retains singular grammar. Each Sessions datum has its own opaque, zero-delay hover title without repeating the visible value. While live, the right edge shows an adaptive current-turn clock: seconds below one minute, then minute, hour, and day colon fields with the first visible field unpadded and later fields two digits. It floors partial seconds, keeps a title-only tooltip and human-readable ARIA, and renders a neutral em dash when unknown; inactive rows retain muted recency. A one-second local clock advances family total at `active_runtime_rate` and current turn at one second per second only while `current_turn_runtime_active` is true. SessionEnd-aware liveness also suppresses any stale observed-agent snapshot that has not cleared yet.

The main rail's fixed no-wrap lifetime group orders retained agent count, one 9 px Agent Orchid bot icon, then agent-only active runtime. Positive totals remain visible after every agent closes; zero or unavailable totals omit the group when no current agents exist. An open list keeps unknown totals as em dashes rather than inferring them from its membership. The second rail exists only for those open agents, starting with one decorative Meter Green bot icon whose restrained opacity pulse stops under reduced-motion, followed by no-wrap model/runtime pairs that wrap at the 320 px width floor without another nested separator. Open model names use Meter Green as explicit healthy/live status while their runtimes stay muted neutral. Known agent-runtime baselines advance from the shared producer timestamp by the number of observed agents with known runtime and an active accrual bit; unknown baselines remain unknown. Long models ellipsize; instant `.wg-row-datum` tooltips replace delayed native titles and retain full identity. Claude tiers sort Opus → Sonnet → Haiku → Fable, Codex tiers sort Astra → Sol → Terra → Luna, and other exact labels sort stably after known tiers; an agent whose model has not folded yet is omitted from the rail entirely rather than rendering a role or `?` placeholder chip. Pi agents reuse those versioned Claude and Codex labels from each raw model id; when a validated launcher role exists, tooltips and accessible labels keep both that role and the raw model id.

`SessionBreakdown.active_runtime_secs` is nullable lifetime family runtime and stays null until runtime backfill completes, except pushed live Pi agents and durably closed Pi lifecycle children can supply known baselines immediately. Nullable `agent_count` and `agent_runtime_secs` describe retained sidechains plus every explicitly marked Pi descendant whose durable `pi_session_lifecycle` parent edges resolve to the visible root. Durable edges use the live resolver's 64-edge, cycle, missing-parent, and cross-host rules; current live Pi children union by session id, so their runtime replaces rather than doubles the durable entry. Pi children retained at the pi-subagents layout are ordinary sidechains measured from their own chains; durable and live baselines stand in only for descendants without one, and a retained live child's pushed accrual rate is set aside, so no child is counted twice. A closed child's `origin_at_ms` to `closed_at_ms` duration remains after `SessionEnd`; an open or recovering durable row establishes count but never claims runtime or liveness without the live fold. Root runtime never enters those values. `current_turn_runtime_secs` is nullable root open-tail evidence, `current_turn_runtime_active` controls its one-second accrual, and shared nullable `runtime_as_of_ms` timestamps every baseline. `active_runtime_rate` remains the additive family accrual rate. `turn_count` is the host-qualified lifetime count of completed root prompt-response turns; in-flight and sub-agent turns do not contribute. `observed_agents` is current-only: it preserves each open agent's identity, nullable source-local runtime, and accrual bit used for agent-total extrapolation, but never reconstructs an ended durable child. A successfully reconciled chain or pushed Pi agent can publish those fields before global historical runtime backfill completes, while a failed or absent chain stays unknown. `observed_only` still renders unavailable tokens and turns as em dashes; a retained or pushed live Pi row renders its real cumulative token total without a provider-specific gap. `background_tasks_running` is live-fold evidence that a pi-background-tasks launch has no terminal notification yet; the row's status dot turns `--meter-amber` (`data-live="background"`) only while the session is otherwise inactive, because a live session's green dot already says it is working. The dot carries the shared `wg-row-datum` instant tooltip (`Active`, `Inactive, background task running`, `Inactive`) with a matching accessible label; the tip is left-anchored because a 6 px anchor at the row edge would clip a centered one.

Exact open-agent membership, transcript identity, and each agent's model all come from [[data-flow#Data Flow#Live Session Tracker|the live fold]] under one lock, so a row's agent list is one consistent answer rather than a merge of two sources that can disagree.

Generic Pi lineage uses a separate rail labeled `live linked session` or `live linked sessions`; those children remain rows with parent markers and never enter agent metrics. Each child's chip reuses the agent rail's `formatSessionModel` family shortener for its model id, keeping the raw id in the chip's accessible label, and falls back to the child's truncated session id when no model is known. Processes explicitly marked as Pi subagents resolve direct lineage through at most 64 edges and flatten into the visible root's agent count, runtime, activity, and open-agent rail; while any of them stays open the root's activity reads as current, so its turn-settle terminal cannot hide the rail mid-run. Missing, cyclic, over-depth, or cross-host proof stays an explicitly unlinked independent row only while live; late proof attaches it, and completion removes it. Recovering durable rows render unlinked without claiming liveness until same-process proof arrives. Session Search keeps direct links by stable provider-qualified parent id.

The retired EPHEMERAL badge is never rendered. Persisted Pi sessions use native source evidence; no-file sessions intentionally have no Sessions row rather than a special transient presentation.

## Custom Hooks

Widget data hooks share a process-lifetime Tauri IPC cache with bounded event refresh and optional fallback polling.

### Integration Hook

`useIntegrations` owns provider status, indicator preference, mutations, and their push listeners.

The Manage shell mounts one [[src/hooks/useIntegrations.ts#useIntegrations]] instance and passes it into Settings, so gating and configuration do not duplicate reads, listeners, or polling.

It drives the [[features#Settings Window]]'s Integrations tab and blocked-window gating. Enable and disable failures stay on the affected provider row, whose existing toggle becomes an accessible retry; a successful retry clears only that provider's error. The `enableProvider` function accepts an optional `apiKey` argument used by service-only providers like MiniMax, while `saveIndicatorPrimaryProvider` persists the status-indicator preference without introducing a separate frontend polling path. `rescan` invokes the `rescan_integrations` IPC and tracks `rescanInFlight` so the "Rescan PATH" row can spin while the backend re-derives the login-shell PATH and re-runs detection.

### Settings Hooks

Four hooks back the [[features#Settings Window]]: each owns one slice of state, calls Tauri IPC for mutations, and subscribes to the matching push event so the Settings surface and the widget titlebar stay in sync.

| Hook | File | Source of truth | Listens for |
|------|------|-----------------|-------------|
| `useIntegrationFeatures` | [[src/hooks/useIntegrationFeatures.ts]] | `IntegrationFeatures` global flags (context preservation, activity tracking, context telemetry) | `integration-features-updated` |
| `useRuntimeSettings` | [[src/hooks/useRuntimeSettings.ts]] | `RuntimeSettings` background-task tunings (live-usage interval, always-on-top) | `runtime-settings-updated` |
| `useRetentionPolicy` | [[src/hooks/useRetentionPolicy.ts]] | `RetentionPolicy` (window, watermark, last run) via `get_retention_policy` / `set_retention_policy` | `retention-maintenance-finished` |
| `useWebUiSettings` | [[src/hooks/useWebUiSettings.ts]] | `WebUiConfig` plus the pairing code and live `WebUiStatus` via the four desktop Web UI commands | None — read on mount and after every write |

[[src/hooks/useWebUiSettings.ts#useWebUiSettings]] keeps configuration and listener status as two reads because they answer different questions: the config is what the user asked for, the status is what the listener did with it. Every write re-reads status, since a successful transition rebinds and a failed one records `web_ui.last_error` while rolling back to the previous socket. `save` returns that typed rejection to its caller after updating shared state, so [[src/components/settings/AllowlistEditor.tsx]] can place an entry validation failure at its input. Rejections are recognized against the backend's `WebUiErrorCode` list rather than cast, so an unrecognized rejection is reported as `unexpected` instead of being labelled with a typed code it never carried. The four commands it drives are absent from the web transport's permitted-command table, so this hook is reachable from the desktop only. Its config and status shapes are imported from [[src/web/httpTransport.ts]], the one TypeScript home for the protocol contract.

`useIntegrationFeatures` exposes typed setters per flag that each invoke a dedicated `set_*_enabled` IPC, while `useRuntimeSettings` saves the whole struct in one call.

[[src/hooks/useRetentionPolicy.ts#useRetentionPolicy]] is deliberately **not**
part of `RuntimeSettings`. `PerformanceTab.update()` saves that struct wholesale
(`{ ...settings, ...patch }`), which is right for a set of independent
background-task tunings and wrong for a destructive boundary: a retention window
is consented to one value at a time, and a wholesale save would let an unrelated
toggle re-assert a window the user never looked at. So the policy travels on its
own commands, and
[[src/hooks/useRetentionPolicy.ts#RETENTION_WINDOW_PRESETS]] mirrors the backend
preset set rather than offering a free-form number the command boundary would
reject. `setWindowDays` stores the policy the backend *returns* instead of an
optimistic one, so a rejected preset leaves the control holding the window the
database actually has. It re-reads on `retention-maintenance-finished` because a
completed run advances the watermark and rewrites the audit record. It is the
only retention hook that can write; the read-only counterpart is
[[src/hooks/useRetentionCutoff.ts#useRetentionCutoff]], described in
[[frontend#Frontend#Components#Retention Degradation]].

The fifth hook, `useUiPrefs`, is gone. It carried the split-pane layout mode, the usage-row time mode, and Live/Analytics panel visibility — every one of which the widget redesign deleted — so the hook, the `UiPrefs` type, its Settings controls, and the frontend-emitted `ui-prefs-updated` event were removed together rather than left as settings that configure nothing.

### Data Fetching Hooks

Hooks that invoke Tauri commands and return async state (data, loading, error).

| Hook | Returns | Tauri Commands |
|------|---------|----------------|
| `useWidgetActivityStats` | Tool-call, turn, prompt, and reasoning totals with their series for the widget readouts, on the same grid; invalidated by token, transcript-analytics, and model-analytics events | `get_widget_activity_stats` |
| `useCodeStats` | Lines added/removed by language, plus the bucketed history the net-lines sparkline reads | `get_code_stats`, `get_code_stats_history` |
| `useCodeInsights` | Tokens-per-LOC and LOC-per-active-hour over the displayed window | `get_code_stats_history`, `get_token_history` |
| `useLlmRuntimeStats` | Cumulative runtime, session count, turn count, avg per turn, sparkline | `get_llm_runtime_stats` |
| `useBreakdownData` | Session/project/host/skill/hook breakdown rows for the widget's five breakdown modes | `get_session_breakdown`, `get_project_breakdown`, `get_host_breakdown`, `get_skill_breakdown`, `get_hook_breakdown` |
| `useModelAnalytics` | One model usage-overview snapshot per scope plus backfill state — see [[frontend#Frontend#Custom Hooks#Model Analytics Hook]] | `get_model_usage_overview`, `retry_model_history_backfill` |
| `useExploreSeries` | Every Explorer series on one shared daily grid (7d/30d/90d) — grouped token activity, total tokens, sessions/projects, net lines, tok/LOC, LOC/hr, LOC/run-hr, and daily runtime; see [[features#Features#Usage Explorer]] | `get_model_usage_overview`, `get_activity_series`, `get_llm_runtime_stats`, `get_token_history`, `get_code_stats_history` |
| `useContextSavingsStats` | Context savings summary, category-scoped time series, breakdowns, and recent events; subscribes to `context-savings-updated`. Powers the [[features#Widget Views#Context View]] and the Usage view's first insight candidate. | `get_context_savings_analytics` |
| `useRetentionCutoff` | Read-only retention watermark + window for the degradation treatment; re-reads on `retention-maintenance-finished` | `get_retention_policy` |
| `useSessionCodeStats` | Batch LOC stats per session (ref-cached) for session search | `get_batch_session_code_stats` |

[[src/hooks/widgetQueryPlan.ts#codeInsightsHistoryQueries]] is the pure range plan shared by hooks and the query-log tests. For each displayed widget range it names only the exact two-period internal range (`2h`, `12h`, `2d`, or `14d`), and breakdown descriptors keep Skills on the selected range.

The hooks the deleted analytics pane owned — `useAnalyticsData`, `useTokenData`, `useLiveSummaryData`, `useSessionHealth`, `useActivityPattern`, `useEfficiencyStats`, `useVelocityStats`, `useCacheEfficiency`, `useSessionSubagents`, `useSkillProjects`, `useModelSessions`, `useSessionModelHistory` — were removed with it. The widget reads `get_token_stats` directly for its footer totals rather than reviving a history hook for three numbers.

[[src/hooks/useCachedInvoke.ts#useCachedInvoke]] is the shared cache primitive
for `useModelAnalytics`, `useWidgetSeries`, `useCodeStats`,
`useCodeInsights`, `useLlmRuntimeStats`, `useContextSavingsStats`,
`useExploreSeries` and `useBreakdownData`. Its optional `pollMs` owns the common fallback interval, so
callers declare cadence without each implementing timer lifecycle.
[[src/hooks/cachedInvokeStore.ts#CachedInvokeStore]] keys
entries by logical command plus stable serialized arguments, retains accepted
data for 45 seconds, shares identical in-flight requests, and never promotes a
rejection to cached data. Fresh remounts read the module entry with zero IPC;
stale entries still render while a background revalidation waits for the
shared cadence. Explicit Retry bypasses that delay, while equal responses keep
their prior object identity. See [[frontend-cache-tests#Frontend Invoke Cache Tests]].

[[src/hooks/useCachedInvokeEvents.ts#useCachedInvokeEvents]] owns the widget's
push listeners. Desktop Manage mounts its own listener for Explore because
its window has a separate cache. Inactive entries are invalidated even with
no React subscriber. Only mounted keys join one non-extending fan-out window, whose
minimum interval is 5,000 ms; continuous events produce periodic refreshes
instead of starving a trailing debounce. Hidden windows mark entries stale
without querying and refresh mounted stale entries when visible again. Async
listener registration and module timers clean up under Strict Mode, while
settled data survives the unmount. Listener promise settlement never
invalidates entries; only an emitted event does. `tokens-updated`,
`sessions-index-updated`, `transcript-analytics-updated`,
`context-savings-updated`, `hooks-observed-updated`, `sessions-live-updated`,
and data-changing `model-analytics-updated` events each invalidate only hooks
that declared that dependency. Mounted session breakdowns refresh immediately
after `transcript-analytics-updated`; sibling analytics queries keep the shared
five-second fan-out. Sessions and Hooks both declare `hooks-observed-updated`,
so accepted lifecycle changes join that normal fan-out without a
feature-specific timer or polling path. Only the Sessions breakdown declares
`sessions-live-updated`, so an agent opening or closing reaches the rows on the
same fan-out, already coalesced by the watcher's admission window upstream.


### State Pattern

Hooks follow a consistent async state pattern: `useState` for data/loading/error, `useRef` for initial load tracking, `useEffect` for fetching and event cleanup, and shared fallback polling where time-window data needs it.

### Model Analytics Hook

`useModelAnalytics` keeps usage-overview and backfill retry state independent so a failed refresh cannot replace the last successfully loaded same-scope overview.

[[src/hooks/useModelAnalytics.ts#useModelAnalytics]] takes `(range, provider, active)`, fetches one `get_model_usage_overview` snapshot per scope, and exposes separate initial-loading, refresh-loading, structured-error, and Retry state. Its command-and-args cache preserves the last accepted overview across view switches and keeps stale data beside refresh errors. Backfill status persists across scope changes from accepted snapshots and the structured retry response; generation, lifecycle, inventory, and monotonic progress outrank wall-clock timestamps so clock rollback cannot hide completion. The guarded Retry remains immediate and never clears recovered overview data. Central event invalidation ignores `model-analytics-updated` events with `dataChanged === false`; data-changing events join the widget's shared five-second fan-out window, while the 60-second fallback poll pauses when the panel or document is hidden and replays once when observable. The Usage graph and [[lat.md/frontend#Frontend#Components#Widget View Region#Models View]] each use this one snapshot; chart-group selection is client-side and does not refetch it.

### Context

React Context providers used across the frontend for shared state.

- **ToastProvider** (`src/hooks/useToast.tsx`) — Notification system via React Context. Provides `toast(level, message)` to any component.

## Type Definitions

[[src/types.ts]] contains shared TypeScript types mirroring the Rust models in [[src-tauri/src/models.rs]].

Key type categories: usage/token tracking (`UsageBucket`, `TokenDataPoint`, `TokenStats`, `ProviderCredits`, `LimitReset`), context savings (`ContextSavingsAnalytics`, `ContextSavingsEvent`), indicator state (`IndicatorPrimaryProvider`, `IndicatorMetric`, `StatusIndicatorState`), model analytics (`ModelUsageOverviewResponse`, `ModelAnalyticsError`), and session search (`SearchHit`, `SearchResults`, `SessionContext`). `IntegrationProvider` includes `pi`; shared provider utilities assign its label, order, and `--provider-pi` hue lookup while Limits omits it because Pi has no quota API.

Display enums: `RangeType` (now carrying the widget's `6h` step), `BreakdownMode`, `SortMode`. `TimeMode` and `AnalyticsTab` went with the usage-row time modes and the analytics tab bar. `RangeType` carries the all-range retention invariant in its doc comment. `SessionBreakdown` carries separate family, root-turn, retained-agent-total, and current-open-agent runtime contracts described in [[frontend#Frontend#Components#Observed Agent Runtime Rows]]; `SessionCodeStats` retains its independent retention note.

Retention types (`RetentionPolicy`, `RetentionPreview`, `RetentionAuditRecord`, `RetentionMaintenanceProgress`, `RetentionMaintenanceResult`) mirror [[src-tauri/src/retention.rs]] and keep snake_case because they arrive straight off `invoke()` with no mapping layer.

## Styling

Pure CSS with no framework, organized around a `:root` design-token layer in `src/styles/index.css` per DESIGN.md.

The widget paints the Flat Polish surface `--surface` (`#14181f`) with the `--text` (`#c9d1d9`) ladder at a 10px base; the windows DESIGN.md §6 defers still paint the `--console-black` (`#121216`) canvas at 11px.

### Typography

Body/UI text is **Geist** and monospace contexts (ids, code, paths) are **Geist Mono** — both self-hosted variable fonts (weights 100–900) with system stacks as fallback.

Both are vendored from the `geist` npm package into `src/assets/fonts/` (`Geist-Variable.woff2`, `GeistMono-Variable.woff2`) and declared via `@font-face` in `index.css` with `font-display: swap`. Every window stylesheet's mono stack leads with `"Geist Mono"`.

### Design Tokens

The canonical palette lives as `:root` CSS custom properties in `src/styles/index.css`, following DESIGN.md. Because [[src/main.tsx]] loads `index.css` for every window, these tokens are global to all stylesheets.

Tokens cover backgrounds (`--console-black`, `--panel-deep`, `--panel-raised`, `--card-graphite`, `--slate-input`, `--graphite-line`), the Graphite Stack line ladder (`--hairline`, `--hairline-strong`) and its interaction fills (`--fill-ghost`, `--fill-hover`), text (`--readout`, `--readout-bright`, `--label`, `--label-faint`), the status meter (`--meter-green` / `--meter-amber` / `--meter-red`), accents (`--signal-blue` / `--signal-cyan` / `--signal-violet` / `--signal-orchid`), provider identity (`--provider-claude` / `--provider-codex` / `--provider-pi` / `--provider-minimax` / `--provider-agent`), and `--radius-*` / `--space-*` scales. Every window stylesheet reads its palette from these vars. The former Tokyo-night palette and divergent green and lifecycle colors, plus the GitHub-dark insight-card/tooltip sub-palette and assorted near-whites (`index.css`, `settings.css`) have all been unified onto the canonical tokens. The only remaining color literals are neutral white/black alpha — the dimming ladder — and one intentional lighter-green toggle-hover tint.

`--hairline` and `--hairline-strong` are the line ladder for the windows DESIGN.md §6 defers — Manage and release-notes. `--hairline` is an alias of `--graphite-line` (`#21262d`) rather than the Flat Polish `--line`, because §6 forbids back-porting Flat Polish tokens piecemeal into a legacy window: a window converts in one pass or not at all. `--hairline-strong` (`rgba(255, 255, 255, 0.18)`) is the hover step under it. Both were referenced by `manage.css` long before they were defined, and an undefined `var()` makes the whole declaration compute to its initial value — so the Manage outer border, its titlebar rule, and the rail divider were silently dropped at every size until the tokens landed.

`--fill-ghost` (`rgba(255, 255, 255, 0.04)`) and `--fill-hover` (`rgba(255, 255, 255, 0.08)`) are the interaction fills under that same line ladder, and share its reasoning: declared as independent white-alpha steps rather than aliased to the Flat Polish `--hover`, because §6 forbids piecemeal back-porting. Despite the names, `--fill-ghost` is the lighter *hover* step and `--fill-hover` the heavier *selected/active* step — 4% is the DESIGN.md §2 hover fill and 8% its "selected is an 8% white fill" rule, giving a 4 → 8 → 18 alpha ladder with `--hairline-strong`. Both stay grayscale, so a selected row never competes with the severity meter or the signal-blue active indicator. They too were referenced before they were defined — and unlike the hairlines, every reference was bare with no `var()` fallback, so the Manage rail hover and active item, the ⌘K palette's active row, the Manage close button, and the rail back button painted no fill at all: selection was carried only by the text-color shift and the blue left-edge indicator.

A second token block in the same `:root` carries the Flat Polish system that DESIGN.md now describes as the whole app's target: the flat surface pair (`--surface` `#14181f`, `--inset`), hairline and hover alphas (`--line`, `--line-soft`, `--hover`), a brightness-first text ladder (`--text-hi`, `--text`, `--faint`), six metric hues (`--metric-runtime`, `--metric-tok-per-loc`, `--metric-loc-per-hr`, `--metric-sessions`, `--metric-projects`, `--metric-net-lines`), and three context-category hues (`--context-preserved`, `--context-retrieved`, `--context-routing`). Each Usage readout passes its hue through the cell as `currentColor`, so swatch and sparkline take it raw while the two text tiers `color-mix` it back toward the neutral ladder — value at 75% hue against `--text`, label at 45% against `--text-hi`. The raw hues sit at 0.30–0.65 relative luminance against `--text-hi`'s 0.84, and colored text at that gap loses its antialiased edge coverage and reads a size smaller; both mixes clear 7:1 on `--surface`, with the paler tier going to the 9px letterspaced label because the 15px value carries enough weight to hold the saturated one. Delta status remains on the separate meter tokens, so identity never reads as state. Context split segments and LIMITS' named window labels reuse the same category tokens without changing their own neutral values. Provider hues are reused unchanged from the block above. The Graphite Stack block survives only for the windows DESIGN.md §6 defers; new surfaces are built on `--surface`.

Alongside them, `index.css` defines the widget's shared primitives: `.wg-key` keycaps, `.wg-toggles`/`.wg-toggle` strips, the `.wg-pill` sync/status pill, `.wg-rule` hairline, `.wg-state` per-band empty/loading/error boxes, `.wg-skeleton` shapes, the `.wg-bar` utilization bar, and the `viz-*` classes the kit renders into. Accessibility is enforced through the selectors rather than left to callers: a toggle only renders as selected under `[aria-pressed="true"]`, the pill's degraded variants key off `data-state`, and the pulse and skeleton animations are wrapped in `prefers-reduced-motion: no-preference`.

### Stylesheets

Per-window CSS files under `src/styles/`, each scoped to a specific feature domain.

| File | Lines | Scope |
|------|-------|-------|
| `src/styles/index.css` | 3,723 | Design tokens, shared chrome, and every widget section |
| `src/styles/settings.css` | 628 | Settings tabs |
| `src/styles/sessions.css` | 511 | Session search section |
| `src/styles/manage.css` | 469 | Manage workspace rail and embedded-section chrome |
| `src/styles/explore.css` | 529 | Explore section: overlay chart card, series panel, correlation strip |

Widget styles live as sections inside `index.css` rather than a separate `widget.css`: one global stylesheet is a constitution constraint, and the widget's rules need the same `:root` tokens every other window reads.

### Color System

Semantic palette, drawn from the `:root` tokens. Status color is reserved; identity color is fixed per provider.

- **Status meter** (`--meter-green` `#34d399` < 50%, `--meter-amber` `#fbbf24` 50-80%, `--meter-red` `#f87171` >= 80%): utilization, trends, success/warning/error. Reserved for threshold state only.
- **Signal blue** (`--signal-blue` `#60a5fa`): accents, selection, focus rings, primary actions. The sessions search/filter focus and active-sort toggle use this — previously green, which collided with the meter.
- **Provider identity** — one fixed color per provider on every surface (widget limit rows, breakdown chips, session-search badges): Claude `--provider-claude` orange `#fb923c`, Codex `--provider-codex` blue `#60a5fa`, Pi `--provider-pi` dark green `#15803d`, MiniMax `--provider-minimax` violet `#a78bfa`, and sub-agent `--provider-agent` orchid `#c084fc`. Pi stays CIEDE2000 ΔE ≥ 20 from severity green in both the Graphite Stack and Flat Polish systems. Blue/orange is the colorblind-safe two-group pairing, deliberately redder than caution amber so identity never reuses a status hue; in the Models view, individual models render as rank-assigned shades of their provider's family ramp.
- **Metric identity** — each Usage readout carries one of six hues across its value, text label, swatch, sparkline stroke, and endpoint, with the two text tiers mixed toward the neutral ladder so colored type keeps its weight; context-category hues remain on their split-bar segments. A category that would otherwise want green/red (added versus removed lines) takes `--metric-net-lines` / `--metric-loc-per-hr` instead, because a category is not a threshold. Delta text still uses status tokens.
- **Limit-window identity** — 5-hour labels reuse Runtime light blue (`--metric-runtime` `#22d3ee`), 7-day labels Projects teal (`--metric-projects` `#2dd4bf`), and Fable labels Tokens-per-LOC purple (`--metric-tok-per-loc` `#a78bfa`). These category tokens are separate from the severity tokens. The semantic `data-window-kind` comes from canonical bucket keys, not display text. Raw labels and stable cell position remain non-color cues; unrecognized dynamic windows stay neutral.
- **Signal cyan** (`--signal-cyan` `#22d3ee`) carries Quill's brand mark and update invitation plus the runtime/throughput metric; the 5-hour limit label reuses that Runtime category token. It is never a provider hue and never interactive chrome.
- Memory type badges: blue (user), red (feedback), green (project), yellow (reference), purple (claude-md)

### Responsive Scaling

The widget main window resizes freely but its density does not scale with it, so the `--s` fit-to-height system and the per-layout `quill-size-*` sizes it depended on no longer have a consumer.

Type sizes, gutters, and the vertical ladder stay fixed at the 360px design width whatever the window measures.

Height behaves the same way: because the ladder is fixed, each view has one natural height at 360px wide rather than a range, which is what makes a static default honest. Usage is both the default and the tallest — 788px measured against the browser mock with its breakdown saturated at `BREAKDOWN_LIMIT` rows — while Models and Context measured shorter on the same fixtures. A default sized for Usage therefore clears every view, and the shorter ones simply leave surface below their last band rather than scrolling.

Bands absorb the width instead of scaling into it. The shell is a flex column at `height: 100vh`, the content column has no width of its own, `.wg-grid` splits into three `1fr` tracks, and rows are flex lines whose text cells carry `min-width: 0` so they ellipsize rather than push.

Absorbing width has a useful ceiling, and only the browser surface reaches it. A desktop window is dragged to a width the user chose, so it is left alone; a browser tab simply inherits the monitor, so `.wg-shell--web` caps at 640px and centres. Beyond that the bands are no longer absorbing width, they are diluting into it — measured against the mock at 360, 560, 640, 720, and 1440px, the limit meters and the readout grid are the first to go slack.

Height follows the same reasoning one step further. Capping width alone left the shell stretched to `100dvh` around content that ended at the footer, so above the cap it sizes to content and treats the viewport as a ceiling instead. That is the one place a Quill surface is a centred panel rather than a filled plane, and it is because a browser tab's dimensions are not a user's stated intent the way a dragged window's are. The one band with an intrinsic width wider than the 320px floor is `.wg-footer`, which wraps its Manage affordance onto a second line under that pressure; at the design width and above it stays a single 40px row. The `.wg-row` hover bleed (`margin: 0 -7px`) reports as horizontal overflow on `.wg-rows` at every width — it is contained by the band's 14px gutter and clipped by `.wg-scroll`, which is the intent.

Accessibility zoom is unaffected — [[src/main.tsx]] still applies Ctrl+`+`/`-`/`0` webview zoom per window, and the widget's content column scrolls so a zoomed-in layout stays reachable. No `--s` declaration survives in `src/styles/index.css`: the scaling system was deleted with the components that consumed it.

## Utilities

Shared formatting helpers under `src/utils/`. The chart helpers went with the charting library; the widget viz kit owns its own geometry.

| File | Exports |
|------|---------|
| `src/utils/format.ts` | `formatNumber()` (thousand separators), `formatDurationSecs()` (human-readable) |
| `src/utils/tokens.ts` | `formatTokenCount()` (1.2M, 5.4k display) |
| `src/utils/time.ts` | `timeAgo()` (ISO string to relative "5m ago") |
| `src/utils/providers.ts` | `providerLabel()`, `providerTag()`, `providerHue()` |
| `src/utils/retention.ts` | `isPruned()`, `formatRetentionCutoff()`, `PRUNED_PLACEHOLDER` — see [[frontend#Frontend#Components#Retention Degradation]] |
