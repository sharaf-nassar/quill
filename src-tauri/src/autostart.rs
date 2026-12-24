//! "Start on boot": a login-time autostart entry, on by default.
//!
//! `auto-launch` owns the per-OS entry: `~/.config/autostart/Quill.desktop` on
//! Linux, the `~/Library/LaunchAgents/Quill.plist` LaunchAgent on macOS. That
//! entry is the only on/off state. The settings table records just that the
//! default was applied, so a user who turns the option off is never
//! re-enabled on a later launch.

use std::path::PathBuf;
use std::sync::Mutex;

use auto_launch::{AutoLaunch, AutoLaunchBuilder, MacOSLaunchMode};

use crate::{appimage_integration, data_paths, get_storage};

/// Names the OS entry (`Quill.desktop` / `Quill.plist`).
const APP_NAME: &str = "Quill";

/// Present once the default was applied or the user made an explicit choice.
const DEFAULT_APPLIED_KEY: &str = "autostart.default_applied";

/// Serializes sync with the Settings toggle, so a sync that saw the entry
/// enabled cannot recreate it after the user turns it off.
static ENTRY_LOCK: Mutex<()> = Mutex::new(());

/// Only a packaged Linux or macOS build on the user's real profile owns the
/// entry. A dev or plain `cargo build` binary would point the installed app's
/// entry at a build directory, a demo run starts from an empty database and
/// would re-apply the default over an opt-out, and Windows is out of scope.
fn manages_entry() -> bool {
    cfg!(any(target_os = "linux", target_os = "macos"))
        && !tauri::is_dev()
        && !data_paths::demo_mode_active()
}

/// The executable the OS entry should launch.
///
/// An AppImage's `current_exe` is a per-run mount, so `$APPIMAGE` stands in for
/// it. The integrated copy wins over the running image because the integration
/// dialog tells the user the original download can be deleted.
fn launch_path() -> Result<PathBuf, String> {
    match std::env::var_os("APPIMAGE") {
        Some(appimage) => {
            Ok(appimage_integration::integrated_appimage()
                .unwrap_or_else(|| PathBuf::from(appimage)))
        }
        None => std::env::current_exe()
            .map_err(|e| format!("Could not resolve the Quill executable: {e}")),
    }
}

fn launcher() -> Result<AutoLaunch, String> {
    if !manages_entry() {
        return Err("Start on boot is unavailable in this build".to_string());
    }
    let path = launch_path()?;
    let path = path
        .to_str()
        .ok_or_else(|| format!("Quill's path is not valid UTF-8: {}", path.display()))?;
    AutoLaunchBuilder::new()
        .set_app_name(APP_NAME)
        .set_app_path(path)
        // The AppleScript login item triggers a System Events automation prompt.
        .set_macos_launch_mode(MacOSLaunchMode::LaunchAgent)
        .build()
        .map_err(|e| e.to_string())
}

/// Session tools on some Linux desktops (XFCE, Cinnamon, MATE) switch an
/// entry off by flagging it in place instead of deleting it. The file only
/// exists on Linux, so this is `false` elsewhere.
fn disabled_in_place() -> bool {
    dirs::home_dir()
        .and_then(|home| {
            let entry = home
                .join(".config")
                .join("autostart")
                .join(format!("{APP_NAME}.desktop"));
            std::fs::read_to_string(entry).ok()
        })
        .is_some_and(|entry| {
            entry
                .lines()
                .map(str::trim)
                .any(|line| line == "Hidden=true" || line.ends_with("Autostart-enabled=false"))
        })
}

fn sync_entry() -> Result<(), String> {
    let _guard = ENTRY_LOCK.lock().unwrap();
    let storage = get_storage()?;
    let launcher = launcher()?;
    // Not `get_setting`: it reports a failed read as absent, which would
    // re-apply the default over an opt-out.
    let first_run = storage
        .get_settings(&[DEFAULT_APPLIED_KEY])?
        .remove(DEFAULT_APPLIED_KEY)
        .flatten()
        .is_none();
    // An existing entry is rewritten so it follows the app when it moves,
    // unless the desktop disabled it. The default only fills a missing entry.
    let wanted = if launcher.is_enabled().map_err(|e| e.to_string())? {
        !disabled_in_place()
    } else {
        first_run
    };
    if wanted {
        launcher.enable().map_err(|e| e.to_string())?;
    }
    if first_run {
        storage.set_setting(DEFAULT_APPLIED_KEY, "1")?;
    }
    Ok(())
}

/// Enable the entry on the first packaged launch, and refresh an enabled
/// entry's path afterwards. Runs at startup and after AppImage integration.
/// Best-effort: a failure only means Quill does not start at the next login.
pub fn sync() {
    if !manages_entry() {
        return;
    }
    if let Err(error) = sync_entry() {
        log::warn!("Could not sync the start-on-boot entry: {error}");
    }
}

/// Whether Quill will start at login. Errors where the entry is not managed
/// (see [`manages_entry`]), which hides the Settings row.
#[tauri::command]
pub async fn get_autostart_enabled() -> Result<bool, String> {
    Ok(launcher()?.is_enabled().map_err(|e| e.to_string())? && !disabled_in_place())
}

#[tauri::command]
pub async fn set_autostart_enabled(enabled: bool) -> Result<(), String> {
    let _guard = ENTRY_LOCK.lock().unwrap();
    let launcher = launcher()?;
    // Marker first: if it cannot be written the entry stays as displayed, and
    // an explicit choice settles the default even when applying it fails.
    get_storage()?.set_setting(DEFAULT_APPLIED_KEY, "1")?;
    if enabled {
        launcher.enable()
    } else {
        launcher.disable()
    }
    .map_err(|e| e.to_string())
}
