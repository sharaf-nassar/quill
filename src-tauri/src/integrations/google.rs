use crate::integrations::types::{IntegrationProvider, ProviderSetupState, ProviderStatus};
use crate::models::GoogleSignIn;
use crate::storage::Storage;
use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Mutex;
use tokio::sync::oneshot;

/// Pi's provider id for the Google AI Ultra plan sign-in.
pub(crate) const PI_PROVIDER: &str = "google-ai-ultra";

/// Cancels the running sign-in. A finished sign-in leaves a closed sender
/// behind; sending to it is a no-op.
static SIGN_IN_CANCEL: Mutex<Option<oneshot::Sender<()>>> = Mutex::new(None);

// @lat: [[features#Features#Live Usage View#Google AI Ultra Allowance]]
pub fn detect() -> Result<ProviderStatus, String> {
    // Google approves sign-in per app and Quill has no approved client, so
    // usage is read through the sign-ins Pi and the agy CLI hold. Either one
    // is enough.
    let (pi_path, mut attempts) = crate::config::resolve_command_path_with_attempts("pi");
    let (agy_path, agy_attempts) = crate::config::resolve_command_path_with_attempts("agy");
    attempts.extend(agy_attempts);
    let detected = pi_path.is_some() || agy_path.is_some();
    Ok(ProviderStatus {
        provider: IntegrationProvider::Google,
        detected_cli: detected,
        detected_home: detected,
        enabled: false,
        setup_state: if detected {
            ProviderSetupState::Installed
        } else {
            ProviderSetupState::NotInstalled
        },
        user_has_made_choice: false,
        last_error: None,
        last_verified_at: Some(Utc::now().to_rfc3339()),
        last_detection_attempts: if detected { Vec::new() } else { attempts },
    })
}

const SIGN_IN_KEY: &str = "integration.google.sign_in.v1";
/// Google ends this plan's sign-in seven days after consent; no token refresh
/// extends it.
const SIGN_IN_LIFETIME: TimeDelta = TimeDelta::days(7);

#[derive(Serialize, Deserialize)]
struct SignInRecord {
    at: DateTime<Utc>,
    exact: bool,
}

fn load_sign_in(storage: &Storage) -> Option<SignInRecord> {
    let json = storage.get_setting(SIGN_IN_KEY).ok().flatten()?;
    serde_json::from_str(&json).ok()
}

fn store_sign_in(storage: &Storage, exact: bool) -> Result<(), String> {
    let record = SignInRecord {
        at: Utc::now(),
        exact,
    };
    let json = serde_json::to_string(&record).map_err(|error| error.to_string())?;
    storage.set_setting(SIGN_IN_KEY, &json)
}

/// Quill ran this sign-in, so its start is exact.
pub(crate) fn record_sign_in(storage: &Storage) -> Result<(), String> {
    store_sign_in(storage, true)
}

/// A poll saw a working token. Without a live record the sign-in began at
/// some earlier moment outside Quill, so now only bounds its expiry from above.
pub(crate) fn observe_signed_in(storage: &Storage) -> Result<(), String> {
    if load_sign_in(storage).is_some_and(|record| record.at + SIGN_IN_LIFETIME > Utc::now()) {
        return Ok(());
    }
    store_sign_in(storage, false)
}

pub(crate) fn clear_sign_in(storage: &Storage) -> Result<(), String> {
    storage.delete_setting(SIGN_IN_KEY)
}

/// Bucket keys read from the agy CLI carry this prefix. Every other Google
/// bucket is read through Pi.
pub(crate) const AGY_BUCKET_PREFIX: &str = "agy_";

/// Set while the last poll found agy signed in, so a restart knows whether
/// the stored agy buckets still belong to a live sign-in.
const AGY_SIGNED_IN_KEY: &str = "integration.google.agy_signed_in.v1";

pub(crate) fn agy_signed_in(storage: &Storage) -> bool {
    matches!(storage.get_setting(AGY_SIGNED_IN_KEY), Ok(Some(_)))
}

pub(crate) fn observe_agy_signed_in(storage: &Storage) -> Result<(), String> {
    if agy_signed_in(storage) {
        return Ok(());
    }
    storage.set_setting(AGY_SIGNED_IN_KEY, "1")
}

pub(crate) fn clear_agy_sign_in(storage: &Storage) -> Result<(), String> {
    storage.delete_setting(AGY_SIGNED_IN_KEY)
}

/// The agy CLI's own quota report, as the JSON it prints. `Ok(None)` when agy
/// is not installed or not signed in.
// @lat: [[features#Features#Live Usage View#Google AI Ultra Allowance#agy quota]]
pub(crate) async fn agy_usage() -> Result<Option<serde_json::Value>, String> {
    let Some(cli_path) = crate::config::resolve_command_path("agy") else {
        return Ok(None);
    };
    // agy documents this probe: it exits 0 only when signed in. Asking a
    // signed-out agy for usage on every poll is not known to stay silent.
    if !run_agy(&cli_path, &["login", "--status"])
        .await?
        .status
        .success()
    {
        return Ok(None);
    }
    let output = run_agy(&cli_path, &["usage", "--json"]).await?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let reason = stderr.lines().map(str::trim).rfind(|line| !line.is_empty());
        return Err(match reason {
            Some(reason) => format!("agy usage failed: {reason:.300}"),
            None => "agy usage failed.".to_string(),
        });
    }
    serde_json::from_slice(&output.stdout)
        .map(Some)
        .map_err(|error| format!("agy usage returned unreadable output: {error}"))
}

async fn run_agy(cli_path: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    let mut command = tokio::process::Command::from(crate::config::external_command(cli_path));
    command
        // Otherwise every poll leaves a file in agy's log directory and
        // repoints the `cli.log` link the user reads.
        .args([
            "--log-file",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        ])
        .args(args)
        .env("PATH", crate::config::path_for_resolved_command(cli_path))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let child = command
        .spawn()
        .map_err(|error| format!("Failed to run agy: {error}"))?;
    tokio::time::timeout(std::time::Duration::from_secs(20), child.wait_with_output())
        .await
        .map_err(|_| "agy timed out".to_string())?
        .map_err(|error| format!("agy failed: {error}"))
}

// @lat: [[features#Features#Live Usage View#Google AI Ultra Allowance#Sign-in expiry]]
pub(crate) fn sign_in_expiry(storage: &Storage) -> Option<GoogleSignIn> {
    let record = load_sign_in(storage)?;
    Some(GoogleSignIn {
        expires_at: (record.at + SIGN_IN_LIFETIME).to_rfc3339(),
        exact: record.exact,
    })
}

/// Watch Pi's credential file so a sign-in or sign-out made in Pi shows up at
/// once instead of at the next poll. Only change events are observed: the
/// file is never read. The watch ends when the returned watcher is dropped.
// @lat: [[features#Features#Live Usage View#Google AI Ultra Allowance#Signed out]]
pub(crate) fn watch_pi_credentials(
    on_change: impl Fn() + Send + 'static,
) -> Result<notify::RecommendedWatcher, String> {
    use notify::{RecursiveMode, Watcher};

    let dir = super::pi::configured_config_dir()?;
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else {
            return;
        };
        let credentials = event
            .paths
            .iter()
            .any(|path| path.file_name() == Some(std::ffi::OsStr::new("auth.json")));
        if credentials && !event.kind.is_access() {
            on_change();
        }
    })
    .map_err(|error| format!("Failed to watch Pi credentials: {error}"))?;
    // The directory, not the file: Pi may replace the file rather than write it.
    watcher
        .watch(&dir, RecursiveMode::NonRecursive)
        .map_err(|error| format!("Failed to watch {}: {error}", dir.display()))?;
    Ok(watcher)
}

pub(crate) fn cancel_sign_in() {
    if let Some(cancel) = SIGN_IN_CANCEL.lock().unwrap().take() {
        let _ = cancel.send(());
    }
}

/// Run Pi's own Google sign-in: Pi opens the browser, receives the callback,
/// and stores the credential. Quill only starts it and waits.
// @lat: [[features#Features#Live Usage View#Google AI Ultra Allowance#Sign-in from Quill]]
pub(crate) async fn sign_in() -> Result<(), String> {
    let cli_path = crate::config::resolve_command_path("pi")
        .ok_or_else(|| "Pi CLI was not found in PATH".to_string())?;
    let (cancel_tx, cancel_rx) = oneshot::channel();
    // A new request supersedes one left waiting, such as after its window closed.
    let previous = SIGN_IN_CANCEL.lock().unwrap().replace(cancel_tx);
    if let Some(previous) = previous {
        let _ = previous.send(());
    }
    run_pi_login(&cli_path, cancel_rx).await
}

#[cfg(unix)]
async fn run_pi_login(cli_path: &Path, cancel: oneshot::Receiver<()>) -> Result<(), String> {
    use std::io::Read;
    use std::process::Stdio;
    use std::time::Duration;

    // Pi waits ten minutes for the browser callback; outlast it so Pi's own
    // timeout message wins.
    const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(11 * 60);

    // Pi refuses an account sign-in unless stdin and stdout are terminals.
    let nix::pty::OpenptyResult { master, slave } = nix::pty::openpty(None, None)
        .map_err(|error| format!("Failed to open a terminal for Pi sign-in: {error}"))?;
    let terminal = || {
        slave
            .try_clone()
            .map(Stdio::from)
            .map_err(|error| format!("Failed to open a terminal for Pi sign-in: {error}"))
    };
    let mut command = tokio::process::Command::from(crate::config::external_command(cli_path));
    command
        .args(["auth", "login", PI_PROVIDER])
        .env("PATH", crate::config::path_for_resolved_command(cli_path))
        .stdin(terminal()?)
        .stdout(terminal()?)
        .stderr(terminal()?)
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|error| format!("Failed to run Pi sign-in: {error}"))?;
    // The reader below ends only once every terminal handle but Pi's is closed.
    drop(command);
    drop(slave);

    // A plain thread, not a runtime task: a browser helper that inherits the
    // terminal can keep this read open long after Pi exits.
    let mut master = std::fs::File::from(master);
    let output = std::sync::Arc::new(Mutex::new(Vec::new()));
    let (drained_tx, drained_rx) = oneshot::channel();
    let sink = output.clone();
    std::thread::spawn(move || {
        let mut chunk = [0u8; 1024];
        // A closed terminal reads as end-of-file on macOS and as an error on Linux.
        while let Ok(read @ 1..) = master.read(&mut chunk) {
            let mut text = sink.lock().unwrap();
            text.extend_from_slice(&chunk[..read]);
            if text.len() > 64 * 1024 {
                text.drain(..32 * 1024);
            }
        }
        let _ = drained_tx.send(());
    });

    let status = tokio::select! {
        status = child.wait() => {
            status.map_err(|error| format!("Pi sign-in failed: {error}"))?
        }
        _ = cancel => {
            let _ = child.kill().await;
            return Err("Sign-in cancelled.".to_string());
        }
        () = tokio::time::sleep(SIGN_IN_TIMEOUT) => {
            let _ = child.kill().await;
            return Err("Google sign-in timed out.".to_string());
        }
    };
    if status.success() {
        return Ok(());
    }
    let _ = tokio::time::timeout(Duration::from_secs(2), drained_rx).await;
    let output = output.lock().unwrap().clone();
    Err(last_terminal_line(&output).unwrap_or_else(|| "Pi sign-in failed.".to_string()))
}

#[cfg(not(unix))]
async fn run_pi_login(_cli_path: &Path, _cancel: oneshot::Receiver<()>) -> Result<(), String> {
    Err(format!(
        "Signing in from Quill needs Linux or macOS. Run: pi auth login {PI_PROVIDER}"
    ))
}

/// Pi prints its failure reason last. Strip the terminal control sequences
/// around it so the line can be shown as a plain message.
#[cfg(unix)]
fn last_terminal_line(output: &[u8]) -> Option<String> {
    static CONTROL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]").expect("valid control sequence pattern")
    });
    let text = String::from_utf8_lossy(output);
    let text = CONTROL.replace_all(&text, "");
    text.split(['\n', '\r'])
        .map(|line| line.trim_matches(|c: char| c.is_control() || c.is_whitespace()))
        .rfind(|line| !line.is_empty())
        .map(|line| line.chars().take(300).collect())
}
