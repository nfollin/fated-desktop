fn main() {
    let attributes = tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "set_ptt_config",
            "set_voice_state",
            "set_overlay_notice",
            "get_overlay_prefs",
            "set_overlay_prefs",
            "set_overlay_map_state",
            "edit_map_position",
            "open_map_popout",
            "open_voice_popout",
            "check_desktop_update",
            "set_overlay_update_state",
            "install_desktop_update",
            "get_desktop_info",
            "get_windows_audio_state",
            "start_audio_troubleshooter_probe",
            "stop_audio_troubleshooter_probe",
            "apply_windows_mic_remediation",
            "open_windows_sound_settings",
        ]),
    );
    tauri_build::try_build(attributes).expect("failed to run tauri-build");
}
