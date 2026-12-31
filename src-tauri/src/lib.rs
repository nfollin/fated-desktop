mod audio_diag;
mod ptt;
mod security;
mod tray;
mod updater;

use audio_diag::{
    AudioDiagController, WindowsAudioState, WindowsMicRemediationRequest,
    WindowsMicRemediationResult, WindowsSoundSettingsTarget,
};
use ptt::{PickupBodyHotkeyStatus, PttConfig, PttController, SUPPORTED_PTT_KEYS};
use security::{
    classify_navigation, is_allowed_overlay_notice_kind, is_companion_origin,
    is_microphone_allowed, sanitize_overlay_notice_text, NavigationDecision, COMPANION_URL,
};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_opener::OpenerExt;
use tray::{
    apply_overlay_prefs, load_overlay_prefs, setup_tray, show_main_window, OverlayMapStatePayload,
    OverlayPrefs, OverlayUpdatePayload, TrayState, VoiceStatePayload,
};
use updater::{
    check_update_once, install_update, spawn_periodic_update_checker, UpdateStatusPayload,
    UpdaterState,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayNoticePayload {
    pub kind: String,
    pub text: String,
    #[serde(alias = "expiresInMs")]
    pub expires_in_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopInfo {
    pub version: String,
    pub platform: &'static str,
    pub ptt_keys: &'static [&'static str],
    pub whisper_hotkey_supported: bool,
    pub overlay_available: bool,
    pub encounter_hotkeys_supported: bool,
    pub pickup_body_hotkey_supported: bool,
    pub pt_carry_actions_supported: bool,
    pub pt_carry_shared_key_supported: bool,
    pub pt_carry_remap_supported: bool,
    pub audio_troubleshooter_supported: bool,
    pub minimap_group_supported: bool,
    pub pickup_body_hotkey: PickupBodyHotkeyStatus,
}

fn sanitize_map_state(raw: OverlayMapStatePayload, now_ms: u64) -> OverlayMapStatePayload {
    if raw.status != "in_game" {
        return OverlayMapStatePayload::default();
    }
    let (Some(lat), Some(lon)) = (raw.lat, raw.lon) else {
        return OverlayMapStatePayload::default();
    };
    if !lat.is_finite()
        || !lon.is_finite()
        || !(-550_000.0..=550_000.0).contains(&lat)
        || !(-600_000.0..=600_000.0).contains(&lon)
    {
        return OverlayMapStatePayload::default();
    }
    let norm_deg = |v: Option<f64>| {
        v.filter(|d| d.is_finite() && (-3600.0..=3600.0).contains(d))
            .map(|d| d.rem_euclid(360.0))
    };
    let species = raw
        .species
        .map(|s| sanitize_overlay_notice_text(&s))
        .filter(|s| !s.is_empty() && s.chars().count() <= 40);
    let growth = raw
        .growth
        .filter(|g| g.is_finite() && (0.0..=1.0).contains(g));

    OverlayMapStatePayload {
        status: "in_game".to_string(),
        lat: Some(lat),
        lon: Some(lon),
        heading_deg: norm_deg(raw.heading_deg),
        actor_heading_deg: norm_deg(raw.actor_heading_deg),
        species,
        growth,
        layers: raw.layers,
        group: raw.group.filter(|group| {
            (1..=5000).contains(&group.expires_at_ms.saturating_sub(now_ms))
                && (1..=30).contains(&group.members.len())
                && group.members.iter().all(|member| {
                    (1..=30).contains(&member.number)
                        && member.x <= 1200
                        && member.y <= 1100
                        && member.x % 5 == 0
                        && member.y % 5 == 0
                })
        }),
    }
}

#[tauri::command]
fn set_ptt_config(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    ptt: tauri::State<'_, PttController>,
    config: PttConfig,
) -> Result<(), String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    ptt.configure(&app, config).map_err(str::to_string)?;
    Ok(())
}

#[tauri::command]
fn set_voice_state(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    tray: tauri::State<'_, TrayState>,
    state: VoiceStatePayload,
) -> Result<(), String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    if url.path() == "/voice" {
        if let Some(ptt) = app.try_state::<PttController>() {
            ptt.set_report_connected(webview.label(), state.connected);
        }
    }
    tray.set_voice_state(&state);
    let _ = app.emit_to("overlay", "voice-overlay-state", &state);
    Ok(())
}

#[tauri::command]
fn set_overlay_notice(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    payload: OverlayNoticePayload,
) -> Result<(), String> {
    if !webview
        .url()
        .ok()
        .is_some_and(|u| is_companion_origin(&u))
    {
        return Err("forbidden_origin".into());
    }
    if !is_allowed_overlay_notice_kind(&payload.kind) {
        return Err("invalid_notice_kind".into());
    }
    let text = sanitize_overlay_notice_text(&payload.text);
    let expires_in_ms = if payload.kind == "clear" {
        0
    } else {
        payload.expires_in_ms.unwrap_or(15_000).min(65_000)
    };
    app.emit_to(
        "overlay",
        "voice-overlay-notice",
        OverlayNoticePayload {
            kind: payload.kind,
            text,
            expires_in_ms: Some(expires_in_ms),
        },
    )
    .map_err(|err| format!("overlay_notice_dispatch_failed: {err}"))?;
    Ok(())
}

#[tauri::command]
fn get_overlay_prefs(
    webview: tauri::Webview,
    tray: tauri::State<'_, TrayState>,
) -> Result<OverlayPrefs, String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    Ok(tray.current_prefs())
}

#[tauri::command]
fn set_overlay_prefs(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    tray: tauri::State<'_, TrayState>,
    prefs: OverlayPrefs,
) -> Result<OverlayPrefs, String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    if let Some(ptt) = app.try_state::<PttController>() {
        ptt.validate_pickup_body_hotkey(prefs.pickup_body_key.as_deref())
            .map_err(str::to_string)?;
    }
    tray.set_prefs(&app, prefs, false)
}

pub(crate) const BROWSER_ARGS: &str =
    "--disable-features=msWebOOUI,msPdfOOUI --disable-background-timer-throttling";

static MAP_POPOUT_LOCK: Mutex<()> = Mutex::new(());
static VOICE_POPOUT_LOCK: Mutex<()> = Mutex::new(());

fn open_or_create_popout<T>(
    lock: &Mutex<()>,
    existing: impl FnOnce() -> Option<T>,
    show: impl FnOnce(T) -> Result<(), String>,
    create: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(window) = existing() {
        show(window)
    } else {
        create()
    }
}

pub(crate) fn show_or_open_map_popout(app: &tauri::AppHandle) -> Result<(), String> {
    open_or_create_popout(
        &MAP_POPOUT_LOCK,
        || app.get_webview_window("map-popout"),
        |window| {
            window.unminimize().map_err(|err| err.to_string())?;
            window.show().map_err(|err| err.to_string())?;
            window.set_focus().map_err(|err| err.to_string())?;
            Ok(())
        },
        || {
            let map_url: url::Url = format!("{COMPANION_URL}/map?popout=1")
                .parse()
                .map_err(|err: url::ParseError| err.to_string())?;
            let nav_handle = app.clone();
            let new_window_handle = app.clone();
            WebviewWindowBuilder::new(app, "map-popout", WebviewUrl::External(map_url))
                .title("Gateway Map · Fated Wilds")
                .inner_size(960.0, 820.0)
                .min_inner_size(420.0, 420.0)
                .additional_browser_args(BROWSER_ARGS)
                .on_navigation(move |url| match classify_navigation(url) {
                    NavigationDecision::AllowInApp => true,
                    NavigationDecision::OpenExternal => {
                        let _ = nav_handle.opener().open_url(url.as_str(), None::<&str>);
                        false
                    }
                    NavigationDecision::Block => false,
                })
                .on_new_window(move |url, _features| {
                    if matches!(classify_navigation(&url), NavigationDecision::OpenExternal) {
                        let _ = new_window_handle
                            .opener()
                            .open_url(url.as_str(), None::<&str>);
                    }
                    NewWindowResponse::Deny
                })
                .build()
                .map(|_| ())
                .map_err(|err| err.to_string())
        },
    )
}

const POPOUT_OPEN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

async fn await_popout_result(
    rx: tokio::sync::oneshot::Receiver<Result<(), String>>,
    timeout: std::time::Duration,
) -> Result<(), String> {
    match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err("popout_channel_closed".to_string()),
        Err(_) => Err("popout_timeout".to_string()),
    }
}

async fn run_popout_on_main_thread(
    app: tauri::AppHandle,
    op: fn(&tauri::AppHandle) -> Result<(), String>,
) -> Result<(), String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let _ = tx.send(op(&handle));
    })
    .map_err(|err| err.to_string())?;
    await_popout_result(rx, POPOUT_OPEN_TIMEOUT).await
}

#[tauri::command]
async fn open_map_popout(app: tauri::AppHandle, webview: tauri::Webview) -> Result<(), String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    // Queue window creation asynchronously on the main thread to avoid Windows
    // WebView2 IPC deadlocks while still reporting failures and timing out cleanly.
    run_popout_on_main_thread(app, show_or_open_map_popout).await
}

pub(crate) fn show_or_open_voice_popout(app: &tauri::AppHandle) -> Result<(), String> {
    open_or_create_popout(
        &VOICE_POPOUT_LOCK,
        || app.get_webview_window("voice-popout"),
        |window| {
            window.unminimize().map_err(|err| err.to_string())?;
            window.show().map_err(|err| err.to_string())?;
            window.set_focus().map_err(|err| err.to_string())?;
            Ok(())
        },
        || {
            let voice_url: url::Url = format!("{COMPANION_URL}/voice?popout=1")
                .parse()
                .map_err(|err: url::ParseError| err.to_string())?;
            let nav_handle = app.clone();
            let new_window_handle = app.clone();
            WebviewWindowBuilder::new(app, "voice-popout", WebviewUrl::External(voice_url))
                .title("Voice Mixer · Fated Wilds")
                .inner_size(480.0, 560.0)
                .min_inner_size(380.0, 420.0)
                .additional_browser_args(BROWSER_ARGS)
                .on_navigation(move |url| match classify_navigation(url) {
                    NavigationDecision::AllowInApp => true,
                    NavigationDecision::OpenExternal => {
                        let _ = nav_handle.opener().open_url(url.as_str(), None::<&str>);
                        false
                    }
                    NavigationDecision::Block => false,
                })
                .on_new_window(move |url, _features| {
                    if matches!(classify_navigation(&url), NavigationDecision::OpenExternal) {
                        let _ = new_window_handle
                            .opener()
                            .open_url(url.as_str(), None::<&str>);
                    }
                    NewWindowResponse::Deny
                })
                .on_permission_request(|webview, kind| {
                    let allowed = webview.url().is_ok_and(|url| is_microphone_allowed(&url))
                        && matches!(kind, tauri::webview::PermissionKind::Microphone);
                    if allowed {
                        tauri::webview::PermissionResponse::Allow
                    } else {
                        tauri::webview::PermissionResponse::Deny
                    }
                })
                .build()
                .map(|_| ())
                .map_err(|err| err.to_string())
        },
    )
}

#[tauri::command]
async fn open_voice_popout(app: tauri::AppHandle, webview: tauri::Webview) -> Result<(), String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    // Queue window creation asynchronously on the main thread to avoid Windows
    // WebView2 IPC deadlocks while still reporting failures and timing out cleanly.
    run_popout_on_main_thread(app, show_or_open_voice_popout).await
}

fn friends_page(url: &url::Url) -> bool {
    is_companion_origin(url)
        && url.path() == "/friends-overlay"
        && url.query().is_none()
        && url.fragment().is_none()
}

fn show_friends(app: &tauri::AppHandle) -> Result<(), String> {
    static LOCK: Mutex<()> = Mutex::new(());
    if !app.state::<TrayState>().current_prefs().visible {
        return Ok(());
    }
    open_or_create_popout(
        &LOCK,
        || app.get_webview_window("friends-overlay"),
        |window| {
            window.unminimize().map_err(|err| err.to_string())?;
            window.show().map_err(|err| err.to_string())?;
            window.set_focus().map_err(|err| err.to_string())
        },
        || {
            let url = format!("{COMPANION_URL}/friends-overlay")
                .parse()
                .map_err(|err: url::ParseError| err.to_string())?;
            // Share the signed-in WebView2 profile without granting the HUD any IPC permissions.
            WebviewWindowBuilder::new(app, "friends-overlay", WebviewUrl::External(url))
                .title("Friends · Fated Wilds")
                .inner_size(440.0, 640.0)
                .min_inner_size(320.0, 360.0)
                .additional_browser_args(BROWSER_ARGS)
                .always_on_top(true)
                .shadow(false)
                .background_color(tauri::window::Color(0, 0, 0, 0))
                .initialization_script("window.__FATED_FRIENDS_OVERLAY__ = true;")
                .on_navigation(friends_page)
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .build()
                .map(|_| ())
                .map_err(|err| err.to_string())
        },
    )
}

pub(crate) fn spawn_friends_from_tray(app: &tauri::AppHandle) {
    let app = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        if let Err(err) = show_friends(&app) {
            eprintln!("Could not open friends overlay: {err}");
        }
    });
}

pub(crate) fn spawn_map_popout_from_tray(app: &tauri::AppHandle) {
    let app = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        let _ = show_or_open_map_popout(&app);
    });
}

pub(crate) fn spawn_voice_popout_from_tray(app: &tauri::AppHandle) {
    let app = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        let _ = show_or_open_voice_popout(&app);
    });
}

#[tauri::command]
fn set_overlay_map_state(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    tray: tauri::State<'_, TrayState>,
    state: OverlayMapStatePayload,
) -> Result<(), String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| err.to_string())?
        .as_millis() as u64;
    let clean = sanitize_map_state(state, now_ms);
    let was_in_game = tray.current_map_state().status == "in_game";
    let now_in_game = clean.status == "in_game";
    tray.set_map_state(&clean);
    let _ = app.emit_to("map-overlay", "map-overlay-state", &clean);
    if was_in_game != now_in_game {
        tray::apply_overlay_prefs(&app, &tray.current_prefs());
    }
    Ok(())
}

#[tauri::command]
fn get_desktop_info(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    tray: tauri::State<'_, TrayState>,
) -> Result<DesktopInfo, String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    let prefs = tray.current_prefs();
    let window_visible = app
        .get_webview_window("overlay")
        .is_some_and(|overlay| overlay.is_visible().unwrap_or(false));
    let pickup_body_hotkey = app
        .try_state::<PttController>()
        .map(|ptt| ptt.pickup_body_status())
        .unwrap_or_default();
    Ok(DesktopInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        platform: std::env::consts::OS,
        ptt_keys: SUPPORTED_PTT_KEYS,
        whisper_hotkey_supported: cfg!(windows),
        encounter_hotkeys_supported: cfg!(windows),
        pickup_body_hotkey_supported: cfg!(windows),
        pt_carry_actions_supported: cfg!(windows),
        pt_carry_shared_key_supported: cfg!(windows),
        pt_carry_remap_supported: cfg!(windows),
        audio_troubleshooter_supported: cfg!(windows),
        minimap_group_supported: true,
        pickup_body_hotkey,
        overlay_available: tray::overlay_available(
            &prefs,
            tray.is_game_foreground(),
            window_visible,
        ),
    })
}

#[tauri::command]
fn get_windows_audio_state(
    webview: tauri::Webview,
    audio_diag: tauri::State<'_, AudioDiagController>,
) -> Result<WindowsAudioState, String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    Ok(audio_diag.get_state())
}

#[tauri::command]
fn start_audio_troubleshooter_probe(
    webview: tauri::Webview,
    audio_diag: tauri::State<'_, AudioDiagController>,
    duration_ms: Option<u64>,
) -> Result<u64, String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    audio_diag.start_probe(duration_ms.unwrap_or(15_000))
}

#[tauri::command]
fn stop_audio_troubleshooter_probe(
    webview: tauri::Webview,
    audio_diag: tauri::State<'_, AudioDiagController>,
) -> Result<(), String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    audio_diag.stop_probe();
    Ok(())
}

#[tauri::command]
fn apply_windows_mic_remediation(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    audio_diag: tauri::State<'_, AudioDiagController>,
    request: WindowsMicRemediationRequest,
) -> Result<WindowsMicRemediationResult, String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    audio_diag.apply_remediation(&app, request)
}

#[tauri::command]
fn open_windows_sound_settings(
    webview: tauri::Webview,
    audio_diag: tauri::State<'_, AudioDiagController>,
    target: WindowsSoundSettingsTarget,
) -> Result<(), String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    audio_diag.open_sound_settings(target)
}

#[tauri::command]
async fn check_desktop_update(
    app: tauri::AppHandle,
    webview: tauri::Webview,
) -> Result<UpdateStatusPayload, String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    check_update_once(&app).await
}

#[tauri::command]
fn set_overlay_update_state(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    tray: tauri::State<'_, TrayState>,
    state: OverlayUpdatePayload,
) -> Result<(), String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    tray.set_update_info(&app, state.needs_update, state.latest_version);
    Ok(())
}

#[tauri::command]
async fn install_desktop_update(
    app: tauri::AppHandle,
    webview: tauri::Webview,
) -> Result<(), String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    install_update(app).await
}

fn spawn_game_visibility_watcher(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let Some(tray) = app.try_state::<TrayState>() else {
                break;
            };
            if tray.is_quitting() {
                break;
            }
            let foreground = crate::ptt::is_the_isle_foreground();
            tray.set_game_foreground(&app, foreground);
        }
    });
}

pub(crate) fn create_main_window(app: &tauri::AppHandle) -> tauri::Result<tauri::WebviewWindow> {
    let companion_url: url::Url = COMPANION_URL
        .parse()
        .map_err(|err: url::ParseError| tauri::Error::Anyhow(err.into()))?;
    let nav_handle = app.clone();
    let new_window_handle = app.clone();

    WebviewWindowBuilder::new(app, "main", WebviewUrl::External(companion_url))
        .title("Fated Wilds")
        .inner_size(1280.0, 860.0)
        .min_inner_size(380.0, 640.0)
        .additional_browser_args(BROWSER_ARGS)
        .on_navigation(move |url| match classify_navigation(url) {
            NavigationDecision::AllowInApp => true,
            NavigationDecision::OpenExternal => {
                let _ = nav_handle.opener().open_url(url.as_str(), None::<&str>);
                false
            }
            NavigationDecision::Block => false,
        })
        .on_new_window(move |url, _features| match classify_navigation(&url) {
            NavigationDecision::OpenExternal => {
                let _ = new_window_handle
                    .opener()
                    .open_url(url.as_str(), None::<&str>);
                NewWindowResponse::Deny
            }
            NavigationDecision::AllowInApp => {
                if let Some(window) = new_window_handle.get_webview_window("main") {
                    let _ = window.navigate(url);
                }
                NewWindowResponse::Deny
            }
            NavigationDecision::Block => NewWindowResponse::Deny,
        })
        .on_permission_request(|webview, kind| {
            let allowed = webview
                .url()
                .is_ok_and(|url| is_microphone_allowed(&url))
                && matches!(kind, tauri::webview::PermissionKind::Microphone);
            if allowed {
                tauri::webview::PermissionResponse::Allow
            } else {
                tauri::webview::PermissionResponse::Deny
            }
        })
        .on_page_load(|webview, payload| {
            if matches!(payload.event(), PageLoadEvent::Started) {
                let url = payload.url();
                let in_companion = is_companion_origin(url);
                let on_voice = in_companion && url.path() == "/voice";
                let top_on_voice = webview
                    .url()
                    .is_ok_and(|u| is_companion_origin(&u) && u.path() == "/voice");
                let voice_popout_open = webview
                    .app_handle()
                    .get_webview_window("voice-popout")
                    .is_some();
                if !on_voice && !top_on_voice && !voice_popout_open {
                    let app = webview.app_handle();
                    if let Some(ptt) = app.try_state::<PttController>() {
                        ptt.disarm(app);
                    }
                    if let Some(audio_diag) = app.try_state::<AudioDiagController>() {
                        audio_diag.stop_probe();
                    }
                    if let Some(tray) = app.try_state::<TrayState>() {
                        tray.set_voice_state(&VoiceStatePayload::default());
                    }
                    let _ = app.emit_to(
                        "overlay",
                        "voice-overlay-state",
                        &VoiceStatePayload::default(),
                    );
                }
                if !in_companion {
                    let app = webview.app_handle();
                    if let Some(tray) = app.try_state::<TrayState>() {
                        let was_in_game = tray.current_map_state().status == "in_game";
                        tray.set_map_state(&OverlayMapStatePayload::default());
                        if was_in_game {
                            tray::apply_overlay_prefs(app, &tray.current_prefs());
                        }
                    }
                    let _ = app.emit_to(
                        "overlay",
                        "voice-overlay-notice",
                        OverlayNoticePayload {
                            kind: "clear".into(),
                            text: String::new(),
                            expires_in_ms: Some(0),
                        },
                    );
                    let _ = app.emit_to(
                        "map-overlay",
                        "map-overlay-state",
                        &OverlayMapStatePayload::default(),
                    );
                }
            }
        })
        .build()
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            set_ptt_config,
            set_voice_state,
            set_overlay_notice,
            get_overlay_prefs,
            set_overlay_prefs,
            set_overlay_map_state,
            open_map_popout,
            open_voice_popout,
            check_desktop_update,
            set_overlay_update_state,
            install_desktop_update,
            get_desktop_info,
            get_windows_audio_state,
            start_audio_troubleshooter_probe,
            stop_audio_troubleshooter_probe,
            apply_windows_mic_remediation,
            open_windows_sound_settings
        ])
        .setup(|app| {
            let tray_state = setup_tray(app.handle())?;
            app.manage(tray_state);
            app.manage(UpdaterState::default());

            let ptt_controller = PttController::spawn(app.handle().clone());
            app.manage(ptt_controller);

            let audio_diag_controller = AudioDiagController::spawn(app.handle().clone());
            app.manage(audio_diag_controller);

            if let Ok(overlay) = WebviewWindowBuilder::new(
                app,
                "overlay",
                WebviewUrl::App("overlay.html".into()),
            )
            .title("Fated Wilds Overlay")
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .background_color(tauri::window::Color(0, 0, 0, 0))
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .focused(false)
            .visible(false)
            .inner_size(360.0, 156.0)
            .position(16.0, 38.0)
            .additional_browser_args(BROWSER_ARGS)
            .on_page_load(|webview, payload| {
                if matches!(payload.event(), PageLoadEvent::Finished) {
                    let app = webview.app_handle();
                    if let Some(tray) = app.try_state::<TrayState>() {
                        let prefs = tray.current_prefs();
                        apply_overlay_prefs(app, &prefs);
                        let _ = app.emit_to("overlay", "voice-overlay-state", &tray.current_voice_state());
                        let _ = app.emit_to("overlay", "voice-overlay-update", &tray.current_update_info());
                    }
                }
            })
            .build()
            {
                let _ = overlay.set_ignore_cursor_events(true);
            }

            if let Ok(map_overlay) = WebviewWindowBuilder::new(
                app,
                "map-overlay",
                WebviewUrl::App("map-overlay.html".into()),
            )
            .title("Fated Wilds Map Overlay")
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .background_color(tauri::window::Color(0, 0, 0, 0))
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .focused(false)
            .visible(false)
            .inner_size(248.0, 276.0)
            .position(1016.0, 38.0)
            .additional_browser_args(BROWSER_ARGS)
            .on_page_load(|webview, payload| {
                if matches!(payload.event(), PageLoadEvent::Finished) {
                    let app = webview.app_handle();
                    if let Some(tray) = app.try_state::<TrayState>() {
                        let prefs = tray.current_prefs();
                        apply_overlay_prefs(app, &prefs);
                        let _ = app.emit_to("map-overlay", "map-overlay-state", &tray.current_map_state());
                    }
                }
            })
            .build()
            {
                let _ = map_overlay.set_ignore_cursor_events(true);
            }

            let initial_prefs = load_overlay_prefs(app.handle());
            apply_overlay_prefs(app.handle(), &initial_prefs);
            spawn_game_visibility_watcher(app.handle().clone());
            spawn_periodic_update_checker(app.handle().clone());

            create_main_window(app.handle())?;

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "voice-popout" && matches!(event, WindowEvent::Destroyed) {
                let app = window.app_handle();
                if let Some(ptt) = app.try_state::<PttController>() {
                    ptt.set_report_connected("voice-popout", false);
                }
                let main_on_voice = app
                    .get_webview_window("main")
                    .and_then(|w| w.url().ok())
                    .is_some_and(|u| is_companion_origin(&u) && u.path() == "/voice");
                if !main_on_voice {
                    if let Some(audio_diag) = app.try_state::<AudioDiagController>() {
                        audio_diag.stop_probe();
                    }
                }
                return;
            }
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                if let Some(tray) = app.try_state::<TrayState>() {
                    let prefs = tray.current_prefs();
                    match tray::decide_main_close_action(&prefs.close_behavior, tray.is_quitting()) {
                        tray::MainCloseAction::AllowClose => {}
                        tray::MainCloseAction::HideToTray => {
                            api.prevent_close();
                            let _ = window.hide();
                        }
                        tray::MainCloseAction::ExitApp => {
                            api.prevent_close();
                            tray.mark_quitting();
                            app.exit(0);
                        }
                    }
                } else {
                    app.exit(0);
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Fated Wilds desktop application");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn friends_overlay_only_loads_its_companion_page() {
        let page = format!("{COMPANION_URL}/friends-overlay");
        assert!(friends_page(&page.parse().unwrap()));
        for value in [
            format!("{page}?other"),
            format!("{page}/"),
            format!("{COMPANION_URL}/voice"),
            "https://example.org/friends-overlay".into(),
        ] {
            assert!(!friends_page(&value.parse().unwrap()));
        }
    }

    #[test]
    fn popout_requests_serialize_and_reuse_the_window() {
        let lock = Arc::new(Mutex::new(()));
        let exists = Arc::new(AtomicBool::new(false));
        let created = Arc::new(AtomicUsize::new(0));
        let shown = Arc::new(AtomicUsize::new(0));
        let mut workers = Vec::new();

        for _ in 0..2 {
            let lock = Arc::clone(&lock);
            let exists = Arc::clone(&exists);
            let created = Arc::clone(&created);
            let shown = Arc::clone(&shown);
            workers.push(thread::spawn(move || {
                open_or_create_popout(
                    &lock,
                    || exists.load(Ordering::Acquire).then_some(()),
                    |_| {
                        shown.fetch_add(1, Ordering::Relaxed);
                        Ok(())
                    },
                    || {
                        created.fetch_add(1, Ordering::Relaxed);
                        thread::sleep(Duration::from_millis(10));
                        exists.store(true, Ordering::Release);
                        Ok(())
                    },
                )
            }));
        }

        for worker in workers {
            worker.join().expect("popout request should finish").unwrap();
        }
        assert_eq!(created.load(Ordering::Relaxed), 1);
        assert_eq!(shown.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn popout_creation_error_is_returned_to_the_caller() {
        let result = open_or_create_popout(&Mutex::new(()), || None::<()>, |_| Ok(()), || {
            Err("window builder failed".to_string())
        });
        assert_eq!(result, Err("window builder failed".to_string()));
    }

    #[test]
    fn popout_await_reports_timeout_and_closed_channel() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("runtime");

        rt.block_on(async {
            let (_tx, rx) = tokio::sync::oneshot::channel();
            assert_eq!(
                await_popout_result(rx, Duration::from_millis(20)).await,
                Err("popout_timeout".to_string())
            );

            let (tx, rx) = tokio::sync::oneshot::channel();
            drop(tx);
            assert_eq!(
                await_popout_result(rx, Duration::from_secs(1)).await,
                Err("popout_channel_closed".to_string())
            );

            let (tx, rx) = tokio::sync::oneshot::channel();
            let _ = tx.send(Err("boom".to_string()));
            assert_eq!(
                await_popout_result(rx, Duration::from_secs(1)).await,
                Err("boom".to_string())
            );
        });
    }

    #[test]
    fn desktop_info_advertises_encounter_hotkey_support_in_camel_case() {
        let value = serde_json::to_value(DesktopInfo {
            version: "0.1.7".into(),
            platform: std::env::consts::OS,
            ptt_keys: SUPPORTED_PTT_KEYS,
            whisper_hotkey_supported: cfg!(windows),
            overlay_available: false,
            encounter_hotkeys_supported: cfg!(windows),
            pickup_body_hotkey_supported: cfg!(windows),
            pt_carry_actions_supported: cfg!(windows),
            pt_carry_shared_key_supported: cfg!(windows),
            pt_carry_remap_supported: cfg!(windows),
            audio_troubleshooter_supported: cfg!(windows),
            minimap_group_supported: true,
            pickup_body_hotkey: PickupBodyHotkeyStatus::default(),
        })
        .expect("desktop info should serialize");
        assert_eq!(value["minimapGroupSupported"], true);
        assert_eq!(value["whisperHotkeySupported"], cfg!(windows));
        assert_eq!(
            value["encounterHotkeysSupported"],
            serde_json::Value::Bool(cfg!(windows))
        );
        assert!(value.get("encounter_hotkeys_supported").is_none());
        assert_eq!(
            value["pickupBodyHotkeySupported"],
            serde_json::Value::Bool(cfg!(windows))
        );
        assert_eq!(
            value["ptCarryActionsSupported"],
            serde_json::Value::Bool(cfg!(windows))
        );
        assert_eq!(
            value["audioTroubleshooterSupported"],
            serde_json::Value::Bool(cfg!(windows))
        );
        assert!(value.get("audio_troubleshooter_supported").is_none());
        assert!(value.get("pt_carry_actions_supported").is_none());
        assert_eq!(value["ptCarrySharedKeySupported"], cfg!(windows));
        assert_eq!(value["ptCarryRemapSupported"], cfg!(windows));
        assert!(value.get("pickup_body_hotkey_supported").is_none());
        assert_eq!(value["pickupBodyHotkey"]["enabled"], false);
        assert_eq!(value["pickupBodyHotkey"]["configured"], false);
        assert_eq!(value["pickupBodyHotkey"]["gameFocused"], false);
        assert_eq!(value["pickupBodyHotkey"]["armed"], false);
        assert_eq!(value["pickupBodyHotkey"]["capturedCount"], 0);
        assert_eq!(value["pickupBodyHotkey"]["emittedCount"], 0);
        assert_eq!(value["pickupBodyHotkey"]["lastError"], "none");
    }

    #[test]
    fn map_layers_round_trip_only_geographic_flags() {
        let mut state = serde_json::json!({"status":"in_game", "lat":0, "lon":0});
        let old: OverlayMapStatePayload = serde_json::from_value(state.clone()).unwrap();
        assert!(sanitize_map_state(old, 0).layers.is_none());

        let layers = serde_json::json!({
            "sanctuaries":true, "migrationZones":true, "patrolZones":false,
            "roads":true, "bridges":false, "structures":true, "placeNames":false,
            "fruits":true, "vegetables":false, "mushrooms":true
        });
        state["layers"] = layers.clone();
        state["layers"]["markers"] = serde_json::json!([{"lat":1, "lon":2}]);
        let raw = serde_json::from_value(state.clone()).unwrap();
        let clean = serde_json::to_value(sanitize_map_state(raw, 0)).unwrap();
        assert_eq!(clean["layers"], layers);

        state["layers"]["roads"] = serde_json::json!("true");
        assert!(serde_json::from_value::<OverlayMapStatePayload>(state).is_err());
    }

    #[test]
    fn map_group_accepts_only_unexpired_numbered_cells() {
        let state = serde_json::json!({
            "status": "in_game", "lat": 0, "lon": 0,
            "group": {
                "expiresAtMs": 1100,
                "members": [{ "number": 2, "x": 550, "y": 560, "displayName": "Private" }]
            }
        });
        let raw: OverlayMapStatePayload = serde_json::from_value(state.clone()).unwrap();
        let clean = serde_json::to_value(sanitize_map_state(raw.clone(), 1000)).unwrap();
        assert_eq!(
            clean["group"],
            serde_json::json!({ "expiresAtMs": 1100, "members": [{ "number": 2, "x": 550, "y": 560 }] })
        );
        assert!(sanitize_map_state(raw, 1100).group.is_none());

        let mut off_grid = state;
        off_grid["group"]["members"][0]["x"] = 551.into();
        let raw = serde_json::from_value(off_grid).unwrap();
        assert!(sanitize_map_state(raw, 1000).group.is_none());
    }

    #[test]
    fn sanitizes_map_state_and_fails_closed() {
        let valid = sanitize_map_state(
            OverlayMapStatePayload {
                status: "in_game".into(),
                lat: Some(12000.0),
                lon: Some(-45000.0),
                heading_deg: Some(-90.0),
                actor_heading_deg: Some(405.0),
                species: Some("Omniraptor\u{202E}".into()),
                growth: Some(0.65),
                layers: Some(tray::MapLayers {
                    bridges: true,
                    ..Default::default()
                }),
                group: None,
            },
            0,
        );
        assert_eq!(valid.status, "in_game");
        assert_eq!(valid.lat, Some(12000.0));
        assert_eq!(valid.lon, Some(-45000.0));
        assert_eq!(valid.heading_deg, Some(270.0));
        assert_eq!(valid.actor_heading_deg, Some(45.0));
        assert_eq!(valid.species.as_deref(), Some("Omniraptor"));
        assert_eq!(valid.growth, Some(0.65));
        assert!(valid.layers.unwrap().bridges);

        let out_of_bounds = sanitize_map_state(
            OverlayMapStatePayload {
                status: "in_game".into(),
                layers: Some(Default::default()),
                lat: Some(900_000.0),
                lon: Some(0.0),
                ..Default::default()
            },
            0,
        );
        assert_eq!(out_of_bounds.status, "unavailable");
        assert_eq!(out_of_bounds.lat, None);
        assert!(out_of_bounds.layers.is_none());
    }
}
