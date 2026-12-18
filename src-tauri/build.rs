fn main() {
    let attributes = tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "set_ptt_config",
            "set_voice_state",
            "set_overlay_notice",
            "get_overlay_prefs",
            "set_overlay_prefs",
            "set_overlay_map_state",
            "get_desktop_info",
        ]),
    );
    tauri_build::try_build(attributes).expect("failed to run tauri-build");
}
