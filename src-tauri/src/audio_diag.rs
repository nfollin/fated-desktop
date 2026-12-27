#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::HashMap;
use std::f32::consts::PI;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::security::{is_companion_origin, sanitize_overlay_notice_text};

pub const MIN_PROBE_LEASE_MS: u64 = 1_000;
pub const MAX_PROBE_LEASE_MS: u64 = 15_000;
pub const MAX_ENUMERATED_ENDPOINTS: usize = 16;
pub const MAX_PROBED_ENDPOINTS: usize = 8;
pub const DBFS_FLOOR: f32 = -96.0;
const ALL_ZEROS_MIN_OBSERVED_SECS: f32 = 0.40;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum MicPrivacyStatus {
    Allowed,
    DeniedOsWide,
    DeniedDesktopApps,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WindowsCaptureEndpoint {
    pub id: String,
    pub friendly_name: String,
    pub adapter_name: String,
    pub usb_vid_pid: Option<String>,
    pub is_default_console: bool,
    pub is_default_comms: bool,
    pub os_muted: bool,
    pub os_volume_scalar: f32,
    pub os_volume_db: Option<f32>,
    pub boost_db: Option<f32>,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub is_likely_virtual: bool,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WindowsAudioState {
    pub supported: bool,
    pub mic_privacy_status: MicPrivacyStatus,
    pub default_console_id: Option<String>,
    pub default_comms_id: Option<String>,
    pub default_role_mismatch: bool,
    pub unplugged_capture_count: u32,
    pub disabled_capture_count: u32,
    pub capture_endpoints: Vec<WindowsCaptureEndpoint>,
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EndpointProbeError {
    ExclusiveModeLocked,
    AccessDenied,
    DeviceInvalidated,
    FormatUnsupported,
    InitFailed,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EndpointProbeMetrics {
    pub id: String,
    pub rms_dbfs: f32,
    pub peak_dbfs: f32,
    pub ch1_peak_dbfs: f32,
    pub ch2_peak_dbfs: Option<f32>,
    pub voice_band_ratio: f32,
    pub all_zeros: bool,
    pub error: Option<EndpointProbeError>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioProbeTickPayload {
    pub session_id: u64,
    pub lease_remaining_ms: u64,
    pub devices: Vec<EndpointProbeMetrics>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowsMicRemediationRequest {
    pub endpoint_id: String,
    pub set_muted: Option<bool>,
    pub set_volume_scalar: Option<f32>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WindowsMicRemediationResult {
    pub endpoint_id: String,
    pub previous_muted: bool,
    pub previous_volume_scalar: f32,
    pub current_muted: bool,
    pub current_volume_scalar: f32,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WindowsSoundSettingsTarget {
    Sound,
    MicrophonePrivacy,
}

pub fn clamp_probe_lease_ms(duration_ms: u64) -> u64 {
    duration_ms.clamp(MIN_PROBE_LEASE_MS, MAX_PROBE_LEASE_MS)
}

pub fn clamp_remediation_volume(scalar: f32) -> f32 {
    if scalar.is_finite() {
        scalar.clamp(0.05, 1.0)
    } else {
        0.80
    }
}

pub fn linear_to_dbfs(value: f32) -> f32 {
    if !value.is_finite() || value <= 1.584_893e-5 {
        DBFS_FLOOR
    } else {
        (20.0 * value.log10()).clamp(DBFS_FLOOR, 6.0)
    }
}

pub fn extract_usb_vid_pid(raw: &str) -> Option<String> {
    let upper = raw.to_ascii_uppercase();
    let vid_pos = upper.find("VID_")?;
    let vid_hex = upper.get(vid_pos + 4..vid_pos + 8)?;
    if !vid_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let rest = upper.get(vid_pos + 8..)?;
    let pid_pos = rest.find("PID_")?;
    let pid_hex = rest.get(pid_pos + 4..pid_pos + 8)?;
    if !pid_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!(
        "{}:{}",
        vid_hex.to_ascii_lowercase(),
        pid_hex.to_ascii_lowercase()
    ))
}

pub fn is_likely_virtual_endpoint(friendly_name: &str) -> bool {
    let lower = friendly_name.to_ascii_lowercase();
    const PATTERNS: &[&str] = &[
        "steam streaming",
        "nvidia broadcast",
        "rtx voice",
        "steelseries sonar",
        "vb-audio",
        "voicemeeter",
        "virtual audio",
        "cable output",
        "oculus virtual",
        "virtual desktop audio",
        "droidcam",
        "epoccam",
        "iriun",
    ];
    PATTERNS.iter().any(|needle| lower.contains(needle))
}

pub fn sanitize_endpoint_label(raw: &str, fallback: &str) -> String {
    let clean = sanitize_overlay_notice_text(raw);
    if clean.is_empty() {
        fallback.to_string()
    } else {
        clean
    }
}

#[derive(Debug, Default)]
pub struct OpaqueEndpointRegistry {
    raw_to_opaque: HashMap<String, String>,
    opaque_to_raw: HashMap<String, String>,
    next_id: usize,
}

impl OpaqueEndpointRegistry {
    pub fn intern(&mut self, raw_id: &str) -> String {
        if let Some(existing) = self.raw_to_opaque.get(raw_id) {
            return existing.clone();
        }
        let token = format!("ep_{}", self.next_id);
        self.next_id += 1;
        self.raw_to_opaque.insert(raw_id.to_string(), token.clone());
        self.opaque_to_raw.insert(token.clone(), raw_id.to_string());
        token
    }

    pub fn resolve_raw(&self, opaque_id: &str) -> Option<&str> {
        self.opaque_to_raw.get(opaque_id).map(String::as_str)
    }
}

#[derive(Debug, Clone)]
struct BiquadSection {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl BiquadSection {
    fn highpass(sample_rate_hz: f32, cutoff_hz: f32) -> Self {
        let fs = sample_rate_hz.max(8_000.0);
        let fc = cutoff_hz.clamp(20.0, fs * 0.45);
        let w0 = 2.0 * PI * fc / fs;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / std::f32::consts::SQRT_2;
        let a0 = 1.0 + alpha;
        let b0 = ((1.0 + cos_w0) * 0.5) / a0;
        let b1 = -(1.0 + cos_w0) / a0;
        let b2 = b0;
        let a1 = (-2.0 * cos_w0) / a0;
        let a2 = (1.0 - alpha) / a0;
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn lowpass(sample_rate_hz: f32, cutoff_hz: f32) -> Self {
        let fs = sample_rate_hz.max(8_000.0);
        let fc = cutoff_hz.clamp(200.0, fs * 0.45);
        let w0 = 2.0 * PI * fc / fs;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / std::f32::consts::SQRT_2;
        let a0 = 1.0 + alpha;
        let b1 = (1.0 - cos_w0) / a0;
        let b0 = b1 * 0.5;
        let b2 = b0;
        let a1 = (-2.0 * cos_w0) / a0;
        let a2 = (1.0 - alpha) / a0;
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

#[derive(Debug, Clone)]
pub struct VoiceBandFilter {
    hp: BiquadSection,
    lp: BiquadSection,
}

impl VoiceBandFilter {
    pub fn new(sample_rate_hz: u32) -> Self {
        let fs = (sample_rate_hz.max(8_000)) as f32;
        Self {
            hp: BiquadSection::highpass(fs, 120.0),
            lp: BiquadSection::lowpass(fs, 3_400.0),
        }
    }

    #[inline]
    pub fn process(&mut self, sample: f32) -> f32 {
        let s = self.hp.process(sample);
        self.lp.process(s)
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone)]
pub struct SignalWindowAccumulator {
    endpoint_id: String,
    channels: u16,
    sample_rate_hz: u32,
    filter: VoiceBandFilter,
    window_frames: u64,
    sum_sq: f64,
    band_sum_sq: f64,
    ac_mean: f32,
    peak: f32,
    ch1_peak: f32,
    ch2_peak: f32,
    lifetime_frames: u64,
    lifetime_nonzero_seen: bool,
    window_nonzero_seen: bool,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl SignalWindowAccumulator {
    pub fn new(endpoint_id: String, sample_rate_hz: u32, channels: u16) -> Self {
        let safe_rate = sample_rate_hz.max(8_000);
        let safe_channels = channels.max(1);
        Self {
            endpoint_id,
            channels: safe_channels,
            sample_rate_hz: safe_rate,
            filter: VoiceBandFilter::new(safe_rate),
            window_frames: 0,
            sum_sq: 0.0,
            band_sum_sq: 0.0,
            ac_mean: 0.0,
            peak: 0.0,
            ch1_peak: 0.0,
            ch2_peak: 0.0,
            lifetime_frames: 0,
            lifetime_nonzero_seen: false,
            window_nonzero_seen: false,
        }
    }

    pub fn push_interleaved_f32(&mut self, samples: &[f32]) {
        let ch = self.channels as usize;
        if ch == 0 {
            return;
        }
        let inv_ch = 1.0 / (ch as f32);
        let dc_alpha = (2.0 * PI * 5.0 / (self.sample_rate_hz as f32)).clamp(0.0001, 0.02);

        for frame in samples.chunks_exact(ch) {
            let c0 = frame[0];
            if c0 != 0.0 {
                self.lifetime_nonzero_seen = true;
                self.window_nonzero_seen = true;
            }
            let abs0 = c0.abs();
            if abs0 > self.ch1_peak {
                self.ch1_peak = abs0;
            }
            if ch >= 2 {
                let c1 = frame[1];
                if c1 != 0.0 {
                    self.lifetime_nonzero_seen = true;
                    self.window_nonzero_seen = true;
                }
                let abs1 = c1.abs();
                if abs1 > self.ch2_peak {
                    self.ch2_peak = abs1;
                }
            }

            let mut mono = 0.0_f32;
            let mut frame_max = 0.0_f32;
            for &s in frame {
                if s != 0.0 {
                    self.lifetime_nonzero_seen = true;
                    self.window_nonzero_seen = true;
                }
                let clean = if s.is_finite() { s.clamp(-2.0, 2.0) } else { 0.0 };
                let a = clean.abs();
                if a > frame_max {
                    frame_max = a;
                }
                mono += clean;
            }
            mono *= inv_ch;
            if frame_max > self.peak {
                self.peak = frame_max;
            }

            // Track ultra-low-frequency DC mean so steady DC offset does not dilute AC broadband denominator
            // or masquerade as audio signal, while keeping 50/60 Hz hum inside total AC energy.
            self.ac_mean += dc_alpha * (mono - self.ac_mean);
            let band = self.filter.process(mono);

            self.sum_sq += (mono as f64) * (mono as f64);
            self.band_sum_sq += (band as f64) * (band as f64);
            self.window_frames += 1;
            self.lifetime_frames += 1;
        }
    }

    pub fn push_silent_frames(&mut self, frame_count: usize) {
        for _ in 0..frame_count {
            let _ = self.filter.process(0.0);
        }
        self.window_frames += frame_count as u64;
        self.lifetime_frames += frame_count as u64;
    }

    pub fn take_metrics(&mut self) -> EndpointProbeMetrics {
        let min_frames_for_all_zeros =
            ((self.sample_rate_hz as f32) * ALL_ZEROS_MIN_OBSERVED_SECS) as u64;
        let all_zeros =
            self.lifetime_frames >= min_frames_for_all_zeros && !self.lifetime_nonzero_seen;

        let (rms, band_rms) = if self.window_frames > 0 {
            let n = self.window_frames as f64;
            ((self.sum_sq / n).sqrt() as f32, (self.band_sum_sq / n).sqrt() as f32)
        } else {
            (0.0, 0.0)
        };

        let ratio = if rms > 1.0e-6 {
            (band_rms / rms).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let metrics = EndpointProbeMetrics {
            id: self.endpoint_id.clone(),
            rms_dbfs: linear_to_dbfs(rms),
            peak_dbfs: linear_to_dbfs(self.peak),
            ch1_peak_dbfs: linear_to_dbfs(self.ch1_peak),
            ch2_peak_dbfs: (self.channels >= 2).then(|| linear_to_dbfs(self.ch2_peak)),
            voice_band_ratio: (ratio * 1000.0).round() / 1000.0,
            all_zeros,
            error: None,
        };

        self.window_frames = 0;
        self.sum_sq = 0.0;
        self.band_sum_sq = 0.0;
        self.peak = 0.0;
        self.ch1_peak = 0.0;
        self.ch2_peak = 0.0;
        self.window_nonzero_seen = false;

        metrics
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn emit_to_companion_voice_windows<S: Serialize + Clone>(
    app: &AppHandle,
    event: &str,
    payload: &S,
) {
    for label in ["main", "voice-popout"] {
        let Some(window) = app.get_webview_window(label) else {
            continue;
        };
        if window.url().ok().is_some_and(|u| is_companion_origin(&u)) {
            let _ = app.emit_to(label, event, payload.clone());
        }
    }
}

#[derive(Default)]
struct ProbeControl {
    session_id: u64,
    lease_deadline: Option<Instant>,
    stopped: bool,
}

pub struct AudioDiagController {
    registry: Arc<Mutex<OpaqueEndpointRegistry>>,
    probe: Arc<(Mutex<ProbeControl>, Condvar)>,
}

impl AudioDiagController {
    pub fn spawn(app: AppHandle) -> Self {
        let registry = Arc::new(Mutex::new(OpaqueEndpointRegistry::default()));
        let probe = Arc::new((Mutex::new(ProbeControl::default()), Condvar::new()));

        #[cfg(windows)]
        {
            imp::spawn_notification_watcher(app.clone(), Arc::clone(&registry));
            imp::spawn_probe_worker(app, Arc::clone(&registry), Arc::clone(&probe));
        }
        #[cfg(not(windows))]
        {
            let _ = &app;
        }

        Self { registry, probe }
    }

    pub fn get_state(&self) -> WindowsAudioState {
        #[cfg(windows)]
        {
            imp::snapshot_windows_audio_state(&self.registry)
        }
        #[cfg(not(windows))]
        {
            let _ = &self.registry;
            WindowsAudioState::default()
        }
    }

    pub fn start_probe(&self, duration_ms: u64) -> Result<u64, String> {
        let clamped = clamp_probe_lease_ms(duration_ms);
        let (lock, cvar) = &*self.probe;
        let mut ctrl = lock.lock().map_err(|_| "audio_probe_unavailable".to_string())?;
        if ctrl.lease_deadline.is_none() {
            ctrl.session_id = ctrl.session_id.wrapping_add(1).max(1);
        }
        ctrl.lease_deadline = Some(Instant::now() + Duration::from_millis(clamped));
        let session_id = ctrl.session_id;
        cvar.notify_all();
        Ok(session_id)
    }

    pub fn stop_probe(&self) {
        let (lock, cvar) = &*self.probe;
        if let Ok(mut ctrl) = lock.lock() {
            if ctrl.lease_deadline.take().is_some() {
                cvar.notify_all();
            }
        }
    }

    pub fn apply_remediation(
        &self,
        app: &AppHandle,
        request: WindowsMicRemediationRequest,
    ) -> Result<WindowsMicRemediationResult, String> {
        #[cfg(windows)]
        {
            let res = imp::apply_windows_mic_remediation(&self.registry, request)?;
            let fresh = imp::snapshot_windows_audio_state(&self.registry);
            emit_to_companion_voice_windows(app, "desktop-audio-endpoints-changed", &fresh);
            Ok(res)
        }
        #[cfg(not(windows))]
        {
            let _ = (app, request);
            Err("unsupported_platform".to_string())
        }
    }

    pub fn open_sound_settings(&self, target: WindowsSoundSettingsTarget) -> Result<(), String> {
        #[cfg(windows)]
        {
            imp::open_windows_sound_settings(target)
        }
        #[cfg(not(windows))]
        {
            let _ = target;
            Err("unsupported_platform".to_string())
        }
    }
}

impl Drop for AudioDiagController {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.probe;
        if let Ok(mut ctrl) = lock.lock() {
            ctrl.lease_deadline = None;
            ctrl.stopped = true;
            cvar.notify_all();
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ptr;
    use std::slice;
    use std::sync::mpsc;

    use windows::core::{implement, Interface, GUID, HRESULT, PCWSTR, PWSTR};
    use windows::Win32::Devices::FunctionDiscovery::{
        PKEY_DeviceInterface_FriendlyName, PKEY_Device_FriendlyName,
    };
    use windows::Win32::Foundation::{ERROR_SUCCESS, PROPERTYKEY};
    use windows::Win32::Media::Audio::Endpoints::{
        IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
    };
    use windows::Win32::Media::Audio::{
        eCapture, eCommunications, eConsole, IAudioCaptureClient, IAudioClient,
        IAudioVolumeLevel, IConnector, IDeviceTopology, IMMDevice, IMMDeviceEnumerator,
        IMMNotificationClient, IMMNotificationClient_Impl, IPart, IPartsList, MMDeviceEnumerator,
        PKEY_AudioEngine_DeviceFormat, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_NOPERSIST, AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
        DEVICE_STATE_ACTIVE, DEVICE_STATE_DISABLED, DEVICE_STATE_UNPLUGGED, EDataFlow, ERole,
        WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    };
    use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE};
    use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
    use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED, STGM_READ,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_READ, REG_SZ,
    };
    use windows::Win32::System::Variant::VT_BLOB;
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    const WAVE_FORMAT_PCM_TAG: u16 = 1;
    const AUDCLNT_E_DEVICE_INVALIDATED_HR: HRESULT = HRESULT(0x8889_0004_u32 as i32);
    const AUDCLNT_E_UNSUPPORTED_FORMAT_HR: HRESULT = HRESULT(0x8889_0008_u32 as i32);
    const AUDCLNT_E_DEVICE_IN_USE_HR: HRESULT = HRESULT(0x8889_000A_u32 as i32);
    const E_ACCESSDENIED_HR: HRESULT = HRESULT(0x8007_0005_u32 as i32);

    const PKEY_DEVICE_INSTANCE_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x78c34fc8_104a_4aca_9ea4_524d52996e57),
        pid: 256,
    };

    struct ComScope(bool);
    impl ComScope {
        fn init_mta() -> Self {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            Self(hr.is_ok())
        }
    }
    impl Drop for ComScope {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn read_reg_sz(root: HKEY, subkey: &str, value_name: &str) -> Option<String> {
        let mut subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
        let value_w: Vec<u16> = value_name.encode_utf16().chain(std::iter::once(0)).collect();
        let mut hkey = HKEY::default();
        let status = unsafe {
            RegOpenKeyExW(
                root,
                PCWSTR(subkey_w.as_mut_ptr()),
                Some(0),
                KEY_READ,
                &mut hkey,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let mut kind = REG_SZ;
        let mut byte_len: u32 = 128;
        let mut buf: Vec<u16> = vec![0u16; (byte_len as usize) / 2];
        let query = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(value_w.as_ptr()),
                None,
                Some(&mut kind),
                Some(buf.as_mut_ptr() as *mut u8),
                Some(&mut byte_len),
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if query != ERROR_SUCCESS || kind != REG_SZ || byte_len < 2 {
            return None;
        }
        let u16_len = (byte_len as usize) / 2;
        let slice = &buf[..u16_len.min(buf.len())];
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        Some(String::from_utf16_lossy(&slice[..end]))
    }

    fn query_mic_privacy_status() -> MicPrivacyStatus {
        const BASE_KEY: &str =
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\microphone";
        const NON_PACKAGED_KEY: &str =
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\microphone\\NonPackaged";

        if let Some(machine_val) = read_reg_sz(HKEY_LOCAL_MACHINE, BASE_KEY, "Value") {
            if machine_val.eq_ignore_ascii_case("Deny") {
                return MicPrivacyStatus::DeniedOsWide;
            }
        }
        if let Some(user_val) = read_reg_sz(HKEY_CURRENT_USER, BASE_KEY, "Value") {
            if user_val.eq_ignore_ascii_case("Deny") {
                return MicPrivacyStatus::DeniedOsWide;
            }
        }
        if let Some(np_val) = read_reg_sz(HKEY_CURRENT_USER, NON_PACKAGED_KEY, "Value") {
            if np_val.eq_ignore_ascii_case("Deny") {
                return MicPrivacyStatus::DeniedDesktopApps;
            }
            if np_val.eq_ignore_ascii_case("Allow") {
                return MicPrivacyStatus::Allowed;
            }
        }
        MicPrivacyStatus::Unknown
    }

    fn device_raw_id(device: &IMMDevice) -> Option<String> {
        unsafe {
            let pwstr: PWSTR = device.GetId().ok()?;
            let s = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            s
        }
    }

    fn read_prop_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
        unsafe {
            let prop = store.GetValue(key).ok()?;
            let allocated = PropVariantToStringAlloc(&prop).ok()?;
            let s = allocated.to_string().ok();
            CoTaskMemFree(Some(allocated.0 as *const _));
            s
        }
    }

    fn read_engine_format(store: &IPropertyStore, device: &IMMDevice) -> (u32, u16) {
        unsafe {
            if let Ok(prop) = store.GetValue(&PKEY_AudioEngine_DeviceFormat) {
                let raw = &prop.Anonymous.Anonymous;
                if raw.vt == VT_BLOB {
                    let blob = &raw.Anonymous.blob;
                    if !blob.pBlobData.is_null()
                        && (blob.cbSize as usize) >= std::mem::size_of::<WAVEFORMATEX>()
                    {
                        let wf = ptr::read_unaligned(blob.pBlobData as *const WAVEFORMATEX);
                        if wf.nSamplesPerSec > 0 && wf.nChannels > 0 {
                            return (wf.nSamplesPerSec, wf.nChannels);
                        }
                    }
                }
            }
            if let Ok(client) = device.Activate::<IAudioClient>(CLSCTX_ALL, None) {
                if let Ok(fmt_ptr) = client.GetMixFormat() {
                    if !fmt_ptr.is_null() {
                        let wf = ptr::read_unaligned(fmt_ptr);
                        CoTaskMemFree(Some(fmt_ptr as *const _));
                        if wf.nSamplesPerSec > 0 && wf.nChannels > 0 {
                            return (wf.nSamplesPerSec, wf.nChannels);
                        }
                    }
                }
            }
        }
        (48_000, 1)
    }

    fn query_topology_boost_db(device: &IMMDevice, master_db: Option<f32>) -> Option<f32> {
        unsafe {
            let topo = device.Activate::<IDeviceTopology>(CLSCTX_ALL, None).ok()?;
            let conn: IConnector = topo.GetConnector(0).ok()?;
            let connected_to = conn.GetConnectedTo().ok()?;
            let mut current_part: IPart = connected_to.cast::<IPart>().ok()?;

            for _ in 0..8 {
                let mut raw_obj: *mut std::ffi::c_void = ptr::null_mut();
                if current_part
                    .Activate(CLSCTX_ALL.0, &IAudioVolumeLevel::IID, Some(&mut raw_obj))
                    .is_ok()
                    && !raw_obj.is_null()
                {
                    let vol_level = IAudioVolumeLevel::from_raw(raw_obj);
                    if let Ok(db) = vol_level.GetLevel(0) {
                        if db.is_finite()
                            && db > 0.5
                            && master_db.map_or(true, |m| (db - m).abs() > 0.5)
                        {
                            return Some((db * 10.0).round() / 10.0);
                        }
                    }
                }
                let incoming: IPartsList = match current_part.EnumPartsIncoming() {
                    Ok(list) => list,
                    Err(_) => break,
                };
                if incoming.GetCount().unwrap_or(0) == 0 {
                    break;
                }
                let Ok(next) = incoming.GetPart(0) else {
                    break;
                };
                current_part = next;
            }
        }
        None
    }

    pub fn snapshot_windows_audio_state(
        registry: &Arc<Mutex<OpaqueEndpointRegistry>>,
    ) -> WindowsAudioState {
        let _com = ComScope::init_mta();
        let Ok(enumerator) = (unsafe {
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        }) else {
            return WindowsAudioState {
                supported: true,
                ..WindowsAudioState::default()
            };
        };

        let count_state = |mask: DEVICE_STATE| -> u32 {
            unsafe {
                enumerator
                    .EnumAudioEndpoints(eCapture, mask)
                    .and_then(|c| c.GetCount())
                    .unwrap_or(0)
            }
        };

        let unplugged_capture_count = count_state(DEVICE_STATE_UNPLUGGED);
        let disabled_capture_count = count_state(DEVICE_STATE_DISABLED);

        let default_console_raw = unsafe {
            enumerator
                .GetDefaultAudioEndpoint(eCapture, eConsole)
                .ok()
                .and_then(|d| device_raw_id(&d))
        };
        let default_comms_raw = unsafe {
            enumerator
                .GetDefaultAudioEndpoint(eCapture, eCommunications)
                .ok()
                .and_then(|d| device_raw_id(&d))
        };

        let Ok(collection) = (unsafe { enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) })
        else {
            return WindowsAudioState {
                supported: true,
                mic_privacy_status: query_mic_privacy_status(),
                unplugged_capture_count,
                disabled_capture_count,
                ..WindowsAudioState::default()
            };
        };

        let total_active = unsafe { collection.GetCount().unwrap_or(0) } as usize;
        let mut reg = match registry.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };

        let default_console_id = default_console_raw.as_deref().map(|id| reg.intern(id));
        let default_comms_id = default_comms_raw.as_deref().map(|id| reg.intern(id));
        let default_role_mismatch = match (&default_console_id, &default_comms_id) {
            (Some(a), Some(b)) => a != b,
            _ => false,
        };

        let mut capture_endpoints = Vec::new();
        for idx in 0..total_active.min(MAX_ENUMERATED_ENDPOINTS) {
            let Ok(device) = (unsafe { collection.Item(idx as u32) }) else {
                continue;
            };
            let Some(raw_id) = device_raw_id(&device) else {
                continue;
            };
            let opaque_id = reg.intern(&raw_id);

            let (friendly_name, adapter_name, usb_vid_pid, sample_rate_hz, channels) =
                if let Ok(store) = unsafe { device.OpenPropertyStore(STGM_READ) } {
                    let friendly = read_prop_string(&store, &PKEY_Device_FriendlyName)
                        .unwrap_or_else(|| format!("Microphone {}", idx + 1));
                    let adapter = read_prop_string(&store, &PKEY_DeviceInterface_FriendlyName)
                        .unwrap_or_else(|| friendly.clone());
                    let vid_pid = read_prop_string(&store, &PKEY_DEVICE_INSTANCE_ID)
                        .and_then(|inst| extract_usb_vid_pid(&inst));
                    let (rate, ch) = read_engine_format(&store, &device);
                    (
                        sanitize_endpoint_label(&friendly, "Microphone"),
                        sanitize_endpoint_label(&adapter, "Microphone"),
                        vid_pid,
                        rate,
                        ch,
                    )
                } else {
                    (
                        format!("Microphone {}", idx + 1),
                        format!("Microphone {}", idx + 1),
                        None,
                        48_000,
                        1,
                    )
                };

            let (os_muted, os_volume_scalar, os_volume_db) = unsafe {
                if let Ok(epv) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                    let muted = epv.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                    let scalar = epv
                        .GetMasterVolumeLevelScalar()
                        .unwrap_or(1.0)
                        .clamp(0.0, 1.0);
                    let db = epv
                        .GetMasterVolumeLevel()
                        .ok()
                        .filter(|v| v.is_finite())
                        .map(|v| (v * 10.0).round() / 10.0);
                    (muted, (scalar * 1000.0).round() / 1000.0, db)
                } else {
                    (false, 1.0, None)
                }
            };

            let boost_db = query_topology_boost_db(&device, os_volume_db);
            let is_likely_virtual = is_likely_virtual_endpoint(&friendly_name);

            capture_endpoints.push(WindowsCaptureEndpoint {
                is_default_console: default_console_id.as_deref() == Some(opaque_id.as_str()),
                is_default_comms: default_comms_id.as_deref() == Some(opaque_id.as_str()),
                id: opaque_id,
                friendly_name,
                adapter_name,
                usb_vid_pid,
                os_muted,
                os_volume_scalar,
                os_volume_db,
                boost_db,
                sample_rate_hz,
                channels,
                is_likely_virtual,
            });
        }

        WindowsAudioState {
            supported: true,
            mic_privacy_status: query_mic_privacy_status(),
            default_console_id,
            default_comms_id,
            default_role_mismatch,
            unplugged_capture_count,
            disabled_capture_count,
            capture_endpoints,
        }
    }

    pub fn apply_windows_mic_remediation(
        registry: &Arc<Mutex<OpaqueEndpointRegistry>>,
        request: WindowsMicRemediationRequest,
    ) -> Result<WindowsMicRemediationResult, String> {
        let raw_id = {
            let reg = registry
                .lock()
                .map_err(|_| "endpoint_registry_unavailable".to_string())?;
            reg.resolve_raw(&request.endpoint_id)
                .ok_or_else(|| "unknown_endpoint".to_string())?
                .to_string()
        };

        let _com = ComScope::init_mta();
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                .map_err(|e| format!("enumerator_unavailable: {e}"))?;
        let raw_w: Vec<u16> = raw_id.encode_utf16().chain(std::iter::once(0)).collect();
        let device = unsafe { enumerator.GetDevice(PCWSTR(raw_w.as_ptr())) }
            .map_err(|_| "endpoint_not_found".to_string())?;
        let epv = unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }
            .map_err(|_| "endpoint_volume_unavailable".to_string())?;

        let previous_muted = unsafe { epv.GetMute() }
            .map(|b| b.as_bool())
            .unwrap_or(false);
        let previous_volume_scalar = unsafe { epv.GetMasterVolumeLevelScalar() }
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);

        if let Some(mute) = request.set_muted {
            unsafe { epv.SetMute(mute, ptr::null()) }
                .map_err(|_| "set_mute_failed".to_string())?;
        }
        if let Some(vol) = request.set_volume_scalar {
            let clamped = clamp_remediation_volume(vol);
            unsafe { epv.SetMasterVolumeLevelScalar(clamped, ptr::null()) }
                .map_err(|_| "set_volume_failed".to_string())?;
        }

        let current_muted = unsafe { epv.GetMute() }
            .map(|b| b.as_bool())
            .unwrap_or(previous_muted);
        let current_volume_scalar = unsafe { epv.GetMasterVolumeLevelScalar() }
            .unwrap_or(previous_volume_scalar)
            .clamp(0.0, 1.0);

        Ok(WindowsMicRemediationResult {
            endpoint_id: request.endpoint_id,
            previous_muted,
            previous_volume_scalar: (previous_volume_scalar * 1000.0).round() / 1000.0,
            current_muted,
            current_volume_scalar: (current_volume_scalar * 1000.0).round() / 1000.0,
        })
    }

    pub fn open_windows_sound_settings(target: WindowsSoundSettingsTarget) -> Result<(), String> {
        let uri = match target {
            WindowsSoundSettingsTarget::Sound => "ms-settings:sound",
            WindowsSoundSettingsTarget::MicrophonePrivacy => "ms-settings:privacy-microphone",
        };
        let op_w: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
        let uri_w: Vec<u16> = uri.encode_utf16().chain(std::iter::once(0)).collect();
        let inst = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(op_w.as_ptr()),
                PCWSTR(uri_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if (inst.0 as isize) <= 32 {
            Err("open_sound_settings_failed".to_string())
        } else {
            Ok(())
        }
    }

    #[derive(Clone, Copy)]
    enum WatcherSignal {
        TopologyChanged,
        VolumeChanged,
    }

    #[implement(IMMNotificationClient)]
    struct EndpointChangeClient {
        tx: mpsc::Sender<WatcherSignal>,
    }

    impl IMMNotificationClient_Impl for EndpointChangeClient_Impl {
        fn OnDeviceStateChanged(
            &self,
            _pwstrdeviceid: &PCWSTR,
            _dwnewstate: DEVICE_STATE,
        ) -> windows::core::Result<()> {
            let _ = self.tx.send(WatcherSignal::TopologyChanged);
            Ok(())
        }
        fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
            let _ = self.tx.send(WatcherSignal::TopologyChanged);
            Ok(())
        }
        fn OnDeviceRemoved(&self, _pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
            let _ = self.tx.send(WatcherSignal::TopologyChanged);
            Ok(())
        }
        fn OnDefaultDeviceChanged(
            &self,
            flow: EDataFlow,
            _role: ERole,
            _pwstrdefaultdeviceid: &PCWSTR,
        ) -> windows::core::Result<()> {
            if flow == eCapture {
                let _ = self.tx.send(WatcherSignal::TopologyChanged);
            }
            Ok(())
        }
        fn OnPropertyValueChanged(
            &self,
            _pwstrdeviceid: &PCWSTR,
            _key: &PROPERTYKEY,
        ) -> windows::core::Result<()> {
            Ok(())
        }
    }

    #[implement(IAudioEndpointVolumeCallback)]
    struct VolumeChangeClient {
        tx: mpsc::Sender<WatcherSignal>,
    }

    impl IAudioEndpointVolumeCallback_Impl for VolumeChangeClient_Impl {
        fn OnNotify(
            &self,
            _pnotify: *mut AUDIO_VOLUME_NOTIFICATION_DATA,
        ) -> windows::core::Result<()> {
            let _ = self.tx.send(WatcherSignal::VolumeChanged);
            Ok(())
        }
    }

    fn bind_volume_callbacks(
        enumerator: &IMMDeviceEnumerator,
        tx: &mpsc::Sender<WatcherSignal>,
    ) -> Vec<(IAudioEndpointVolume, IAudioEndpointVolumeCallback)> {
        let mut bound = Vec::new();
        let Ok(collection) =
            (unsafe { enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) })
        else {
            return bound;
        };
        let count = unsafe { collection.GetCount().unwrap_or(0) } as usize;
        for idx in 0..count.min(MAX_ENUMERATED_ENDPOINTS) {
            let Ok(dev) = (unsafe { collection.Item(idx as u32) }) else {
                continue;
            };
            let Ok(epv) = (unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }) else {
                continue;
            };
            let cb: IAudioEndpointVolumeCallback = VolumeChangeClient { tx: tx.clone() }.into();
            if unsafe { epv.RegisterControlChangeNotify(&cb) }.is_ok() {
                bound.push((epv, cb));
            }
        }
        bound
    }

    fn unbind_volume_callbacks(bound: &mut Vec<(IAudioEndpointVolume, IAudioEndpointVolumeCallback)>) {
        for (epv, cb) in bound.drain(..) {
            unsafe {
                let _ = epv.UnregisterControlChangeNotify(&cb);
            }
        }
    }

    pub fn spawn_notification_watcher(
        app: AppHandle,
        registry: Arc<Mutex<OpaqueEndpointRegistry>>,
    ) {
        std::thread::Builder::new()
            .name("fated-audio-watcher".to_string())
            .spawn(move || {
                let _com = ComScope::init_mta();
                let Ok(enumerator) = (unsafe {
                    CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
                }) else {
                    return;
                };
                let (tx, rx) = mpsc::channel();
                let client: IMMNotificationClient = EndpointChangeClient { tx: tx.clone() }.into();
                if unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }.is_err() {
                    return;
                }
                let mut vol_callbacks = bind_volume_callbacks(&enumerator, &tx);

                while let Ok(first_sig) = rx.recv() {
                    let mut topology_dirty = matches!(first_sig, WatcherSignal::TopologyChanged);
                    let debounce_until = Instant::now() + Duration::from_millis(150);
                    while let Some(rem) = debounce_until.checked_duration_since(Instant::now()) {
                        match rx.recv_timeout(rem) {
                            Ok(sig) => {
                                if matches!(sig, WatcherSignal::TopologyChanged) {
                                    topology_dirty = true;
                                }
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => break,
                            Err(mpsc::RecvTimeoutError::Disconnected) => {
                                unbind_volume_callbacks(&mut vol_callbacks);
                                unsafe {
                                    let _ = enumerator
                                        .UnregisterEndpointNotificationCallback(&client);
                                }
                                return;
                            }
                        }
                    }
                    if topology_dirty {
                        unbind_volume_callbacks(&mut vol_callbacks);
                        vol_callbacks = bind_volume_callbacks(&enumerator, &tx);
                    }
                    let state = snapshot_windows_audio_state(&registry);
                    emit_to_companion_voice_windows(&app, "desktop-audio-endpoints-changed", &state);
                }

                unbind_volume_callbacks(&mut vol_callbacks);
                unsafe {
                    let _ = enumerator.UnregisterEndpointNotificationCallback(&client);
                }
            })
            .ok();
    }

    #[derive(Clone, Copy)]
    enum SampleEncoding {
        Float32,
        Pcm16,
        Pcm24,
        Pcm32,
    }

    struct ActiveDeviceStream {
        endpoint_id: String,
        audio_client: IAudioClient,
        capture_client: IAudioCaptureClient,
        encoding: SampleEncoding,
        block_align: usize,
        channels: usize,
        accumulator: SignalWindowAccumulator,
        scratch: Vec<f32>,
    }

    impl Drop for ActiveDeviceStream {
        fn drop(&mut self) {
            unsafe {
                let _ = self.audio_client.Stop();
            }
        }
    }

    struct BrokenDeviceEntry {
        endpoint_id: String,
        error: EndpointProbeError,
    }

    fn classify_hresult(hr: HRESULT) -> EndpointProbeError {
        if hr == AUDCLNT_E_DEVICE_IN_USE_HR {
            EndpointProbeError::ExclusiveModeLocked
        } else if hr == E_ACCESSDENIED_HR {
            EndpointProbeError::AccessDenied
        } else if hr == AUDCLNT_E_DEVICE_INVALIDATED_HR {
            EndpointProbeError::DeviceInvalidated
        } else if hr == AUDCLNT_E_UNSUPPORTED_FORMAT_HR {
            EndpointProbeError::FormatUnsupported
        } else {
            EndpointProbeError::InitFailed
        }
    }

    unsafe fn parse_mix_encoding(fmt_ptr: *const WAVEFORMATEX) -> Option<(SampleEncoding, u32, u16, usize)> {
        if fmt_ptr.is_null() {
            return None;
        }
        let wf = ptr::read_unaligned(fmt_ptr);
        if wf.nChannels == 0 || wf.nSamplesPerSec == 0 || wf.nBlockAlign == 0 {
            return None;
        }
        let tag = wf.wFormatTag as u32;
        let bits = wf.wBitsPerSample;
        let encoding = if tag == WAVE_FORMAT_IEEE_FLOAT {
            (bits == 32).then_some(SampleEncoding::Float32)?
        } else if tag == (WAVE_FORMAT_PCM_TAG as u32) {
            match bits {
                16 => SampleEncoding::Pcm16,
                24 => SampleEncoding::Pcm24,
                32 => SampleEncoding::Pcm32,
                _ => return None,
            }
        } else if tag == WAVE_FORMAT_EXTENSIBLE {
            const SUBTYPE_IEEE_FLOAT: GUID =
                GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
            let ext = ptr::read_unaligned(fmt_ptr as *const WAVEFORMATEXTENSIBLE);
            let sub = ptr::addr_of!(ext.SubFormat).read_unaligned();
            if sub == SUBTYPE_IEEE_FLOAT && bits == 32 {
                SampleEncoding::Float32
            } else if sub == KSDATAFORMAT_SUBTYPE_PCM {
                match bits {
                    16 => SampleEncoding::Pcm16,
                    24 => SampleEncoding::Pcm24,
                    32 => SampleEncoding::Pcm32,
                    _ => return None,
                }
            } else {
                return None;
            }
        } else {
            return None;
        };
        Some((encoding, wf.nSamplesPerSec, wf.nChannels, wf.nBlockAlign as usize))
    }

    fn open_probe_streams(
        enumerator: &IMMDeviceEnumerator,
        registry: &Arc<Mutex<OpaqueEndpointRegistry>>,
    ) -> (Vec<ActiveDeviceStream>, Vec<BrokenDeviceEntry>) {
        let mut active = Vec::new();
        let mut broken = Vec::new();

        let Ok(collection) =
            (unsafe { enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) })
        else {
            return (active, broken);
        };
        let total = unsafe { collection.GetCount().unwrap_or(0) } as usize;

        for idx in 0..total.min(MAX_PROBED_ENDPOINTS) {
            let Ok(device) = (unsafe { collection.Item(idx as u32) }) else {
                continue;
            };
            let Some(raw_id) = device_raw_id(&device) else {
                continue;
            };
            let endpoint_id = {
                let mut reg = match registry.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                reg.intern(&raw_id)
            };

            let audio_client = match unsafe { device.Activate::<IAudioClient>(CLSCTX_ALL, None) } {
                Ok(c) => c,
                Err(e) => {
                    broken.push(BrokenDeviceEntry {
                        endpoint_id,
                        error: classify_hresult(e.code()),
                    });
                    continue;
                }
            };

            let fmt_ptr = match unsafe { audio_client.GetMixFormat() } {
                Ok(p) if !p.is_null() => p,
                _ => {
                    broken.push(BrokenDeviceEntry {
                        endpoint_id,
                        error: EndpointProbeError::FormatUnsupported,
                    });
                    continue;
                }
            };

            let parsed = unsafe { parse_mix_encoding(fmt_ptr) };
            let Some((encoding, sample_rate_hz, channels, block_align)) = parsed else {
                unsafe { CoTaskMemFree(Some(fmt_ptr as *const _)) };
                broken.push(BrokenDeviceEntry {
                    endpoint_id,
                    error: EndpointProbeError::FormatUnsupported,
                });
                continue;
            };

            let init_res = unsafe {
                audio_client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_NOPERSIST,
                    400_000, // 40 ms buffer in 100-ns units
                    0,
                    fmt_ptr,
                    None,
                )
            };
            unsafe { CoTaskMemFree(Some(fmt_ptr as *const _)) };

            if let Err(e) = init_res {
                broken.push(BrokenDeviceEntry {
                    endpoint_id,
                    error: classify_hresult(e.code()),
                });
                continue;
            }

            let capture_client = match unsafe { audio_client.GetService::<IAudioCaptureClient>() } {
                Ok(cap) => cap,
                Err(e) => {
                    broken.push(BrokenDeviceEntry {
                        endpoint_id,
                        error: classify_hresult(e.code()),
                    });
                    continue;
                }
            };

            if let Err(e) = unsafe { audio_client.Start() } {
                broken.push(BrokenDeviceEntry {
                    endpoint_id,
                    error: classify_hresult(e.code()),
                });
                continue;
            }

            active.push(ActiveDeviceStream {
                endpoint_id: endpoint_id.clone(),
                audio_client,
                capture_client,
                encoding,
                block_align,
                channels: channels as usize,
                accumulator: SignalWindowAccumulator::new(endpoint_id, sample_rate_hz, channels),
                scratch: Vec::with_capacity(2048),
            });
        }

        (active, broken)
    }

    fn drain_device_packets(stream: &mut ActiveDeviceStream) -> Result<(), EndpointProbeError> {
        loop {
            let packet_frames = unsafe { stream.capture_client.GetNextPacketSize() }
                .map_err(|e| classify_hresult(e.code()))?;
            if packet_frames == 0 {
                break;
            }
            let mut data_ptr: *mut u8 = ptr::null_mut();
            let mut frames_to_read: u32 = 0;
            let mut flags: u32 = 0;
            unsafe {
                stream.capture_client.GetBuffer(
                    &mut data_ptr,
                    &mut frames_to_read,
                    &mut flags,
                    None,
                    None,
                )
            }
            .map_err(|e| classify_hresult(e.code()))?;

            let frames = frames_to_read as usize;
            let is_silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0 || data_ptr.is_null();

            if is_silent || frames == 0 {
                stream.accumulator.push_silent_frames(frames);
            } else {
                let byte_len = frames.saturating_mul(stream.block_align);
                let bytes = unsafe { slice::from_raw_parts(data_ptr as *const u8, byte_len) };
                let total_samples = frames.saturating_mul(stream.channels);
                stream.scratch.clear();
                stream.scratch.reserve(total_samples);

                match stream.encoding {
                    SampleEncoding::Float32 => {
                        for chunk in bytes.chunks_exact(4).take(total_samples) {
                            let val = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                            stream.scratch.push(val);
                        }
                    }
                    SampleEncoding::Pcm16 => {
                        for chunk in bytes.chunks_exact(2).take(total_samples) {
                            let val = i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0;
                            stream.scratch.push(val);
                        }
                    }
                    SampleEncoding::Pcm24 => {
                        for chunk in bytes.chunks_exact(3).take(total_samples) {
                            let signed =
                                ((chunk[2] as i32) << 24 | (chunk[1] as i32) << 16 | (chunk[0] as i32) << 8)
                                    >> 8;
                            stream.scratch.push((signed as f32) / 8_388_608.0);
                        }
                    }
                    SampleEncoding::Pcm32 => {
                        for chunk in bytes.chunks_exact(4).take(total_samples) {
                            let val = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as f32
                                / 2_147_483_648.0;
                            stream.scratch.push(val);
                        }
                    }
                }
                stream.accumulator.push_interleaved_f32(&stream.scratch);
            }

            let _ = unsafe { stream.capture_client.ReleaseBuffer(frames_to_read) };
        }
        Ok(())
    }

    pub fn spawn_probe_worker(
        app: AppHandle,
        registry: Arc<Mutex<OpaqueEndpointRegistry>>,
        probe: Arc<(Mutex<ProbeControl>, Condvar)>,
    ) {
        std::thread::Builder::new()
            .name("fated-audio-probe".to_string())
            .spawn(move || {
                let _com = ComScope::init_mta();
                let Ok(enumerator) = (unsafe {
                    CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
                }) else {
                    return;
                };

                let (lock, cvar) = &*probe;
                loop {
                    let session_id = {
                        let mut ctrl = match lock.lock() {
                            Ok(g) => g,
                            Err(p) => p.into_inner(),
                        };
                        while !ctrl.stopped
                            && ctrl
                                .lease_deadline
                                .is_none_or(|d| Instant::now() >= d)
                        {
                            ctrl.lease_deadline = None;
                            ctrl = match cvar.wait(ctrl) {
                                Ok(g) => g,
                                Err(p) => p.into_inner(),
                            };
                        }
                        if ctrl.stopped {
                            return;
                        }
                        ctrl.session_id
                    };

                    let (mut streams, mut broken) = open_probe_streams(&enumerator, &registry);

                    loop {
                        let wait_res = {
                            let mut ctrl = match lock.lock() {
                                Ok(g) => g,
                                Err(p) => p.into_inner(),
                            };
                            if ctrl.stopped || ctrl.session_id != session_id {
                                break;
                            }
                            let Some(deadline) = ctrl.lease_deadline else {
                                break;
                            };
                            let now = Instant::now();
                            if now >= deadline {
                                ctrl.lease_deadline = None;
                                break;
                            }
                            let sleep_dur =
                                Duration::from_millis(100).min(deadline.saturating_duration_since(now));
                            let (guard, _) = match cvar.wait_timeout(ctrl, sleep_dur) {
                                Ok(pair) => pair,
                                Err(p) => p.into_inner(),
                            };
                            ctrl = guard;
                            if ctrl.stopped || ctrl.session_id != session_id {
                                break;
                            }
                            match ctrl.lease_deadline {
                                Some(d) if Instant::now() < d => {
                                    d.saturating_duration_since(Instant::now()).as_millis() as u64
                                }
                                _ => {
                                    ctrl.lease_deadline = None;
                                    break;
                                }
                            }
                        };

                        let mut devices = Vec::with_capacity(streams.len() + broken.len());
                        let mut idx = 0;
                        while idx < streams.len() {
                            match drain_device_packets(&mut streams[idx]) {
                                Ok(()) => {
                                    devices.push(streams[idx].accumulator.take_metrics());
                                    idx += 1;
                                }
                                Err(err) => {
                                    let failed = streams.swap_remove(idx);
                                    broken.push(BrokenDeviceEntry {
                                        endpoint_id: failed.endpoint_id.clone(),
                                        error: err,
                                    });
                                }
                            }
                        }
                        for b in &broken {
                            devices.push(EndpointProbeMetrics {
                                id: b.endpoint_id.clone(),
                                rms_dbfs: DBFS_FLOOR,
                                peak_dbfs: DBFS_FLOOR,
                                ch1_peak_dbfs: DBFS_FLOOR,
                                ch2_peak_dbfs: None,
                                voice_band_ratio: 0.0,
                                all_zeros: false,
                                error: Some(b.error),
                            });
                        }

                        let tick = AudioProbeTickPayload {
                            session_id,
                            lease_remaining_ms: wait_res,
                            devices,
                        };
                        emit_to_companion_voice_windows(&app, "desktop-audio-probe-tick", &tick);
                    }
                    drop(streams);
                }
            })
            .ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_usb_vid_pid_case_insensitively() {
        assert_eq!(
            extract_usb_vid_pid("USB\\VID_0951&PID_16DF&MI_00\\6&1a2b3c4d&0&0000"),
            Some("0951:16df".to_string())
        );
        assert_eq!(
            extract_usb_vid_pid("{1}.USB\\vid_0d8c&pid_0014\\5&abc"),
            Some("0d8c:0014".to_string())
        );
        assert_eq!(extract_usb_vid_pid("HDAUDIO\\FUNC_01&VEN_10EC"), None);
        assert_eq!(extract_usb_vid_pid("USB\\VID_ZZZZ&PID_1234"), None);
    }

    #[test]
    fn classifies_virtual_capture_endpoints() {
        for virt in [
            "Microphone (Steam Streaming Microphone)",
            "Microphone (NVIDIA Broadcast)",
            "SteelSeries Sonar - Microphone",
            "CABLE Output (VB-Audio Virtual Cable)",
            "Voicemeeter Out B1",
            "Headset Microphone (Oculus Virtual Audio Device)",
        ] {
            assert!(
                is_likely_virtual_endpoint(virt),
                "expected {virt} to be virtual"
            );
        }
        for hw in [
            "Microphone (HyperX QuadCast)",
            "Headset Microphone (Arctis Nova 7)",
            "Microphone (Realtek(R) Audio)",
            "Analogue 1 + 2 (Focusrite USB Audio)",
        ] {
            assert!(
                !is_likely_virtual_endpoint(hw),
                "expected {hw} to be physical"
            );
        }
    }

    #[test]
    fn voice_band_biquad_separates_speech_from_60hz_hum_and_dc() {
        for &rate in &[16_000_u32, 44_100, 48_000] {
            // 60 Hz hum + DC offset
            let mut hum_acc = SignalWindowAccumulator::new("ep_hum".into(), rate, 1);
            let frames = (rate / 2) as usize;
            let hum_samples: Vec<f32> = (0..frames)
                .map(|i| {
                    let t = (i as f32) / (rate as f32);
                    0.05 + 0.08 * (2.0 * PI * 55.0 * t).sin()
                })
                .collect();
            hum_acc.push_interleaved_f32(&hum_samples);
            let hum_metrics = hum_acc.take_metrics();
            assert!(
                hum_metrics.voice_band_ratio < 0.25,
                "expected low voice band ratio for 55Hz+DC at {rate}Hz, got {}",
                hum_metrics.voice_band_ratio
            );

            // Speech harmonics (300 Hz + 950 Hz + 1800 Hz)
            let mut speech_acc = SignalWindowAccumulator::new("ep_speech".into(), rate, 1);
            let speech_samples: Vec<f32> = (0..frames)
                .map(|i| {
                    let t = (i as f32) / (rate as f32);
                    0.12 * (2.0 * PI * 300.0 * t).sin()
                        + 0.08 * (2.0 * PI * 950.0 * t).sin()
                        + 0.05 * (2.0 * PI * 1800.0 * t).sin()
                })
                .collect();
            speech_acc.push_interleaved_f32(&speech_samples);
            let speech_metrics = speech_acc.take_metrics();
            assert!(
                speech_metrics.voice_band_ratio > 0.80,
                "expected high voice band ratio for speech harmonics at {rate}Hz, got {}",
                speech_metrics.voice_band_ratio
            );
        }
    }

    #[test]
    fn detects_all_zeros_and_channel_2_imbalance() {
        let mut zero_acc = SignalWindowAccumulator::new("ep_zero".into(), 48_000, 1);
        zero_acc.push_interleaved_f32(&vec![0.0_f32; 24_000]); // 500 ms
        let zero_metrics = zero_acc.take_metrics();
        assert!(zero_metrics.all_zeros);
        assert_eq!(zero_metrics.peak_dbfs, DBFS_FLOOR);

        let mut xlr_acc = SignalWindowAccumulator::new("ep_xlr".into(), 48_000, 2);
        let mut stereo = Vec::with_capacity(48_000);
        for i in 0..24_000 {
            let t = (i as f32) / 48_000.0;
            stereo.push(0.0); // Ch 1 silent
            stereo.push(0.25 * (2.0 * PI * 440.0 * t).sin()); // Ch 2 active (~ -12 dBFS)
        }
        xlr_acc.push_interleaved_f32(&stereo);
        let xlr_metrics = xlr_acc.take_metrics();
        assert!(!xlr_metrics.all_zeros);
        assert_eq!(xlr_metrics.ch1_peak_dbfs, DBFS_FLOOR);
        let ch2 = xlr_metrics.ch2_peak_dbfs.expect("stereo should report ch2");
        assert!(ch2 > -13.0 && ch2 < -11.5, "unexpected ch2 dbfs: {ch2}");
    }

    #[test]
    fn probe_lease_clamps_to_15s_and_opaque_registry_hides_raw_guids() {
        assert_eq!(clamp_probe_lease_ms(0), 1_000);
        assert_eq!(clamp_probe_lease_ms(5_000), 5_000);
        assert_eq!(clamp_probe_lease_ms(999_999), 15_000);
        assert_eq!(clamp_remediation_volume(-1.0), 0.05);
        assert_eq!(clamp_remediation_volume(2.5), 1.0);
        assert_eq!(clamp_remediation_volume(f32::NAN), 0.80);

        let mut reg = OpaqueEndpointRegistry::default();
        let a = reg.intern("{0.0.1.00000000}.{11111111-2222-3333-4444-555555555555}");
        let b = reg.intern("{0.0.1.00000000}.{aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee}");
        let a_again = reg.intern("{0.0.1.00000000}.{11111111-2222-3333-4444-555555555555}");
        assert_eq!(a, "ep_0");
        assert_eq!(b, "ep_1");
        assert_eq!(a, a_again);
        assert_eq!(
            reg.resolve_raw("ep_0"),
            Some("{0.0.1.00000000}.{11111111-2222-3333-4444-555555555555}")
        );
        assert_eq!(reg.resolve_raw("ep_999"), None);
    }
}
