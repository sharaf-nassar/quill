//! App updates: the periodic release check, the status the widget renders,
//! and the one install-and-relaunch path shared by the titlebar button, the
//! tray dialog, and the opt-in automatic install.
//!
//! Rust owns all of it so the check keeps running while the widget is hidden
//! in the tray, and so two installs can never run at once.

#[cfg(unix)]
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use chrono::Utc;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::live_tracker::LiveTracker;
use crate::{data_paths, get_storage, read_bool_setting};

/// Emitted with an [`AppUpdateStatus`] whenever it changes.
const STATUS_EVENT: &str = "app-update-status";

/// The one version the automatic path has tried to install. See
/// [`auto_install`] for why a version gets a single attempt.
const AUTO_ATTEMPTED_VERSION_KEY: &str = "updates.auto_install_attempted_version";

/// Lets startup work settle before the first network request.
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(15);
const CHECK_INTERVAL: Duration = Duration::from_secs(4 * 60 * 60);
/// How long after startup the automatic path stays off. The live tracker's
/// cold sweep has to finish before [`is_idle`] can see running agents, and a
/// restart seconds after someone opens Quill is an interruption.
const AUTO_INSTALL_WARMUP: Duration = Duration::from_secs(5 * 60);
/// A peer that accepts the connection and then goes silent would otherwise
/// hang the check loop, or hold an install open, until Quill restarts.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const READ_STALL_TIMEOUT: Duration = Duration::from_secs(60);
/// How often a found release is re-tested against [`is_idle`], and how soon
/// the Settings toggle takes effect.
const TICK: Duration = Duration::from_secs(60);

static AVAILABLE_VERSION: Mutex<Option<String>> = Mutex::new(None);
static INSTALLING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateStatus {
    /// The newer release the last successful check found, if any.
    version: Option<String>,
    /// A download or install is running, whoever started it.
    installing: bool,
    /// Whether this build can install a release with nobody at the keyboard.
    auto_install_supported: bool,
}

fn status(available: &Option<String>) -> AppUpdateStatus {
    AppUpdateStatus {
        version: available.clone(),
        installing: INSTALLING.load(Ordering::Acquire),
        auto_install_supported: unattended_install_supported(),
    }
}

fn available_version() -> Option<String> {
    AVAILABLE_VERSION.lock().unwrap().clone()
}

fn publish(app: &AppHandle) {
    // Held across the emit, so two publishers cannot deliver the older
    // snapshot last.
    let available = AVAILABLE_VERSION.lock().unwrap();
    if let Err(error) = app.emit(STATUS_EVENT, status(&available)) {
        log::warn!("Failed to emit {STATUS_EVENT}: {error}");
    }
}

/// Whether this build can install a release with nobody at the keyboard. A
/// dev or demo run must never replace the installed app.
fn unattended_install_supported() -> bool {
    !tauri::is_dev() && !data_paths::demo_mode_active() && install_needs_no_password()
}

fn install_needs_no_password() -> bool {
    // Outside an AppImage the Linux updater installs a package through
    // `pkexec`, which stops for a password.
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("APPIMAGE").is_some_and(|appimage| user_can_replace(Path::new(&appimage)))
    }
    // A bundle the user cannot move makes the updater block the main thread
    // on an administrator prompt. The bundle is three levels above
    // `Quill.app/Contents/MacOS/<binary>`.
    #[cfg(target_os = "macos")]
    {
        std::env::current_exe()
            .is_ok_and(|exe| exe.ancestors().nth(3).is_some_and(user_can_replace))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        true
    }
}

/// Whether the updater can swap `target` (the AppImage, or the macOS app
/// bundle) with the user's own rights. It renames the target out of its
/// directory, and moving a directory also rewrites its `..` entry.
#[cfg(unix)]
fn user_can_replace(target: &Path) -> bool {
    use nix::unistd::{AccessFlags, access};

    let writable = |path: &Path| access(path, AccessFlags::W_OK).is_ok();
    target.parent().is_some_and(writable) && (!target.is_dir() || writable(target))
}

/// Ask the release feed for a newer version and record the answer. A failed
/// check keeps the last known answer.
async fn check(app: &AppHandle) -> Result<Option<Update>, String> {
    let update = app
        .updater_builder()
        // `Update` carries this client setup into the download.
        .configure_client(|client| {
            client
                .connect_timeout(CONNECT_TIMEOUT)
                .read_timeout(READ_STALL_TIMEOUT)
        })
        .build()
        .map_err(|e| format!("Failed to create updater: {e}"))?
        .check()
        .await
        .map_err(|e| format!("Failed to check for updates: {e}"))?;
    let version = update.as_ref().map(|update| update.version.clone());
    let changed = {
        let mut available = AVAILABLE_VERSION.lock().unwrap();
        let changed = *available != version;
        available.clone_from(&version);
        changed
    };
    if changed {
        if let Some(version) = &version {
            log::info!("Update available: {version}");
        }
        publish(app);
    }
    Ok(update)
}

/// Held for one download-and-install. Dropping it on a failure reopens the
/// titlebar button; a success exits the process first.
struct InstallGuard<'a>(&'a AppHandle);

impl<'a> InstallGuard<'a> {
    fn begin(app: &'a AppHandle) -> Result<Self, String> {
        INSTALLING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| "An update is already being installed".to_string())?;
        publish(app);
        Ok(Self(app))
    }
}

impl Drop for InstallGuard<'_> {
    fn drop(&mut self) {
        INSTALLING.store(false, Ordering::Release);
        publish(self.0);
    }
}

/// Fetch the release and verify its signature.
async fn download(update: &Update) -> Result<Vec<u8>, String> {
    update
        .download(|_, _| {}, || {})
        .await
        .map_err(|e| format!("Failed to download update {}: {e}", update.version))
}

/// Replace the installed app, then hand over to the new process.
///
/// The detached relaunch is what lets the new instance claim the
/// single-instance lock (see `spawn_delayed_relaunch`). On Windows the
/// installer exits this process and relaunches Quill itself, so `install`
/// never returns there.
async fn install_and_relaunch(
    app: &AppHandle,
    update: Update,
    bytes: Vec<u8>,
) -> Result<(), String> {
    let version = update.version.clone();
    // A multi-megabyte write, and on macOS possibly a wait on a system prompt.
    tauri::async_runtime::spawn_blocking(move || update.install(bytes))
        .await
        .map_err(|e| format!("Install task for update {version} failed: {e}"))?
        .map_err(|e| format!("Failed to install update {version}: {e}"))?;
    // The relaunch target is logged because a relaunch that fails leaves no
    // process behind to report it.
    let relaunch_binary = tauri::process::current_binary(&app.env())
        .map(|path| path.display().to_string())
        .unwrap_or_else(|error| format!("<unresolved: {error}>"));
    log::info!(
        "Update {version} installed; releasing single-instance lock and relaunching {relaunch_binary}"
    );
    crate::spawn_delayed_relaunch(app)?;
    app.exit(0);
    Ok(())
}

/// Install `update` because the user asked for it.
async fn install(app: &AppHandle, update: Update) -> Result<(), String> {
    let _guard = InstallGuard::begin(app)?;
    log::info!("Installing update {} on request", update.version);
    let bytes = download(&update).await?;
    install_and_relaunch(app, update, bytes).await
}

#[tauri::command]
pub async fn get_app_update_status() -> AppUpdateStatus {
    status(&available_version())
}

/// The titlebar update button. Re-checks so it installs the newest release,
/// not the one the button was drawn for.
#[tauri::command]
pub async fn install_app_update(app: AppHandle) -> Result<(), String> {
    let update = check(&app)
        .await?
        .ok_or_else(|| "No update available".to_string())?;
    install(&app, update).await
}

/// Tray "Check for Update": a native prompt for a found release, and an
/// explicit answer when there is none.
pub(crate) async fn check_from_tray(app: &AppHandle) {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    match check(app).await {
        Ok(Some(update)) => {
            let version = update.version.clone();
            let app_handle = app.clone();
            app.dialog()
                .message(format!("Version {version} is available. Install now?"))
                .title("Update Available")
                .buttons(MessageDialogButtons::OkCancelCustom(
                    "Install".into(),
                    "Not Now".into(),
                ))
                .show(move |confirmed| {
                    if confirmed {
                        tauri::async_runtime::spawn(async move {
                            if let Err(error) = install(&app_handle, update).await {
                                log::error!("{error}");
                                app_handle
                                    .dialog()
                                    .message(error)
                                    .title("Update Failed")
                                    .kind(MessageDialogKind::Error)
                                    .show(|_| {});
                            }
                        });
                    }
                });
        }
        Ok(None) => {
            app.dialog()
                .message("You're already running the latest version.")
                .title("No Update Available")
                .kind(MessageDialogKind::Info)
                .show(|_| {});
        }
        Err(error) => log::error!("{error}"),
    }
}

/// Whether a restart right now would interrupt nobody.
///
/// A restart closes every Quill window and takes the local server away from
/// running agents for a few seconds, so each of these holds an update back:
/// a window other than the widget, the widget having focus, a maintenance
/// run, and an agent session with recent activity. With activity tracking
/// off there are no sessions to consult and only the first three apply.
fn is_idle(app: &AppHandle) -> bool {
    let window_in_use = app.webview_windows().iter().any(|(label, window)| {
        if label == "main" {
            window.is_focused().unwrap_or(false)
        } else {
            window.is_visible().unwrap_or(true)
        }
    });
    if window_in_use || crate::ingest_is_quiesced() {
        return false;
    }
    !app.try_state::<Arc<LiveTracker>>()
        .is_some_and(|tracker| tracker.has_live_sessions(Utc::now()))
}

/// Whether the automatic path should install `version` now: the user opted
/// in, this version has not been tried yet, and nobody would be interrupted.
fn auto_install_due(app: &AppHandle, version: &str) -> bool {
    if !unattended_install_supported() {
        return false;
    }
    let Ok(storage) = get_storage() else {
        return false;
    };
    if !read_bool_setting(storage, crate::AUTO_UPDATE_KEY, false) {
        return false;
    }
    // Not `get_setting`: it reports a failed read as absent. A failed read
    // counts as already tried, because skipping one automatic install is
    // cheaper than repeating one.
    let untried = storage
        .get_settings(&[AUTO_ATTEMPTED_VERSION_KEY])
        .is_ok_and(|mut settings| {
            settings
                .remove(AUTO_ATTEMPTED_VERSION_KEY)
                .flatten()
                .as_deref()
                != Some(version)
        });
    untried && is_idle(app)
}

/// Install the newest release with nobody asking for it. `Ok` without a
/// restart means there was nothing left to install, or the idle window
/// closed first; the caller tries again on a later tick.
async fn auto_install(app: &AppHandle) -> Result<(), String> {
    // Re-checked, like the titlebar button: the release the loop last saw
    // can be hours old, and by now withdrawn or superseded.
    let Some(update) = check(app).await? else {
        return Ok(());
    };
    if !auto_install_due(app, &update.version) {
        return Ok(());
    }
    let _guard = InstallGuard::begin(app)?;
    log::info!("Installing update {} automatically", update.version);
    // shortcut: a download that outlasts the idle window is thrown away and
    // repeated later; keep the bytes on disk if that turns out to be common.
    let bytes = download(&update).await?;
    if !auto_install_due(app, &update.version) {
        log::info!(
            "Update {} deferred: Quill stopped being idle during the download",
            update.version
        );
        return Ok(());
    }
    // Recorded before the install, so a release that cannot be installed, or
    // that leaves the old version running, gets one automatic attempt instead
    // of a restart on every launch. The titlebar button still offers it.
    get_storage()?.set_setting(AUTO_ATTEMPTED_VERSION_KEY, &update.version)?;
    install_and_relaunch(app, update, bytes).await
}

/// Check for a release shortly after startup and every four hours, and
/// install a found one while [`auto_install_due`] holds.
pub(crate) fn spawn(app: AppHandle) {
    // A dev build would poll the installed app's release feed for a version
    // it can never install.
    if tauri::is_dev() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let started = Instant::now();
        tokio::time::sleep(FIRST_CHECK_DELAY).await;
        let mut next_check = Instant::now();
        // Set by a failed automatic install and cleared by the next periodic
        // check, so a release that keeps failing is not downloaded again
        // every minute.
        let mut auto_paused = false;
        loop {
            if Instant::now() >= next_check {
                next_check = Instant::now() + CHECK_INTERVAL;
                auto_paused = false;
                if let Err(error) = check(&app).await {
                    log::warn!("Update check skipped: {error}");
                }
            }
            // The shared version, so a release first found by a tray check
            // is installed too.
            if !auto_paused
                && started.elapsed() >= AUTO_INSTALL_WARMUP
                && let Some(version) = available_version()
                && auto_install_due(&app, &version)
                && let Err(error) = auto_install(&app).await
            {
                log::warn!("Automatic update failed: {error}");
                auto_paused = true;
            }
            tokio::time::sleep(TICK).await;
        }
    });
}
