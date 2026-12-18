use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::AsyncWriteExt;
use url::Url;

use crate::security::{
    is_allowed_github_redirect_url, is_allowed_installer_url, is_newer_semver,
    is_valid_sha256_hex, parse_semver_triple, COMPANION_URL,
};
use crate::tray::{OverlayUpdatePayload, TrayState};

pub const UPDATE_CHECK_INITIAL_DELAY: Duration = Duration::from_secs(5);
pub const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(300);
pub const MAX_INSTALLER_BYTES: u64 = 256 * 1024 * 1024;
pub const MIN_INSTALLER_BYTES: u64 = 64 * 1024;
pub const MSI_MAGIC: &[u8; 8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallerKind {
    Msi,
    Exe,
}

impl InstallerKind {
    pub fn from_url(url: &Url) -> Option<Self> {
        let lower = url.path().to_ascii_lowercase();
        if lower.ends_with(".msi") {
            Some(Self::Msi)
        } else if lower.ends_with(".exe") {
            Some(Self::Exe)
        } else {
            None
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Msi => "msi",
            Self::Exe => "exe",
        }
    }

    pub fn magic_bytes(self) -> &'static [u8] {
        match self {
            Self::Msi => MSI_MAGIC,
            Self::Exe => b"MZ",
        }
    }

    pub fn header_error(self) -> &'static str {
        match self {
            Self::Msi => "invalid_msi_header",
            Self::Exe => "invalid_pe_header",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VoiceConfigResponse {
    desktop_url: Option<String>,
    desktop_version: Option<String>,
    desktop_sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatusPayload {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub needs_update: bool,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgressPayload {
    pub stage: String,
    pub progress_percent: u8,
    pub latest_version: Option<String>,
    pub error: Option<String>,
}

pub struct UpdaterState {
    installing: AtomicBool,
}

impl Default for UpdaterState {
    fn default() -> Self {
        Self {
            installing: AtomicBool::new(false),
        }
    }
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn build_http_client(timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(Policy::none())
        .timeout(timeout)
        .user_agent(format!("TheFatedDesktop/{}", current_version()))
        .build()
        .map_err(|e| format!("http_client_error: {e}"))
}

fn build_installer_download_client(timeout: Duration) -> Result<reqwest::Client, String> {
    let policy = Policy::custom(|attempt| {
        if attempt.previous().len() >= 3 {
            return attempt.error("too_many_redirects");
        }
        let target = attempt.url();
        if is_allowed_github_redirect_url(target) || is_allowed_installer_url(target) {
            attempt.follow()
        } else {
            attempt.error("forbidden_redirect")
        }
    });
    reqwest::Client::builder()
        .redirect(policy)
        .timeout(timeout)
        .user_agent(format!("TheFatedDesktop/{}", current_version()))
        .build()
        .map_err(|e| format!("http_client_error: {e}"))
}

fn resolve_update_status(cfg: VoiceConfigResponse, current: &str) -> Result<UpdateStatusPayload, String> {
    let latest_version = cfg
        .desktop_version
        .map(|v| v.trim().to_string())
        .filter(|v| parse_semver_triple(v).is_some());
    let base = Url::parse(COMPANION_URL).map_err(|e| e.to_string())?;
    let download_url = cfg
        .desktop_url
        .as_deref()
        .and_then(|raw| base.join(raw.trim()).ok())
        .filter(is_allowed_installer_url)
        .map(|u| u.to_string());
    let sha256 = cfg
        .desktop_sha256
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| is_valid_sha256_hex(s));
    let needs_update = latest_version
        .as_deref()
        .is_some_and(|latest| is_newer_semver(latest, current))
        && download_url.is_some();

    Ok(UpdateStatusPayload {
        current_version: current.to_string(),
        latest_version,
        needs_update,
        download_url,
        sha256,
    })
}

async fn fetch_update_status() -> Result<UpdateStatusPayload, String> {
    let client = build_http_client(Duration::from_secs(10))?;
    let url = format!("{COMPANION_URL}/voice-config.json");
    let resp = client
        .get(&url)
        .header("Cache-Control", "no-store")
        .send()
        .await
        .map_err(|e| format!("update_check_failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("update_check_http_{}", resp.status().as_u16()));
    }
    let cfg = resp
        .json::<VoiceConfigResponse>()
        .await
        .map_err(|e| format!("update_check_parse_failed: {e}"))?;
    resolve_update_status(cfg, current_version())
}

pub fn apply_update_status_to_ui(app: &AppHandle, status: &UpdateStatusPayload) {
    if let Some(tray) = app.try_state::<TrayState>() {
        tray.set_update_info(app, status.needs_update, status.latest_version.clone());
    } else {
        let _ = app.emit_to(
            "overlay",
            "voice-overlay-update",
            OverlayUpdatePayload {
                needs_update: status.needs_update,
                latest_version: status.latest_version.clone(),
            },
        );
    }
    let _ = app.emit_to("main", "desktop-update-status", status);
}

pub async fn check_update_once(app: &AppHandle) -> Result<UpdateStatusPayload, String> {
    let status = fetch_update_status().await?;
    apply_update_status_to_ui(app, &status);
    Ok(status)
}

pub fn spawn_periodic_update_checker(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(UPDATE_CHECK_INITIAL_DELAY).await;
        loop {
            if let Ok(status) = fetch_update_status().await {
                apply_update_status_to_ui(&app, &status);
            }
            tokio::time::sleep(UPDATE_CHECK_INTERVAL).await;
        }
    });
}

fn emit_progress(app: &AppHandle, stage: &str, progress_percent: u8, latest_version: Option<String>, error: Option<String>) {
    let _ = app.emit_to(
        "main",
        "desktop-update-progress",
        UpdateProgressPayload {
            stage: stage.to_string(),
            progress_percent,
            latest_version,
            error,
        },
    );
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[cfg(test)]
pub fn verify_installer_bytes(
    bytes: &[u8],
    expected_sha256: &str,
    kind: InstallerKind,
) -> Result<(), String> {
    if !is_valid_sha256_hex(expected_sha256) {
        return Err("invalid_expected_sha256".to_string());
    }
    if (bytes.len() as u64) < MIN_INSTALLER_BYTES {
        return Err("installer_too_small".to_string());
    }
    if !bytes.starts_with(kind.magic_bytes()) {
        return Err(kind.header_error().to_string());
    }
    let actual = hex_lower(&Sha256::digest(bytes));
    if actual != expected_sha256.trim().to_ascii_lowercase() {
        return Err("sha256_mismatch".to_string());
    }
    Ok(())
}

fn updates_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let base = app
        .path()
        .app_local_data_dir()
        .map_err(|e| format!("local_data_dir_unavailable: {e}"))?;
    Ok(base.join("updates"))
}

fn safe_version_filename(version: &str) -> String {
    let clean: String = version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
        .collect();
    if clean.is_empty() {
        "latest".to_string()
    } else {
        clean
    }
}

async fn download_and_verify_installer(
    app: &AppHandle,
    url_str: &str,
    expected_sha256: &str,
    latest_version: Option<&str>,
    dest_path: &Path,
    kind: InstallerKind,
) -> Result<(), String> {
    let url = Url::parse(url_str).map_err(|e| format!("invalid_installer_url: {e}"))?;
    if !is_allowed_installer_url(&url) {
        return Err("forbidden_installer_url".to_string());
    }
    if !is_valid_sha256_hex(expected_sha256) {
        return Err("missing_installer_sha256".to_string());
    }
    if let Some(parent) = dest_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| format!("create_updates_dir_failed: {e}"))?;
    }
    let part_ext = format!("{}.part", kind.extension());
    let part_path = dest_path.with_extension(part_ext);
    let _ = tokio::fs::remove_file(&part_path).await;

    let client = build_installer_download_client(Duration::from_secs(120))?;
    let resp = client
        .get(url)
        .header("Cache-Control", "no-store")
        .send()
        .await
        .map_err(|e| format!("installer_download_failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("installer_download_http_{}", resp.status().as_u16()));
    }
    let total = resp.content_length().filter(|&n| n > 0 && n <= MAX_INSTALLER_BYTES);
    let mut file = tokio::fs::File::create(&part_path)
        .await
        .map_err(|e| format!("create_part_failed: {e}"))?;
    let mut hasher = Sha256::new();
    let mut written: u64 = 0;
    let expected_magic = kind.magic_bytes();
    let mut header_checked = false;
    let mut header_buf = [0u8; 8];
    let mut header_len = 0usize;
    let mut last_pct: u8 = 0;
    let mut stream = resp.bytes_stream();

    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err(format!("installer_stream_failed: {e}"));
            }
        };
        if written.saturating_add(chunk.len() as u64) > MAX_INSTALLER_BYTES {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err("installer_too_large".to_string());
        }
        if !header_checked {
            let take = (expected_magic.len() - header_len).min(chunk.len());
            header_buf[header_len..header_len + take].copy_from_slice(&chunk[..take]);
            header_len += take;
            if header_len == expected_magic.len() {
                if &header_buf[..expected_magic.len()] != expected_magic {
                    let _ = tokio::fs::remove_file(&part_path).await;
                    return Err(kind.header_error().to_string());
                }
                header_checked = true;
            }
        }
        if let Err(e) = file.write_all(&chunk).await {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(format!("write_part_failed: {e}"));
        }
        hasher.update(&chunk);
        written += chunk.len() as u64;
        if let Some(total_bytes) = total {
            let pct = ((written.saturating_mul(100)) / total_bytes).min(99) as u8;
            if pct >= last_pct.saturating_add(4) || pct == 99 {
                last_pct = pct;
                emit_progress(
                    app,
                    "downloading",
                    pct,
                    latest_version.map(str::to_string),
                    None,
                );
            }
        }
    }

    if let Err(e) = file.flush().await {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(format!("flush_part_failed: {e}"));
    }
    drop(file);

    if written < MIN_INSTALLER_BYTES || !header_checked {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err("installer_incomplete".to_string());
    }
    let actual_hash = hex_lower(&hasher.finalize());
    if actual_hash != expected_sha256.trim().to_ascii_lowercase() {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err("sha256_mismatch".to_string());
    }

    let _ = tokio::fs::remove_file(dest_path).await;
    tokio::fs::rename(&part_path, dest_path)
        .await
        .map_err(|e| format!("finalize_installer_failed: {e}"))?;
    Ok(())
}

pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let state = app.state::<UpdaterState>();
    if state.installing.swap(true, Ordering::SeqCst) {
        return Err("update_already_in_progress".to_string());
    }
    struct InstallGuard<'a>(&'a AtomicBool);
    impl Drop for InstallGuard<'_> {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }
    let _guard = InstallGuard(&state.installing);

    let status = fetch_update_status().await.map_err(|e| {
        emit_progress(&app, "error", 0, None, Some(e.clone()));
        e
    })?;
    apply_update_status_to_ui(&app, &status);

    if !status.needs_update {
        return Err("already_up_to_date".to_string());
    }
    let Some(download_url) = status.download_url.as_deref() else {
        let err = "download_url_unavailable".to_string();
        emit_progress(&app, "error", 0, status.latest_version.clone(), Some(err.clone()));
        return Err(err);
    };
    let Some(sha256) = status.sha256.as_deref() else {
        let err = "missing_installer_sha256".to_string();
        emit_progress(&app, "error", 0, status.latest_version.clone(), Some(err.clone()));
        return Err(err);
    };

    let parsed_url = Url::parse(download_url).map_err(|e| {
        let err = format!("invalid_installer_url: {e}");
        emit_progress(&app, "error", 0, status.latest_version.clone(), Some(err.clone()));
        err
    })?;
    let kind = InstallerKind::from_url(&parsed_url).ok_or_else(|| {
        let err = "unsupported_installer_kind".to_string();
        emit_progress(&app, "error", 0, status.latest_version.clone(), Some(err.clone()));
        err
    })?;

    let version_tag = status
        .latest_version
        .as_deref()
        .map(safe_version_filename)
        .unwrap_or_else(|| "latest".to_string());
    let dest_path = updates_dir(&app)?.join(format!(
        "TheFated-Setup-{version_tag}.{}",
        kind.extension()
    ));

    emit_progress(&app, "downloading", 0, status.latest_version.clone(), None);
    if let Err(err) = download_and_verify_installer(
        &app,
        download_url,
        sha256,
        status.latest_version.as_deref(),
        &dest_path,
        kind,
    )
    .await
    {
        emit_progress(&app, "error", 0, status.latest_version.clone(), Some(err.clone()));
        return Err(err);
    }

    emit_progress(&app, "installing", 100, status.latest_version.clone(), None);
    let spawn_res = match kind {
        InstallerKind::Msi => {
            let dest_str = dest_path.to_string_lossy().into_owned();
            Command::new("msiexec.exe")
                .args(["/i", &dest_str, "/passive"])
                .spawn()
        }
        InstallerKind::Exe => Command::new(&dest_path)
            .args(["/P", "/R", "/UPDATE"])
            .spawn(),
    };
    spawn_res.map_err(|e| {
        let err = format!("launch_installer_failed: {e}");
        emit_progress(&app, "error", 100, status.latest_version.clone(), Some(err.clone()));
        err
    })?;

    if let Some(tray) = app.try_state::<TrayState>() {
        tray.mark_quitting();
    }
    let exit_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(150)).await;
        exit_handle.exit(0);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_voice_config_and_detects_newer_version() {
        let status = resolve_update_status(
            VoiceConfigResponse {
                desktop_url: Some("/downloads/TheFated-Setup.exe".into()),
                desktop_version: Some("0.2.0".into()),
                desktop_sha256: Some("A".repeat(64)),
            },
            "0.1.1",
        )
        .unwrap();
        assert!(status.needs_update);
        assert_eq!(status.latest_version.as_deref(), Some("0.2.0"));
        assert_eq!(
            status.download_url.as_deref(),
            Some("https://fated.laserfate.com/downloads/TheFated-Setup.exe")
        );
        assert_eq!(status.sha256.as_deref(), Some("a".repeat(64).as_str()));

        let gh = resolve_update_status(
            VoiceConfigResponse {
                desktop_url: Some(
                    "https://github.com/nfollin/fated-desktop/releases/download/v0.2.0/TheFated-0.2.0-x64.msi"
                        .into(),
                ),
                desktop_version: Some("0.2.0".into()),
                desktop_sha256: Some("B".repeat(64)),
            },
            "0.1.3",
        )
        .unwrap();
        assert!(gh.needs_update);
        assert_eq!(
            gh.download_url.as_deref(),
            Some("https://github.com/nfollin/fated-desktop/releases/download/v0.2.0/TheFated-0.2.0-x64.msi")
        );

        let same = resolve_update_status(
            VoiceConfigResponse {
                desktop_url: Some("/downloads/TheFated-Setup.exe".into()),
                desktop_version: Some("0.1.1".into()),
                desktop_sha256: None,
            },
            "0.1.1",
        )
        .unwrap();
        assert!(!same.needs_update);
    }

    #[test]
    fn verifies_pe_and_msi_headers_length_and_sha256() {
        let mut fake_exe = vec![0u8; MIN_INSTALLER_BYTES as usize];
        fake_exe[0] = b'M';
        fake_exe[1] = b'Z';
        let exe_digest = hex_lower(&Sha256::digest(&fake_exe));
        assert!(verify_installer_bytes(&fake_exe, &exe_digest, InstallerKind::Exe).is_ok());

        let mut bad_exe = fake_exe.clone();
        bad_exe[0] = b'X';
        assert_eq!(
            verify_installer_bytes(&bad_exe, &exe_digest, InstallerKind::Exe).unwrap_err(),
            "invalid_pe_header"
        );
        assert_eq!(
            verify_installer_bytes(&fake_exe, &"0".repeat(64), InstallerKind::Exe).unwrap_err(),
            "sha256_mismatch"
        );
        assert_eq!(
            verify_installer_bytes(b"MZ", &exe_digest, InstallerKind::Exe).unwrap_err(),
            "installer_too_small"
        );

        let mut fake_msi = vec![0u8; MIN_INSTALLER_BYTES as usize];
        fake_msi[..8].copy_from_slice(MSI_MAGIC);
        let msi_digest = hex_lower(&Sha256::digest(&fake_msi));
        assert!(verify_installer_bytes(&fake_msi, &msi_digest, InstallerKind::Msi).is_ok());
        assert_eq!(
            verify_installer_bytes(&fake_exe, &exe_digest, InstallerKind::Msi).unwrap_err(),
            "invalid_msi_header"
        );
        assert_eq!(
            verify_installer_bytes(&fake_msi, &msi_digest, InstallerKind::Exe).unwrap_err(),
            "invalid_pe_header"
        );
    }

    #[test]
    fn manifests_declare_identical_desktop_version() {
        let pkg: serde_json::Value =
            serde_json::from_str(include_str!("../../package.json")).expect("package.json");
        let tauri_conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
        let pkg_ver = pkg["version"].as_str().expect("package.json version");
        let tauri_ver = tauri_conf["version"].as_str().expect("tauri.conf.json version");
        assert_eq!(pkg_ver, current_version());
        assert_eq!(tauri_ver, current_version());
        assert!(parse_semver_triple(current_version()).is_some());
    }
}
