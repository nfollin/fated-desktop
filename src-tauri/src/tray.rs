use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};

pub const TRAY_ID: &str = "the-fated-tray";
pub const MAP_ZOOM_STEPS: &[f64] = &[1.5, 2.25, 3.5, 5.0, 7.5, 11.0];

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatePayload {
    pub connected: bool,
    pub muted: bool,
    pub deafened: bool,
    #[serde(default)]
    pub speaking: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OverlayMapStatePayload {
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lat: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lon: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heading_deg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor_heading_deg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub species: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub growth: Option<f64>,
}

impl Default for OverlayMapStatePayload {
    fn default() -> Self {
        Self {
            status: "unavailable".to_string(),
            lat: None,
            lon: None,
            heading_deg: None,
            actor_heading_deg: None,
            species: None,
            growth: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TrayCommandPayload {
    pub command: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceOverlayConfigPayload {
    pub voice_status: bool,
    pub notices: bool,
    pub align: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapOverlayConfigPayload {
    pub map_zoom: f64,
    pub zoom_in_key: String,
    pub zoom_out_key: String,
    pub map_trail: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct OverlayUpdatePayload {
    pub needs_update: bool,
    pub latest_version: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct OverlayPrefs {
    pub visible: bool,
    pub voice_status: bool,
    pub notices: bool,
    pub map: bool,
    pub map_trail: bool,
    pub corner: String,
    pub map_zoom: f64,
    pub zoom_in_key: String,
    pub zoom_out_key: String,
    pub call_match_key: String,
    pub forensics_key: String,
    pub message_delivery: String,
    pub close_behavior: String,
}

impl Default for OverlayPrefs {
    fn default() -> Self {
        Self {
            visible: true,
            voice_status: true,
            notices: true,
            map: true,
            map_trail: true,
            corner: "top-left".to_string(),
            map_zoom: 3.5,
            zoom_in_key: "Equal".to_string(),
            zoom_out_key: "Minus".to_string(),
            call_match_key: "F7".to_string(),
            forensics_key: "F8".to_string(),
            message_delivery: "auto".to_string(),
            close_behavior: "exit".to_string(),
        }
    }
}

impl OverlayPrefs {
    pub fn sanitized(mut self) -> Self {
        if !matches!(
            self.corner.as_str(),
            "top-left" | "top-right" | "bottom-left" | "bottom-right"
        ) {
            self.corner = "top-left".to_string();
        }
        if !self.map_zoom.is_finite() {
            self.map_zoom = 3.5;
        } else {
            self.map_zoom = (self.map_zoom.clamp(1.5, 12.0) * 100.0).round() / 100.0;
        }
        if crate::ptt::parse_ptt_combo(&self.zoom_in_key).is_none() {
            self.zoom_in_key = "Equal".to_string();
        }
        if crate::ptt::parse_ptt_combo(&self.zoom_out_key).is_none() {
            self.zoom_out_key = "Minus".to_string();
        }
        if self.zoom_in_key == self.zoom_out_key {
            self.zoom_out_key = if self.zoom_in_key == "Minus" {
                "Equal".to_string()
            } else {
                "Minus".to_string()
            };
        }
        if crate::ptt::parse_ptt_combo(&self.call_match_key).is_none() {
            self.call_match_key = "F7".to_string();
        }
        if crate::ptt::parse_ptt_combo(&self.forensics_key).is_none() {
            self.forensics_key = "F8".to_string();
        }
        if !matches!(self.message_delivery.as_str(), "auto" | "system") {
            self.message_delivery = "auto".to_string();
        }
        if !matches!(self.close_behavior.as_str(), "tray" | "exit") {
            self.close_behavior = "exit".to_string();
        }
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainCloseAction {
    AllowClose,
    HideToTray,
    ExitApp,
}

pub fn decide_main_close_action(close_behavior: &str, is_quitting: bool) -> MainCloseAction {
    if is_quitting {
        MainCloseAction::AllowClose
    } else if close_behavior == "tray" {
        MainCloseAction::HideToTray
    } else {
        MainCloseAction::ExitApp
    }
}

pub fn step_zoom_value(current: f64, zoom_in: bool) -> f64 {
    let cur = if current.is_finite() { current } else { 3.5 };
    let mut best_idx = 0usize;
    let mut best_dist = f64::INFINITY;
    for (i, &step) in MAP_ZOOM_STEPS.iter().enumerate() {
        let d = (step - cur).abs();
        if d < best_dist {
            best_dist = d;
            best_idx = i;
        }
    }
    let next_idx = if zoom_in {
        (best_idx + 1).min(MAP_ZOOM_STEPS.len() - 1)
    } else {
        best_idx.saturating_sub(1)
    };
    MAP_ZOOM_STEPS[next_idx]
}

fn prefs_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_local_data_dir()
        .ok()
        .map(|dir| dir.join("overlay-prefs.json"))
}

pub fn load_overlay_prefs(app: &AppHandle) -> OverlayPrefs {
    let Some(path) = prefs_path(app) else {
        return OverlayPrefs::default();
    };
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<OverlayPrefs>(&s).ok())
        .map(OverlayPrefs::sanitized)
        .unwrap_or_default()
}

fn save_overlay_prefs(app: &AppHandle, prefs: &OverlayPrefs) {
    if let Some(path) = prefs_path(app) {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string(prefs) {
            let _ = fs::write(path, json);
        }
    }
}

pub fn effective_overlay_visibility(prefs: &OverlayPrefs, game_open: bool) -> (bool, bool) {
    if !game_open || !prefs.visible {
        return (false, false);
    }
    (prefs.voice_status || prefs.notices, prefs.map)
}

pub fn overlay_available(
    prefs: &OverlayPrefs,
    game_foreground: bool,
    window_visible: bool,
) -> bool {
    prefs.message_delivery == "auto"
        && prefs.visible
        && prefs.notices
        && game_foreground
        && window_visible
}

pub fn apply_overlay_prefs(app: &AppHandle, prefs: &OverlayPrefs) {
    let game_open = app
        .try_state::<TrayState>()
        .map(|t| t.is_game_foreground())
        .unwrap_or_else(crate::ptt::is_the_isle_foreground);
    let (voice_visible, map_visible) = effective_overlay_visibility(prefs, game_open);
    let align = if prefs.corner.ends_with("right") {
        "right"
    } else {
        "left"
    };

    let mut voice_height_px = 0i32;
    if let Some(overlay) = app.get_webview_window("overlay") {
        if voice_visible {
            let _ = overlay.show();
        } else {
            let _ = overlay.hide();
        }
        let scale = overlay.scale_factor().unwrap_or(1.0);
        let margin = (16.0 * scale).round() as i32;
        let top_margin = (38.0 * scale).round() as i32;
        let size = overlay.outer_size().unwrap_or(tauri::PhysicalSize::new(
            (360.0 * scale) as u32,
            (156.0 * scale) as u32,
        ));
        voice_height_px = size.height as i32;
        if let Ok(Some(monitor)) = overlay.current_monitor().or_else(|_| overlay.primary_monitor()) {
            let area = monitor.work_area();
            let right_x = area.position.x + area.size.width as i32 - size.width as i32 - margin;
            let left_x = area.position.x + margin;
            let top_y = area.position.y + top_margin;
            let bottom_y = area.position.y + area.size.height as i32 - size.height as i32 - margin;
            let (x, y) = match prefs.corner.as_str() {
                "top-right" => (right_x, top_y),
                "bottom-left" => (left_x, bottom_y),
                "bottom-right" => (right_x, bottom_y),
                _ => (left_x, top_y),
            };
            let _ = overlay.set_position(PhysicalPosition::new(x, y));
        }
        let _ = app.emit_to("overlay", "voice-overlay-align", align);
        let _ = app.emit_to(
            "overlay",
            "voice-overlay-config",
            VoiceOverlayConfigPayload {
                voice_status: prefs.voice_status,
                notices: prefs.notices,
                align,
            },
        );
    }

    if let Some(map_overlay) = app.get_webview_window("map-overlay") {
        if map_visible {
            let _ = map_overlay.show();
        } else {
            let _ = map_overlay.hide();
        }
        let scale = map_overlay.scale_factor().unwrap_or(1.0);
        let margin = (16.0 * scale).round() as i32;
        let top_margin = (38.0 * scale).round() as i32;
        let gap = (8.0 * scale).round() as i32;
        let map_size = map_overlay
            .outer_size()
            .unwrap_or(tauri::PhysicalSize::new((248.0 * scale) as u32, (276.0 * scale) as u32));
        if let Ok(Some(monitor)) = map_overlay
            .current_monitor()
            .or_else(|_| map_overlay.primary_monitor())
        {
            let area = monitor.work_area();
            let right_x = area.position.x + area.size.width as i32 - map_size.width as i32 - margin;
            let extra_top = if voice_visible && prefs.corner == "top-right" {
                voice_height_px + gap
            } else {
                0
            };
            let top_y = area.position.y + top_margin + extra_top;
            let _ = map_overlay.set_position(PhysicalPosition::new(right_x, top_y));
        }
        let _ = app.emit_to(
            "map-overlay",
            "map-overlay-config",
            MapOverlayConfigPayload {
                map_zoom: prefs.map_zoom,
                zoom_in_key: prefs.zoom_in_key.clone(),
                zoom_out_key: prefs.zoom_out_key.clone(),
                map_trail: prefs.map_trail,
            },
        );
    }

    if let Some(ptt) = app.try_state::<crate::ptt::PttController>() {
        ptt.configure_zoom(map_visible, &prefs.zoom_in_key, &prefs.zoom_out_key);
        ptt.configure_encounter_hotkeys(
            game_open,
            game_open,
            &prefs.forensics_key,
            &prefs.call_match_key,
        );
    }
}

pub struct TrayState {
    connected: AtomicBool,
    quitting: AtomicBool,
    game_foreground: AtomicBool,
    prefs: Mutex<OverlayPrefs>,
    voice_state: Mutex<VoiceStatePayload>,
    map_state: Mutex<OverlayMapStatePayload>,
    update_info: Mutex<OverlayUpdatePayload>,
    toggle_mute_item: MenuItem<tauri::Wry>,
    toggle_deafen_item: MenuItem<tauri::Wry>,
    leave_voice_item: MenuItem<tauri::Wry>,
    show_overlay_item: CheckMenuItem<tauri::Wry>,
    voice_status_item: CheckMenuItem<tauri::Wry>,
    notices_item: CheckMenuItem<tauri::Wry>,
    map_item: CheckMenuItem<tauri::Wry>,
    corner_items: [(&'static str, CheckMenuItem<tauri::Wry>); 4],
    close_behavior_items: [(&'static str, CheckMenuItem<tauri::Wry>); 2],
    update_item: MenuItem<tauri::Wry>,
    tray: TrayIcon<tauri::Wry>,
}

impl TrayState {
    fn refresh_tooltip(&self, state: &VoiceStatePayload, update: &OverlayUpdatePayload) {
        let base = if !state.connected {
            "The Fated"
        } else if state.deafened {
            "The Fated · Voice deafened"
        } else if state.muted {
            "The Fated · Voice muted"
        } else {
            "The Fated · Voice connected"
        };
        let tooltip = if update.needs_update {
            if let Some(v) = update.latest_version.as_deref() {
                format!("{base} · Needs update (v{v})")
            } else {
                format!("{base} · Needs update")
            }
        } else {
            base.to_string()
        };
        let _ = self.tray.set_tooltip(Some(&tooltip));
    }

    pub fn set_voice_state(&self, state: &VoiceStatePayload) {
        {
            let mut guard = self.voice_state.lock().expect("voice state lock poisoned");
            *guard = state.clone();
        }
        self.connected.store(state.connected, Ordering::Relaxed);
        let _ = self.toggle_mute_item.set_enabled(state.connected);
        let _ = self.toggle_deafen_item.set_enabled(state.connected);
        let _ = self.leave_voice_item.set_enabled(state.connected);

        let update = self.current_update_info();
        self.refresh_tooltip(state, &update);
    }

    pub fn set_update_info(
        &self,
        app: &AppHandle,
        needs_update: bool,
        latest_version: Option<String>,
    ) {
        let clean_ver = latest_version
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty() && crate::security::parse_semver_triple(v).is_some());
        let next = OverlayUpdatePayload {
            needs_update,
            latest_version: clean_ver,
        };
        {
            let mut guard = self.update_info.lock().expect("update info lock poisoned");
            *guard = next.clone();
        }
        if next.needs_update {
            let label = match next.latest_version.as_deref() {
                Some(v) => format!("Needs Update — Reinstall v{v}"),
                None => "Needs Update — Reinstall".to_string(),
            };
            let _ = self.update_item.set_text(label);
            let _ = self.update_item.set_enabled(true);
        } else {
            let _ = self.update_item.set_text("Up to Date");
            let _ = self.update_item.set_enabled(false);
        }
        let voice = self.current_voice_state();
        self.refresh_tooltip(&voice, &next);
        let _ = app.emit_to("overlay", "voice-overlay-update", &next);
    }

    pub fn current_update_info(&self) -> OverlayUpdatePayload {
        self.update_info
            .lock()
            .expect("update info lock poisoned")
            .clone()
    }

    pub fn current_voice_state(&self) -> VoiceStatePayload {
        self.voice_state
            .lock()
            .expect("voice state lock poisoned")
            .clone()
    }

    pub fn set_map_state(&self, state: &OverlayMapStatePayload) {
        let mut guard = self.map_state.lock().expect("map state lock poisoned");
        *guard = state.clone();
    }

    pub fn current_map_state(&self) -> OverlayMapStatePayload {
        self.map_state
            .lock()
            .expect("map state lock poisoned")
            .clone()
    }

    pub fn current_prefs(&self) -> OverlayPrefs {
        self.prefs.lock().expect("prefs lock poisoned").clone()
    }

    pub fn is_voice_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    pub fn mark_quitting(&self) {
        self.quitting.store(true, Ordering::Relaxed);
    }

    pub fn is_quitting(&self) -> bool {
        self.quitting.load(Ordering::Relaxed)
    }

    pub fn is_game_foreground(&self) -> bool {
        self.game_foreground.load(Ordering::Relaxed)
    }

    pub fn set_game_foreground(&self, app: &AppHandle, foreground: bool) -> bool {
        let prev = self.game_foreground.swap(foreground, Ordering::Relaxed);
        if prev != foreground {
            apply_overlay_prefs(app, &self.current_prefs());
            true
        } else {
            false
        }
    }

    fn sync_menu_checks(&self, prefs: &OverlayPrefs) {
        let _ = self.show_overlay_item.set_checked(prefs.visible);
        let _ = self.voice_status_item.set_checked(prefs.voice_status);
        let _ = self.notices_item.set_checked(prefs.notices);
        let _ = self.map_item.set_checked(prefs.map);
        for (id, item) in &self.corner_items {
            let _ = item.set_checked(*id == prefs.corner);
        }
        for (id, item) in &self.close_behavior_items {
            let _ = item.set_checked(*id == prefs.close_behavior);
        }
    }

    pub fn set_prefs(&self, app: &AppHandle, next: OverlayPrefs, emit_main: bool) -> OverlayPrefs {
        let sanitized = next.sanitized();
        {
            let mut guard = self.prefs.lock().expect("prefs lock poisoned");
            *guard = sanitized.clone();
        }
        self.sync_menu_checks(&sanitized);
        save_overlay_prefs(app, &sanitized);
        apply_overlay_prefs(app, &sanitized);
        if emit_main {
            let _ = app.emit_to("main", "overlay-prefs-changed", &sanitized);
        }
        sanitized
    }

    pub fn step_map_zoom(&self, app: &AppHandle, zoom_in: bool) -> OverlayPrefs {
        let current = self.current_prefs();
        let next_zoom = step_zoom_value(current.map_zoom, zoom_in);
        if (next_zoom - current.map_zoom).abs() < 1e-6 {
            return current;
        }
        let mut next = current;
        next.map_zoom = next_zoom;
        self.set_prefs(app, next, true)
    }

    pub fn toggle_overlay(&self, app: &AppHandle) {
        let mut next = self.current_prefs();
        next.visible = !next.visible;
        self.set_prefs(app, next, true);
    }

    pub fn toggle_element(&self, app: &AppHandle, element: &str) {
        let mut next = self.current_prefs();
        match element {
            "voice_status" => next.voice_status = !next.voice_status,
            "notices" => next.notices = !next.notices,
            "map" => next.map = !next.map,
            _ => return,
        }
        self.set_prefs(app, next, true);
    }

    pub fn set_overlay_corner(&self, app: &AppHandle, corner: &str) {
        let mut next = self.current_prefs();
        next.corner = corner.to_string();
        self.set_prefs(app, next, true);
    }

    pub fn set_close_behavior(&self, app: &AppHandle, behavior: &str) {
        let mut next = self.current_prefs();
        next.close_behavior = behavior.to_string();
        self.set_prefs(app, next, true);
    }
}

pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    } else if let Ok(window) = crate::create_main_window(app) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<TrayState> {
    let initial_prefs = load_overlay_prefs(app);
    let show_item = MenuItem::with_id(app, "show", "Show", true, None::<&str>)?;
    let popout_map_item =
        MenuItem::with_id(app, "popout_map", "Pop out Gateway map", true, None::<&str>)?;
    let popout_voice_item =
        MenuItem::with_id(app, "popout_voice", "Pop out Voice mixer", true, None::<&str>)?;
    let toggle_mute_item =
        MenuItem::with_id(app, "toggle_mute", "Toggle Mute", false, None::<&str>)?;
    let toggle_deafen_item =
        MenuItem::with_id(app, "toggle_deafen", "Toggle Deafen", false, None::<&str>)?;
    let leave_voice_item =
        MenuItem::with_id(app, "leave_voice", "Leave Voice", false, None::<&str>)?;
    let show_overlay_item = CheckMenuItem::with_id(
        app,
        "overlay_toggle",
        "Show In-Game Overlays",
        true,
        initial_prefs.visible,
        None::<&str>,
    )?;
    let voice_status_item = CheckMenuItem::with_id(
        app,
        "overlay_voice_status",
        "Voice Status",
        true,
        initial_prefs.voice_status,
        None::<&str>,
    )?;
    let notices_item = CheckMenuItem::with_id(
        app,
        "overlay_notices",
        "Action Notices",
        true,
        initial_prefs.notices,
        None::<&str>,
    )?;
    let map_item = CheckMenuItem::with_id(
        app,
        "overlay_map",
        "Top-Right Mini-Map",
        true,
        initial_prefs.map,
        None::<&str>,
    )?;
    let elements_menu = Submenu::with_items(
        app,
        "Overlay Elements",
        true,
        &[&voice_status_item, &notices_item, &map_item],
    )?;
    let corner_tl = CheckMenuItem::with_id(
        app,
        "corner_top_left",
        "Top Left",
        true,
        initial_prefs.corner == "top-left",
        None::<&str>,
    )?;
    let corner_tr = CheckMenuItem::with_id(
        app,
        "corner_top_right",
        "Top Right",
        true,
        initial_prefs.corner == "top-right",
        None::<&str>,
    )?;
    let corner_bl = CheckMenuItem::with_id(
        app,
        "corner_bottom_left",
        "Bottom Left",
        true,
        initial_prefs.corner == "bottom-left",
        None::<&str>,
    )?;
    let corner_br = CheckMenuItem::with_id(
        app,
        "corner_bottom_right",
        "Bottom Right",
        true,
        initial_prefs.corner == "bottom-right",
        None::<&str>,
    )?;
    let corner_menu = Submenu::with_items(
        app,
        "Voice Overlay Corner",
        true,
        &[&corner_tl, &corner_tr, &corner_bl, &corner_br],
    )?;
    let close_to_tray = CheckMenuItem::with_id(
        app,
        "close_to_tray",
        "Minimize to Tray",
        true,
        initial_prefs.close_behavior == "tray",
        None::<&str>,
    )?;
    let close_to_exit = CheckMenuItem::with_id(
        app,
        "close_to_exit",
        "Exit App",
        true,
        initial_prefs.close_behavior == "exit",
        None::<&str>,
    )?;
    let close_behavior_menu = Submenu::with_items(
        app,
        "When Closing Window",
        true,
        &[&close_to_tray, &close_to_exit],
    )?;
    let separator = PredefinedMenuItem::separator(app)?;
    let update_item = MenuItem::with_id(app, "update_install", "Up to Date", false, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &show_item,
            &popout_map_item,
            &popout_voice_item,
            &toggle_mute_item,
            &toggle_deafen_item,
            &leave_voice_item,
            &show_overlay_item,
            &elements_menu,
            &corner_menu,
            &close_behavior_menu,
            &separator,
            &update_item,
            &quit_item,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("The Fated")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main_window(app),
            "popout_map" => {
                crate::spawn_map_popout_from_tray(app);
            }
            "popout_voice" => {
                crate::spawn_voice_popout_from_tray(app);
            }
            "toggle_mute" => {
                let _ = app.emit_to(
                    "main",
                    "tray-command",
                    TrayCommandPayload {
                        command: "toggle-mute",
                    },
                );
            }
            "toggle_deafen" => {
                let _ = app.emit_to(
                    "main",
                    "tray-command",
                    TrayCommandPayload {
                        command: "toggle-deafen",
                    },
                );
            }
            "leave_voice" => {
                let _ = app.emit_to(
                    "main",
                    "tray-command",
                    TrayCommandPayload {
                        command: "leave-voice",
                    },
                );
            }
            "overlay_toggle" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.toggle_overlay(app);
                }
            }
            "overlay_voice_status" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.toggle_element(app, "voice_status");
                }
            }
            "overlay_notices" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.toggle_element(app, "notices");
                }
            }
            "overlay_map" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.toggle_element(app, "map");
                }
            }
            "corner_top_left" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.set_overlay_corner(app, "top-left");
                }
            }
            "corner_top_right" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.set_overlay_corner(app, "top-right");
                }
            }
            "corner_bottom_left" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.set_overlay_corner(app, "bottom-left");
                }
            }
            "corner_bottom_right" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.set_overlay_corner(app, "bottom-right");
                }
            }
            "close_to_tray" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.set_close_behavior(app, "tray");
                }
            }
            "close_to_exit" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.set_close_behavior(app, "exit");
                }
            }
            "update_install" => {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = crate::updater::install_update(handle).await;
                });
            }
            "quit" => {
                if let Some(state) = app.try_state::<TrayState>() {
                    state.mark_quitting();
                }
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => {
                show_main_window(tray.app_handle());
            }
            _ => {}
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    let tray = builder.build(app)?;

    Ok(TrayState {
        connected: AtomicBool::new(false),
        quitting: AtomicBool::new(false),
        game_foreground: AtomicBool::new(crate::ptt::is_the_isle_foreground()),
        prefs: Mutex::new(initial_prefs),
        voice_state: Mutex::new(VoiceStatePayload::default()),
        map_state: Mutex::new(OverlayMapStatePayload::default()),
        update_info: Mutex::new(OverlayUpdatePayload::default()),
        toggle_mute_item,
        toggle_deafen_item,
        leave_voice_item,
        show_overlay_item,
        voice_status_item,
        notices_item,
        map_item,
        corner_items: [
            ("top-left", corner_tl),
            ("top-right", corner_tr),
            ("bottom-left", corner_bl),
            ("bottom-right", corner_br),
        ],
        close_behavior_items: [("tray", close_to_tray), ("exit", close_to_exit)],
        update_item,
        tray,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_overlay_prefs_and_legacy_json() {
        let legacy: OverlayPrefs =
            serde_json::from_str(r#"{"visible":false,"corner":"top-right"}"#)
                .expect("legacy json should parse");
        let sanitized = legacy.sanitized();
        assert!(!sanitized.visible);
        assert!(sanitized.voice_status);
        assert!(sanitized.notices);
        assert!(sanitized.map);
        assert!(sanitized.map_trail);
        assert_eq!(sanitized.corner, "top-right");
        assert_eq!(sanitized.map_zoom, 3.5);
        assert_eq!(sanitized.zoom_in_key, "Equal");
        assert_eq!(sanitized.zoom_out_key, "Minus");
        assert_eq!(sanitized.call_match_key, "F7");
        assert_eq!(sanitized.forensics_key, "F8");
        assert_eq!(sanitized.message_delivery, "auto");
        assert_eq!(sanitized.close_behavior, "exit");

        let invalid = OverlayPrefs {
            visible: true,
            voice_status: true,
            notices: false,
            map: true,
            map_trail: false,
            corner: "center".into(),
            map_zoom: 999.0,
            zoom_in_key: "Enter".into(),
            zoom_out_key: "Equal".into(),
            call_match_key: "Enter".into(),
            forensics_key: "Ctrl+".into(),
            message_delivery: "overlay-only".into(),
            close_behavior: "hibernate".into(),
        }
        .sanitized();
        assert_eq!(invalid.corner, "top-left");
        assert_eq!(invalid.map_zoom, 12.0);
        assert_eq!(invalid.zoom_in_key, "Equal");
        assert_eq!(invalid.zoom_out_key, "Minus");
        assert_eq!(invalid.call_match_key, "F7");
        assert_eq!(invalid.forensics_key, "F8");
        assert_eq!(invalid.message_delivery, "auto");
        assert_eq!(invalid.close_behavior, "exit");

        let exit_pref = OverlayPrefs {
            close_behavior: "exit".into(),
            ..OverlayPrefs::default()
        }
        .sanitized();
        assert_eq!(exit_pref.close_behavior, "exit");

        let tray_pref = OverlayPrefs {
            close_behavior: "tray".into(),
            ..OverlayPrefs::default()
        }
        .sanitized();
        assert_eq!(tray_pref.close_behavior, "tray");
    }

    #[test]
    fn encounter_hotkey_preferences_default_round_trip_and_preserve_valid_bindings() {
        let defaults = OverlayPrefs::default();
        assert_eq!(defaults.call_match_key, "F7");
        assert_eq!(defaults.forensics_key, "F8");
        assert_eq!(defaults.message_delivery, "auto");
        let round_trip: OverlayPrefs =
            serde_json::from_str(&serde_json::to_string(&defaults).expect("serialize prefs"))
                .expect("deserialize prefs");
        assert_eq!(round_trip, defaults);

        let legacy: OverlayPrefs = serde_json::from_str(r#"{"visible":true}"#)
            .expect("legacy preferences should gain encounter defaults");
        assert_eq!(legacy.call_match_key, "F7");
        assert_eq!(legacy.forensics_key, "F8");

        let custom: OverlayPrefs = serde_json::from_str(
            r#"{"forensicsKey":"I","callMatchKey":"Ctrl+Shift+F7","messageDelivery":"system"}"#,
        )
        .expect("valid encounter bindings should parse");
        let custom = custom.sanitized();
        assert_eq!(custom.forensics_key, "I");
        assert_eq!(custom.call_match_key, "Ctrl+Shift+F7");
        assert_eq!(custom.message_delivery, "system");
    }

    #[test]
    fn decides_main_close_action_from_pref_and_quit_state() {
        assert_eq!(
            decide_main_close_action("tray", false),
            MainCloseAction::HideToTray
        );
        assert_eq!(
            decide_main_close_action("exit", false),
            MainCloseAction::ExitApp
        );
        assert_eq!(
            decide_main_close_action("invalid", false),
            MainCloseAction::ExitApp
        );
        assert_eq!(
            decide_main_close_action("", false),
            MainCloseAction::ExitApp
        );
        assert_eq!(
            decide_main_close_action("tray", true),
            MainCloseAction::AllowClose
        );
        assert_eq!(
            decide_main_close_action("exit", true),
            MainCloseAction::AllowClose
        );
    }

    #[test]
    fn steps_map_zoom_across_supported_levels() {
        assert_eq!(step_zoom_value(3.5, true), 5.0);
        assert_eq!(step_zoom_value(5.0, true), 7.5);
        assert_eq!(step_zoom_value(11.0, true), 11.0);
        assert_eq!(step_zoom_value(3.5, false), 2.25);
        assert_eq!(step_zoom_value(1.5, false), 1.5);
    }

    #[test]
    fn gates_overlay_visibility_on_the_isle_foreground_state() {
        let prefs = OverlayPrefs::default();
        assert_eq!(effective_overlay_visibility(&prefs, false), (false, false));
        assert_eq!(effective_overlay_visibility(&prefs, true), (true, true));

        let hidden = OverlayPrefs {
            visible: false,
            ..OverlayPrefs::default()
        };
        assert_eq!(effective_overlay_visibility(&hidden, true), (false, false));

        let voice_off_notices_on = OverlayPrefs {
            visible: true,
            voice_status: false,
            notices: true,
            map: false,
            ..OverlayPrefs::default()
        };
        assert_eq!(
            effective_overlay_visibility(&voice_off_notices_on, true),
            (true, false)
        );
        assert_eq!(
            effective_overlay_visibility(&voice_off_notices_on, false),
            (false, false)
        );

        let all_elements_off = OverlayPrefs {
            visible: true,
            voice_status: false,
            notices: false,
            map: false,
            ..OverlayPrefs::default()
        };
        assert_eq!(
            effective_overlay_visibility(&all_elements_off, true),
            (false, false)
        );
    }

    #[test]
    fn reports_overlay_availability_only_for_visible_auto_delivery() {
        let prefs = OverlayPrefs::default();
        assert!(overlay_available(&prefs, true, true));
        assert!(!overlay_available(&prefs, false, true));
        assert!(!overlay_available(&prefs, true, false));

        let hidden = OverlayPrefs {
            visible: false,
            ..OverlayPrefs::default()
        };
        assert!(!overlay_available(&hidden, true, true));

        let notices_off = OverlayPrefs {
            notices: false,
            ..OverlayPrefs::default()
        };
        assert!(!overlay_available(&notices_off, true, true));

        let system = OverlayPrefs {
            message_delivery: "system".into(),
            ..OverlayPrefs::default()
        };
        assert!(!overlay_available(&system, true, true));
    }
}
