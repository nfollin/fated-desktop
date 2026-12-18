mod ptt;
mod security;
mod tray;

use ptt::{PttConfig, PttController, SUPPORTED_PTT_KEYS};
use security::{
    classify_navigation, is_allowed_overlay_notice_kind, is_companion_origin,
    is_microphone_allowed, sanitize_overlay_notice_text, NavigationDecision, COMPANION_URL,
};
use serde::{Deserialize, Serialize};
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_opener::OpenerExt;
use tray::{
    apply_overlay_prefs, load_overlay_prefs, setup_tray, show_main_window, TrayState,
    VoiceStatePayload,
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
    ptt.configure(&app, config);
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
    let _ = app.emit_to(
        "overlay",
        "voice-overlay-notice",
        OverlayNoticePayload {
            kind: payload.kind,
            text,
            expires_in_ms: Some(expires_in_ms),
        },
    );
    Ok(())
}

#[tauri::command]
fn get_desktop_info(webview: tauri::Webview) -> Result<DesktopInfo, String> {
    let url = webview.url().map_err(|err| err.to_string())?;
    if !is_companion_origin(&url) {
        return Err("forbidden_origin".to_string());
    }
    Ok(DesktopInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        platform: std::env::consts::OS,
        ptt_keys: SUPPORTED_PTT_KEYS,
    })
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
            get_desktop_info
        ])
        .setup(|app| {
            let tray_state = setup_tray(app.handle())?;
            app.manage(tray_state);

            let ptt_controller = PttController::spawn(app.handle().clone());
            app.manage(ptt_controller);

            let companion_url: url::Url = COMPANION_URL.parse()?;
            let nav_handle = app.handle().clone();
            let new_window_handle = app.handle().clone();

            const BROWSER_ARGS: &str =
                "--disable-features=msWebOOUI,msPdfOOUI --disable-background-timer-throttling";

            if let Ok(overlay) = WebviewWindowBuilder::new(
                app,
                "overlay",
                WebviewUrl::App("overlay.html".into()),
            )
            .title("The Fated Overlay")
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .background_color(tauri::window::Color(0, 0, 0, 0))
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .focused(false)
            .inner_size(360.0, 84.0)
            .position(16.0, 38.0)
            .additional_browser_args(BROWSER_ARGS)
            .build()
            {
                let _ = overlay.set_ignore_cursor_events(true);
                let prefs = load_overlay_prefs(app.handle());
                apply_overlay_prefs(app.handle(), &prefs);
            }

            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(companion_url))
                .title("The Fated")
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
                        let on_voice = is_companion_origin(url) && url.path() == "/voice";
                        let top_on_voice = webview
                            .url()
                            .is_ok_and(|u| is_companion_origin(&u) && u.path() == "/voice");
                        if !on_voice && !top_on_voice {
                            let app = webview.app_handle();
                            if let Some(ptt) = app.try_state::<PttController>() {
                                ptt.disarm(app);
                            }
                            if let Some(tray) = app.try_state::<TrayState>() {
                                tray.set_voice_state(&VoiceStatePayload::default());
                            }
                            let _ = app.emit_to(
                                "overlay",
                                "voice-overlay-state",
                                &VoiceStatePayload::default(),
                            );
                            let _ = app.emit_to(
                                "overlay",
                                "voice-overlay-notice",
                                OverlayNoticePayload {
                                    kind: "clear".into(),
                                    text: String::new(),
                                    expires_in_ms: Some(0),
                                },
                            );
                        }
                    }
                })
                .build()?;

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                if let Some(tray) = app.try_state::<TrayState>() {
                    if tray.is_voice_connected() && !tray.is_quitting() {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running The Fated desktop application");
}
