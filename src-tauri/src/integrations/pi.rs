use crate::integrations::config_contract::remove_at as remove_file;
use crate::integrations::deploy::{
    FileSnapshots, deployment_stamp_current, deployment_stamp_matches, recover_staged_batch,
    write_deployment_stamp,
};
use crate::integrations::types::{IntegrationProvider, ProviderSetupState, ProviderStatus};
use crate::models::IntegrationFeatures;
use crate::storage::Storage;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tauri::Manager;

pub(crate) const INTEGRATION_STATE_VERSION: u8 = 2;
const MIN_PI_VERSION: (u64, u64, u64) = (0, 84, 0);
const CONFIG_DIR_ENV: &str = "PI_CODING_AGENT_DIR";
const SESSION_DIR_ENV: &str = "PI_CODING_AGENT_SESSION_DIR";
const EXTENSION_FILE: &str = "quill.ts";
const AGENTS_TEMPLATE_FILE: &str = "agents-md-section.md";
const QUILL_EXTENSION_HEADER: &str = "// quill-managed:pi";
const PAYLOAD_HEADER: &str = "// quill-managed-pi-payload: 3";
const QUILL_BUILD_SENTINEL: &str = "0.0.0-injected-by-ci";
const CONTEXT_HTTP_ENABLED_KEY: &str = "context_http.enabled";
const PI_REPORTER_ENABLED_KEY: &str = "pi_reporter.enabled";
const FEATURES_DECLARATION: &str = "const FEATURES";
const AGENTS_BLOCK_START: &str = "<!-- quill-managed:pi:start -->";
const AGENTS_APPENDED_START: &str = "<!-- quill-managed:pi:start:appended -->";
const AGENTS_BLOCK_END: &str = "<!-- quill-managed:pi:end -->";
const AGENTS_CONTEXT_START: &str = "<!-- quill-template:pi:context -->";

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct PiIntegrationState {
    pub(crate) version: u8,
    pub(crate) config_dir: PathBuf,
    pub(crate) session_dir: PathBuf,
    pub(crate) pi_version: String,
}

#[derive(Clone, Debug)]
struct PiInstallPaths {
    provider_root: PathBuf,
    config_dir: PathBuf,
    session_dir: PathBuf,
    quill_config: PathBuf,
    auth_secret: PathBuf,
}

impl PiInstallPaths {
    fn extensions_dir(&self) -> PathBuf {
        self.config_dir.join("extensions")
    }

    fn extension_path(&self) -> PathBuf {
        self.extensions_dir().join(EXTENSION_FILE)
    }

    fn agents_path(&self) -> PathBuf {
        self.config_dir.join("AGENTS.md")
    }

    fn state_path(&self) -> PathBuf {
        self.provider_root.join("integration-state.json")
    }

    fn stamp_path(&self) -> PathBuf {
        self.provider_root.join(".quill-deploy-stamp")
    }

    fn log_path(&self) -> PathBuf {
        self.quill_config.with_file_name("pi-extension.log")
    }
}

fn transaction_targets(provider_root: &Path) -> [PathBuf; 1] {
    [provider_root.join("configuration")]
}

pub fn detect() -> Result<ProviderStatus, String> {
    let (cli_path, attempts) = crate::config::resolve_command_path_with_attempts("pi");
    let paths = resolve_install_paths();
    let detected_home = paths.as_ref().is_ok_and(|paths| paths.config_dir.is_dir());
    let Some(cli_path) = cli_path else {
        return Ok(status_from_detection(
            false,
            detected_home,
            paths.map(|_| String::new()),
            attempts,
        ));
    };

    let version = paths.and_then(|paths| {
        read_pi_version(&cli_path).and_then(|version| {
            validate_pi_version(&version)?;
            verify_extensions_writable(&paths.extensions_dir())?;
            Ok(version)
        })
    });
    Ok(status_from_detection(
        true,
        detected_home,
        version,
        attempts,
    ))
}

fn status_from_detection(
    detected_cli: bool,
    detected_home: bool,
    version: Result<String, String>,
    attempts: Vec<String>,
) -> ProviderStatus {
    let (setup_state, last_error) = match version {
        Err(error) => (ProviderSetupState::Error, Some(error)),
        _ => (
            match (detected_cli, detected_home) {
                (true, true) => ProviderSetupState::Installed,
                (false, false) => ProviderSetupState::NotInstalled,
                _ => ProviderSetupState::Missing,
            },
            None,
        ),
    };
    ProviderStatus {
        provider: IntegrationProvider::Pi,
        detected_cli,
        detected_home,
        enabled: false,
        setup_state,
        user_has_made_choice: false,
        last_error,
        last_verified_at: Some(Utc::now().to_rfc3339()),
        last_detection_attempts: if detected_cli { Vec::new() } else { attempts },
    }
}

fn read_pi_version(cli_path: &Path) -> Result<String, String> {
    let output = crate::config::external_command(cli_path)
        .arg("--version")
        .env("PATH", crate::config::path_for_resolved_command(cli_path))
        .output()
        .map_err(|error| format!("Failed to run pi --version: {error}"))?;
    if !output.status.success() {
        return Err("pi --version exited with non-zero status".to_string());
    }
    String::from_utf8(output.stdout)
        .map(|output| output.trim().to_string())
        .map_err(|_| "pi --version returned non-UTF-8 output".to_string())
}

/// Export a refreshed subscription token through Pi's credential boundary.
/// The minimum supported Pi version includes this command, so Quill never
/// reads or writes Pi's refresh token directly.
pub(crate) async fn oauth_bearer_token(provider: &'static str) -> Result<String, String> {
    let cli_path = crate::config::resolve_command_path("pi")
        .ok_or_else(|| "Pi CLI was not found in PATH".to_string())?;
    let mut command = tokio::process::Command::from(crate::config::external_command(&cli_path));
    command
        .args([
            "auth",
            "print-bearer-token",
            "--provider",
            provider,
            "--min-expiry",
            "5m",
        ])
        .env("PATH", crate::config::path_for_resolved_command(&cli_path))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = command
        .spawn()
        .map_err(|error| format!("Failed to run Pi OAuth export: {error}"))?;
    let output = match tokio::time::timeout(Duration::from_secs(15), child.wait_with_output()).await
    {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => return Err(format!("Pi OAuth export failed: {error}")),
        Err(_) => return Err("Pi OAuth export timed out".to_string()),
    };
    if !output.status.success() {
        return Err(format!(
            "Pi has no usable OAuth bearer token for {provider}"
        ));
    }

    let token = String::from_utf8(output.stdout)
        .map_err(|_| "Pi OAuth export returned non-UTF-8 output".to_string())?;
    let token = token.trim();
    if token.is_empty() || token.chars().any(char::is_whitespace) {
        return Err("Pi OAuth export returned an invalid bearer token".to_string());
    }
    Ok(token.to_string())
}

fn validate_pi_version(output: &str) -> Result<String, String> {
    let raw = output
        .split_whitespace()
        .find(|part| {
            part.chars()
                .next()
                .is_some_and(|first| first.is_ascii_digit())
        })
        .ok_or_else(|| format!("Could not parse pi version: {output}"))?;
    let numeric = raw.split(['-', '+']).next().unwrap_or(raw);
    let mut parts = numeric.split('.');
    let version = (
        parts.next().and_then(|part| part.parse::<u64>().ok()),
        parts.next().and_then(|part| part.parse::<u64>().ok()),
        parts.next().and_then(|part| part.parse::<u64>().ok()),
    );
    let version = match version {
        (Some(major), Some(minor), Some(patch)) if parts.next().is_none() => (major, minor, patch),
        _ => return Err(format!("Could not parse pi version: {output}")),
    };
    if version < MIN_PI_VERSION {
        return Err(format!("Quill requires pi >= 0.84.0; found {numeric}"));
    }
    Ok(numeric.to_string())
}

// @lat: [[infrastructure#Infrastructure#Pi Integration Deployment]]
pub fn install(app: &tauri::AppHandle, features: IntegrationFeatures) -> Result<(), String> {
    let paths = resolve_install_paths()?;
    let cli_path = crate::config::resolve_command_path("pi")
        .ok_or_else(|| "Pi CLI was not found in PATH".to_string())?;
    let version = validate_pi_version(&read_pi_version(&cli_path)?)?;
    let bundle = pi_bundle(app)?;
    install_from_bundle(&bundle, &paths, &version, features, &Storage::init()?)
}

fn install_from_bundle(
    bundle: &Path,
    paths: &PiInstallPaths,
    version: &str,
    features: IntegrationFeatures,
    storage: &Storage,
) -> Result<(), String> {
    validate_pi_version(version)?;
    validate_directory_path(&paths.config_dir, "Pi config directory")?;
    validate_directory_path(&paths.session_dir, "Pi session directory")?;
    verify_extensions_writable(&paths.extensions_dir())?;
    let payload = render_extension(bundle, features)?;
    let extension = paths.extension_path();
    if read_optional_file(&extension)?.is_some_and(|bytes| !has_extension_header(&bytes)) {
        return Err(format!(
            "Pi extension {} exists but is not Quill-owned",
            extension.display()
        ));
    }
    load_state(&paths.state_path())?;
    let agents = resolved_agents_path(&paths.agents_path())?;
    let prior_settings = capture_reporter_settings(storage)?;
    let snapshots = capture_snapshots(paths, &agents, Some(extension.clone()), false)?;
    let setup = (|| {
        crate::integrations::config_contract::write_local_contract_at(
            &paths.quill_config,
            &paths.auth_secret,
            &crate::sessions::SessionIndex::local_hostname(),
            crate::integrations::config_contract::main_port(),
            crate::integrations::config_contract::context_port(),
        )?;
        write_reporter_enabled(&paths.quill_config, true)?;
        fs::create_dir_all(paths.extensions_dir()).map_err(|error| {
            format!(
                "Failed to create Pi extensions directory {}: {error}",
                paths.extensions_dir().display()
            )
        })?;
        fs::write(&extension, payload).map_err(|error| {
            format!(
                "Failed to install Pi extension {}: {error}",
                extension.display()
            )
        })?;
        storage.set_settings_atomically(&[
            (
                CONTEXT_HTTP_ENABLED_KEY,
                setting_value(features.context_preservation),
            ),
            (PI_REPORTER_ENABLED_KEY, "true"),
        ])?;
        update_agents_block(&agents, &bundle.join(AGENTS_TEMPLATE_FILE), features)?;
        write_integration_state(paths, version)?;
        verify_without_stamp(bundle, paths, features, storage)?;
        let stamp = current_stamp(bundle, version, features)?;
        write_deployment_stamp(&paths.provider_root, &stamp)?;
        Ok(())
    })();

    match setup {
        Ok(()) => snapshots
            .commit()
            .map_err(|error| restore_reporter_settings(storage, &prior_settings, error)),
        Err(error) => {
            let error = restore_reporter_settings(storage, &prior_settings, error);
            Err(snapshots.restore_with_error(error))
        }
    }
}

pub fn uninstall(remove_shared_config: bool) -> Result<(), String> {
    uninstall_with_paths(
        &resolve_install_paths()?,
        &Storage::init()?,
        remove_shared_config,
    )
}

fn uninstall_with_paths(
    paths: &PiInstallPaths,
    storage: &Storage,
    remove_shared_config: bool,
) -> Result<(), String> {
    load_state(&paths.state_path())?;
    let extension = owned_extension(paths)?.map(|_| paths.extension_path());
    let agents = resolved_agents_path(&paths.agents_path())?;
    let prior_settings = capture_reporter_settings(storage)?;
    let snapshots = capture_snapshots(paths, &agents, extension.clone(), true)?;
    let result = (|| {
        if let Some(path) = extension {
            remove_file(&path)?;
        }
        remove_agents_block(&agents, agents != paths.agents_path())?;
        for path in [paths.state_path(), paths.stamp_path(), paths.log_path()] {
            remove_file(&path)?;
        }
        // Pi is the only installed consumer of this listener today.
        storage.set_settings_atomically(&[
            (CONTEXT_HTTP_ENABLED_KEY, "false"),
            (PI_REPORTER_ENABLED_KEY, "false"),
        ])?;
        if remove_shared_config {
            remove_file(&paths.quill_config)?;
        } else {
            write_reporter_enabled(&paths.quill_config, false)?;
        }
        verify_uninstalled(paths, storage, remove_shared_config)?;
        Ok(())
    })();
    match result {
        Ok(()) => snapshots
            .commit()
            .map_err(|error| restore_reporter_settings(storage, &prior_settings, error)),
        Err(error) => {
            let error = restore_reporter_settings(storage, &prior_settings, error);
            Err(snapshots.restore_with_error(error))
        }
    }
}

fn is_local_config(value: &serde_json::Value) -> bool {
    value
        .get("url")
        .and_then(serde_json::Value::as_str)
        .and_then(|url| reqwest::Url::parse(url).ok())
        .and_then(|url| url.host_str().map(str::to_owned))
        .is_some_and(|host| matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1"))
}

fn write_reporter_enabled(config_path: &Path, enabled: bool) -> Result<(), String> {
    let mut value: serde_json::Value = serde_json::from_slice(
        &fs::read(config_path)
            .map_err(|error| format!("Failed to read {}: {error}", config_path.display()))?,
    )
    .map_err(|error| format!("Failed to parse {}: {error}", config_path.display()))?;
    if !is_local_config(&value) {
        return Ok(());
    }
    value
        .as_object_mut()
        .ok_or_else(|| format!("{} must contain a JSON object", config_path.display()))?
        .insert(
            "pi_reporter".to_string(),
            serde_json::json!({ "enabled": enabled }),
        );
    fs::write(
        config_path,
        serde_json::to_vec_pretty(&value)
            .map_err(|error| format!("Failed to serialize Pi config: {error}"))?,
    )
    .map_err(|error| format!("Failed to write {}: {error}", config_path.display()))
}

fn verify_reporter_enabled(config_path: &Path, enabled: bool) -> Result<(), String> {
    let value: serde_json::Value = serde_json::from_slice(
        &fs::read(config_path)
            .map_err(|error| format!("Failed to read {}: {error}", config_path.display()))?,
    )
    .map_err(|error| format!("Failed to parse {}: {error}", config_path.display()))?;
    if is_local_config(&value) && value["pi_reporter"]["enabled"] != enabled {
        return Err("Pi reporter enablement does not match integration state".to_string());
    }
    Ok(())
}

pub fn verify(app: &tauri::AppHandle, features: IntegrationFeatures) -> Result<(), String> {
    let paths = resolve_install_paths()?;
    verify_with_paths(&pi_bundle(app)?, &paths, features, &Storage::init()?)
}

fn verify_with_paths(
    bundle: &Path,
    paths: &PiInstallPaths,
    features: IntegrationFeatures,
    storage: &Storage,
) -> Result<(), String> {
    verify_without_stamp(bundle, paths, features, storage)?;
    let state = load_state(&paths.state_path())?
        .ok_or_else(|| "Pi integration state is missing".to_string())?;
    let stamp = current_stamp(bundle, &state.pi_version, features)?;
    if !deployment_stamp_matches(&paths.provider_root, &stamp) {
        return Err("Pi deployment stamp is stale".to_string());
    }
    Ok(())
}

fn verify_without_stamp(
    bundle: &Path,
    paths: &PiInstallPaths,
    features: IntegrationFeatures,
    storage: &Storage,
) -> Result<(), String> {
    let expected = render_extension(bundle, features)?;
    if owned_extension(paths)?.as_deref() != Some(expected.as_slice()) {
        return Err("Pi extension payload does not match this Quill build".to_string());
    }
    verify_agents_block(
        &resolved_agents_path(&paths.agents_path())?,
        &bundle.join(AGENTS_TEMPLATE_FILE),
        features,
    )?;
    let state = load_state(&paths.state_path())?
        .ok_or_else(|| "Pi integration state is missing".to_string())?;
    if state.config_dir != paths.config_dir || state.session_dir != paths.session_dir {
        return Err("Pi integration state does not match its install paths".to_string());
    }
    if storage.get_setting(CONTEXT_HTTP_ENABLED_KEY)?.as_deref()
        != Some(setting_value(features.context_preservation))
    {
        return Err(
            "Pi context HTTP listener setting does not match the deployed feature".to_string(),
        );
    }
    if storage.get_setting(PI_REPORTER_ENABLED_KEY)?.as_deref() != Some("true") {
        return Err("Pi reporter ingestion is disabled".to_string());
    }
    crate::integrations::config_contract::verify_local_contract_at(
        &paths.quill_config,
        &paths.auth_secret,
        &crate::sessions::SessionIndex::local_hostname(),
        crate::integrations::config_contract::main_port(),
        crate::integrations::config_contract::context_port(),
    )?;
    verify_reporter_enabled(&paths.quill_config, true)
}

pub(crate) fn deployment_is_current(app: &tauri::AppHandle, features: IntegrationFeatures) -> bool {
    verify(app, features).is_ok()
}

#[cfg(test)]
fn deployment_is_current_with_paths(
    bundle: &Path,
    paths: &PiInstallPaths,
    features: IntegrationFeatures,
    storage: &Storage,
) -> bool {
    verify_with_paths(bundle, paths, features, storage).is_ok()
}

pub(crate) fn recover_interrupted_install() -> Result<(), String> {
    let root = provider_root();
    validate_managed_directory(&root)?;
    recover_staged_batch(&transaction_targets(&root))?;
    // A failed rollback blocks shared mutations. A bad Pi profile only disables Pi.
    let installed = resolve_install_paths().and_then(|paths| owned_extension(&paths));
    reconcile_reporter_settings(installed, &Storage::init()?)
}

fn reconcile_reporter_settings(
    installed: Result<Option<Vec<u8>>, String>,
    storage: &Storage,
) -> Result<(), String> {
    let installed = installed.unwrap_or_else(|error| {
        log::warn!("Disabling Pi reporter until its deployment can be verified: {error}");
        None
    });
    let context_enabled = installed
        .as_deref()
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .is_some_and(deployed_context_preservation);
    storage.set_settings_atomically(&[
        (CONTEXT_HTTP_ENABLED_KEY, setting_value(context_enabled)),
        (PI_REPORTER_ENABLED_KEY, setting_value(installed.is_some())),
    ])
}

// Old extensions can still write markers until their Pi session reloads.
pub(crate) fn retire_obsolete_files() -> Result<(), String> {
    let root = quill_config_dir();
    validate_managed_directory(&root)?;
    let log = root.join("pi-extension.log");
    if entry_type(&log)?.is_some_and(|kind| kind.is_file()) {
        remove_file(&log)?;
    }
    let context = root.join("context");
    validate_managed_directory(&context)?;
    let markers = context.join("markers");
    validate_managed_directory(&markers)?;
    let entries = match fs::read_dir(&markers) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("Read Pi marker directory: {error}")),
    };
    for entry in entries {
        let entry = entry.map_err(|error| format!("Read Pi marker entry: {error}"))?;
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|name| name.strip_prefix("pi-")) else {
            continue;
        };
        if !(1..=120).contains(&id.len())
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            || !entry_type(&entry.path())?.is_some_and(|kind| kind.is_dir())
        {
            continue;
        }
        let marker = entry.path().join("tainted.json");
        if !entry_type(&marker)?.is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let file = fs::File::open(&marker)
            .map_err(|error| format!("Read {}: {error}", marker.display()))?;
        let Ok(state) = serde_json::from_reader::<_, serde_json::Value>(std::io::Read::take(
            file,
            2 * 1024 * 1024,
        )) else {
            continue;
        };
        if state.as_object().is_some_and(|fields| fields.len() == 1)
            && state["paths"].as_array().is_some_and(|paths| {
                paths.len() <= 256 && paths.iter().all(serde_json::Value::is_string)
            })
        {
            remove_file(&marker)?;
            // Never recurse into a shared or repurposed directory.
            let _ = fs::remove_dir(entry.path());
        }
    }
    Ok(())
}

fn setting_value(enabled: bool) -> &'static str {
    if enabled { "true" } else { "false" }
}

const REPORTER_TRANSACTION_SETTINGS: [&str; 2] =
    [CONTEXT_HTTP_ENABLED_KEY, PI_REPORTER_ENABLED_KEY];

fn capture_reporter_settings(storage: &Storage) -> Result<Vec<Option<String>>, String> {
    REPORTER_TRANSACTION_SETTINGS
        .iter()
        .map(|key| storage.get_setting(key))
        .collect()
}

fn restore_reporter_settings(
    storage: &Storage,
    prior: &[Option<String>],
    primary: String,
) -> String {
    let mut errors = Vec::new();
    for (key, value) in REPORTER_TRANSACTION_SETTINGS.iter().zip(prior) {
        let restored = match value {
            Some(value) => storage.set_setting(key, value),
            None => storage.delete_setting(key),
        };
        if let Err(error) = restored {
            errors.push(format!("{key}: {error}"));
        }
    }
    if errors.is_empty() {
        primary
    } else {
        format!(
            "{primary}; Pi integration settings rollback failed: {}",
            errors.join("; ")
        )
    }
}

fn capture_snapshots(
    paths: &PiInstallPaths,
    agents: &Path,
    extension: Option<PathBuf>,
    include_log: bool,
) -> Result<FileSnapshots, String> {
    validate_managed_directory(&paths.provider_root)?;
    let mut files = vec![
        paths.state_path(),
        paths.stamp_path(),
        paths.quill_config.clone(),
    ];
    if include_log {
        files.push(paths.log_path());
    }
    files.extend(extension);
    for path in &files {
        if regular_file_exists(path)? {
            let canonical = fs::canonicalize(path)
                .map_err(|error| format!("Failed to resolve {}: {error}", path.display()))?;
            if canonical == agents {
                return Err(format!(
                    "Pi AGENTS.md aliases managed file {}",
                    path.display()
                ));
            }
        }
    }
    files.push(agents.to_path_buf());
    FileSnapshots::capture(&transaction_targets(&paths.provider_root), &files)
}

fn current_stamp(
    bundle: &Path,
    version: &str,
    features: IntegrationFeatures,
) -> Result<String, String> {
    deployment_stamp_current(
        &[bundle],
        &format!(
            "{}\u{1f}{version}\u{1f}{}\u{1f}{}\u{1f}{}",
            env!("CARGO_PKG_VERSION"),
            features.context_preservation,
            features.activity_tracking,
            features.context_telemetry,
        ),
    )
}

/// Byte range of the payload's `const FEATURES = { … };` declaration.
///
/// The bundled payload is formatter-owned: any tool that rewraps it splits a
/// one-line declaration across several lines. Matching the exact bytes made
/// deployment fail closed on a pure reformat — install refused the payload and
/// left the previous extension in place — so the marker is the declaration
/// itself rather than its layout. Rendering always emits the one-line form.
fn features_declaration(source: &str) -> Option<std::ops::Range<usize>> {
    let start = source
        .match_indices(FEATURES_DECLARATION)
        .find_map(|(start, keyword)| {
            let after = source[start + keyword.len()..].trim_start();
            let at_line_start = start == 0 || source.as_bytes()[start - 1] == b'\n';
            (at_line_start
                && after
                    .strip_prefix('=')
                    .is_some_and(|value| value.trim_start().starts_with('{')))
            .then_some(start)
        })?;
    let end = start + source[start..].find("};")? + 2;
    Some(start..end)
}

fn deployed_context_preservation(source: &str) -> bool {
    let Some(declaration) = features_declaration(source).map(|range| &source[range]) else {
        return false;
    };
    let Some(fields) = declaration
        .split_once('{')
        .and_then(|(_, fields)| fields.strip_suffix("};"))
    else {
        return false;
    };
    let mut context = fields.split(',').filter_map(|field| {
        let (key, value) = field.split_once(':')?;
        (key.trim() == "context_preservation").then(|| value.trim())
    });
    context.next() == Some("true") && context.next().is_none()
}

fn render_extension(bundle: &Path, features: IntegrationFeatures) -> Result<Vec<u8>, String> {
    let mut source = fs::read_to_string(bundle.join(EXTENSION_FILE))
        .map_err(|error| format!("Failed to read bundled Pi extension: {error}"))?;
    if !has_extension_header(source.as_bytes()) || source.lines().nth(1) != Some(PAYLOAD_HEADER) {
        return Err("Bundled Pi extension payload header is missing".to_string());
    }
    let Some(declaration) = features_declaration(&source) else {
        return Err("Bundled Pi extension feature marker is missing".to_string());
    };
    source.replace_range(
        declaration,
        &format!(
            "const FEATURES = {{ context_preservation: {}, activity_tracking: {}, context_telemetry: {} }};",
            features.context_preservation,
            features.activity_tracking,
            features.context_telemetry,
        ),
    );
    source = source.replace(QUILL_BUILD_SENTINEL, env!("CARGO_PKG_VERSION"));
    Ok(source.into_bytes())
}

fn pi_bundle(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let resource_dir = app
        .path()
        .resource_dir()
        .map_err(|error| format!("Cannot get resource dir: {error}"))?;
    Ok(resource_dir.join("pi-integration"))
}

fn write_integration_state(paths: &PiInstallPaths, version: &str) -> Result<(), String> {
    fs::create_dir_all(&paths.provider_root).map_err(|error| {
        format!(
            "Failed to create {}: {error}",
            paths.provider_root.display()
        )
    })?;
    let state = PiIntegrationState {
        version: INTEGRATION_STATE_VERSION,
        config_dir: paths.config_dir.clone(),
        session_dir: paths.session_dir.clone(),
        pi_version: version.to_string(),
    };
    let bytes = serde_json::to_vec_pretty(&state)
        .map_err(|error| format!("Failed to serialize Pi integration state: {error}"))?;
    fs::write(paths.state_path(), bytes)
        .map_err(|error| format!("Failed to write Pi integration state: {error}"))
}

fn load_state(path: &Path) -> Result<Option<PiIntegrationState>, String> {
    let Some(bytes) = read_optional_file(path)? else {
        return Ok(None);
    };
    let state: PiIntegrationState = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Failed to parse {}: {error}", path.display()))?;
    if state.version != INTEGRATION_STATE_VERSION {
        return Err(format!(
            "Unsupported Pi integration state version {}",
            state.version
        ));
    }
    validate_directory_path(&state.config_dir, "Pi config directory")?;
    validate_directory_path(&state.session_dir, "Pi session directory")?;
    validate_pi_version(&state.pi_version)?;
    Ok(Some(state))
}

fn quill_config_dir() -> PathBuf {
    crate::data_paths::quill_config_dir()
}

fn provider_root() -> PathBuf {
    quill_config_dir().join("pi")
}

pub(crate) fn configured_config_dir() -> Result<PathBuf, String> {
    let path = match std::env::var_os(CONFIG_DIR_ENV) {
        Some(value) if value.is_empty() => {
            return Err(format!("{CONFIG_DIR_ENV} is set but empty"));
        }
        Some(value) => PathBuf::from(value),
        None => dirs::home_dir()
            .ok_or_else(|| "Cannot determine home directory".to_string())?
            .join(".pi/agent"),
    };
    validate_directory_path(&path, "Pi config directory")?;
    Ok(path)
}

fn configured_session_dir(config_dir: &Path) -> Result<PathBuf, String> {
    let path = match std::env::var_os(SESSION_DIR_ENV) {
        Some(value) if value.is_empty() => {
            return Err(format!("{SESSION_DIR_ENV} is set but empty"));
        }
        Some(value) => PathBuf::from(value),
        None => config_dir.join("sessions"),
    };
    validate_directory_path(&path, "Pi session directory")?;
    Ok(path)
}

fn paths_from_configured_dirs() -> Result<PiInstallPaths, String> {
    let config_dir = configured_config_dir()?;
    Ok(PiInstallPaths {
        provider_root: provider_root(),
        session_dir: configured_session_dir(&config_dir)?,
        config_dir,
        quill_config: crate::integrations::config_contract::config_path(),
        auth_secret: crate::integrations::config_contract::auth_secret_path(),
    })
}

fn resolve_install_paths() -> Result<PiInstallPaths, String> {
    let root = provider_root();
    validate_managed_directory(&root)?;
    if let Some(state) = load_state(&root.join("integration-state.json"))? {
        return Ok(PiInstallPaths {
            provider_root: root,
            config_dir: state.config_dir,
            session_dir: state.session_dir,
            quill_config: crate::integrations::config_contract::config_path(),
            auth_secret: crate::integrations::config_contract::auth_secret_path(),
        });
    }
    paths_from_configured_dirs()
}

fn validate_directory_path(path: &Path, label: &str) -> Result<(), String> {
    if !path.is_absolute() {
        return Err(format!(
            "{label} is not an absolute path: {}",
            path.display()
        ));
    }
    match fs::metadata(path) {
        Ok(metadata) if !metadata.is_dir() => {
            Err(format!("{label} is not a directory: {}", path.display()))
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "Failed to inspect {label} {}: {error}",
            path.display()
        )),
    }
}

fn verify_extensions_writable(path: &Path) -> Result<(), String> {
    validate_managed_directory(path)?;
    let mut existing = path;
    while !existing.exists() {
        existing = existing
            .parent()
            .ok_or_else(|| format!("Cannot find a writable parent for {}", path.display()))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(existing)
            .map_err(|error| format!("Failed to inspect {}: {error}", existing.display()))?
            .permissions()
            .mode();
        if mode & 0o222 == 0 {
            return Err(format!(
                "Pi extensions directory is not writable: {}",
                path.display()
            ));
        }
    }
    #[cfg(not(unix))]
    if fs::metadata(existing)
        .map_err(|error| format!("Failed to inspect {}: {error}", existing.display()))?
        .permissions()
        .readonly()
    {
        return Err(format!(
            "Pi extensions directory is not writable: {}",
            path.display()
        ));
    }
    Ok(())
}

fn entry_type(path: &Path) -> Result<Option<fs::FileType>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata.file_type())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Failed to inspect {}: {error}", path.display())),
    }
}

fn validate_managed_directory(path: &Path) -> Result<(), String> {
    if entry_type(path)?.is_some_and(|kind| !kind.is_dir()) {
        return Err(format!(
            "{} is not a directory or is a symbolic link",
            path.display()
        ));
    }
    Ok(())
}

fn regular_file_exists(path: &Path) -> Result<bool, String> {
    match entry_type(path)? {
        Some(kind) if kind.is_file() => Ok(true),
        None => Ok(false),
        Some(_) => Err(format!(
            "{} is not a regular file or is a symbolic link",
            path.display()
        )),
    }
}

fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|error| format!("Failed to read {}: {error}", path.display()))
}

fn read_optional_file(path: &Path) -> Result<Option<Vec<u8>>, String> {
    regular_file_exists(path)?
        .then(|| read_file(path))
        .transpose()
}

fn has_extension_header(bytes: &[u8]) -> bool {
    let first = bytes
        .split(|byte| *byte == b'\n')
        .next()
        .unwrap_or_default();
    first.strip_suffix(b"\r").unwrap_or(first) == QUILL_EXTENSION_HEADER.as_bytes()
}

fn owned_extension(paths: &PiInstallPaths) -> Result<Option<Vec<u8>>, String> {
    validate_managed_directory(&paths.extensions_dir())?;
    let path = paths.extension_path();
    if !entry_type(&path)?.is_some_and(|kind| kind.is_file()) {
        return Ok(None);
    }
    let bytes = read_file(&path)?;
    Ok(has_extension_header(&bytes).then_some(bytes))
}

fn resolved_agents_path(path: &Path) -> Result<PathBuf, String> {
    if entry_type(path)?.is_some_and(|kind| kind.is_symlink()) {
        let target = fs::canonicalize(path)
            .map_err(|error| format!("Failed to resolve {}: {error}", path.display()))?;
        if regular_file_exists(&target)? {
            return Ok(target);
        }
        return Err(format!(
            "Pi instruction target {} is missing",
            target.display()
        ));
    }
    regular_file_exists(path)?;
    Ok(path.to_path_buf())
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn managed_block_range(content: &[u8]) -> Result<Option<(usize, usize)>, String> {
    let start = find_bytes(content, AGENTS_BLOCK_START.as_bytes());
    let appended = find_bytes(content, AGENTS_APPENDED_START.as_bytes());
    let end = find_bytes(content, AGENTS_BLOCK_END.as_bytes());
    let (start, marker) = match (start, appended) {
        (Some(start), None) => (start, AGENTS_BLOCK_START),
        (None, Some(start)) if start > 0 && content[start - 1] == b'\n' => {
            (start, AGENTS_APPENDED_START)
        }
        (None, None) if end.is_none() => return Ok(None),
        _ => return Err("Pi AGENTS.md has invalid Quill managed block markers".to_string()),
    };
    let body_start = start + marker.len();
    let end = end
        .filter(|end| *end > body_start)
        .ok_or_else(|| "Pi AGENTS.md has unmatched Quill managed block markers".to_string())?
        + AGENTS_BLOCK_END.len();
    if find_bytes(&content[body_start..], marker.as_bytes()).is_some()
        || find_bytes(&content[end..], AGENTS_BLOCK_END.as_bytes()).is_some()
    {
        return Err("Pi AGENTS.md has duplicate Quill managed block markers".to_string());
    }
    Ok(Some((start - usize::from(appended.is_some()), end)))
}

fn render_agents_block(
    path: &Path,
    features: IntegrationFeatures,
    appended: bool,
) -> Result<Vec<u8>, String> {
    let template = fs::read_to_string(path).map_err(|error| {
        format!(
            "Failed to read Pi AGENTS template {}: {error}",
            path.display()
        )
    })?;
    let template = template.trim_end_matches(['\r', '\n']);
    if managed_block_range(template.as_bytes())? != Some((0, template.len())) {
        return Err("Bundled Pi AGENTS template lacks managed block markers".to_string());
    }
    let (history, context) = template[AGENTS_BLOCK_START.len()..]
        .split_once(AGENTS_CONTEXT_START)
        .ok_or_else(|| "Bundled Pi AGENTS template lacks the context marker".to_string())?;
    let tail = if features.context_preservation {
        context.trim_start_matches(['\r', '\n'])
    } else {
        AGENTS_BLOCK_END
    };
    // Only the appended marker owns a preceding newline. Legacy markers cannot claim it.
    let prefix = if appended { "\n" } else { "" };
    let start = if appended {
        AGENTS_APPENDED_START
    } else {
        AGENTS_BLOCK_START
    };
    Ok(format!("{prefix}{start}{history}{tail}").into_bytes())
}

fn update_agents_block(
    path: &Path,
    template_path: &Path,
    features: IntegrationFeatures,
) -> Result<(), String> {
    let mut existing = read_optional_file(path)?.unwrap_or_default();
    let (start, end, appended) = if let Some((start, end)) = managed_block_range(&existing)? {
        (start, end, existing[start] == b'\n')
    } else {
        (existing.len(), existing.len(), !existing.is_empty())
    };
    let template = render_agents_block(template_path, features, appended)?;
    if existing[start..end] == template {
        return Ok(());
    }
    existing.splice(start..end, template);
    fs::write(path, existing)
        .map_err(|error| format!("Failed to write {}: {error}", path.display()))
}

fn verify_agents_block(
    path: &Path,
    template_path: &Path,
    features: IntegrationFeatures,
) -> Result<(), String> {
    let content = read_file(path)?;
    let (start, end) = managed_block_range(&content)?
        .ok_or_else(|| "Pi AGENTS.md does not contain the Quill managed block".to_string())?;
    if content[start..end] != render_agents_block(template_path, features, content[start] == b'\n')?
    {
        return Err("Pi AGENTS.md Quill managed block is stale".to_string());
    }
    Ok(())
}

fn remove_agents_block(path: &Path, shared: bool) -> Result<(), String> {
    let Some(mut content) = read_optional_file(path)? else {
        return Ok(());
    };
    let Some((start, end)) = managed_block_range(&content)? else {
        return Ok(());
    };
    content.drain(start..end);
    // The original installer terminated a standalone block with one LF.
    if !shared && (content.is_empty() || (start == 0 && content == b"\n")) {
        remove_file(path)
    } else {
        fs::write(path, content)
            .map_err(|error| format!("Failed to write {}: {error}", path.display()))
    }
}

// @lat: [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Disable status]]
fn verify_uninstalled(
    paths: &PiInstallPaths,
    storage: &Storage,
    shared_config_removed: bool,
) -> Result<(), String> {
    if owned_extension(paths)?.is_some() {
        return Err("A Quill-owned Pi extension remains after uninstall".to_string());
    }
    if let Some(content) = read_optional_file(&resolved_agents_path(&paths.agents_path())?)?
        && managed_block_range(&content)?.is_some()
    {
        return Err("Pi AGENTS.md managed block remains after uninstall".to_string());
    }
    if entry_type(&paths.state_path())?.is_some()
        || entry_type(&paths.stamp_path())?.is_some()
        || entry_type(&paths.log_path())?.is_some()
    {
        return Err("Pi lifecycle metadata remains after uninstall".to_string());
    }
    if storage.get_setting(CONTEXT_HTTP_ENABLED_KEY)?.as_deref() != Some("false") {
        return Err("Pi context HTTP listener setting remains enabled after uninstall".to_string());
    }
    if storage.get_setting(PI_REPORTER_ENABLED_KEY)?.as_deref() != Some("false") {
        return Err("Pi reporter ingestion remains enabled after uninstall".to_string());
    }
    if !shared_config_removed {
        verify_reporter_enabled(&paths.quill_config, false)?;
    }
    Ok(())
}

pub(crate) fn integration_state_path() -> PathBuf {
    provider_root().join("integration-state.json")
}

pub(crate) fn resolve_session_dir() -> Result<PathBuf, String> {
    let config_dir = match std::env::var_os(CONFIG_DIR_ENV) {
        Some(value) if value.is_empty() => {
            return Err(format!("{CONFIG_DIR_ENV} is set but empty"));
        }
        Some(value) => PathBuf::from(value),
        None => dirs::home_dir()
            .ok_or("Cannot determine home directory")?
            .join(".pi/agent"),
    };
    resolve_session_dir_from(&integration_state_path(), config_dir.join("sessions"))
}

pub(crate) fn resolve_session_dir_from(
    state_path: &Path,
    default: PathBuf,
) -> Result<PathBuf, String> {
    let path = if let Some(state) = load_state(state_path)? {
        state.session_dir
    } else {
        match std::env::var_os(SESSION_DIR_ENV) {
            Some(value) if value.is_empty() => {
                return Err(format!("{SESSION_DIR_ENV} is set but empty"));
            }
            Some(value) => PathBuf::from(value),
            None => default,
        }
    };

    validate_directory_path(&path, "Pi session directory")?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAYLOAD: &str = "// quill-managed:pi\n// quill-managed-pi-payload: 3\nconst FEATURES = { context_preservation: true, activity_tracking: true, context_telemetry: true };\nexport const PI_PROTOCOL_V2_QUILL_BUILD = \"0.0.0-injected-by-ci\";\nexport default function quill() {}\n";
    const AGENTS: &str = include_str!("../../pi-integration/agents-md-section.md");

    struct Harness {
        _temp: tempfile::TempDir,
        bundle: PathBuf,
        paths: PiInstallPaths,
        storage: Storage,
    }

    impl Harness {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let bundle = temp.path().join("bundle");
            fs::create_dir_all(&bundle).unwrap();
            fs::write(bundle.join(EXTENSION_FILE), PAYLOAD).unwrap();
            fs::write(bundle.join(AGENTS_TEMPLATE_FILE), AGENTS).unwrap();
            let config_dir = temp.path().join("pi-agent");
            let auth_secret = temp.path().join("auth_secret");
            fs::write(&auth_secret, "pi-only-secret").unwrap();
            let paths = PiInstallPaths {
                provider_root: temp.path().join("quill-pi"),
                session_dir: config_dir.join("sessions"),
                config_dir,
                quill_config: temp.path().join("quill-config.json"),
                auth_secret,
            };
            let storage = Storage::init_at(temp.path().join("quill.db"), false).unwrap();
            Self {
                _temp: temp,
                bundle,
                paths,
                storage,
            }
        }
    }

    // @lat: [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Shared Config Contract]]
    #[test]
    fn pi_only_install_provisions_config_and_repair_heals_drift() {
        let harness = Harness::new();
        let features = IntegrationFeatures::default();
        install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            features,
            &harness.storage,
        )
        .unwrap();

        let read_config = || -> serde_json::Value {
            serde_json::from_slice(&fs::read(&harness.paths.quill_config).unwrap()).unwrap()
        };
        let installed = read_config();
        assert_eq!(
            installed["pi_reporter"],
            serde_json::json!({ "enabled": true })
        );
        assert_eq!(installed["url"], "http://localhost:19876");
        assert_eq!(installed["context_url"], "http://localhost:19877");
        assert_eq!(installed["secret"], "pi-only-secret");
        assert!(
            installed["hostname"]
                .as_str()
                .is_some_and(|host| !host.is_empty())
        );

        fs::write(
            &harness.paths.quill_config,
            serde_json::to_vec(&serde_json::json!({
                "url": "http://localhost:10000",
                "context_url": "http://localhost:10001",
                "hostname": "stale-host",
                "secret": "stale-secret",
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(!deployment_is_current_with_paths(
            &harness.bundle,
            &harness.paths,
            features,
            &harness.storage,
        ));

        install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            features,
            &harness.storage,
        )
        .unwrap();
        let repaired = read_config();
        assert_eq!(repaired["url"], "http://localhost:19876");
        assert_eq!(repaired["context_url"], "http://localhost:19877");
        assert_eq!(repaired["secret"], "pi-only-secret");
        assert_ne!(repaired["hostname"], "stale-host");
    }

    // @lat: [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Shared Config Lifetime]]
    #[test]
    fn pi_uninstall_removes_shared_config_only_for_last_provider() {
        let harness = Harness::new();
        let features = IntegrationFeatures::default();
        install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            features,
            &harness.storage,
        )
        .unwrap();

        uninstall_with_paths(&harness.paths, &harness.storage, false).unwrap();
        assert!(harness.paths.quill_config.exists());
        install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            features,
            &harness.storage,
        )
        .unwrap();
        uninstall_with_paths(&harness.paths, &harness.storage, true).unwrap();
        assert!(!harness.paths.quill_config.exists());
    }

    // @lat: [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Version Gate]]
    #[test]
    fn version_gate_rejects_old_and_unparseable_cli_output() {
        for (cli, home, expected) in [
            (false, false, ProviderSetupState::NotInstalled),
            (true, false, ProviderSetupState::Missing),
            (false, true, ProviderSetupState::Missing),
            (true, true, ProviderSetupState::Installed),
        ] {
            assert_eq!(
                status_from_detection(cli, home, Ok("0.84.1".into()), Vec::new()).setup_state,
                expected
            );
        }
        assert!(validate_pi_version("0.84.0").is_ok());
        assert!(validate_pi_version("0.84.1").is_ok());
        assert!(
            validate_pi_version("0.83.9")
                .unwrap_err()
                .contains("requires pi >= 0.84.0")
        );
        assert!(
            validate_pi_version("pi unknown")
                .unwrap_err()
                .contains("Could not parse")
        );

        let status = status_from_detection(true, true, Err("unknown version".into()), Vec::new());
        assert_eq!(status.setup_state, ProviderSetupState::Error);
        assert_eq!(status.last_error.as_deref(), Some("unknown version"));
    }

    // @lat: [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Transactional Round Trip]]
    #[test]
    fn install_and_uninstall_preserve_user_bytes_and_other_extensions() {
        let harness = Harness::new();
        let agents = harness.paths.agents_path();
        let other = harness.paths.extensions_dir().join("mine.ts");
        fs::create_dir_all(harness.paths.extensions_dir()).unwrap();
        let foreign = b"<!-- quill-managed:codex:start -->\r\nCodex context\r\n<!-- quill-managed:codex:end -->\r\n### Session History (Quill)\r\nClaude guidance without newline";
        #[cfg(unix)]
        {
            let shared = harness.paths.config_dir.join("CLAUDE.md");
            fs::write(&shared, foreign).unwrap();
            std::os::unix::fs::symlink(shared, &agents).unwrap();
        }
        #[cfg(not(unix))]
        fs::write(&agents, foreign).unwrap();
        fs::write(&other, b"export default () => 42;\n").unwrap();
        let spool = harness
            .paths
            .quill_config
            .parent()
            .unwrap()
            .join("pi-spool");
        let log = harness
            .paths
            .quill_config
            .parent()
            .unwrap()
            .join("pi-extension.log");
        fs::create_dir(&spool).unwrap();
        fs::write(spool.join("session.123.jsonl"), b"spooled\n").unwrap();
        fs::write(&log, b"bounded log\n").unwrap();

        let features = IntegrationFeatures::default();
        install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            features,
            &harness.storage,
        )
        .unwrap();
        verify_with_paths(&harness.bundle, &harness.paths, features, &harness.storage).unwrap();
        let mut installed_agents = fs::read(&agents).unwrap();
        assert!(
            installed_agents[foreign.len()..]
                .starts_with(format!("\n{AGENTS_APPENDED_START}\n").as_bytes())
        );
        let foreign_suffix = b"\n\nMore shared instructions.\n";
        installed_agents.extend_from_slice(foreign_suffix);
        fs::write(&agents, installed_agents).unwrap();
        assert_eq!(fs::read(&other).unwrap(), b"export default () => 42;\n");

        uninstall_with_paths(&harness.paths, &harness.storage, true).unwrap();
        assert_eq!(
            fs::read(&agents).unwrap(),
            [foreign.as_slice(), foreign_suffix.as_slice()].concat()
        );
        #[cfg(unix)]
        assert!(fs::symlink_metadata(&agents).unwrap().is_symlink());
        assert_eq!(fs::read(&other).unwrap(), b"export default () => 42;\n");
        assert!(!harness.paths.extension_path().exists());
        assert!(!harness.paths.state_path().exists());
        assert!(!harness.paths.stamp_path().exists());
        assert!(spool.exists());
        assert!(!log.exists());
    }

    // @lat: [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Crash Recovery]]
    #[test]
    fn next_recovery_restores_an_interrupted_pi_mutation() {
        let harness = Harness::new();
        let agents = harness.paths.agents_path();
        fs::create_dir_all(harness.paths.extensions_dir()).unwrap();
        fs::write(&agents, b"original agents").unwrap();
        for enabled in [true, false] {
            let payload = render_extension(
                &harness.bundle,
                IntegrationFeatures {
                    context_preservation: enabled,
                    ..IntegrationFeatures::default()
                },
            )
            .unwrap();
            fs::write(harness.paths.extension_path(), &payload).unwrap();
            write_integration_state(&harness.paths, "0.84.1").unwrap();
            let snapshots = capture_snapshots(
                &harness.paths,
                &agents,
                Some(harness.paths.extension_path()),
                false,
            )
            .unwrap();
            fs::write(&agents, b"partial agents").unwrap();
            fs::write(harness.paths.extension_path(), b"partial extension").unwrap();
            fs::write(harness.paths.state_path(), b"partial state").unwrap();
            harness
                .storage
                .set_setting(CONTEXT_HTTP_ENABLED_KEY, setting_value(!enabled))
                .unwrap();
            drop(snapshots);

            recover_staged_batch(&transaction_targets(&harness.paths.provider_root)).unwrap();
            assert!(load_state(&harness.paths.state_path()).unwrap().is_some());
            reconcile_reporter_settings(owned_extension(&harness.paths), &harness.storage).unwrap();
            assert_eq!(fs::read(&agents).unwrap(), b"original agents");
            assert_eq!(fs::read(harness.paths.extension_path()).unwrap(), payload);
            assert_eq!(
                harness
                    .storage
                    .get_setting(CONTEXT_HTTP_ENABLED_KEY)
                    .unwrap()
                    .as_deref(),
                Some(setting_value(enabled))
            );
        }
        let snapshots = capture_snapshots(
            &harness.paths,
            &agents,
            Some(harness.paths.extension_path()),
            false,
        )
        .unwrap();
        for path in [harness.paths.extension_path(), harness.paths.stamp_path()] {
            if path.is_file() {
                fs::remove_file(&path).unwrap();
            }
            fs::create_dir(&path).unwrap();
            fs::write(path.join("unrelated"), b"keep").unwrap();
        }
        drop(snapshots);
        assert!(recover_staged_batch(&transaction_targets(&harness.paths.provider_root)).is_err());
        for path in [harness.paths.extension_path(), harness.paths.stamp_path()] {
            assert_eq!(fs::read(path.join("unrelated")).unwrap(), b"keep");
        }
    }

    // @lat: [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Transactional repair rollback]]
    #[test]
    fn failed_repair_restores_config_extension_state_and_database_settings() {
        let harness = Harness::new();
        fs::create_dir_all(harness.paths.extensions_dir()).unwrap();
        let old_extension = b"// quill-managed:pi\n// old reporter bytes\n";
        let old_agents = b"user instructions\n";
        let old_config = br#"{"url":"http://localhost:19000","secret":"old"}"#;
        fs::write(harness.paths.extension_path(), old_extension).unwrap();
        fs::write(harness.paths.agents_path(), old_agents).unwrap();
        fs::write(&harness.paths.quill_config, old_config).unwrap();
        harness
            .storage
            .set_settings_atomically(&[
                (CONTEXT_HTTP_ENABLED_KEY, "false"),
                (PI_REPORTER_ENABLED_KEY, "false"),
            ])
            .unwrap();
        fs::write(
            harness.bundle.join(AGENTS_TEMPLATE_FILE),
            b"invalid template without ownership markers\n",
        )
        .unwrap();

        let error = install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            IntegrationFeatures {
                context_preservation: true,
                ..IntegrationFeatures::default()
            },
            &harness.storage,
        )
        .unwrap_err();
        assert!(error.contains("lacks managed block markers"));
        assert_eq!(
            fs::read(harness.paths.extension_path()).unwrap(),
            old_extension
        );
        assert_eq!(fs::read(harness.paths.agents_path()).unwrap(), old_agents);
        assert_eq!(fs::read(&harness.paths.quill_config).unwrap(), old_config);
        for (key, expected) in [
            (CONTEXT_HTTP_ENABLED_KEY, "false"),
            (PI_REPORTER_ENABLED_KEY, "false"),
        ] {
            assert_eq!(
                harness.storage.get_setting(key).unwrap().as_deref(),
                Some(expected)
            );
        }
        assert!(!harness.paths.state_path().exists());
        assert!(!harness.paths.stamp_path().exists());
    }

    // @lat: [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Semantic Verification]]
    #[test]
    fn verification_rejects_stale_or_tampered_deployments() {
        let harness = Harness::new();
        let features = IntegrationFeatures::default();
        install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            features,
            &harness.storage,
        )
        .unwrap();

        fs::write(harness.paths.stamp_path(), "stale").unwrap();
        assert!(!deployment_is_current_with_paths(
            &harness.bundle,
            &harness.paths,
            features,
            &harness.storage
        ));
        install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            features,
            &harness.storage,
        )
        .unwrap();

        fs::write(
            harness.paths.extension_path(),
            PAYLOAD.replace(
                "export default",
                "export const tampered = 1; export default",
            ),
        )
        .unwrap();
        assert!(
            verify_with_paths(&harness.bundle, &harness.paths, features, &harness.storage).is_err()
        );
        install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            features,
            &harness.storage,
        )
        .unwrap();

        fs::write(harness.paths.agents_path(), "user only").unwrap();
        assert!(
            verify_with_paths(&harness.bundle, &harness.paths, features, &harness.storage).is_err()
        );
        install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            features,
            &harness.storage,
        )
        .unwrap();

        fs::write(harness.paths.state_path(), "not json").unwrap();
        assert!(
            verify_with_paths(&harness.bundle, &harness.paths, features, &harness.storage).is_err()
        );
        assert!(uninstall_with_paths(&harness.paths, &harness.storage, true).is_err());
        assert!(
            install_from_bundle(
                &harness.bundle,
                &harness.paths,
                "0.84.1",
                features,
                &harness.storage
            )
            .is_err()
        );
        assert_eq!(fs::read(harness.paths.state_path()).unwrap(), b"not json");
        assert!(harness.paths.extension_path().exists());
    }

    // @lat: [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Upgrade In Place]]
    #[test]
    fn old_stamp_install_is_repaired_to_current_payload() {
        let harness = Harness::new();
        let features = IntegrationFeatures::default();
        install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            features,
            &harness.storage,
        )
        .unwrap();

        fs::write(
            harness.paths.extension_path(),
            "// quill-managed:pi\n// quill-managed-pi-payload: 2\nexport default function oldQuill() {}\n",
        )
        .unwrap();
        fs::write(harness.paths.stamp_path(), "old-build-stamp").unwrap();
        assert!(!deployment_is_current_with_paths(
            &harness.bundle,
            &harness.paths,
            features,
            &harness.storage,
        ));

        install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            features,
            &harness.storage,
        )
        .unwrap();

        assert!(deployment_is_current_with_paths(
            &harness.bundle,
            &harness.paths,
            features,
            &harness.storage,
        ));
        assert_eq!(
            fs::read(harness.paths.extension_path()).unwrap(),
            render_extension(&harness.bundle, features).unwrap(),
        );
    }

    // @lat: [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Owned File Boundaries]]
    #[test]
    fn only_the_known_extension_path_and_an_exact_header_confer_ownership() {
        let harness = Harness::new();
        let features = IntegrationFeatures::default();
        fs::create_dir_all(harness.paths.extensions_dir()).unwrap();
        let lookalike = harness.paths.extensions_dir().join("old-quill.ts");
        let nested = harness.paths.extensions_dir().join("user-package");
        fs::create_dir(&nested).unwrap();
        let header = "// quill-managed:pi\n";
        fs::write(&lookalike, header).unwrap();
        fs::write(nested.join(EXTENSION_FILE), header).unwrap();

        install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            features,
            &harness.storage,
        )
        .unwrap();
        uninstall_with_paths(&harness.paths, &harness.storage, true).unwrap();
        assert_eq!(fs::read_to_string(lookalike).unwrap(), header);
        assert_eq!(
            fs::read_to_string(nested.join(EXTENSION_FILE)).unwrap(),
            header
        );
        let impostor = "// quill-managed:pi suffix\n// quill-managed:pi\n";
        fs::write(harness.paths.extension_path(), impostor).unwrap();
        let error = install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            features,
            &harness.storage,
        )
        .unwrap_err();
        assert!(error.contains("not Quill-owned"));
        assert_eq!(
            fs::read_to_string(harness.paths.extension_path()).unwrap(),
            impostor
        );

        uninstall_with_paths(&harness.paths, &harness.storage, true).unwrap();
        assert_eq!(
            fs::read_to_string(harness.paths.extension_path()).unwrap(),
            impostor
        );
        fs::create_dir(harness.paths.log_path()).unwrap();
        let unrelated_log = harness.paths.log_path().join("keep");
        fs::write(&unrelated_log, b"keep").unwrap();
        assert!(uninstall_with_paths(&harness.paths, &harness.storage, true).is_err());
        assert_eq!(fs::read(unrelated_log).unwrap(), b"keep");

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            fs::remove_file(harness.paths.extension_path()).unwrap();
            let target = harness.paths.config_dir.join("outside.ts");
            fs::write(&target, PAYLOAD).unwrap();
            symlink(&target, harness.paths.extension_path()).unwrap();
            let error = install_from_bundle(
                &harness.bundle,
                &harness.paths,
                "0.84.1",
                features,
                &harness.storage,
            )
            .unwrap_err();
            assert!(error.contains("symbolic link"));
            assert_eq!(fs::read_to_string(target).unwrap(), PAYLOAD);
        }
    }

    // @lat: [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Writable Extension Directory]]
    #[cfg(unix)]
    #[test]
    fn read_only_extension_directory_is_a_typed_detection_error() {
        use std::os::unix::fs::PermissionsExt;

        let harness = Harness::new();
        fs::create_dir_all(harness.paths.extensions_dir()).unwrap();
        fs::set_permissions(
            harness.paths.extensions_dir(),
            fs::Permissions::from_mode(0o500),
        )
        .unwrap();

        let error = verify_extensions_writable(&harness.paths.extensions_dir()).unwrap_err();
        assert!(error.contains("not writable"));
        let status = status_from_detection(true, true, Err(error.clone()), Vec::new());
        assert_eq!(status.setup_state, ProviderSetupState::Error);
        assert_eq!(status.last_error.as_deref(), Some(error.as_str()));
    }

    // @lat: [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Packaged Assets]]
    #[test]
    fn packaged_resource_manifest_includes_pi_assets() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        let resources = config["bundle"]["resources"].as_array().unwrap();
        let pi_resources: Vec<_> = resources
            .iter()
            .filter_map(|entry| {
                entry
                    .as_str()
                    .filter(|path| path.starts_with("pi-integration"))
            })
            .collect();
        assert_eq!(
            pi_resources,
            [
                "pi-integration/quill.ts",
                "pi-integration/agents-md-section.md"
            ]
        );
        for path in pi_resources {
            assert!(Path::new(env!("CARGO_MANIFEST_DIR")).join(path).is_file());
        }
    }

    // @lat: [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Context HTTP Setting]]
    #[test]
    fn install_and_uninstall_wire_the_context_http_setting() {
        let harness = Harness::new();
        for enabled in [true, false, true] {
            install_from_bundle(
                &harness.bundle,
                &harness.paths,
                "0.84.1",
                IntegrationFeatures {
                    context_preservation: enabled,
                    ..IntegrationFeatures::default()
                },
                &harness.storage,
            )
            .unwrap();
            assert_eq!(
                harness
                    .storage
                    .get_setting(CONTEXT_HTTP_ENABLED_KEY)
                    .unwrap()
                    .as_deref(),
                Some(setting_value(enabled))
            );
            assert_eq!(
                harness
                    .storage
                    .get_setting(PI_REPORTER_ENABLED_KEY)
                    .unwrap()
                    .as_deref(),
                Some("true")
            );
            let instructions = fs::read_to_string(harness.paths.agents_path()).unwrap();
            assert!(instructions.contains("`quill_search_history`"));
            for tool in [
                "quill_execute",
                "quill_fetch_and_index",
                "quill_search_context",
                "quill_get_context_source",
            ] {
                assert_eq!(instructions.contains(tool), enabled);
            }
            assert!(!instructions.contains("quill_index_context"));
        }
        uninstall_with_paths(&harness.paths, &harness.storage, true).unwrap();
        let after_uninstall = harness
            .storage
            .get_setting(CONTEXT_HTTP_ENABLED_KEY)
            .unwrap();

        assert_eq!(after_uninstall.as_deref(), Some("false"));
        assert_eq!(
            harness
                .storage
                .get_setting(PI_REPORTER_ENABLED_KEY)
                .unwrap()
                .as_deref(),
            Some("false")
        );
    }

    // @lat: [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Feature-gated Payload]]
    #[test]
    fn deployed_payload_and_stamp_follow_integration_features() {
        let harness = Harness::new();
        let features = IntegrationFeatures {
            context_preservation: false,
            activity_tracking: true,
            ..IntegrationFeatures::default()
        };
        install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            features,
            &harness.storage,
        )
        .unwrap();
        let installed = fs::read_to_string(harness.paths.extension_path()).unwrap();
        assert!(installed.contains(
            "const FEATURES = { context_preservation: false, activity_tracking: true, context_telemetry: true };"
        ));
        assert!(installed.contains(env!("CARGO_PKG_VERSION")));
        assert!(deployment_is_current_with_paths(
            &harness.bundle,
            &harness.paths,
            features,
            &harness.storage,
        ));

        let disabled = IntegrationFeatures {
            activity_tracking: false,
            ..features
        };
        assert!(!deployment_is_current_with_paths(
            &harness.bundle,
            &harness.paths,
            disabled,
            &harness.storage,
        ));

        let telemetry_disabled = IntegrationFeatures {
            context_telemetry: false,
            ..features
        };
        assert!(!deployment_is_current_with_paths(
            &harness.bundle,
            &harness.paths,
            telemetry_disabled,
            &harness.storage,
        ));
    }

    // @lat: [[pi-lifecycle-tests#Pi Lifecycle Test Specs#Feature-gated Payload]]
    #[test]
    fn a_reformatted_feature_declaration_still_renders_and_verifies() {
        // A formatter rewrapping the payload must not fail deployment closed:
        // the exact-bytes marker did, silently stranding the old extension.
        let harness = Harness::new();
        let wrapped = PAYLOAD.replace(
            "const FEATURES = { context_preservation: true, activity_tracking: true, context_telemetry: true };",
            "const FEATURES = {\n  context_preservation: true,\n  activity_tracking: true,\n  context_telemetry: true,\n};",
        );
        fs::write(harness.bundle.join(EXTENSION_FILE), &wrapped).unwrap();

        let features = IntegrationFeatures {
            context_preservation: false,
            ..IntegrationFeatures::default()
        };
        install_from_bundle(
            &harness.bundle,
            &harness.paths,
            "0.84.1",
            features,
            &harness.storage,
        )
        .unwrap();

        let installed = fs::read_to_string(harness.paths.extension_path()).unwrap();
        assert!(installed.contains(
            "const FEATURES = { context_preservation: false, activity_tracking: true, context_telemetry: true };"
        ));
        // The rewrapped declaration is replaced, not left beside the rendered one.
        assert!(!installed.contains("context_preservation: true"));
        assert_eq!(installed.matches("const FEATURES").count(), 1);
    }
}
