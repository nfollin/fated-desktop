use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};

pub const TRAY_ID: &str = "the-fated-tray";

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatePayload {
    pub connected: bool,
    pub muted: bool,
    pub deafened: bool,
    #[serde(default)]
    pub speaking: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrayCommandPayload {
    pub command: &'static str,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct OverlayPrefs {
    pub visible: bool,
    pub corner: String,
}

impl Default for OverlayPrefs {
    fn default() -> Self {
        Self {
            visible: true,
            corner: "top-left".to_string(),
        }
    }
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
        .map(|mut p| {
            if !matches!(
                p.corner.as_str(),
                "top-left" | "top-right" | "bottom-left" | "bottom-right"
            ) {
                p.corner = "top-left".to_string();
            }
            p
        })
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

pub fn apply_overlay_prefs(app: &AppHandle, prefs: &OverlayPrefs) {
    let Some(overlay) = app.get_webview_window("overlay") else {
        return;
    };
    if prefs.visible {
        let _ = overlay.show();
    } else {
        let _ = overlay.hide();
    }
    let scale = overlay.scale_factor().unwrap_or(1.0);
    let margin = (16.0 * scale).round() as i32;
    let top_margin = (38.0 * scale).round() as i32;
    let size = overlay
        .outer_size()
        .unwrap_or(tauri::PhysicalSize::new((360.0 * scale) as u32, (84.0 * scale) as u32));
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
    let align = if prefs.corner.ends_with("right") {
        "right"
    } else {
        "left"
    };
    let _ = app.emit_to("overlay", "voice-overlay-align", align);
}

pub struct TrayState {
    connected: AtomicBool,
    quitting: AtomicBool,
    prefs: Mutex<OverlayPrefs>,
    toggle_mute_item: MenuItem<tauri::Wry>,
    toggle_deafen_item: MenuItem<tauri::Wry>,
    leave_voice_item: MenuItem<tauri::Wry>,
    show_overlay_item: CheckMenuItem<tauri::Wry>,
    corner_items: [(&'static str, CheckMenuItem<tauri::Wry>); 4],
    tray: TrayIcon<tauri::Wry>,
}

impl TrayState {
    pub fn set_voice_state(&self, state: &VoiceStatePayload) {
        self.connected.store(state.connected, Ordering::Relaxed);
        let _ = self.toggle_mute_item.set_enabled(state.connected);
        let _ = self.toggle_deafen_item.set_enabled(state.connected);
        let _ = self.leave_voice_item.set_enabled(state.connected);

        let tooltip = if !state.connected {
            "The Fated"
        } else if state.deafened {
            "The Fated · Voice deafened"
        } else if state.muted {
            "The Fated · Voice muted"
        } else {
            "The Fated · Voice connected"
        };
        let _ = self.tray.set_tooltip(Some(tooltip));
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

    pub fn toggle_overlay(&self, app: &AppHandle) {
        let updated = {
            let mut guard = self.prefs.lock().expect("prefs lock poisoned");
            guard.visible = !guard.visible;
            guard.clone()
        };
        let _ = self.show_overlay_item.set_checked(updated.visible);
        save_overlay_prefs(app, &updated);
        apply_overlay_prefs(app, &updated);
    }

    pub fn set_overlay_corner(&self, app: &AppHandle, corner: &str) {
        let updated = {
            let mut guard = self.prefs.lock().expect("prefs lock poisoned");
            guard.corner = corner.to_string();
            guard.clone()
        };
        for (id, item) in &self.corner_items {
            let _ = item.set_checked(*id == updated.corner);
        }
        save_overlay_prefs(app, &updated);
        apply_overlay_prefs(app, &updated);
    }
}

pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<TrayState> {
    let initial_prefs = load_overlay_prefs(app);
    let show_item = MenuItem::with_id(app, "show", "Show", true, None::<&str>)?;
    let toggle_mute_item =
        MenuItem::with_id(app, "toggle_mute", "Toggle Mute", false, None::<&str>)?;
    let toggle_deafen_item =
        MenuItem::with_id(app, "toggle_deafen", "Toggle Deafen", false, None::<&str>)?;
    let leave_voice_item =
        MenuItem::with_id(app, "leave_voice", "Leave Voice", false, None::<&str>)?;
    let show_overlay_item = CheckMenuItem::with_id(
        app,
        "overlay_toggle",
        "Show In-Game Overlay",
        true,
        initial_prefs.visible,
        None::<&str>,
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
        "Overlay Corner",
        true,
        &[&corner_tl, &corner_tr, &corner_bl, &corner_br],
    )?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &show_item,
            &toggle_mute_item,
            &toggle_deafen_item,
            &leave_voice_item,
            &show_overlay_item,
            &corner_menu,
            &separator,
            &quit_item,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("The Fated")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main_window(app),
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
            "quit" => {
                if let Some(state) = app.try_state::<TrayState>() {
                    state.mark_quitting();
                }
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    let tray = builder.build(app)?;

    Ok(TrayState {
        connected: AtomicBool::new(false),
        quitting: AtomicBool::new(false),
        prefs: Mutex::new(initial_prefs),
        toggle_mute_item,
        toggle_deafen_item,
        leave_voice_item,
        show_overlay_item,
        corner_items: [
            ("top-left", corner_tl),
            ("top-right", corner_tr),
            ("bottom-left", corner_bl),
            ("bottom-right", corner_br),
        ],
        tray,
    })
}
