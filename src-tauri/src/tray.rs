use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};

use crate::ptt::{exact_combo_overlaps_zoom, exact_combos_overlap, key_to_vk, parse_ptt_combo};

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
    #[serde(default)]
    pub whispering: bool,
}

// Only visibility flags for public geography may cross into the local HUD.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapLayers {
    pub sanctuaries: bool,
    pub migration_zones: bool,
    pub patrol_zones: bool,
    pub roads: bool,
    pub bridges: bool,
    pub structures: bool,
    pub place_names: bool,
    pub fruits: bool,
    pub vegetables: bool,
    pub mushrooms: bool,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layers: Option<MapLayers>,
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
            layers: None,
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
    pub broadcast_cloak: bool,
    pub corner: String,
    pub map_corner: String,
    pub map_zoom: f64,
    pub zoom_in_key: String,
    pub zoom_out_key: String,
    pub call_match_key: String,
    pub forensics_key: String,
    pub report_key: Option<String>,
    pub report_alt_key: Option<String>,
    pub retrace_key: Option<String>,
    pub pickup_body_key: Option<String>,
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
            broadcast_cloak: false,
            corner: "top-left".to_string(),
            map_corner: "top-right".to_string(),
            map_zoom: 3.5,
            zoom_in_key: "Equal".to_string(),
            zoom_out_key: "Minus".to_string(),
            call_match_key: "F7".to_string(),
            forensics_key: "F8".to_string(),
            report_key: None,
            report_alt_key: None,
            retrace_key: None,
            pickup_body_key: None,
            message_delivery: "auto".to_string(),
            close_behavior: "tray".to_string(),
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
        if !matches!(
            self.map_corner.as_str(),
            "top-left" | "top-right" | "bottom-left" | "bottom-right"
        ) {
            self.map_corner = "top-right".to_string();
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
        if self
            .pickup_body_key
            .as_deref()
            .is_some_and(|key| parse_ptt_combo(key).is_none())
        {
            self.pickup_body_key = None;
        }
        if !matches!(self.message_delivery.as_str(), "auto" | "system") {
            self.message_delivery = "auto".to_string();
        }
        if !matches!(self.close_behavior.as_str(), "tray" | "exit") {
            self.close_behavior = "tray".to_string();
        }
        self
    }

    fn validated_for_save(mut self) -> Result<Self, String> {
        self.zoom_in_key = canonicalize_binding(&self.zoom_in_key, "zoomInKey")?;
        self.zoom_out_key = canonicalize_binding(&self.zoom_out_key, "zoomOutKey")?;
        self.forensics_key = canonicalize_binding(&self.forensics_key, "forensicsKey")?;
        self.call_match_key = canonicalize_binding(&self.call_match_key, "callMatchKey")?;
        for (key, field) in [
            (&mut self.report_key, "reportKey"),
            (&mut self.report_alt_key, "reportAltKey"),
            (&mut self.retrace_key, "retraceKey"),
        ] {
            if let Some(binding) = key {
                *binding = canonicalize_binding(binding, field)?;
            }
        }
        self.pickup_body_key = self
            .pickup_body_key
            .as_deref()
            .map(|key| canonicalize_binding(key, "pickupBodyKey"))
            .transpose()?;

        let zoom_in = parse_ptt_combo(&self.zoom_in_key).expect("validated zoom-in binding");
        let zoom_out = parse_ptt_combo(&self.zoom_out_key).expect("validated zoom-out binding");
        let forensics = parse_ptt_combo(&self.forensics_key).expect("validated forensics binding");
        let call_match =
            parse_ptt_combo(&self.call_match_key).expect("validated call-match binding");
        let pickup_body = self
            .pickup_body_key
            .as_deref()
            .map(|key| parse_ptt_combo(key).expect("validated pickup-body binding"));

        if exact_combos_overlap(&forensics, &call_match) {
            return Err("encounter_hotkeys_conflict".into());
        }
        if exact_combo_overlaps_zoom(&forensics, &zoom_in, zoom_out.key_vk != 0x6B)
            || exact_combo_overlaps_zoom(&forensics, &zoom_out, zoom_in.key_vk != 0x6D)
            || exact_combo_overlaps_zoom(&call_match, &zoom_in, zoom_out.key_vk != 0x6B)
            || exact_combo_overlaps_zoom(&call_match, &zoom_out, zoom_in.key_vk != 0x6D)
        {
            return Err("encounter_zoom_hotkeys_conflict".into());
        }
        if pickup_body.as_ref().is_some_and(|pickup| {
            exact_combos_overlap(pickup, &forensics)
                || exact_combos_overlap(pickup, &call_match)
                || exact_combo_overlaps_zoom(pickup, &zoom_in, zoom_out.key_vk != 0x6B)
                || exact_combo_overlaps_zoom(pickup, &zoom_out, zoom_in.key_vk != 0x6D)
        }) {
            return Err("pickup_body_hotkey_conflict".into());
        }
        if zoom_in.key_vk == zoom_out.key_vk {
            return Err("map_zoom_hotkeys_conflict".into());
        }

        Ok(self.sanitized())
    }
}

fn canonicalize_binding(raw: &str, field: &str) -> Result<String, String> {
    let parts: Vec<&str> = raw.split('+').collect();
    let (&key, modifiers) = parts
        .split_last()
        .ok_or_else(|| format!("invalid_{field}"))?;
    if key_to_vk(key).is_none() {
        return Err(format!("unsupported_{field}"));
    }
    let _combo = parse_ptt_combo(raw).ok_or_else(|| format!("invalid_{field}"))?;

    let has_generic = |token: &str| modifiers.contains(&token);
    for (generic, left, right) in [
        ("Ctrl", "LeftCtrl", "RightCtrl"),
        ("Shift", "LeftShift", "RightShift"),
        ("Alt", "LeftAlt", "RightAlt"),
    ] {
        if has_generic(generic) && (has_generic(left) || has_generic(right)) {
            return Err(format!("repeated_modifier_{field}"));
        }
    }

    const MODIFIER_ORDER: &[&str] = &[
        "Ctrl",
        "LeftCtrl",
        "RightCtrl",
        "Shift",
        "LeftShift",
        "RightShift",
        "Alt",
        "LeftAlt",
        "RightAlt",
    ];
    let mut canonical_modifiers = modifiers.to_vec();
    canonical_modifiers.sort_by_key(|modifier| {
        MODIFIER_ORDER
            .iter()
            .position(|known| known == modifier)
            .expect("the binding parser only accepts known modifiers")
    });
    let mut canonical = canonical_modifiers.join("+");
    if !canonical.is_empty() {
        canonical.push('+');
    }
    canonical.push_str(key);
    debug_assert!(parse_ptt_combo(&canonical).is_some());
    Ok(canonical)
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

static PREFS_TEMP_ID: AtomicU64 = AtomicU64::new(0);

pub fn load_overlay_prefs(app: &AppHandle) -> OverlayPrefs {
    let Some(path) = prefs_path(app) else {
        return OverlayPrefs::default();
    };
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<OverlayPrefs>(&s).ok())
        .map(sanitize_loaded_preferences)
        .unwrap_or_default()
}

fn sanitize_loaded_preferences(prefs: OverlayPrefs) -> OverlayPrefs {
    let prefs = prefs.sanitized();
    if let Ok(validated) = prefs.clone().validated_for_save() {
        return validated;
    }

    let defaults = OverlayPrefs::default();
    OverlayPrefs {
        zoom_in_key: defaults.zoom_in_key,
        zoom_out_key: defaults.zoom_out_key,
        forensics_key: defaults.forensics_key,
        call_match_key: defaults.call_match_key,
        report_key: None,
        report_alt_key: None,
        retrace_key: None,
        pickup_body_key: None,
        ..prefs
    }
}

fn save_overlay_prefs(app: &AppHandle, prefs: &OverlayPrefs) -> Result<(), String> {
    let path = prefs_path(app).ok_or_else(|| "overlay_prefs_path_unavailable".to_string())?;
    save_overlay_prefs_at_path(&path, prefs)
}

fn save_overlay_prefs_at_path(
    path: &std::path::Path,
    prefs: &impl Serialize,
) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "overlay_prefs_path_unavailable".to_string())?;
    fs::create_dir_all(parent).map_err(|err| format!("overlay_prefs_directory_failed: {err}"))?;
    let json = serde_json::to_vec(prefs)
        .map_err(|err| format!("overlay_prefs_serialize_failed: {err}"))?;
    let file_name = path
        .file_name()
        .ok_or_else(|| "overlay_prefs_path_unavailable".to_string())?
        .to_string_lossy();

    for _ in 0..8 {
        let nonce = PREFS_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let temporary =
            path.with_file_name(format!(".{file_name}.tmp-{}-{nonce}", std::process::id()));
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(format!("overlay_prefs_temp_create_failed: {err}")),
        };

        let write_result = file
            .write_all(&json)
            .and_then(|()| file.sync_all())
            .map_err(|err| format!("overlay_prefs_write_failed: {err}"))
            .and_then(|()| {
                fs::rename(&temporary, path)
                    .map_err(|err| format!("overlay_prefs_replace_failed: {err}"))
            });
        if write_result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        return write_result;
    }

    Err("overlay_prefs_temp_name_exhausted".into())
}

// The tray's free placement belongs to this PC. Steam still synchronizes the
// corner preset, and a different preset relinquishes the local placement.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct MapPlacement {
    monitor: Option<String>,
    corner: String,
    x: f64,
    y: f64,
}

fn placement_path(app: &AppHandle) -> Option<PathBuf> {
    prefs_path(app).map(|p| p.with_file_name("mini-map-position.json"))
}

fn load_placement(app: &AppHandle, corner: &str) -> Option<MapPlacement> {
    let saved: MapPlacement = serde_json::from_slice(&fs::read(placement_path(app)?).ok()?).ok()?;
    (saved.corner == corner && (0.0..=1.0).contains(&saved.x) && (0.0..=1.0).contains(&saved.y))
        .then_some(saved)
}

fn fraction(pos: i32, origin: i32, size: u32, window: u32) -> f64 {
    let travel = size.saturating_sub(window).max(1);
    ((f64::from(pos) - f64::from(origin)) / f64::from(travel)).clamp(0.0, 1.0)
}

fn pixel(fraction: f64, origin: i32, size: u32, window: u32) -> i32 {
    (f64::from(origin) + fraction.clamp(0.0, 1.0) * f64::from(size.saturating_sub(window))).round()
        as i32
}

#[tauri::command]
pub fn edit_map_position(window: tauri::WebviewWindow, action: String) -> Result<(), String> {
    if window.label() != "map-overlay" {
        return Err("wrong_window".into());
    }
    let app = window.app_handle();
    let tray = app.state::<TrayState>();
    if !tray.editing_map.load(Ordering::Acquire) {
        return Err("map_locked".into());
    }
    match action.as_str() {
        "drag" => native_result(window.start_dragging(), "drag_map"),
        "lock" => {
            let pos = native_result(window.outer_position(), "map_position")?;
            let size = native_result(window.outer_size(), "map_size")?;
            let monitor =
                native_result(window.current_monitor(), "map_monitor")?.ok_or("no_monitor")?;
            let area = monitor.work_area();
            tray.save_placement(
                app,
                Some(MapPlacement {
                    monitor: monitor.name().cloned(),
                    corner: tray.current_prefs().map_corner,
                    x: fraction(pos.x, area.position.x, area.size.width, size.width),
                    y: fraction(pos.y, area.position.y, area.size.height, size.height),
                }),
            )?;
            tray.finish_edit(app)
        }
        "cancel" => tray.finish_edit(app),
        _ => Err("unknown_map_action".into()),
    }
}

fn map_zoom_enabled(prefs: &OverlayPrefs) -> bool {
    prefs.visible && prefs.map && !prefs.broadcast_cloak
}

fn clamped_map_position(
    area_left: i32,
    area_top: i32,
    area_width: u32,
    area_height: u32,
    window_width: u32,
    window_height: u32,
    corner: &str,
    scale: f64,
    voice_height: Option<u32>,
) -> PhysicalPosition<i32> {
    let left = i64::from(area_left);
    let top = i64::from(area_top);
    let width = i64::from(area_width);
    let height = i64::from(area_height);
    let map_width = i64::from(window_width);
    let map_height = i64::from(window_height);
    let margin = (16.0 * scale).round().max(0.0) as i64;
    let top_margin = (38.0 * scale).round().max(0.0) as i64;
    let gap = (8.0 * scale).round().max(0.0) as i64;
    let occupied_height = voice_height.map(i64::from).unwrap_or(0);
    let is_right = matches!(corner, "top-right" | "bottom-right");
    let is_bottom = matches!(corner, "bottom-left" | "bottom-right");
    let right_edge = left + width;
    let bottom_edge = top + height;
    let max_left = (right_edge - map_width).max(left);
    let max_top = (bottom_edge - map_height).max(top);
    let x = if is_right {
        right_edge - map_width - margin
    } else {
        left + margin
    }
    .clamp(left, max_left);
    let y = if is_bottom {
        bottom_edge
            - map_height
            - margin
            - occupied_height
            - if voice_height.is_some() { gap } else { 0 }
    } else {
        top + top_margin + occupied_height + if voice_height.is_some() { gap } else { 0 }
    }
    .clamp(top, max_top);

    PhysicalPosition::new(x as i32, y as i32)
}

pub fn effective_overlay_visibility(prefs: &OverlayPrefs, game_open: bool) -> (bool, bool) {
    if !game_open || !prefs.visible {
        return (false, false);
    }
    (prefs.voice_status || prefs.notices, map_zoom_enabled(prefs))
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
    let _ = try_apply_overlay_prefs(app, prefs);
}

fn native_result<T>(result: Result<T, impl std::fmt::Display>, context: &str) -> Result<T, String> {
    result.map_err(|err| format!("{context}: {err}"))
}

fn try_apply_overlay_prefs(app: &AppHandle, prefs: &OverlayPrefs) -> Result<(), String> {
    let game_open = app
        .try_state::<TrayState>()
        .map(|t| t.is_game_foreground())
        .unwrap_or_else(crate::ptt::is_the_isle_foreground);
    let (voice_visible, map_visible) = effective_overlay_visibility(prefs, game_open);
    if !prefs.visible {
        if let Some(friends) = app.get_webview_window("friends-overlay") {
            native_result(friends.destroy(), "close friends overlay")?;
        }
    }
    let align = if prefs.corner.ends_with("right") {
        "right"
    } else {
        "left"
    };

    if let Some(ptt) = app.try_state::<crate::ptt::PttController>() {
        // The 250 ms overlay visibility timer can lag behind an Alt+Tab.
        // Keep bindings configured. The input watcher checks focus each sample.
        ptt.configure_zoom(
            map_zoom_enabled(prefs),
            &prefs.zoom_in_key,
            &prefs.zoom_out_key,
        );
        ptt.configure_report_keys([
            prefs.report_key.as_deref().unwrap_or("F9"),
            prefs.report_alt_key.as_deref().unwrap_or("Shift+R"),
        ]);
        ptt.configure_encounter_hotkeys(true, true, &prefs.forensics_key, &prefs.call_match_key);
        ptt.configure_pickup_body_hotkey(prefs.pickup_body_key.as_deref())
            .map_err(str::to_string)?;
    }

    let overlay = app
        .get_webview_window("overlay")
        .ok_or_else(|| "overlay_window_unavailable".to_string())?;
    native_result(
        if voice_visible {
            overlay.show()
        } else {
            overlay.hide()
        },
        "overlay_visibility_failed",
    )?;
    let scale = native_result(overlay.scale_factor(), "overlay_scale_failed")?;
    let margin = (16.0 * scale).round() as i32;
    let top_margin = (38.0 * scale).round() as i32;
    let size = native_result(overlay.outer_size(), "overlay_size_failed")?;
    let monitor = native_result(
        overlay
            .current_monitor()
            .or_else(|_| overlay.primary_monitor()),
        "overlay_monitor_failed",
    )?
    .ok_or_else(|| "overlay_monitor_unavailable".to_string())?;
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
    native_result(
        overlay.set_position(PhysicalPosition::new(x, y)),
        "overlay_position_failed",
    )?;
    native_result(
        app.emit_to("overlay", "voice-overlay-align", align),
        "overlay_align_dispatch_failed",
    )?;
    native_result(
        app.emit_to(
            "overlay",
            "voice-overlay-config",
            VoiceOverlayConfigPayload {
                voice_status: prefs.voice_status,
                notices: prefs.notices,
                align,
            },
        ),
        "overlay_config_dispatch_failed",
    )?;

    let state = app.try_state::<TrayState>();
    if let Some(tray) = &state {
        if tray.editing_map.load(Ordering::Acquire) {
            if map_zoom_enabled(prefs) && tray.current_prefs().map_corner == prefs.map_corner {
                return Ok(());
            }
            tray.end_edit(app)?;
        }
    }
    let placement = state
        .as_ref()
        .and_then(|tray| tray.placement.lock().unwrap().clone())
        .filter(|saved| saved.corner == prefs.map_corner);
    let has_live_map = app
        .try_state::<TrayState>()
        .map(|t| t.current_map_state().status == "in_game")
        .unwrap_or(false);
    let map_overlay = app
        .get_webview_window("map-overlay")
        .ok_or_else(|| "map_overlay_window_unavailable".to_string())?;
    native_result(
        if map_visible && has_live_map {
            map_overlay.show()
        } else {
            map_overlay.hide()
        },
        "map_overlay_visibility_failed",
    )?;
    let scale = native_result(map_overlay.scale_factor(), "map_overlay_scale_failed")?;
    let map_size = native_result(map_overlay.outer_size(), "map_overlay_size_failed")?;
    let monitor = native_result(
        map_overlay
            .current_monitor()
            .or_else(|_| map_overlay.primary_monitor()),
        "map_overlay_monitor_failed",
    )?
    .ok_or_else(|| "map_overlay_monitor_unavailable".to_string())?;
    let monitor = placement
        .as_ref()
        .and_then(|saved| {
            let name = saved.monitor.as_ref()?;
            map_overlay
                .available_monitors()
                .ok()?
                .into_iter()
                .find(|m| m.name() == Some(name))
        })
        .unwrap_or(monitor);
    let area = monitor.work_area();
    let voice_height = if voice_visible && prefs.corner == prefs.map_corner {
        Some(size.height)
    } else {
        None
    };
    let position = if let Some(saved) = placement {
        PhysicalPosition::new(
            pixel(saved.x, area.position.x, area.size.width, map_size.width),
            pixel(saved.y, area.position.y, area.size.height, map_size.height),
        )
    } else {
        clamped_map_position(
            area.position.x,
            area.position.y,
            area.size.width,
            area.size.height,
            map_size.width,
            map_size.height,
            &prefs.map_corner,
            scale,
            voice_height,
        )
    };
    native_result(
        map_overlay.set_position(position),
        "map_overlay_position_failed",
    )?;
    native_result(
        app.emit_to(
            "map-overlay",
            "map-overlay-config",
            MapOverlayConfigPayload {
                map_zoom: prefs.map_zoom,
                zoom_in_key: prefs.zoom_in_key.clone(),
                zoom_out_key: prefs.zoom_out_key.clone(),
                map_trail: prefs.map_trail,
            },
        ),
        "map_overlay_config_dispatch_failed",
    )
}

pub struct TrayState {
    editing_map: AtomicBool,
    placement: Mutex<Option<MapPlacement>>,
    edit_map_item: MenuItem<tauri::Wry>,
    connected: AtomicBool,
    quitting: AtomicBool,
    game_foreground: AtomicBool,
    prefs: Mutex<OverlayPrefs>,
    prefs_update: Mutex<()>,
    voice_state: Mutex<VoiceStatePayload>,
    map_state: Mutex<OverlayMapStatePayload>,
    update_info: Mutex<OverlayUpdatePayload>,
    toggle_mute_item: MenuItem<tauri::Wry>,
    toggle_deafen_item: MenuItem<tauri::Wry>,
    leave_voice_item: MenuItem<tauri::Wry>,
    friends_item: MenuItem<tauri::Wry>,
    show_overlay_item: CheckMenuItem<tauri::Wry>,
    voice_status_item: CheckMenuItem<tauri::Wry>,
    notices_item: CheckMenuItem<tauri::Wry>,
    map_item: CheckMenuItem<tauri::Wry>,
    broadcast_cloak_item: CheckMenuItem<tauri::Wry>,
    corner_items: [(&'static str, CheckMenuItem<tauri::Wry>); 4],
    map_position_items: [(&'static str, CheckMenuItem<tauri::Wry>); 4],
    close_behavior_items: [(&'static str, CheckMenuItem<tauri::Wry>); 2],
    update_item: MenuItem<tauri::Wry>,
    tray: TrayIcon<tauri::Wry>,
}

fn commit_overlay_prefs(
    current: &mut OverlayPrefs,
    next: OverlayPrefs,
    mut apply: impl FnMut(&OverlayPrefs) -> Result<(), String>,
    mut persist: impl FnMut(&OverlayPrefs) -> Result<(), String>,
) -> Result<OverlayPrefs, String> {
    let next = next.validated_for_save()?;
    let previous = current.clone();

    if let Err(error) = apply(&next) {
        return match apply(&previous) {
            Ok(()) => Err(error),
            Err(restore_error) => Err(format!(
                "{error}; previous settings restore failed: {restore_error}"
            )),
        };
    }
    if let Err(error) = persist(&next) {
        return match apply(&previous) {
            Ok(()) => Err(error),
            Err(restore_error) => Err(format!(
                "{error}; previous settings restore failed: {restore_error}"
            )),
        };
    }

    *current = next.clone();
    Ok(next)
}

impl TrayState {
    fn refresh_tooltip(&self, state: &VoiceStatePayload, update: &OverlayUpdatePayload) {
        let base = if !state.connected {
            "Fated Wilds"
        } else if state.deafened {
            "Fated Wilds · Voice deafened"
        } else if state.muted {
            "Fated Wilds · Voice muted"
        } else {
            "Fated Wilds · Voice connected"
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
            let app_handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                if let Some(tray) = app_handle.try_state::<TrayState>() {
                    apply_overlay_prefs(&app_handle, &tray.current_prefs());
                }
            });
            true
        } else {
            false
        }
    }

    fn sync_menu_checks(&self, prefs: &OverlayPrefs) {
        let _ = self.friends_item.set_enabled(prefs.visible);
        let _ = self.show_overlay_item.set_checked(prefs.visible);
        let _ = self.voice_status_item.set_checked(prefs.voice_status);
        let _ = self.notices_item.set_checked(prefs.notices);
        let _ = self.map_item.set_checked(prefs.map);
        let _ = self.broadcast_cloak_item.set_checked(prefs.broadcast_cloak);
        for (id, item) in &self.corner_items {
            let _ = item.set_checked(*id == prefs.corner);
        }
        let editing = self.editing_map.load(Ordering::Acquire);
        let _ = self
            .edit_map_item
            .set_enabled(editing || map_zoom_enabled(prefs));
        let _ = self.edit_map_item.set_text(if editing {
            "Cancel Move"
        } else {
            "Unlock Mini-Map"
        });
        let custom = self.placement.lock().unwrap().is_some();
        for (id, item) in &self.map_position_items {
            let _ = item.set_checked(!custom && *id == prefs.map_corner);
        }
        for (id, item) in &self.close_behavior_items {
            let _ = item.set_checked(*id == prefs.close_behavior);
        }
    }

    pub fn set_prefs(
        &self,
        app: &AppHandle,
        next: OverlayPrefs,
        emit_main: bool,
    ) -> Result<OverlayPrefs, String> {
        let _update = self
            .prefs_update
            .lock()
            .expect("prefs update lock poisoned");
        let mut current = self.current_prefs();
        let saved = commit_overlay_prefs(
            &mut current,
            next,
            |prefs| try_apply_overlay_prefs(app, prefs),
            |prefs| save_overlay_prefs(app, prefs),
        )?;
        if self.current_prefs().map_corner != saved.map_corner
            && self.placement.lock().unwrap().is_some()
        {
            let _ = self.save_placement(app, None);
        }
        *self.prefs.lock().expect("prefs lock poisoned") = saved.clone();
        self.sync_menu_checks(&saved);
        if emit_main {
            let _ = app.emit_to("main", "overlay-prefs-changed", &saved);
        }
        Ok(saved)
    }

    pub fn step_map_zoom(&self, app: &AppHandle, zoom_in: bool) {
        let app_handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(tray) = app_handle.try_state::<TrayState>() {
                let current = tray.current_prefs();
                let next_zoom = step_zoom_value(current.map_zoom, zoom_in);
                if (next_zoom - current.map_zoom).abs() >= 1e-6 {
                    let mut next = current;
                    next.map_zoom = next_zoom;
                    let _ = tray.set_prefs(&app_handle, next, true);
                }
            }
        });
    }

    pub fn toggle_overlay(&self, app: &AppHandle) {
        let mut next = self.current_prefs();
        next.visible = !next.visible;
        let _ = self.set_prefs(app, next, true);
    }

    pub fn toggle_element(&self, app: &AppHandle, element: &str) {
        let mut next = self.current_prefs();
        match element {
            "voice_status" => next.voice_status = !next.voice_status,
            "notices" => next.notices = !next.notices,
            "map" => next.map = !next.map,
            "broadcast_cloak" => next.broadcast_cloak = !next.broadcast_cloak,
            _ => return,
        }
        let _ = self.set_prefs(app, next, true);
    }

    pub fn set_overlay_corner(&self, app: &AppHandle, corner: &str) {
        let mut next = self.current_prefs();
        next.corner = corner.to_string();
        let _ = self.set_prefs(app, next, true);
    }

    fn save_placement(
        &self,
        app: &AppHandle,
        placement: Option<MapPlacement>,
    ) -> Result<(), String> {
        let path = placement_path(app).ok_or("map_position_path")?;
        save_overlay_prefs_at_path(&path, &placement)?;
        *self.placement.lock().unwrap() = placement;
        Ok(())
    }

    fn end_edit(&self, app: &AppHandle) -> Result<(), String> {
        let window = app
            .get_webview_window("map-overlay")
            .ok_or("map_unavailable")?;
        native_result(window.set_ignore_cursor_events(true), "map_click_through")?;
        self.editing_map.store(false, Ordering::Release);
        let _ = app.emit_to("map-overlay", "map-edit", false);
        let prefs = self.current_prefs();
        self.sync_menu_checks(&prefs);
        Ok(())
    }

    fn finish_edit(&self, app: &AppHandle) -> Result<(), String> {
        self.end_edit(app)?;
        try_apply_overlay_prefs(app, &self.current_prefs())
    }

    fn toggle_map_edit(&self, app: &AppHandle) {
        if self.editing_map.load(Ordering::Acquire) {
            let _ = self.finish_edit(app);
            return;
        }
        let Some(window) = app.get_webview_window("map-overlay") else {
            return;
        };
        if !map_zoom_enabled(&self.current_prefs()) {
            return;
        }
        self.editing_map.store(true, Ordering::Release);
        if app.emit_to("map-overlay", "map-edit", true).is_err()
            || window.set_ignore_cursor_events(false).is_err()
            || window.show().is_err()
        {
            let _ = self.finish_edit(app);
            return;
        }
        self.sync_menu_checks(&self.current_prefs());
    }

    pub fn set_map_corner(&self, app: &AppHandle, corner: &str) {
        let mut next = self.current_prefs();
        if self.editing_map.load(Ordering::Acquire) {
            let _ = self.finish_edit(app);
        }
        if next.map_corner == corner && self.placement.lock().unwrap().is_some() {
            if self.save_placement(app, None).is_err() {
                return;
            }
        }
        next.map_corner = corner.to_string();
        let _ = self.set_prefs(app, next, true);
    }

    pub fn set_close_behavior(&self, app: &AppHandle, behavior: &str) {
        let mut next = self.current_prefs();
        next.close_behavior = behavior.to_string();
        let _ = self.set_prefs(app, next, true);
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
    let friends_item = MenuItem::with_id(
        app,
        "friends_overlay",
        "Friends overlay",
        initial_prefs.visible,
        None::<&str>,
    )?;
    let popout_map_item =
        MenuItem::with_id(app, "popout_map", "Pop out Gateway map", true, None::<&str>)?;
    let popout_voice_item = MenuItem::with_id(
        app,
        "popout_voice",
        "Pop out Voice mixer",
        true,
        None::<&str>,
    )?;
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
        "Gateway Mini-Map",
        true,
        initial_prefs.map,
        None::<&str>,
    )?;
    let broadcast_cloak_item = CheckMenuItem::with_id(
        app,
        "overlay_broadcast_cloak",
        "Broadcast Cloak (Hide Map)",
        true,
        initial_prefs.broadcast_cloak,
        None::<&str>,
    )?;
    let elements_menu = Submenu::with_items(
        app,
        "Overlay Elements",
        true,
        &[
            &voice_status_item,
            &notices_item,
            &map_item,
            &broadcast_cloak_item,
        ],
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
    let map_tl = CheckMenuItem::with_id(
        app,
        "map_top_left",
        "Top Left",
        true,
        initial_prefs.map_corner == "top-left",
        None::<&str>,
    )?;
    let map_tr = CheckMenuItem::with_id(
        app,
        "map_top_right",
        "Top Right",
        true,
        initial_prefs.map_corner == "top-right",
        None::<&str>,
    )?;
    let map_bl = CheckMenuItem::with_id(
        app,
        "map_bottom_left",
        "Bottom Left",
        true,
        initial_prefs.map_corner == "bottom-left",
        None::<&str>,
    )?;
    let map_br = CheckMenuItem::with_id(
        app,
        "map_bottom_right",
        "Bottom Right",
        true,
        initial_prefs.map_corner == "bottom-right",
        None::<&str>,
    )?;
    let edit_map_item = MenuItem::with_id(
        app,
        "map_edit",
        "Unlock Mini-Map",
        map_zoom_enabled(&initial_prefs),
        None::<&str>,
    )?;
    let map_reset = MenuItem::with_id(
        app,
        "map_reset",
        "Reset Mini-Map to Top Right",
        true,
        None::<&str>,
    )?;
    let map_position_menu = Submenu::with_items(
        app,
        "Mini-Map Position",
        true,
        &[
            &edit_map_item,
            &map_tl,
            &map_tr,
            &map_bl,
            &map_br,
            &map_reset,
        ],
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
            &friends_item,
            &popout_map_item,
            &popout_voice_item,
            &toggle_mute_item,
            &toggle_deafen_item,
            &leave_voice_item,
            &show_overlay_item,
            &elements_menu,
            &corner_menu,
            &map_position_menu,
            &close_behavior_menu,
            &separator,
            &update_item,
            &quit_item,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("Fated Wilds")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main_window(app),
            "friends_overlay" => crate::spawn_friends_from_tray(app),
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
            "overlay_broadcast_cloak" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.toggle_element(app, "broadcast_cloak");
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
            "map_edit" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.toggle_map_edit(app);
                }
            }
            "map_top_left" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.set_map_corner(app, "top-left");
                }
            }
            "map_top_right" | "map_reset" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.set_map_corner(app, "top-right");
                }
            }
            "map_bottom_left" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.set_map_corner(app, "bottom-left");
                }
            }
            "map_bottom_right" => {
                if let Some(tray) = app.try_state::<TrayState>() {
                    tray.set_map_corner(app, "bottom-right");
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

    let placement = load_placement(app, &initial_prefs.map_corner);
    if placement.is_some() {
        for item in [&map_tl, &map_tr, &map_bl, &map_br] {
            let _ = item.set_checked(false);
        }
    }
    Ok(TrayState {
        editing_map: AtomicBool::new(false),
        placement: Mutex::new(placement),
        edit_map_item,
        connected: AtomicBool::new(false),
        quitting: AtomicBool::new(false),
        game_foreground: AtomicBool::new(crate::ptt::is_the_isle_foreground()),
        prefs: Mutex::new(initial_prefs),
        prefs_update: Mutex::new(()),
        voice_state: Mutex::new(VoiceStatePayload::default()),
        map_state: Mutex::new(OverlayMapStatePayload::default()),
        update_info: Mutex::new(OverlayUpdatePayload::default()),
        toggle_mute_item,
        toggle_deafen_item,
        leave_voice_item,
        friends_item,
        show_overlay_item,
        voice_status_item,
        notices_item,
        map_item,
        broadcast_cloak_item,
        corner_items: [
            ("top-left", corner_tl),
            ("top-right", corner_tr),
            ("bottom-left", corner_bl),
            ("bottom-right", corner_br),
        ],
        map_position_items: [
            ("top-left", map_tl),
            ("top-right", map_tr),
            ("bottom-left", map_bl),
            ("bottom-right", map_br),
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
        assert!(!sanitized.broadcast_cloak);
        assert_eq!(sanitized.corner, "top-right");
        assert_eq!(sanitized.map_corner, "top-right");
        assert_eq!(sanitized.map_zoom, 3.5);
        assert_eq!(sanitized.zoom_in_key, "Equal");
        assert_eq!(sanitized.zoom_out_key, "Minus");
        assert_eq!(sanitized.call_match_key, "F7");
        assert_eq!(sanitized.forensics_key, "F8");
        assert_eq!(sanitized.message_delivery, "auto");
        assert_eq!(sanitized.close_behavior, "tray");

        let invalid = OverlayPrefs {
            report_key: None,
            report_alt_key: None,
            retrace_key: None,
            visible: true,
            voice_status: true,
            notices: false,
            map: true,
            map_trail: false,
            broadcast_cloak: false,
            corner: "center".into(),
            map_corner: "center".into(),
            map_zoom: 999.0,
            zoom_in_key: "Enter".into(),
            zoom_out_key: "Equal".into(),
            call_match_key: "Enter".into(),
            forensics_key: "Ctrl+".into(),
            pickup_body_key: Some("Enter".into()),
            message_delivery: "overlay-only".into(),
            close_behavior: "hibernate".into(),
        }
        .sanitized();
        assert_eq!(invalid.corner, "top-left");
        assert_eq!(invalid.map_corner, "top-right");
        assert_eq!(invalid.map_zoom, 12.0);
        assert_eq!(invalid.zoom_in_key, "Equal");
        assert_eq!(invalid.zoom_out_key, "Minus");
        assert_eq!(invalid.call_match_key, "F7");
        assert_eq!(invalid.forensics_key, "F8");
        assert_eq!(invalid.pickup_body_key, None);
        assert_eq!(invalid.message_delivery, "auto");
        assert_eq!(invalid.close_behavior, "tray");

        let exit_pref = OverlayPrefs {
            close_behavior: "exit".into(),
            ..OverlayPrefs::default()
        }
        .sanitized();
        assert_eq!(exit_pref.close_behavior, "exit");

        let legacy_g_pickup = OverlayPrefs {
            pickup_body_key: Some("G".into()),
            ..OverlayPrefs::default()
        }
        .sanitized();
        assert_eq!(legacy_g_pickup.pickup_body_key.as_deref(), Some("G"));
        assert!(legacy_g_pickup.validated_for_save().is_ok());

        let tray_pref = OverlayPrefs {
            close_behavior: "tray".into(),
            ..OverlayPrefs::default()
        }
        .sanitized();
        assert_eq!(tray_pref.close_behavior, "tray");
    }

    #[test]
    fn free_position_survives_resizing_and_negative_monitor_origins() {
        let relative = fraction(-1084, -1920, 1920, 248);
        assert_eq!(pixel(relative, -1920, 1920, 248), -1084);
        assert_eq!(pixel(relative, 0, 1248, 248), 500);
        assert_eq!(pixel(fraction(-1, 0, 1200, 248), 0, 1200, 248), 0);
        assert_eq!(pixel(fraction(9999, 0, 1200, 248), 0, 1200, 248), 952);
        assert_eq!(pixel(0.9, 100, 100, 248), 100);
    }

    #[test]
    fn map_position_clamps_each_corner_inside_the_monitor_work_area() {
        let cases = [
            ("top-left", -1904, 138),
            ("top-right", -276, 138),
            ("bottom-left", -1904, 784),
            ("bottom-right", -276, 784),
        ];
        for (corner, expected_x, expected_y) in cases {
            let position =
                clamped_map_position(-1920, 100, 1920, 1080, 260, 380, corner, 1.0, None);
            assert_eq!(
                position,
                PhysicalPosition::new(expected_x, expected_y),
                "{corner}"
            );
            assert!(
                position.x >= -1920 && position.x + 260 <= 0,
                "{corner} x bounds"
            );
            assert!(
                position.y >= 100 && position.y + 380 <= 1180,
                "{corner} y bounds"
            );
        }
    }

    #[test]
    fn map_corner_preferences_round_trip_and_default_for_legacy_files() {
        let prefs = OverlayPrefs {
            map_corner: "bottom-left".into(),
            ..OverlayPrefs::default()
        };
        let encoded = serde_json::to_string(&prefs).expect("serialize map position");
        let decoded: OverlayPrefs =
            serde_json::from_str(&encoded).expect("deserialize map position");
        assert_eq!(decoded.map_corner, "bottom-left");

        let legacy: OverlayPrefs =
            serde_json::from_str(r#"{"visible":true}"#).expect("deserialize legacy prefs");
        assert_eq!(legacy.map_corner, "top-right");
    }

    #[test]
    fn map_position_clamps_oversized_windows_to_work_area_origin() {
        let position =
            clamped_map_position(-120, 40, 200, 100, 400, 250, "bottom-right", 1.0, None);
        assert_eq!(position, PhysicalPosition::new(-120, 40));
    }

    #[test]
    fn map_position_leaves_room_for_voice_when_both_use_the_same_corner() {
        let top = clamped_map_position(0, 0, 1920, 1080, 260, 380, "top-right", 1.0, Some(48));
        assert_eq!(top, PhysicalPosition::new(1644, 94));
        let bottom = clamped_map_position(0, 0, 1920, 1080, 260, 380, "bottom-left", 1.0, Some(48));
        assert_eq!(bottom, PhysicalPosition::new(16, 628));
    }

    #[test]
    fn encounter_hotkey_preferences_default_round_trip_and_preserve_valid_bindings() {
        let defaults = OverlayPrefs::default();
        assert_eq!(defaults.call_match_key, "F7");
        assert_eq!(defaults.forensics_key, "F8");
        assert_eq!(defaults.pickup_body_key, None);
        assert_eq!(defaults.message_delivery, "auto");
        let round_trip: OverlayPrefs =
            serde_json::from_str(&serde_json::to_string(&defaults).expect("serialize prefs"))
                .expect("deserialize prefs");
        assert_eq!(round_trip, defaults);

        let legacy: OverlayPrefs = serde_json::from_str(r#"{"visible":true}"#)
            .expect("legacy preferences should gain encounter defaults");
        assert_eq!(legacy.call_match_key, "F7");
        assert_eq!(legacy.forensics_key, "F8");
        assert_eq!(legacy.pickup_body_key, None);

        let custom: OverlayPrefs = serde_json::from_str(
            r#"{"forensicsKey":"I","callMatchKey":"Ctrl+Shift+F7","pickupBodyKey":"Shift+Ctrl+Q","messageDelivery":"system"}"#,
        )
        .expect("valid encounter bindings should parse");
        let custom = custom
            .validated_for_save()
            .expect("valid custom bindings should be retained");
        assert_eq!(custom.forensics_key, "I");
        assert_eq!(custom.call_match_key, "Ctrl+Shift+F7");
        assert_eq!(custom.pickup_body_key.as_deref(), Some("Ctrl+Shift+Q"));
        assert_eq!(custom.message_delivery, "system");
    }

    #[test]
    fn legacy_conflicting_bindings_recover_to_defaults_without_losing_other_prefs() {
        let loaded = sanitize_loaded_preferences(OverlayPrefs {
            visible: false,
            forensics_key: "Ctrl+I".into(),
            call_match_key: "LeftCtrl+I".into(),
            ..OverlayPrefs::default()
        });
        assert!(!loaded.visible);
        assert_eq!(loaded.forensics_key, "F8");
        assert_eq!(loaded.call_match_key, "F7");
        assert_eq!(loaded.zoom_in_key, "Equal");
        assert_eq!(loaded.zoom_out_key, "Minus");
        assert_eq!(loaded.pickup_body_key, None);
    }

    #[test]
    fn new_preferences_canonicalize_modifiers_and_allow_exact_distinct_chords() {
        let prefs = OverlayPrefs {
            forensics_key: "I".into(),
            call_match_key: "Shift+Ctrl+I".into(),
            ..OverlayPrefs::default()
        }
        .validated_for_save()
        .expect("different exact modifier sets should coexist");
        assert_eq!(prefs.forensics_key, "I");
        assert_eq!(prefs.call_match_key, "Ctrl+Shift+I");

        let prefs = OverlayPrefs {
            zoom_in_key: "Equal".into(),
            zoom_out_key: "NumpadAdd".into(),
            ..OverlayPrefs::default()
        }
        .validated_for_save()
        .expect("the numpad alias is disabled when its key is explicitly bound");
        assert_eq!(prefs.zoom_in_key, "Equal");
        assert_eq!(prefs.zoom_out_key, "NumpadAdd");
    }

    #[test]
    fn new_preferences_reject_unsupported_repeated_and_conflicting_bindings() {
        let repeated = OverlayPrefs {
            forensics_key: "Ctrl+Ctrl+I".into(),
            ..OverlayPrefs::default()
        };
        assert_eq!(
            repeated.validated_for_save().unwrap_err(),
            "invalid_forensicsKey"
        );

        let unsupported = OverlayPrefs {
            forensics_key: "Enter".into(),
            ..OverlayPrefs::default()
        };
        assert_eq!(
            unsupported.validated_for_save().unwrap_err(),
            "unsupported_forensicsKey"
        );

        let unsupported_pickup = OverlayPrefs {
            pickup_body_key: Some("Enter".into()),
            ..OverlayPrefs::default()
        };
        assert_eq!(
            unsupported_pickup.validated_for_save().unwrap_err(),
            "unsupported_pickupBodyKey"
        );

        let duplicate_pickup = OverlayPrefs {
            pickup_body_key: Some("I".into()),
            forensics_key: "I".into(),
            ..OverlayPrefs::default()
        };
        assert_eq!(
            duplicate_pickup.validated_for_save().unwrap_err(),
            "pickup_body_hotkey_conflict"
        );

        let reverse_duplicate_pickup = OverlayPrefs {
            forensics_key: "Q".into(),
            pickup_body_key: Some("Q".into()),
            ..OverlayPrefs::default()
        };
        assert_eq!(
            reverse_duplicate_pickup.validated_for_save().unwrap_err(),
            "pickup_body_hotkey_conflict"
        );

        let carry_uses_modified_g = OverlayPrefs {
            pickup_body_key: Some("Ctrl+G".into()),
            forensics_key: "G".into(),
            ..OverlayPrefs::default()
        }
        .validated_for_save()
        .expect("an exact carry chord should leave bare G available");
        assert_eq!(
            carry_uses_modified_g.pickup_body_key.as_deref(),
            Some("Ctrl+G")
        );

        let pickup_over_zoom = OverlayPrefs {
            pickup_body_key: Some("Equal".into()),
            ..OverlayPrefs::default()
        };
        assert_eq!(
            pickup_over_zoom.validated_for_save().unwrap_err(),
            "pickup_body_hotkey_conflict"
        );

        let pickup_over_zoom_alias = OverlayPrefs {
            pickup_body_key: Some("NumpadAdd".into()),
            ..OverlayPrefs::default()
        };
        assert_eq!(
            pickup_over_zoom_alias.validated_for_save().unwrap_err(),
            "pickup_body_hotkey_conflict"
        );

        let default_zoom_alias = OverlayPrefs {
            forensics_key: "NumpadAdd".into(),
            ..OverlayPrefs::default()
        };
        assert_eq!(
            default_zoom_alias.validated_for_save().unwrap_err(),
            "encounter_zoom_hotkeys_conflict"
        );

        let duplicate_encounter = OverlayPrefs {
            forensics_key: "Ctrl+I".into(),
            call_match_key: "LeftCtrl+I".into(),
            ..OverlayPrefs::default()
        };
        assert_eq!(
            duplicate_encounter.validated_for_save().unwrap_err(),
            "encounter_hotkeys_conflict"
        );

        let encounter_over_zoom = OverlayPrefs {
            zoom_in_key: "I".into(),
            forensics_key: "Ctrl+I".into(),
            ..OverlayPrefs::default()
        };
        assert_eq!(
            encounter_over_zoom.validated_for_save().unwrap_err(),
            "encounter_zoom_hotkeys_conflict"
        );

        let duplicate_zoom = OverlayPrefs {
            zoom_in_key: "Ctrl+I".into(),
            zoom_out_key: "I".into(),
            ..OverlayPrefs::default()
        };
        assert_eq!(
            duplicate_zoom.validated_for_save().unwrap_err(),
            "map_zoom_hotkeys_conflict"
        );
    }

    #[test]
    fn parser_supported_bindings_are_accepted_after_zoom_keys_are_reassigned() {
        let call_match_key = ["LeftCtrl", "Semicolon"].join("+");
        let prefs = OverlayPrefs {
            zoom_in_key: "Space".into(),
            zoom_out_key: "Backslash".into(),
            forensics_key: "NumpadAdd".into(),
            call_match_key: call_match_key.clone(),
            ..OverlayPrefs::default()
        }
        .validated_for_save()
        .expect("parser-supported keys should remain available");
        assert_eq!(prefs.zoom_in_key, "Space");
        assert_eq!(prefs.zoom_out_key, "Backslash");
        assert_eq!(prefs.forensics_key, "NumpadAdd");
        assert_eq!(prefs.call_match_key, call_match_key);
    }

    #[test]
    fn pickup_body_binding_is_independent_of_overlay_visibility() {
        let prefs = OverlayPrefs {
            visible: false,
            pickup_body_key: Some("Ctrl+Q".into()),
            ..OverlayPrefs::default()
        }
        .validated_for_save()
        .expect("valid pickup binding should remain configured with the overlay hidden");
        assert_eq!(prefs.pickup_body_key.as_deref(), Some("Ctrl+Q"));
        assert_eq!(effective_overlay_visibility(&prefs, true), (false, false));
    }

    #[test]
    fn ptt_conflict_rejects_pickup_preference_and_keeps_last_valid_value() {
        let mut current = OverlayPrefs::default();
        let previous = current.clone();
        let pickup = OverlayPrefs {
            pickup_body_key: Some("Ctrl+Q".into()),
            ..previous.clone()
        };
        let ptt_combo = crate::ptt::parse_ptt_combo("Q").expect("PTT binding should parse");
        let mut persisted = false;

        let result = commit_overlay_prefs(
            &mut current,
            pickup,
            |prefs| {
                let conflicts = prefs
                    .pickup_body_key
                    .as_deref()
                    .and_then(crate::ptt::parse_ptt_combo)
                    .is_some_and(|pickup| {
                        crate::ptt::pickup_combo_overlaps_ptt(&pickup, &ptt_combo)
                    });
                if conflicts {
                    Err("pickup_body_hotkey_conflict".to_string())
                } else {
                    Ok(())
                }
            },
            |_| {
                persisted = true;
                Ok(())
            },
        );

        assert_eq!(result.unwrap_err(), "pickup_body_hotkey_conflict");
        assert_eq!(current, previous);
        assert!(!persisted);
    }

    #[test]
    fn failed_prefs_persistence_keeps_previous_settings_and_restores_application() {
        let mut current = OverlayPrefs::default();
        let previous = current.clone();
        let mut applied = Vec::new();
        let next = OverlayPrefs {
            forensics_key: "I".into(),
            call_match_key: "Ctrl+I".into(),
            ..previous.clone()
        };

        let result = commit_overlay_prefs(
            &mut current,
            next,
            |prefs| {
                applied.push(prefs.clone());
                Ok(())
            },
            |_| Err("overlay_prefs_write_failed".to_string()),
        );

        assert_eq!(result.unwrap_err(), "overlay_prefs_write_failed");
        assert_eq!(current, previous);
        assert_eq!(applied.len(), 2);
        assert_eq!(applied[0].forensics_key, "I");
        assert_eq!(applied[1], previous);
    }

    #[test]
    fn failed_prefs_application_keeps_previous_settings_and_does_not_persist() {
        let mut current = OverlayPrefs::default();
        let previous = current.clone();
        let mut applied = Vec::new();
        let mut persisted = false;
        let result = commit_overlay_prefs(
            &mut current,
            OverlayPrefs {
                forensics_key: "I".into(),
                ..previous.clone()
            },
            |prefs| {
                applied.push(prefs.clone());
                if prefs.forensics_key == "I" {
                    Err("overlay_config_dispatch_failed".to_string())
                } else {
                    Ok(())
                }
            },
            |_| {
                persisted = true;
                Ok(())
            },
        );
        assert_eq!(result.unwrap_err(), "overlay_config_dispatch_failed");
        assert_eq!(current, previous);
        assert_eq!(applied.len(), 2);
        assert_eq!(applied[1], previous);
        assert!(!persisted);
    }

    #[test]
    fn invalid_prefs_are_rejected_before_application_or_persistence() {
        let mut current = OverlayPrefs::default();
        let previous = current.clone();
        let mut apply_called = false;
        let mut persist_called = false;
        let result = commit_overlay_prefs(
            &mut current,
            OverlayPrefs {
                forensics_key: "Ctrl+Ctrl+I".into(),
                ..previous.clone()
            },
            |_| {
                apply_called = true;
                Ok(())
            },
            |_| {
                persist_called = true;
                Ok(())
            },
        );
        assert_eq!(result.unwrap_err(), "invalid_forensicsKey");
        assert!(!apply_called);
        assert!(!persist_called);
        assert_eq!(current, previous);
    }

    #[test]
    fn atomic_prefs_replace_round_trips_custom_bindings() {
        let id = PREFS_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "the-fated-prefs-round-trip-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("create test directory");
        let target = root.join("overlay-prefs.json");
        fs::write(&target, "previous preferences").expect("create old preferences file");
        let expected = OverlayPrefs {
            forensics_key: "I".into(),
            call_match_key: "Ctrl+I".into(),
            ..OverlayPrefs::default()
        }
        .validated_for_save()
        .expect("valid I and Ctrl+I bindings should coexist");

        save_overlay_prefs_at_path(&target, &expected).expect("replace existing preferences");
        let actual = serde_json::from_slice::<OverlayPrefs>(
            &fs::read(&target).expect("read written preferences"),
        )
        .expect("written preferences should parse");
        assert_eq!(actual, expected);
        assert_eq!(fs::read_dir(&root).expect("list test directory").count(), 1);
        fs::remove_dir_all(root).expect("remove test directory");
    }

    #[test]
    fn failed_atomic_prefs_replace_leaves_existing_target_untouched() {
        let id = PREFS_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("the-fated-prefs-test-{}-{id}", std::process::id()));
        let target = root.join("overlay-prefs.json");
        fs::create_dir_all(&target).expect("create target directory");
        let sentinel = target.join("keep.txt");
        fs::write(&sentinel, "previous preferences").expect("create sentinel");

        let error = save_overlay_prefs_at_path(&target, &OverlayPrefs::default())
            .expect_err("a file cannot replace a directory");
        assert!(error.starts_with("overlay_prefs_replace_failed:"));
        assert_eq!(
            fs::read_to_string(&sentinel).expect("sentinel should remain"),
            "previous preferences"
        );
        assert_eq!(
            fs::read_dir(&root)
                .expect("target parent should remain")
                .count(),
            1,
            "temporary file should be removed after failure"
        );
        fs::remove_dir_all(root).expect("remove test directory");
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
    fn configured_zoom_survives_hidden_game_window_but_respects_map_privacy() {
        let mut prefs = OverlayPrefs::default();
        assert_eq!(effective_overlay_visibility(&prefs, false), (false, false));
        assert!(map_zoom_enabled(&prefs));
        prefs.broadcast_cloak = true;
        assert!(!map_zoom_enabled(&prefs));
        prefs.broadcast_cloak = false;
        prefs.map = false;
        assert!(!map_zoom_enabled(&prefs));
        prefs.map = true;
        prefs.visible = false;
        assert!(!map_zoom_enabled(&prefs));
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

        let cloaked = OverlayPrefs {
            visible: true,
            map: true,
            broadcast_cloak: true,
            ..OverlayPrefs::default()
        };
        assert_eq!(effective_overlay_visibility(&cloaked, true), (true, false));
        assert_eq!(
            effective_overlay_visibility(&cloaked, false),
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
