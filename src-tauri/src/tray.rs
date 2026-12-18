use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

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

pub struct TrayState {
    connected: AtomicBool,
    quitting: AtomicBool,
    toggle_mute_item: MenuItem<tauri::Wry>,
    toggle_deafen_item: MenuItem<tauri::Wry>,
    leave_voice_item: MenuItem<tauri::Wry>,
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
}

pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<TrayState> {
    let show_item = MenuItem::with_id(app, "show", "Show", true, None::<&str>)?;
    let toggle_mute_item =
        MenuItem::with_id(app, "toggle_mute", "Toggle Mute", false, None::<&str>)?;
    let toggle_deafen_item =
        MenuItem::with_id(app, "toggle_deafen", "Toggle Deafen", false, None::<&str>)?;
    let leave_voice_item =
        MenuItem::with_id(app, "leave_voice", "Leave Voice", false, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &show_item,
            &toggle_mute_item,
            &toggle_deafen_item,
            &leave_voice_item,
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
                let _ = app.emit(
                    "tray-command",
                    TrayCommandPayload {
                        command: "toggle-mute",
                    },
                );
            }
            "toggle_deafen" => {
                let _ = app.emit(
                    "tray-command",
                    TrayCommandPayload {
                        command: "toggle-deafen",
                    },
                );
            }
            "leave_voice" => {
                let _ = app.emit(
                    "tray-command",
                    TrayCommandPayload {
                        command: "leave-voice",
                    },
                );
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
        toggle_mute_item,
        toggle_deafen_item,
        leave_voice_item,
        tray,
    })
}
