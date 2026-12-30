use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::security::is_companion_origin;
use crate::tray::TrayState;

pub const TARGET_GAME_PROCESS: &str = "TheIsleClient-Win64-Shipping.exe";
pub const POLL_INTERVAL: Duration = Duration::from_millis(10);
const PT_CARRY_ACTION_EVENT: &str = "pt-carry-action";

pub const SUPPORTED_PTT_KEYS: &[&str] = &[
    "A",
    "B",
    "C",
    "D",
    "E",
    "F",
    "G",
    "H",
    "I",
    "J",
    "K",
    "L",
    "M",
    "N",
    "O",
    "P",
    "Q",
    "R",
    "S",
    "T",
    "U",
    "V",
    "W",
    "X",
    "Y",
    "Z",
    "0",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
    "Mouse4",
    "Mouse5",
    "Tab",
    "CapsLock",
    "Space",
    "LeftShift",
    "RightShift",
    "LeftCtrl",
    "RightCtrl",
    "LeftAlt",
    "RightAlt",
    "Semicolon",
    "Equal",
    "Comma",
    "Minus",
    "NumpadAdd",
    "NumpadSubtract",
    "Period",
    "Slash",
    "Backquote",
    "BracketLeft",
    "Backslash",
    "BracketRight",
    "Quote",
];

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PttConfig {
    pub armed: bool,
    pub key: String,
    // The site supplies the default (B) after checking existing account bindings.
    // Older sites omit this field and must not start polling an extra key.
    pub whisper_key: Option<String>,
    #[serde(default)]
    pub game_only: bool,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct PttEventPayload {
    pub pressed: bool,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum EncounterHotkeyKind {
    Forensics,
    CallMatch,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct EncounterHotkeyPayload {
    pub kind: EncounterHotkeyKind,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PtCarryActionPayload {
    pub request_id: String,
    pub captured_at_ms: u64,
    pub action: PtCarryAction,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PtCarryAction {
    Pickup,
    Drop,
    Toggle,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PickupBodyHotkeyStatus {
    pub enabled: bool,
    pub configured: bool,
    pub game_focused: bool,
    pub armed: bool,
    pub captured_count: u64,
    pub emitted_count: u64,
    pub last_error: &'static str,
}

impl Default for PickupBodyHotkeyStatus {
    fn default() -> Self {
        Self {
            enabled: false,
            configured: false,
            game_focused: false,
            armed: false,
            captured_count: 0,
            emitted_count: 0,
            last_error: "none",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PttTransition {
    Pressed,
    Released,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PttCombo {
    pub modifiers: Vec<u16>,
    pub key_vk: u16,
}

fn modifier_to_vk(token: &str) -> Option<u16> {
    match token {
        "Ctrl" => Some(0x11),       // VK_CONTROL
        "Shift" => Some(0x10),      // VK_SHIFT
        "Alt" => Some(0x12),        // VK_MENU
        "LeftCtrl" => Some(0xA2),   // VK_LCONTROL
        "RightCtrl" => Some(0xA3),  // VK_RCONTROL
        "LeftShift" => Some(0xA0),  // VK_LSHIFT
        "RightShift" => Some(0xA1), // VK_RSHIFT
        "LeftAlt" => Some(0xA4),    // VK_LMENU
        "RightAlt" => Some(0xA5),   // VK_RMENU
        _ => None,
    }
}

pub fn key_to_vk(key: &str) -> Option<u16> {
    if key.len() == 1 {
        let byte = key.as_bytes()[0];
        if byte.is_ascii_uppercase() || byte.is_ascii_digit() {
            return Some(byte as u16);
        }
        return None;
    }
    if let Some(num) = key.strip_prefix('F') {
        if let Ok(index) = num.parse::<u16>() {
            if (1..=12).contains(&index) {
                return Some(0x70 + index - 1);
            }
        }
        return None;
    }
    match key {
        "Mouse4" => Some(0x05),     // VK_XBUTTON1
        "Mouse5" => Some(0x06),     // VK_XBUTTON2
        "Tab" => Some(0x09),        // VK_TAB
        "CapsLock" => Some(0x14),   // VK_CAPITAL
        "Space" => Some(0x20),      // VK_SPACE
        "LeftShift" => Some(0xA0),  // VK_LSHIFT
        "RightShift" => Some(0xA1), // VK_RSHIFT
        "LeftCtrl" => Some(0xA2),   // VK_LCONTROL
        "RightCtrl" => Some(0xA3),  // VK_RCONTROL
        "LeftAlt" => Some(0xA4),    // VK_LMENU
        "RightAlt" => Some(0xA5),   // VK_RMENU
        "Semicolon" => Some(0xBA),
        "Equal" => Some(0xBB),
        "Comma" => Some(0xBC),
        "Minus" => Some(0xBD),
        "NumpadAdd" => Some(0x6B),
        "NumpadSubtract" => Some(0x6D),
        "Period" => Some(0xBE),
        "Slash" => Some(0xBF),
        "Backquote" => Some(0xC0),
        "BracketLeft" => Some(0xDB),
        "Backslash" => Some(0xDC),
        "BracketRight" => Some(0xDD),
        "Quote" => Some(0xDE),
        _ => None,
    }
}

pub fn parse_ptt_combo(key: &str) -> Option<PttCombo> {
    if key.is_empty() {
        return None;
    }
    let parts: Vec<&str> = key.split('+').collect();
    let (&last, prefix) = parts.split_last()?;
    let key_vk = key_to_vk(last)?;
    let mut modifiers = Vec::with_capacity(prefix.len());
    for &mod_tok in prefix {
        let vk = modifier_to_vk(mod_tok)?;
        if modifiers.contains(&vk) {
            return None;
        }
        modifiers.push(vk);
    }
    Some(PttCombo { modifiers, key_vk })
}

pub fn is_target_process_path(path: &str) -> bool {
    let filename = path.rsplit(['\\', '/']).next().unwrap_or("");
    filename.eq_ignore_ascii_case(TARGET_GAME_PROCESS)
}

#[derive(Debug, Default)]
pub struct PttState {
    armed: bool,
    combo: Option<PttCombo>,
    game_only: bool,
    pressed: bool,
    awaiting_release_before_arm: bool,
}

impl PttState {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_armed(&self) -> bool {
        self.armed && self.combo.is_some()
    }

    pub fn current_combo(&self) -> Option<PttCombo> {
        if self.armed {
            self.combo.clone()
        } else {
            None
        }
    }

    pub fn game_only(&self) -> bool {
        self.game_only
    }

    pub fn configure(&mut self, armed: bool, key: &str, game_only: bool) -> Option<PttTransition> {
        let next_combo = parse_ptt_combo(key);
        let next_armed = armed && next_combo.is_some();

        if !next_armed {
            let transition = if self.pressed {
                Some(PttTransition::Released)
            } else {
                None
            };
            self.armed = false;
            self.combo = next_combo;
            self.game_only = game_only;
            self.pressed = false;
            self.awaiting_release_before_arm = false;
            return transition;
        }

        let binding_changed = !self.armed || self.combo != next_combo;
        let transition = if binding_changed && self.pressed {
            self.pressed = false;
            Some(PttTransition::Released)
        } else {
            None
        };

        if binding_changed {
            // Require observing the key released at least once after arming or
            // rebinding so holding the arm button / binding key cannot latch mic on.
            self.awaiting_release_before_arm = true;
        }

        self.armed = true;
        self.combo = next_combo;
        self.game_only = game_only;
        transition
    }

    pub fn poll(&mut self, key_down: bool, game_focused: bool) -> Option<PttTransition> {
        if !self.is_armed() {
            if self.pressed {
                self.pressed = false;
                return Some(PttTransition::Released);
            }
            return None;
        }

        if self.awaiting_release_before_arm {
            if !key_down {
                self.awaiting_release_before_arm = false;
            }
            return None;
        }

        let active = key_down && (!self.game_only || game_focused);
        if active && !self.pressed {
            self.pressed = true;
            Some(PttTransition::Pressed)
        } else if !active && self.pressed {
            self.pressed = false;
            Some(PttTransition::Released)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomDirection {
    In,
    Out,
}

#[derive(Debug, Default)]
pub struct MapZoomState {
    active: bool,
    zoom_in: Option<PttCombo>,
    zoom_out: Option<PttCombo>,
    in_down: bool,
    out_down: bool,
    awaiting_release: bool,
}

impl MapZoomState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_active(&self) -> bool {
        self.active && (self.zoom_in.is_some() || self.zoom_out.is_some())
    }

    pub fn current_combos(&self) -> (Option<PttCombo>, Option<PttCombo>) {
        if self.active {
            (self.zoom_in.clone(), self.zoom_out.clone())
        } else {
            (None, None)
        }
    }

    pub fn configure_zoom(&mut self, active: bool, zoom_in_key: &str, zoom_out_key: &str) {
        let next_in = parse_ptt_combo(zoom_in_key);
        let next_out = parse_ptt_combo(zoom_out_key);
        let next_active = active && (next_in.is_some() || next_out.is_some());
        if !next_active {
            self.active = false;
            self.zoom_in = next_in;
            self.zoom_out = next_out;
            self.in_down = false;
            self.out_down = false;
            self.awaiting_release = false;
            return;
        }
        let changed = !self.active || self.zoom_in != next_in || self.zoom_out != next_out;
        if changed {
            self.awaiting_release = true;
            self.in_down = false;
            self.out_down = false;
        }
        self.active = true;
        self.zoom_in = next_in;
        self.zoom_out = next_out;
    }

    pub fn poll_zoom(
        &mut self,
        in_down: bool,
        out_down: bool,
        game_focused: bool,
    ) -> Option<ZoomDirection> {
        if !self.is_active() {
            self.in_down = false;
            self.out_down = false;
            return None;
        }
        if !game_focused {
            self.awaiting_release = true;
            return None;
        }
        let prev_in = self.in_down;
        let prev_out = self.out_down;
        self.in_down = in_down;
        self.out_down = out_down;
        // Seed each edge independently so a held key cannot block its peer.
        if std::mem::take(&mut self.awaiting_release) {
            return None;
        }
        if in_down && !prev_in {
            return Some(ZoomDirection::In);
        }
        if out_down && !prev_out {
            return Some(ZoomDirection::Out);
        }
        None
    }
}

#[derive(Debug, Default)]
pub struct EncounterHotkeyState {
    forensics: Option<PttCombo>,
    call_match: Option<PttCombo>,
    forensics_primary_down: bool,
    call_match_primary_down: bool,
    awaiting_release: bool,
}

#[derive(Debug, Default)]
pub struct GameHotkeyState {
    combo: Option<PttCombo>,
    primary_down: bool,
    awaiting_release: bool,
}

impl GameHotkeyState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn configure(&mut self, key: Option<&str>) {
        let next = key.and_then(parse_ptt_combo);
        if self.combo != next {
            self.combo = next;
            self.primary_down = false;
            self.awaiting_release = self.combo.is_some();
        }
    }

    pub fn current_combo(&self) -> Option<PttCombo> {
        self.combo.clone()
    }

    pub fn is_active(&self) -> bool {
        self.combo.is_some()
    }

    pub fn is_armed(&self) -> bool {
        self.combo.is_some() && !self.awaiting_release
    }

    pub fn poll(&mut self, primary_down: bool, combo_down: bool, game_focused: bool) -> bool {
        if self.combo.is_none() {
            self.primary_down = false;
            self.awaiting_release = false;
            return false;
        }
        if !game_focused {
            self.primary_down = false;
            self.awaiting_release = true;
            return false;
        }
        if self.awaiting_release {
            if !primary_down {
                self.awaiting_release = false;
                self.primary_down = false;
            }
            return false;
        }
        let triggered = combo_down && primary_down && !self.primary_down;
        self.primary_down = primary_down;
        triggered
    }
}

impl EncounterHotkeyState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn configure(
        &mut self,
        forensics_active: bool,
        call_match_active: bool,
        forensics_key: &str,
        call_match_key: &str,
    ) {
        let next_forensics = forensics_active
            .then(|| parse_ptt_combo(forensics_key))
            .flatten();
        let next_call_match = call_match_active
            .then(|| parse_ptt_combo(call_match_key))
            .flatten();
        let changed = self.forensics != next_forensics || self.call_match != next_call_match;

        if changed {
            self.awaiting_release = true;
            self.forensics_primary_down = false;
            self.call_match_primary_down = false;
        }
        self.forensics = next_forensics;
        self.call_match = next_call_match;
    }

    pub fn is_active(&self) -> bool {
        self.forensics.is_some() || self.call_match.is_some()
    }

    pub fn current_combos(&self) -> (Option<PttCombo>, Option<PttCombo>) {
        if self.is_active() {
            (self.forensics.clone(), self.call_match.clone())
        } else {
            (None, None)
        }
    }

    pub fn poll(
        &mut self,
        forensics_primary_down: bool,
        call_match_primary_down: bool,
        forensics_down: bool,
        call_match_down: bool,
        game_focused: bool,
    ) -> Vec<EncounterHotkeyKind> {
        if !self.is_active() {
            self.forensics_primary_down = false;
            self.call_match_primary_down = false;
            return Vec::new();
        }

        if !game_focused {
            self.awaiting_release = true;
            self.forensics_primary_down = false;
            self.call_match_primary_down = false;
            return Vec::new();
        }

        if std::mem::take(&mut self.awaiting_release) {
            self.forensics_primary_down = forensics_primary_down;
            self.call_match_primary_down = call_match_primary_down;
            return Vec::new();
        }

        let mut triggered = Vec::new();
        if forensics_down && forensics_primary_down && !self.forensics_primary_down {
            triggered.push(EncounterHotkeyKind::Forensics);
        }
        if call_match_down && call_match_primary_down && !self.call_match_primary_down {
            triggered.push(EncounterHotkeyKind::CallMatch);
        }
        self.forensics_primary_down = forensics_primary_down;
        self.call_match_primary_down = call_match_primary_down;
        triggered
    }
}

pub struct PttController {
    inner: Arc<(Mutex<PttShared>, Condvar)>,
}

#[derive(Default)]
struct ReportHotkeys {
    target: Option<&'static str>,
    keys: [GameHotkeyState; 2],
}

impl ReportHotkeys {
    fn set_connected(&mut self, label: &'static str, connected: bool) {
        if !connected && self.target != Some(label) {
            return;
        }
        let next = connected.then_some(label);
        if self.target == next {
            return;
        }
        self.target = next;
        self.keys = Default::default();
        for (key, binding) in self.keys.iter_mut().zip(["F9", "Shift+R"]) {
            key.configure(connected.then_some(binding));
        }
    }

    fn poll(&mut self, focused: bool, samples: [(bool, bool); 2], conflicts: [bool; 2]) -> bool {
        let mut send = false;
        for (i, key) in self.keys.iter_mut().enumerate() {
            let (primary, exact) = samples[i];
            send |= key.poll(primary, exact, focused) && !conflicts[i];
        }
        send
    }
}

struct PttShared {
    report: ReportHotkeys,
    voice: VoiceHotkeys,
    zoom: MapZoomState,
    encounter: EncounterHotkeyState,
    pickup_body: GameHotkeyState,
    drop_body: GameHotkeyState,
    pickup_body_game_focused: bool,
    pickup_body_captured_count: u64,
    pickup_body_emitted_count: u64,
    pickup_body_last_error: &'static str,
    stopped: bool,
}

impl PttController {
    pub fn spawn(app: AppHandle) -> Self {
        let inner = Arc::new((
            Mutex::new(PttShared {
                report: ReportHotkeys::default(),
                voice: VoiceHotkeys::default(),
                zoom: MapZoomState::new(),
                encounter: EncounterHotkeyState::new(),
                pickup_body: GameHotkeyState::new(),
                drop_body: GameHotkeyState::new(),
                pickup_body_game_focused: false,
                pickup_body_captured_count: 0,
                pickup_body_emitted_count: 0,
                pickup_body_last_error: "none",
                stopped: false,
            }),
            Condvar::new(),
        ));
        let worker_inner = Arc::clone(&inner);
        std::thread::Builder::new()
            .name("fated-ptt-watcher".to_string())
            .spawn(move || watcher_loop(app, worker_inner))
            .expect("failed to spawn PTT watcher thread");
        Self { inner }
    }

    pub fn configure(&self, app: &AppHandle, config: PttConfig) -> Result<(), &'static str> {
        let transitions = {
            let (lock, cvar) = &*self.inner;
            let mut shared = lock.lock().expect("PTT state mutex poisoned");
            let pickup_combo = shared.pickup_body.current_combo();
            let transitions = shared.voice.configure(pickup_combo.as_ref(), &config)?;
            cvar.notify_all();
            transitions
        };
        emit_voice_transitions(app, transitions);
        Ok(())
    }

    pub fn set_report_connected(&self, label: &str, connected: bool) {
        let label = match label {
            "main" => "main",
            "voice-popout" => "voice-popout",
            _ => return,
        };
        let (lock, cvar) = &*self.inner;
        if let Ok(mut shared) = lock.lock() {
            shared
                .report
                .set_connected(label, connected && cfg!(windows));
            cvar.notify_all();
        }
    }

    pub fn disarm(&self, app: &AppHandle) {
        self.set_report_connected("main", false);
        let _ = self.configure(
            app,
            PttConfig {
                armed: false,
                key: String::new(),
                whisper_key: None,
                game_only: false,
            },
        );
    }

    pub fn configure_zoom(&self, active: bool, zoom_in_key: &str, zoom_out_key: &str) {
        let (lock, cvar) = &*self.inner;
        if let Ok(mut shared) = lock.lock() {
            shared
                .zoom
                .configure_zoom(active, zoom_in_key, zoom_out_key);
            cvar.notify_all();
        }
    }

    pub fn configure_encounter_hotkeys(
        &self,
        forensics_active: bool,
        call_match_active: bool,
        forensics_key: &str,
        call_match_key: &str,
    ) {
        let (lock, cvar) = &*self.inner;
        if let Ok(mut shared) = lock.lock() {
            shared.encounter.configure(
                forensics_active,
                call_match_active,
                forensics_key,
                call_match_key,
            );
            cvar.notify_all();
        }
    }

    pub fn configure_pickup_body_hotkey(&self, key: Option<&str>) -> Result<(), &'static str> {
        let (lock, cvar) = &*self.inner;
        let mut shared = lock.lock().map_err(|_| "ptt_state_unavailable")?;
        let effective_key = effective_pickup_body_key(key, cfg!(windows));
        let voice_combos = shared.voice.combos();
        let shared = &mut *shared;
        configure_pickup_body_state(
            &mut shared.pickup_body,
            &mut shared.drop_body,
            &voice_combos,
            effective_key,
        )?;
        if !shared.pickup_body.is_active() {
            shared.pickup_body_game_focused = false;
        }
        cvar.notify_all();
        Ok(())
    }

    pub fn validate_pickup_body_hotkey(&self, key: Option<&str>) -> Result<(), &'static str> {
        if !cfg!(windows) {
            return Ok(());
        }
        let Some(pickup_combo) = key.and_then(parse_ptt_combo) else {
            return Ok(());
        };
        let (lock, _) = &*self.inner;
        let shared = lock.lock().map_err(|_| "ptt_state_unavailable")?;
        if pickup_conflicts(&pickup_combo, &shared.voice.combos()) {
            return Err("pickup_body_hotkey_conflict");
        }
        Ok(())
    }

    pub fn pickup_body_status(&self) -> PickupBodyHotkeyStatus {
        let (lock, _) = &*self.inner;
        let Ok(shared) = lock.lock() else {
            return PickupBodyHotkeyStatus {
                enabled: cfg!(windows),
                last_error: "status_unavailable",
                ..PickupBodyHotkeyStatus::default()
            };
        };
        let configured = shared.pickup_body.is_active();
        PickupBodyHotkeyStatus {
            enabled: cfg!(windows) && configured,
            configured,
            game_focused: shared.pickup_body_game_focused,
            armed: shared.pickup_body.is_armed(),
            captured_count: shared.pickup_body_captured_count,
            emitted_count: shared.pickup_body_emitted_count,
            last_error: shared.pickup_body_last_error,
        }
    }

    pub fn stop(&self) {
        let (lock, cvar) = &*self.inner;
        if let Ok(mut shared) = lock.lock() {
            shared.stopped = true;
            cvar.notify_all();
        }
    }
}

impl Drop for PttController {
    fn drop(&mut self) {
        self.stop();
    }
}

fn voice_events(
    [talk, whisper]: [Option<PttTransition>; 2],
) -> impl Iterator<Item = (&'static str, PttEventPayload)> {
    // For simultaneous holds, start whisper first and release it last. The site
    // can prioritize whisper without a momentary full-volume transmission.
    let mut events = [("desktop-ptt", talk), ("desktop-whisper", whisper)];
    if whisper == Some(PttTransition::Pressed) {
        events.reverse();
    }
    events.into_iter().filter_map(|(event, transition)| {
        let pressed = transition? == PttTransition::Pressed;
        Some((event, PttEventPayload { pressed }))
    })
}

fn emit_voice_transitions(app: &AppHandle, transitions: [Option<PttTransition>; 2]) {
    for (event, payload) in voice_events(transitions) {
        let _ = app.emit(event, payload);
    }
}

fn emit_encounter_hotkey(app: &AppHandle, kind: EncounterHotkeyKind) {
    let Some(main) = app.get_webview_window("main") else {
        return;
    };
    let Ok(url) = main.url() else {
        return;
    };
    if !is_companion_origin(&url) {
        return;
    }
    let _ = app.emit_to("main", "encounter-hotkey", EncounterHotkeyPayload { kind });
}

fn emit_pt_carry_action(
    app: &AppHandle,
    payload: PtCarryActionPayload,
) -> Result<(), &'static str> {
    let Some(main) = app.get_webview_window("main") else {
        return Err("main_window_unavailable");
    };
    let Ok(url) = main.url() else {
        return Err("main_url_unavailable");
    };
    if !is_companion_origin(&url) {
        return Err("origin_blocked");
    }
    app.emit_to("main", PT_CARRY_ACTION_EVENT, payload)
        .map_err(|_| "dispatch_failed")
}

fn new_pt_carry_action_payload(action: PtCarryAction) -> PtCarryActionPayload {
    let captured_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64;
    PtCarryActionPayload {
        request_id: uuid::Uuid::new_v4().to_string(),
        captured_at_ms,
        action,
    }
}

fn is_combo_down(combo: &PttCombo, allow_numpad_alias: bool) -> bool {
    let mods_down = combo.modifiers.iter().all(|&m| is_vk_down(m));
    if !mods_down {
        return false;
    }
    if is_vk_down(combo.key_vk) {
        return true;
    }
    if allow_numpad_alias && combo.modifiers.is_empty() {
        if combo.key_vk == 0xBB && is_vk_down(0x6B) {
            return true;
        }
        if combo.key_vk == 0xBD && is_vk_down(0x6D) {
            return true;
        }
    }
    false
}

// Read the primary once. A short tap must not be split between two key reads.
fn sample_exact_key(
    combo: Option<&PttCombo>,
    game_focused: bool,
    is_down: impl Fn(u16) -> bool,
) -> (bool, bool) {
    let Some(combo) = combo.filter(|_| game_focused) else {
        return (false, false);
    };
    let primary = is_down(combo.key_vk);
    (
        primary,
        primary && encounter_modifiers_match_exactly_with(combo, is_down),
    )
}

fn modifiers_match_exactly_with(combo: &PttCombo, is_down: impl Fn(u16) -> bool) -> bool {
    const FAMILIES: [(u16, u16, u16); 3] = [
        (0x11, 0xA2, 0xA3), // Ctrl, LeftCtrl, RightCtrl
        (0x10, 0xA0, 0xA1), // Shift, LeftShift, RightShift
        (0x12, 0xA4, 0xA5), // Alt, LeftAlt, RightAlt
    ];

    FAMILIES.into_iter().all(|(generic, left, right)| {
        // A modifier used as the primary key is allowed to be down without
        // also being declared as a modifier in the combo.
        let key_is_left = combo.key_vk == left;
        let key_is_right = combo.key_vk == right;
        let key_is_generic = combo.key_vk == generic;
        let generic_requested = combo.modifiers.contains(&generic);
        let left_requested = combo.modifiers.contains(&left);
        let right_requested = combo.modifiers.contains(&right);
        let left_down = is_down(left) && (!key_is_left || left_requested);
        let right_down = is_down(right) && (!key_is_right || right_requested);

        if generic_requested {
            (left_down || right_down || is_down(generic))
                && (!left_requested || left_down)
                && (!right_requested || right_down)
        } else if left_requested || right_requested {
            left_down == left_requested && right_down == right_requested
        } else if key_is_generic {
            left_down || right_down || is_down(generic)
        } else {
            !left_down && !right_down
        }
    })
}

fn encounter_modifiers_match_exactly_with(combo: &PttCombo, is_down: impl Fn(u16) -> bool) -> bool {
    !is_down(0x5B) && !is_down(0x5C) && modifiers_match_exactly_with(combo, is_down)
}

pub(crate) fn exact_combos_overlap(left: &PttCombo, right: &PttCombo) -> bool {
    left.key_vk == right.key_vk
        && (0..64).any(|state| {
            let is_down = |vk| modifier_state_is_down(vk, state);
            encounter_modifiers_match_exactly_with(left, is_down)
                && encounter_modifiers_match_exactly_with(right, is_down)
        })
}

pub(crate) fn exact_combo_overlaps_zoom(
    exact: &PttCombo,
    zoom: &PttCombo,
    allow_numpad_alias: bool,
) -> bool {
    let same_primary = exact.key_vk == zoom.key_vk;
    let numpad_alias = allow_numpad_alias
        && zoom.modifiers.is_empty()
        && ((zoom.key_vk == 0xBB && exact.key_vk == 0x6B)
            || (zoom.key_vk == 0xBD && exact.key_vk == 0x6D));
    (same_primary || numpad_alias)
        && (0..64).any(|state| {
            let is_down = |vk| modifier_state_is_down(vk, state);
            encounter_modifiers_match_exactly_with(exact, is_down)
                && zoom.modifiers.iter().all(|&modifier| is_down(modifier))
        })
}

pub(crate) fn pickup_combo_overlaps_ptt(pickup: &PttCombo, ptt: &PttCombo) -> bool {
    pickup.key_vk == ptt.key_vk
        && (0..64).any(|state| {
            encounter_modifiers_match_exactly_with(pickup, |vk| modifier_state_is_down(vk, state))
                && ptt
                    .modifiers
                    .iter()
                    .all(|&modifier| modifier_state_is_down(modifier, state))
        })
}

// Both keys use the same arming and focus policy, but have independent edges
// and release guards so rebinding one cannot press or release the other.
#[derive(Default)]
struct VoiceHotkeys {
    talk: PttState,
    whisper: PttState,
}

impl VoiceHotkeys {
    fn combos(&self) -> [Option<PttCombo>; 2] {
        [self.talk.current_combo(), self.whisper.current_combo()]
    }

    fn configure(
        &mut self,
        pickup: Option<&PttCombo>,
        config: &PttConfig,
    ) -> Result<[Option<PttTransition>; 2], &'static str> {
        let whisper = config.whisper_key.as_deref().unwrap_or_default();
        if config.armed {
            let combos = [parse_ptt_combo(&config.key), parse_ptt_combo(whisper)];
            if combos[0].is_none() || (config.whisper_key.is_some() && combos[1].is_none()) {
                return Err("invalid_ptt_binding");
            }
            // Both bindings accept extra modifiers, so even Ctrl+B and Shift+B
            // would fire together on Ctrl+Shift+B.
            if let [Some(talk), Some(whisper)] = &combos {
                if talk.key_vk == whisper.key_vk {
                    return Err("ptt_hotkey_conflict");
                }
            }
            if pickup.is_some_and(|key| pickup_conflicts(key, &combos)) {
                return Err("pickup_body_hotkey_conflict");
            }
        }
        Ok([
            self.talk
                .configure(config.armed, &config.key, config.game_only),
            self.whisper
                .configure(config.armed, whisper, config.game_only),
        ])
    }

    fn poll(&mut self, [talk, whisper]: [bool; 2], focused: bool) -> [Option<PttTransition>; 2] {
        [
            self.talk.poll(talk, focused),
            self.whisper.poll(whisper, focused),
        ]
    }
}

fn pickup_conflicts(pickup: &PttCombo, voice_combos: &[Option<PttCombo>; 2]) -> bool {
    let drop_combo = parse_ptt_combo("G").expect("fixed drop binding should parse");
    (pickup.key_vk == drop_combo.key_vk && pickup != &drop_combo)
        || voice_combos.iter().flatten().any(|ptt| {
            pickup_combo_overlaps_ptt(pickup, ptt) || pickup_combo_overlaps_ptt(&drop_combo, ptt)
        })
}

fn configure_pickup_body_state(
    state: &mut GameHotkeyState,
    drop_state: &mut GameHotkeyState,
    voice_combos: &[Option<PttCombo>; 2],
    key: Option<&str>,
) -> Result<(), &'static str> {
    let next_combo = key.and_then(parse_ptt_combo);
    if key.is_some() && next_combo.is_none() {
        return Err("invalid_pickupBodyKey");
    }
    if next_combo
        .as_ref()
        .is_some_and(|key| pickup_conflicts(key, voice_combos))
    {
        return Err("pickup_body_hotkey_conflict");
    }
    state.configure(key);
    // One physical G press must have only one watcher and one request ID.
    drop_state.configure(key.filter(|key| *key != "G").map(|_| "G"));
    Ok(())
}

fn effective_pickup_body_key(key: Option<&str>, windows_supported: bool) -> Option<&str> {
    windows_supported.then_some(key).flatten()
}

fn modifier_state_is_down(vk: u16, state: u32) -> bool {
    match vk {
        0xA2 => state & (1 << 0) != 0,
        0xA3 => state & (1 << 1) != 0,
        0x11 => state & ((1 << 0) | (1 << 1)) != 0,
        0xA0 => state & (1 << 2) != 0,
        0xA1 => state & (1 << 3) != 0,
        0x10 => state & ((1 << 2) | (1 << 3)) != 0,
        0xA4 => state & (1 << 4) != 0,
        0xA5 => state & (1 << 5) != 0,
        0x12 => state & ((1 << 4) | (1 << 5)) != 0,
        _ => false,
    }
}

fn watcher_loop(app: AppHandle, inner: Arc<(Mutex<PttShared>, Condvar)>) {
    let (lock, cvar) = &*inner;
    let mut guard = lock.lock().expect("PTT state mutex poisoned");

    let mut foreground = ForegroundGame::default();
    while !guard.stopped {
        let report_target = guard.report.target;
        let report_combos = guard
            .report
            .keys
            .each_ref()
            .map(GameHotkeyState::current_combo);
        let voice_combos = guard.voice.combos();
        let voice_armed = voice_combos.iter().any(Option::is_some);
        let game_only = guard.voice.talk.game_only();
        let (zoom_in, zoom_out) = guard.zoom.current_combos();
        let (forensics, call_match) = guard.encounter.current_combos();
        let pickup_body = guard.pickup_body.current_combo();
        let drop_body = guard.drop_body.current_combo();
        if report_target.is_none()
            && !voice_armed
            && zoom_in.is_none()
            && zoom_out.is_none()
            && forensics.is_none()
            && call_match.is_none()
            && pickup_body.is_none()
            && drop_body.is_none()
        {
            foreground = ForegroundGame::default();
            guard = cvar.wait(guard).expect("PTT state mutex poisoned");
            continue;
        }
        drop(guard);

        let need_focus = report_target.is_some()
            || (voice_armed && game_only)
            || zoom_in.is_some()
            || zoom_out.is_some()
            || forensics.is_some()
            || call_match.is_some()
            || pickup_body.is_some()
            || drop_body.is_some();
        let game_focused = if need_focus {
            foreground.poll()
        } else {
            foreground = ForegroundGame::default();
            false
        };
        let voice_down = voice_combos
            .each_ref()
            .map(|key| key.as_ref().is_some_and(|c| is_combo_down(c, false)));
        let in_down = game_focused
            && zoom_in.as_ref().is_some_and(|c| {
                let alias = zoom_out.as_ref().is_none_or(|o| o.key_vk != 0x6B);
                is_combo_down(c, alias)
            });
        let out_down = game_focused
            && zoom_out.as_ref().is_some_and(|c| {
                let alias = zoom_in.as_ref().is_none_or(|i| i.key_vk != 0x6D);
                is_combo_down(c, alias)
            });
        let (forensics_primary_down, forensics_down) =
            sample_exact_key(forensics.as_ref(), game_focused, is_vk_down);
        let (call_match_primary_down, call_match_down) =
            sample_exact_key(call_match.as_ref(), game_focused, is_vk_down);
        let (pickup_body_primary_down, pickup_body_down) =
            sample_exact_key(pickup_body.as_ref(), game_focused, is_vk_down);
        let (drop_body_primary_down, drop_body_down) =
            sample_exact_key(drop_body.as_ref(), game_focused, is_vk_down);
        let report_samples = report_combos
            .each_ref()
            .map(|key| sample_exact_key(key.as_ref(), game_focused, is_vk_down));

        guard = lock.lock().expect("PTT state mutex poisoned");
        if guard.stopped {
            break;
        }
        // An existing game binding wins. Keep tracking the primary key through
        // a conflict so a modifier change cannot report a held key.
        let report_triggered = if report_target.is_some() && guard.report.target == report_target {
            let conflicts = std::array::from_fn(|i| {
                if !report_samples[i].1 {
                    return false;
                }
                let Some(key) = report_combos[i].as_ref() else {
                    return false;
                };
                voice_combos
                    .iter()
                    .flatten()
                    .any(|c| pickup_combo_overlaps_ptt(key, c))
                    || [&zoom_in, &zoom_out]
                        .into_iter()
                        .flatten()
                        .any(|c| exact_combo_overlaps_zoom(key, c, false))
                    || [&forensics, &call_match, &pickup_body, &drop_body]
                        .into_iter()
                        .flatten()
                        .any(|c| exact_combos_overlap(key, c))
            });
            guard.report.poll(game_focused, report_samples, conflicts)
        } else {
            false
        };
        let transitions = if voice_armed
            && guard.voice.combos() == voice_combos
            && guard.voice.talk.game_only() == game_only
        {
            guard.voice.poll(voice_down, game_focused)
        } else {
            [None, None]
        };
        let zoom_dir = if guard.zoom.current_combos() == (zoom_in, zoom_out) {
            guard.zoom.poll_zoom(in_down, out_down, game_focused)
        } else {
            None
        };
        let encounter_events = if guard.encounter.current_combos() == (forensics, call_match) {
            guard.encounter.poll(
                forensics_primary_down,
                call_match_primary_down,
                forensics_down,
                call_match_down,
                game_focused,
            )
        } else {
            Vec::new()
        };
        let pickup_body_triggered =
            if pickup_body.is_some() && guard.pickup_body.current_combo() == pickup_body {
                guard.pickup_body_game_focused = game_focused;
                guard
                    .pickup_body
                    .poll(pickup_body_primary_down, pickup_body_down, game_focused)
            } else {
                guard.pickup_body_game_focused = false;
                false
            };
        let drop_body_triggered =
            if drop_body.is_some() && guard.drop_body.current_combo() == drop_body {
                guard
                    .drop_body
                    .poll(drop_body_primary_down, drop_body_down, game_focused)
            } else {
                false
            };
        guard.pickup_body_captured_count = guard
            .pickup_body_captured_count
            .saturating_add(u64::from(pickup_body_triggered) + u64::from(drop_body_triggered));
        drop(guard);

        // Timestamp the press before any potentially blocking WebView calls.
        let pickup = pickup_body_triggered.then(|| {
            new_pt_carry_action_payload(if drop_body.is_none() {
                PtCarryAction::Toggle
            } else {
                PtCarryAction::Pickup
            })
        });
        let drop_action =
            drop_body_triggered.then(|| new_pt_carry_action_payload(PtCarryAction::Drop));
        emit_voice_transitions(&app, transitions);
        if let Some(dir) = zoom_dir {
            if let Some(tray) = app.try_state::<TrayState>() {
                tray.step_map_zoom(&app, matches!(dir, ZoomDirection::In));
            }
        }
        // WebView URL checks can block on the UI thread. Queue them in order
        // so a slow window cannot stall the next sample or a PTT release.
        let carrying = pickup.is_some() || drop_action.is_some();
        let report = report_target.filter(|_| report_triggered);
        if report.is_some() || carrying || !encounter_events.is_empty() {
            let handle = app.clone();
            let state = Arc::clone(&inner);
            let queued = app.run_on_main_thread(move || {
                if !is_the_isle_foreground() {
                    if carrying {
                        if let Ok(mut shared) = state.0.lock() {
                            shared.pickup_body_last_error = "focus_lost";
                        }
                    }
                    return;
                }
                if let Some(label) = report {
                    let joined = state
                        .0
                        .lock()
                        .is_ok_and(|shared| shared.report.target == Some(label));
                    if joined
                        && handle
                            .get_webview_window(label)
                            .and_then(|w| w.url().ok())
                            .is_some_and(|u| is_companion_origin(&u) && u.path() == "/voice")
                    {
                        let _ = handle.emit_to(label, "desktop-quick-report", ());
                    }
                }
                for kind in encounter_events {
                    emit_encounter_hotkey(&handle, kind);
                }
                for payload in [pickup, drop_action].into_iter().flatten() {
                    let emit_result = emit_pt_carry_action(&handle, payload);
                    if let Ok(mut shared) = state.0.lock() {
                        match emit_result {
                            Ok(()) => {
                                shared.pickup_body_emitted_count =
                                    shared.pickup_body_emitted_count.saturating_add(1);
                                shared.pickup_body_last_error = "none";
                            }
                            Err(error) => shared.pickup_body_last_error = error,
                        }
                    }
                }
            });
            if carrying && queued.is_err() {
                if let Ok(mut shared) = lock.lock() {
                    shared.pickup_body_last_error = "dispatch_failed";
                }
            }
        }
        guard = lock.lock().expect("PTT state mutex poisoned");
        if guard.stopped {
            break;
        }
        let ptt_armed = guard.voice.talk.is_armed() || guard.voice.whisper.is_armed();
        let report_active = guard.report.target.is_some();
        let zoom_active = guard.zoom.is_active();
        let encounter_active = guard.encounter.is_active();
        let pickup_body_active = guard.pickup_body.is_active();
        let drop_body_active = guard.drop_body.is_active();
        if report_active
            || ptt_armed
            || zoom_active
            || encounter_active
            || pickup_body_active
            || drop_body_active
        {
            let (next_guard, _) = cvar
                .wait_timeout(guard, POLL_INTERVAL)
                .expect("PTT state mutex poisoned");
            guard = next_guard;
        }
    }
}

#[cfg(windows)]
fn is_vk_down(vk: u16) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // High bit indicates the key is currently down.
    let state = unsafe { GetAsyncKeyState(vk as i32) };
    (state as u16 & 0x8000) != 0
}

#[cfg(not(windows))]
fn is_vk_down(_vk: u16) -> bool {
    false
}

// Only the hotkey watcher keeps a handle across samples. The overlay watcher
// and one-off callers can independently check focus without sharing a lock.
#[derive(Default)]
struct ForegroundGame {
    #[cfg(windows)]
    current: Option<ForegroundProcess>,
}

#[cfg(windows)]
struct ForegroundProcess {
    window: usize,
    pid: u32,
    handle: std::os::windows::io::OwnedHandle,
    is_game: bool,
}

#[cfg(windows)]
impl ForegroundProcess {
    fn open(window: usize, pid: u32) -> Option<Self> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
        };

        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if raw.is_null() {
            return None;
        }
        // SAFETY: OpenProcess returned a new, non-null handle owned by this sample.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        if unsafe {
            QueryFullProcessImageNameW(handle.as_raw_handle(), 0, buf.as_mut_ptr(), &mut len)
        } == 0
        {
            return None;
        }
        Some(Self {
            window,
            pid,
            handle,
            is_game: is_target_process_path(&String::from_utf16_lossy(&buf[..len as usize])),
        })
    }

    fn is_running(&self) -> bool {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::STILL_ACTIVE;
        use windows_sys::Win32::System::Threading::GetExitCodeProcess;

        let mut code = 0;
        unsafe {
            GetExitCodeProcess(self.handle.as_raw_handle(), &mut code) != 0
                && code == STILL_ACTIVE as u32
        }
    }
}

impl ForegroundGame {
    #[cfg(windows)]
    fn poll(&mut self) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId,
        };

        let hwnd = unsafe { GetForegroundWindow() };
        let mut pid = 0;
        if !hwnd.is_null() {
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        }
        self.sample(hwnd as usize, pid, ForegroundProcess::open)
    }

    #[cfg(windows)]
    fn sample(
        &mut self,
        window: usize,
        pid: u32,
        open: impl FnOnce(usize, u32) -> Option<ForegroundProcess>,
    ) -> bool {
        if window == 0 || pid == 0 {
            self.current = None;
            return false;
        }
        if let Some(process) = &self.current {
            if process.window == window && process.pid == pid && process.is_running() {
                return process.is_game;
            }
        }
        self.current = open(window, pid);
        self.current.as_ref().is_some_and(|process| process.is_game)
    }

    #[cfg(not(windows))]
    fn poll(&mut self) -> bool {
        false
    }
}

pub(crate) fn is_the_isle_foreground() -> bool {
    ForegroundGame::default().poll()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modifiers_match_keys(combo: &PttCombo, keys: &[u16]) -> bool {
        modifiers_match_exactly_with(combo, |vk| keys.contains(&vk))
    }

    #[test]
    fn maps_all_supported_keys_to_expected_virtual_keys() {
        assert_eq!(key_to_vk("A"), Some(0x41));
        assert_eq!(key_to_vk("V"), Some(0x56));
        assert_eq!(key_to_vk("Z"), Some(0x5A));
        assert_eq!(key_to_vk("0"), Some(0x30));
        assert_eq!(key_to_vk("9"), Some(0x39));
        assert_eq!(key_to_vk("F1"), Some(0x70));
        assert_eq!(key_to_vk("F12"), Some(0x7B));
        assert_eq!(key_to_vk("Mouse4"), Some(0x05));
        assert_eq!(key_to_vk("Mouse5"), Some(0x06));
        assert_eq!(key_to_vk("CapsLock"), Some(0x14));
        assert_eq!(key_to_vk("LeftAlt"), Some(0xA4));
        assert_eq!(key_to_vk("RightCtrl"), Some(0xA3));

        assert_eq!(key_to_vk("Space"), Some(0x20));
        assert_eq!(
            parse_ptt_combo("Ctrl+Shift+V"),
            Some(PttCombo {
                modifiers: vec![0x11, 0x10],
                key_vk: 0x56
            })
        );
        assert_eq!(
            parse_ptt_combo("Shift+Mouse4"),
            Some(PttCombo {
                modifiers: vec![0x10],
                key_vk: 0x05
            })
        );
        assert_eq!(parse_ptt_combo("Shift+Shift+V"), None);

        for unsupported in ["", "a", "F0", "F13", "Enter", "Mouse1", "Shift"] {
            assert_eq!(
                key_to_vk(unsupported),
                None,
                "unexpected VK for {unsupported}"
            );
        }
        for key in SUPPORTED_PTT_KEYS {
            assert!(key_to_vk(key).is_some(), "missing VK for {key}");
        }
        for key in [
            "Space",
            "Tab",
            "LeftCtrl",
            "RightCtrl",
            "LeftShift",
            "RightShift",
            "LeftAlt",
            "RightAlt",
            "Semicolon",
            "Equal",
            "Comma",
            "Minus",
            "NumpadAdd",
            "NumpadSubtract",
            "Period",
            "Slash",
            "Backquote",
            "BracketLeft",
            "Backslash",
            "BracketRight",
            "Quote",
        ] {
            assert!(
                SUPPORTED_PTT_KEYS.contains(&key),
                "desktop info omitted parser-supported key {key}"
            );
        }
    }

    #[test]
    fn arm_while_held_guard_requires_release_before_pressing() {
        let mut ptt = PttState::new();
        assert_eq!(ptt.configure(true, "V", false), None);

        // Key was already down when armed: must stay unpressed until released.
        assert_eq!(ptt.poll(true, true), None);
        assert_eq!(ptt.poll(true, true), None);

        // Key is released: clears guard without emitting Released since never pressed.
        assert_eq!(ptt.poll(false, true), None);

        // Next press emits Pressed, release emits Released.
        assert_eq!(ptt.poll(true, true), Some(PttTransition::Pressed));
        assert_eq!(ptt.poll(true, true), None);
        assert_eq!(ptt.poll(false, true), Some(PttTransition::Released));
        assert_eq!(ptt.poll(false, true), None);
    }

    #[test]
    fn unarming_or_rebinding_while_pressed_releases_cleanly() {
        let mut ptt = PttState::new();
        ptt.configure(true, "V", false);
        assert_eq!(ptt.poll(false, true), None);
        assert_eq!(ptt.poll(true, true), Some(PttTransition::Pressed));

        // Rebinding while pressed must emit Released and re-arm the held guard.
        assert_eq!(
            ptt.configure(true, "Mouse4", false),
            Some(PttTransition::Released)
        );
        assert_eq!(ptt.poll(true, true), None);
        assert_eq!(ptt.poll(false, true), None);
        assert_eq!(ptt.poll(true, true), Some(PttTransition::Pressed));

        // Disarming while pressed must emit Released.
        assert_eq!(
            ptt.configure(false, "Mouse4", false),
            Some(PttTransition::Released)
        );
        assert!(!ptt.is_armed());
    }

    #[test]
    fn game_only_gate_requires_the_isle_foreground_and_releases_on_alt_tab() {
        let mut ptt = PttState::new();
        ptt.configure(true, "F5", true);
        assert_eq!(ptt.poll(false, false), None);

        // Key pressed while another app is focused: stays silent.
        assert_eq!(ptt.poll(true, false), None);

        // Focus moves to The Isle: activates.
        assert_eq!(ptt.poll(true, true), Some(PttTransition::Pressed));

        // Alt-tab away while still holding: immediately releases.
        assert_eq!(ptt.poll(true, false), Some(PttTransition::Released));

        // Toggling game_only while already armed preserves release state.
        assert_eq!(ptt.configure(true, "F5", false), None);
        assert_eq!(ptt.poll(true, false), Some(PttTransition::Pressed));
    }

    #[test]
    fn whisper_is_opt_in_for_older_sites_and_rebinding_waits_for_release() {
        use PttTransition::{Pressed, Released};
        let mut voice = VoiceHotkeys::default();
        let legacy = serde_json::from_str::<PttConfig>(r#"{"armed":true,"key":"B"}"#).unwrap();
        voice.configure(None, &legacy).unwrap();
        assert_eq!(voice.combos(), [parse_ptt_combo("B"), None]);
        let mut config = serde_json::from_str::<PttConfig>(
            r#"{"armed":true,"key":"V","whisperKey":"B","gameOnly":true}"#,
        )
        .unwrap();
        voice.configure(None, &config).unwrap();
        assert_eq!(voice.combos(), [parse_ptt_combo("V"), parse_ptt_combo("B")]);
        assert_eq!(voice.poll([false, true], true), [None, None]);
        voice.poll([false, false], true);
        assert_eq!(voice.poll([false, true], false), [None, None]);
        assert_eq!(voice.poll([false, true], true), [None, Some(Pressed)]);
        assert_eq!(voice.poll([false, true], true), [None, None]);
        assert_eq!(voice.poll([false, true], false), [None, Some(Released)]);
        assert_eq!(
            voice.poll([true, true], true),
            [Some(Pressed), Some(Pressed)]
        );
        config.whisper_key = Some("Shift+Mouse4".into());
        assert_eq!(voice.configure(None, &config), Ok([None, Some(Released)]));
        assert_eq!(voice.combos()[1], parse_ptt_combo("Shift+Mouse4"));
        assert_eq!(voice.poll([true, true], true), [None, None]);
        assert_eq!(voice.poll([true, false], true), [None, None]);
        assert_eq!(voice.poll([true, true], true), [None, Some(Pressed)]);
        assert_eq!(voice.poll([false, true], true), [Some(Released), None]);
        assert_eq!(voice.poll([false, false], true), [None, Some(Released)]);
        voice.poll([true, true], true);
        config.armed = false;
        assert_eq!(
            voice.configure(None, &config),
            Ok([Some(Released), Some(Released)])
        );
        assert_eq!(voice.combos(), [None, None]);
        assert_eq!(voice.poll([true, true], true), [None, None]);
    }

    #[test]
    fn whisper_event_precedes_a_simultaneous_press_and_follows_a_simultaneous_release() {
        use PttTransition::{Pressed, Released};
        let events = |edges| {
            voice_events(edges)
                .map(|(name, payload)| (name, payload.pressed))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            events([Some(Pressed); 2]),
            [("desktop-whisper", true), ("desktop-ptt", true)]
        );
        assert_eq!(
            events([Some(Released); 2]),
            [("desktop-ptt", false), ("desktop-whisper", false)]
        );
        assert_eq!(events([None, Some(Released)]), [("desktop-whisper", false)]);
        assert_eq!(events([Some(Pressed), None]), [("desktop-ptt", true)]);
    }

    #[test]
    fn whisper_conflicts_preserve_both_previous_bindings() {
        let mut voice = VoiceHotkeys::default();
        let mut config = PttConfig {
            armed: true,
            key: "V".into(),
            whisper_key: Some("B".into()),
            game_only: false,
        };
        voice.configure(None, &config).unwrap();
        let initial = voice.combos();
        let pickup = parse_ptt_combo("Ctrl+Q");
        config.key = "Ctrl+V".into();
        for (whisper, error) in [
            ("Shift+V", "ptt_hotkey_conflict"),
            ("Q", "pickup_body_hotkey_conflict"),
            ("G", "pickup_body_hotkey_conflict"),
            ("Invalid", "invalid_ptt_binding"),
        ] {
            config.whisper_key = Some(whisper.into());
            assert_eq!(voice.configure(pickup.as_ref(), &config), Err(error));
            assert_eq!(voice.combos(), initial);
        }
        assert!(pickup_conflicts(
            &parse_ptt_combo("Shift+B").unwrap(),
            &initial
        ));
        config.whisper_key = None;
        voice.configure(None, &config).unwrap();
        assert_eq!(voice.combos(), [parse_ptt_combo("Ctrl+V"), None]);
    }

    #[test]
    fn matches_the_isle_executable_name_case_insensitively() {
        assert!(is_target_process_path(
            r"C:\Program Files (x86)\Steam\steamapps\common\The Isle\TheIsle\Binaries\Win64\TheIsleClient-Win64-Shipping.exe"
        ));
        assert!(is_target_process_path("theisleclient-win64-shipping.exe"));
        assert!(!is_target_process_path(r"C:\Windows\notepad.exe"));
        assert!(!is_target_process_path(""));
    }

    #[test]
    fn map_zoom_state_triggers_on_rising_edge_in_game_only() {
        assert_eq!(key_to_vk("NumpadAdd"), Some(0x6B));
        assert_eq!(key_to_vk("NumpadSubtract"), Some(0x6D));

        let mut zoom = MapZoomState::new();
        zoom.configure_zoom(true, "Equal", "Minus");
        assert!(zoom.is_active());

        // Held during config must release first.
        assert_eq!(zoom.poll_zoom(true, false, true), None);
        assert_eq!(zoom.poll_zoom(false, false, true), None);

        // Key pressed while not focused in The Isle does nothing.
        assert_eq!(zoom.poll_zoom(true, false, false), None);
        assert_eq!(zoom.poll_zoom(false, false, false), None);
        assert_eq!(zoom.poll_zoom(false, false, true), None);

        // Rising edge in game zooms in once; holding does not repeat.
        assert_eq!(zoom.poll_zoom(true, false, true), Some(ZoomDirection::In));
        assert_eq!(zoom.poll_zoom(true, false, true), None);
        assert_eq!(zoom.poll_zoom(false, false, true), None);

        // Out key zooms out once on rising edge.
        assert_eq!(zoom.poll_zoom(false, true, true), Some(ZoomDirection::Out));
        assert_eq!(zoom.poll_zoom(false, true, true), None);

        // Deactivating clears state.
        zoom.configure_zoom(false, "Equal", "Minus");
        assert!(!zoom.is_active());
        assert_eq!(zoom.poll_zoom(true, false, true), None);
    }

    #[test]
    fn report_keys_require_voice_game_focus_and_a_fresh_unclaimed_press() {
        let mut keys = ReportHotkeys::default();
        let up = [(false, false); 2];
        let down = [(true, true), (false, false)];
        let free = [false; 2];
        assert!(!keys.poll(true, down, free));
        keys.set_connected("main", true);
        assert_eq!(keys.keys[0].current_combo(), parse_ptt_combo("F9"));
        assert_eq!(keys.keys[1].current_combo(), parse_ptt_combo("Shift+R"));
        assert!(!keys.poll(true, down, free));
        assert!(!keys.poll(true, up, free));
        assert!(keys.poll(true, down, free));
        assert!(!keys.poll(true, down, free));
        assert!(!keys.poll(false, up, free));
        assert!(!keys.poll(true, down, free));
        assert!(!keys.poll(true, up, free));
        assert!(!keys.poll(true, down, [true, false]));
        assert!(!keys.poll(true, down, free));
        assert!(keys.poll(true, [(false, false), (true, true)], free));
        keys.set_connected("main", false);
        assert!(keys.keys.iter().all(|key| !key.is_active()));
    }

    #[test]
    fn one_sample_taps_are_preserved_and_background_input_is_never_read() {
        use std::cell::Cell;
        for key in ["F7", "F8", "Mouse4", "Mouse5", "Q", "G", "F9"] {
            let combo = parse_ptt_combo(key).unwrap();
            let reads = Cell::new(0);
            let tap = |vk| {
                if vk != combo.key_vk {
                    return false;
                }
                reads.set(reads.get() + 1);
                reads.get() == 1
            };
            assert_eq!(
                sample_exact_key(Some(&combo), false, |_| panic!("outside game")),
                (false, false)
            );
            assert_eq!(
                sample_exact_key(None, true, |_| panic!("disabled")),
                (false, false)
            );
            assert_eq!(sample_exact_key(Some(&combo), true, tap), (true, true));
            assert_eq!(reads.get(), 1);
        }
        let combo = parse_ptt_combo("Ctrl+I").unwrap();
        assert_eq!(
            sample_exact_key(Some(&combo), true, |v| v == 0x49),
            (true, false)
        );
        assert_eq!(
            sample_exact_key(Some(&combo), true, |v| matches!(v, 0x49 | 0xA2)),
            (true, true)
        );
    }

    #[test]
    fn held_bindings_on_refocus_neither_fire_nor_block_other_shortcuts() {
        let mut zoom = MapZoomState::new();
        let mut encounters = EncounterHotkeyState::new();
        zoom.configure_zoom(true, "Equal", "Minus");
        encounters.configure(true, true, "I", "F7");
        for _ in 0..2 {
            assert_eq!(zoom.poll_zoom(false, false, false), None);
            assert!(encounters
                .poll(false, false, false, false, false)
                .is_empty());
            // First game sample after Alt+Tab. Suppress the two held keys.
            assert_eq!(zoom.poll_zoom(true, false, true), None);
            assert!(encounters.poll(true, false, true, false, true).is_empty());
            // A different key on the very next sample must work.
            assert_eq!(zoom.poll_zoom(true, true, true), Some(ZoomDirection::Out));
            assert_eq!(
                encounters.poll(true, true, true, true, true),
                vec![EncounterHotkeyKind::CallMatch]
            );
            assert_eq!(zoom.poll_zoom(true, true, true), None);
            assert!(encounters.poll(true, true, true, true, true).is_empty());
            assert_eq!(zoom.poll_zoom(false, false, true), None);
            assert!(encounters.poll(false, false, false, false, true).is_empty());
            assert_eq!(zoom.poll_zoom(true, false, true), Some(ZoomDirection::In));
            assert_eq!(
                encounters.poll(true, false, true, false, true),
                vec![EncounterHotkeyKind::Forensics]
            );
        }
    }

    #[test]
    fn encounter_hotkeys_support_i_and_modifier_combinations() {
        let forensics = parse_ptt_combo("I").expect("I should remain supported");
        let call_match = parse_ptt_combo("Ctrl+Shift+F7").expect("combo should parse");
        assert_eq!(forensics.key_vk, 0x49);
        assert_eq!(call_match.key_vk, 0x76);
        assert_eq!(call_match.modifiers, vec![0x11, 0x10]);
    }

    #[test]
    fn encounter_modifier_matching_requires_the_exact_modifier_set() {
        let combo = parse_ptt_combo("Ctrl+Shift+I").expect("combo should parse");
        assert!(modifiers_match_keys(&combo, &[0xA2, 0xA1]));
        assert!(modifiers_match_keys(&combo, &[0xA3, 0xA0]));
        assert!(!modifiers_match_keys(&combo, &[0xA2]));
        assert!(!modifiers_match_keys(&combo, &[0xA2, 0xA1, 0xA4]));

        let left_ctrl = parse_ptt_combo("LeftCtrl+I").expect("combo should parse");
        assert!(modifiers_match_keys(&left_ctrl, &[0xA2]));
        assert!(!modifiers_match_keys(&left_ctrl, &[0xA2, 0xA3]));
        assert!(!modifiers_match_keys(&left_ctrl, &[0xA3]));

        let plain = parse_ptt_combo("I").expect("combo should parse");
        assert!(modifiers_match_keys(&plain, &[]));
        assert!(!modifiers_match_keys(&plain, &[0xA2]));
    }

    #[test]
    fn encounter_modifier_matching_rejects_windows_meta_keys() {
        let plain = parse_ptt_combo("I").expect("I should remain supported");
        assert!(encounter_modifiers_match_exactly_with(&plain, |_| false));
        assert!(!encounter_modifiers_match_exactly_with(&plain, |vk| vk == 0x5B));
        assert!(!encounter_modifiers_match_exactly_with(&plain, |vk| vk == 0x5C));
    }

    #[test]
    fn encounter_hotkeys_trigger_once_per_press_and_wait_for_release_after_rebind() {
        let mut hotkeys = EncounterHotkeyState::new();
        hotkeys.configure(true, true, "I", "F7");

        // Active during initial configuration but never triggers a held key.
        assert!(hotkeys.poll(true, false, true, false, true).is_empty());
        assert!(hotkeys.poll(false, false, false, false, true).is_empty());
        assert_eq!(
            hotkeys.poll(true, false, true, false, true),
            vec![EncounterHotkeyKind::Forensics]
        );
        assert!(hotkeys.poll(false, false, false, false, true).is_empty());
        assert_eq!(
            hotkeys.poll(true, false, true, false, true),
            vec![EncounterHotkeyKind::Forensics]
        );
        assert!(hotkeys.poll(true, false, true, false, true).is_empty());
        assert!(hotkeys.poll(false, false, false, false, true).is_empty());

        assert_eq!(
            hotkeys.poll(false, true, false, true, true),
            vec![EncounterHotkeyKind::CallMatch]
        );
        assert!(hotkeys.poll(false, true, false, true, true).is_empty());

        hotkeys.configure(true, true, "Ctrl+I", "F7");
        assert!(hotkeys.poll(true, false, false, false, true).is_empty());
        assert!(hotkeys.poll(false, false, false, false, true).is_empty());
        assert_eq!(
            hotkeys.poll(true, false, true, false, true),
            vec![EncounterHotkeyKind::Forensics]
        );
        assert!(hotkeys.poll(false, false, false, false, true).is_empty());
        assert_eq!(
            hotkeys.poll(true, false, true, false, true),
            vec![EncounterHotkeyKind::Forensics]
        );
    }

    #[test]
    fn encounter_hotkeys_require_game_focus_and_release_before_refocus() {
        let mut hotkeys = EncounterHotkeyState::new();
        hotkeys.configure(true, true, "I", "F7");
        assert!(hotkeys.poll(false, false, false, false, true).is_empty());
        assert!(hotkeys.poll(true, false, true, false, false).is_empty());
        assert!(hotkeys.poll(true, false, true, false, true).is_empty());
        assert!(hotkeys.poll(false, false, false, false, true).is_empty());
        assert_eq!(
            hotkeys.poll(true, false, true, false, true),
            vec![EncounterHotkeyKind::Forensics]
        );
    }

    #[test]
    fn encounter_hotkeys_remain_active_when_overlay_and_notices_are_disabled() {
        let mut hotkeys = EncounterHotkeyState::new();
        hotkeys.configure(true, true, "I", "F7");
        assert!(hotkeys.poll(false, false, false, false, true).is_empty());
        assert_eq!(
            hotkeys.poll(true, false, true, false, true),
            vec![EncounterHotkeyKind::Forensics]
        );
        assert!(hotkeys.poll(false, false, false, false, true).is_empty());
        assert_eq!(
            hotkeys.poll(false, true, false, true, true),
            vec![EncounterHotkeyKind::CallMatch]
        );
    }

    #[test]
    fn encounter_hotkey_modifier_churn_cannot_retrigger_a_held_primary_key() {
        let mut hotkeys = EncounterHotkeyState::new();
        hotkeys.configure(true, true, "Ctrl+I", "F7");
        assert!(hotkeys.poll(false, false, false, false, true).is_empty());

        // A chord only fires when its primary key goes down with exact modifiers.
        assert!(hotkeys.poll(true, false, false, false, true).is_empty());
        assert!(hotkeys.poll(true, false, true, false, true).is_empty());
        assert!(hotkeys.poll(true, false, false, false, true).is_empty());
        assert!(hotkeys.poll(true, false, true, false, true).is_empty());

        assert!(hotkeys.poll(false, false, false, false, true).is_empty());
        assert_eq!(
            hotkeys.poll(true, false, true, false, true),
            vec![EncounterHotkeyKind::Forensics]
        );

        // Releasing and pressing a modifier while I stays down must not repeat.
        assert!(hotkeys.poll(true, false, false, false, true).is_empty());
        assert!(hotkeys.poll(true, false, true, false, true).is_empty());
    }

    #[test]
    #[cfg(windows)]
    fn background_pickup_reuses_only_the_current_live_foreground_process() {
        let mut focus = ForegroundGame::default();
        let mut pickup = GameHotkeyState::new();
        pickup.configure(Some("Q"));
        let pid = std::process::id();
        let mut opens = 0;
        let mut inspect = |window, pid| {
            opens += 1;
            // Exercise the real Windows handle lifetime without needing a game install.
            let mut process = ForegroundProcess::open(window, pid).unwrap();
            assert!(!process.is_game);
            process.is_game = window == 1;
            Some(process)
        };
        for _ in 0..100 {
            let game = focus.sample(1, pid, &mut inspect);
            assert!(game);
            assert!(!pickup.poll(false, false, game));
        }
        assert!(pickup.poll(true, true, focus.sample(1, pid, &mut inspect)));
        // Alt-tab to another window, then back with Q still held.
        assert!(!pickup.poll(true, true, focus.sample(2, pid, &mut inspect)));
        assert!(!pickup.poll(true, true, focus.sample(1, pid, &mut inspect)));
        assert!(!pickup.poll(false, false, focus.sample(1, pid, &mut inspect)));
        assert!(pickup.poll(true, true, focus.sample(1, pid, &mut inspect)));
        assert_eq!(opens, 3);
        // A reused window, failed query or missing foreground cannot inherit focus.
        assert!(!focus.sample(1, pid + 1, |_, _| None));
        assert!(focus.current.is_none());
        assert!(!focus.sample(0, 0, |_, _| unreachable!()));
    }

    #[test]
    fn pickup_body_hotkey_requires_release_after_arm_and_fires_once_per_press() {
        let mut pickup = GameHotkeyState::new();
        pickup.configure(Some("Ctrl+Q"));

        assert!(!pickup.poll(false, false, true));
        assert!(pickup.poll(true, true, true));
        assert!(!pickup.poll(true, true, true));
        assert!(!pickup.poll(false, false, true));
        assert!(pickup.poll(true, true, true));
    }

    #[test]
    fn pickup_body_hotkey_ignores_modifier_churn_until_primary_release() {
        let mut pickup = GameHotkeyState::new();
        pickup.configure(Some("Ctrl+Q"));

        assert!(!pickup.poll(false, false, true));
        assert!(!pickup.poll(true, false, true));
        assert!(!pickup.poll(true, true, true));
        assert!(!pickup.poll(true, false, true));
        assert!(!pickup.poll(false, false, true));
        assert!(pickup.poll(true, true, true));
    }

    #[test]
    fn pickup_body_hotkey_requires_exact_configured_modifiers() {
        let combo = parse_ptt_combo("Ctrl+Q").expect("pickup binding should parse");
        assert!(encounter_modifiers_match_exactly_with(&combo, |vk| vk == 0xA2));
        assert!(!encounter_modifiers_match_exactly_with(&combo, |vk| vk
            == 0xA2
            || vk == 0xA1));
    }

    #[test]
    fn shared_g_has_one_watcher_and_requires_release_between_toggles() {
        let mut pickup = GameHotkeyState::new();
        let mut drop = GameHotkeyState::new();
        configure_pickup_body_state(&mut pickup, &mut drop, &[None, None], Some("Q")).unwrap();
        configure_pickup_body_state(&mut pickup, &mut drop, &[None, None], Some("G")).unwrap();
        assert!(!drop.is_active());
        assert!(!pickup.poll(true, true, true));
        for _ in 0..2 {
            assert!(!pickup.poll(false, false, true));
            assert!(pickup.poll(true, true, true));
            assert!(!pickup.poll(true, true, true));
        }
        assert_eq!(
            serde_json::to_value(new_pt_carry_action_payload(PtCarryAction::Toggle)).unwrap()
                ["action"],
            "toggle"
        );
        for voice in [[parse_ptt_combo("G"), None], [None, parse_ptt_combo("G")]] {
            assert!(
                configure_pickup_body_state(&mut pickup, &mut drop, &voice, Some("G")).is_err()
            );
        }
        assert!(
            configure_pickup_body_state(&mut pickup, &mut drop, &[None, None], Some("Ctrl+G"))
                .is_err()
        );
        configure_pickup_body_state(&mut pickup, &mut drop, &[None, None], None).unwrap();
        assert!(!pickup.is_active() && !drop.is_active());
    }

    #[test]
    fn configured_pickup_and_fixed_drop_each_fire_once_on_their_own_press() {
        let mut pickup = GameHotkeyState::new();
        let mut drop = GameHotkeyState::new();
        configure_pickup_body_state(&mut pickup, &mut drop, &[None, None], Some("Q"))
            .expect("Q should configure pickup and enable G drop");

        assert!(!pickup.poll(false, false, true));
        assert!(!drop.poll(false, false, true));
        assert!(pickup.poll(true, true, true));
        assert!(!drop.poll(false, false, true));
        assert!(!pickup.poll(true, true, true));
        assert!(!drop.poll(false, false, true));
        assert!(!pickup.poll(false, false, true));
        assert!(!drop.poll(false, false, true));
        assert!(!pickup.poll(false, false, true));
        assert!(drop.poll(true, true, true));
        assert!(!drop.poll(true, true, true));
    }

    #[test]
    fn carry_action_payload_uses_explicit_lowercase_action_and_named_event_contract() {
        let pickup = new_pt_carry_action_payload(PtCarryAction::Pickup);
        let drop = new_pt_carry_action_payload(PtCarryAction::Drop);

        assert_eq!(
            serde_json::to_value(pickup).expect("pickup should serialize")["action"],
            "pickup"
        );
        assert_eq!(
            serde_json::to_value(drop).expect("drop should serialize")["action"],
            "drop"
        );
        assert_eq!(PT_CARRY_ACTION_EVENT, "pt-carry-action");
    }

    #[test]
    fn pickup_body_binding_is_off_when_platform_support_is_unavailable() {
        assert_eq!(effective_pickup_body_key(Some("G"), false), None);
        assert_eq!(effective_pickup_body_key(Some("Q"), true), Some("Q"));
    }

    #[test]
    fn pickup_body_hotkey_conflicts_with_permissive_ptt_modifier_supersets() {
        let pickup = parse_ptt_combo("Ctrl+Shift+Q").expect("pickup binding should parse");
        let ptt = parse_ptt_combo("Ctrl+Q").expect("PTT binding should parse");
        assert!(pickup_combo_overlaps_ptt(&pickup, &ptt));

        let pickup = parse_ptt_combo("Ctrl+Q").expect("pickup binding should parse");
        let ptt = parse_ptt_combo("Shift+Q").expect("PTT binding should parse");
        assert!(!pickup_combo_overlaps_ptt(&pickup, &ptt));
    }

    #[test]
    fn rejecting_ptt_and_pickup_conflicts_preserves_both_previous_bindings() {
        let mut voice = VoiceHotkeys::default();
        voice.talk.configure(true, "V", false);
        let pickup_state = {
            let mut pickup = GameHotkeyState::new();
            pickup.configure(Some("Ctrl+Q"));
            pickup
        };
        let before_ptt = voice.combos();
        let ptt_config = PttConfig {
            armed: true,
            key: "G".into(),
            whisper_key: None,
            game_only: false,
        };
        assert_eq!(
            voice.configure(pickup_state.current_combo().as_ref(), &ptt_config),
            Err("pickup_body_hotkey_conflict")
        );
        assert_eq!(voice.combos(), before_ptt);

        let ptt_combo = parse_ptt_combo("G").expect("PTT binding should parse");
        let mut pickup_state = GameHotkeyState::new();
        pickup_state.configure(Some("B"));
        let before_pickup = pickup_state.current_combo();
        assert_eq!(
            configure_pickup_body_state(
                &mut pickup_state,
                &mut GameHotkeyState::new(),
                &[Some(ptt_combo), None],
                Some("Q"),
            ),
            Err("pickup_body_hotkey_conflict")
        );
        assert_eq!(pickup_state.current_combo(), before_pickup);
    }

    #[test]
    fn pickup_body_hotkey_requires_release_after_focus_loss_and_rebind() {
        let mut pickup = GameHotkeyState::new();
        pickup.configure(Some("Q"));
        assert!(!pickup.poll(false, false, true));
        assert!(pickup.poll(true, true, true));

        assert!(!pickup.poll(true, true, false));
        assert!(!pickup.poll(true, true, true));
        assert!(!pickup.poll(false, false, true));
        assert!(pickup.poll(true, true, true));

        pickup.configure(Some("B"));
        assert!(!pickup.poll(true, true, true));
        assert!(!pickup.poll(false, false, true));
        assert!(pickup.poll(true, true, true));
        pickup.configure(None);
        assert!(!pickup.is_active());
        assert!(!pickup.poll(true, true, true));
    }

    #[test]
    fn pickup_intent_payload_has_only_private_safe_shape_and_unique_request_ids() {
        let first = new_pt_carry_action_payload(PtCarryAction::Pickup);
        let second = new_pt_carry_action_payload(PtCarryAction::Drop);
        let value = serde_json::to_value(&first).expect("intent should serialize");
        assert_ne!(first.request_id, second.request_id);
        assert!(uuid::Uuid::parse_str(&first.request_id).is_ok());
        assert!(value["capturedAtMs"].as_u64().is_some());
        assert_eq!(value.as_object().map(|fields| fields.len()), Some(3));
        assert!(value.get("request_id").is_none());
        assert!(value.get("key").is_none());
        assert!(value.get("steamId").is_none());
        assert_eq!(value["action"], "pickup");
    }

    #[test]
    fn pickup_intent_origin_check_rejects_untrusted_webviews() {
        let trusted = "https://fatedwilds.com/voice"
            .parse()
            .expect("trusted URL should parse");
        let untrusted = "https://example.com/voice"
            .parse()
            .expect("untrusted URL should parse");
        assert!(is_companion_origin(&trusted));
        assert!(!is_companion_origin(&untrusted));
    }
}
