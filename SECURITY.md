# Security Policy

This document describes the security model, permission boundaries, and vulnerability reporting process for **Fated Wilds** Windows desktop companion app (`nfollin/fated-desktop`, bundle ID `com.laserfate.thefated`), built with Tauri v2 and WebView2.

## Trust Boundary & Origin ACL

- **Strict Companion Origin (`src-tauri/capabilities/fated-remote.json`, `src-tauri/src/security.rs`):**
  - The main application window loads `https://fatedwilds.com`.
  - Tauri's `fated-remote` capability grants access to `core:event:default` and the three desktop commands (`set_ptt_config`, `set_voice_state`, `get_desktop_info`) **only** to window `main` when loaded from `https://fatedwilds.com/*` (`local: false`).
  - Every Rust command handler (`src-tauri/src/lib.rs`) also independently verifies `is_companion_origin(&url)`—requiring `https`, host `fatedwilds.com`, default port (no explicit port), and no URL username/password—returning `forbidden_origin` on any mismatch.
- **Microphone & Hardware Permissions (`on_permission_request`):**
  - Only `PermissionKind::Microphone` is allowed, and **only** when the webview's current origin satisfies `is_microphone_allowed(&url)` (`https://fatedwilds.com`).
  - All other permissions (camera, geolocation, notifications, etc.) and microphone requests from any other origin—including Steam OpenID pages—are denied.

## Navigation & External Link Handling

- **`classify_navigation` (`src-tauri/src/security.rs`, `src-tauri/src/lib.rs`):**
  - **Allowed in-app:** Only clean `https://` URLs with no embedded userinfo and no custom port on `fatedwilds.com`, `steamcommunity.com`, or `login.steampowered.com` (for Steam OpenID sign-in).
  - **Opened externally:** Any other clean `https://` link (such as Twitch or external community links) is intercepted in `on_navigation` and `on_new_window` and opened in your default system browser via `tauri-plugin-opener` (`open_js_links_on_click(false)`).
  - **Blocked outright:** Plaintext `http://` (including `localhost`/`127.0.0.1`), `file://`, `javascript:`, `data:`, `blob:`, `vbscript:`, `ftp://`, malformed URLs, and any URL containing `user:pass@` authority credentials are blocked.

## Keyboard Polling & Game Isolation (`src-tauri/src/ptt.rs`)

- **Minimal Key Watching:**
  - Navigating away from `/voice` immediately disarms PTT (`on_page_load`) and resets tray voice state. The watcher sleeps when all shortcuts are inactive.
  - While joined and The Isle has focus, F9 and Shift+R can send a single empty `desktop-quick-report` event to the connected, origin-checked Voice window. Active game bindings take priority.
  - While armed, PTT reads only the configured virtual-key/modifier combo (every 10 ms), using an `awaiting_release_before_arm` guard so holding a key while arming cannot latch the mic open. The same loop checks map zoom and encounter bindings only while those features are active.
  - It never installs a global keyboard hook (`SetWindowsHookEx`), never logs or buffers arbitrary keystrokes, and emits only a boolean `{ pressed }` state to the companion page while PTT is armed.
- **Encounter Shortcuts:**
  - While The Isle is foreground, the same watcher polls only the configured forensics and call-match combos, even when overlays are hidden. Each fires once when the primary key goes down with the exact modifier set and waits for release after a focus or binding change.
  - The origin-checked `get_desktop_info` command reports `encounterHotkeysSupported` as true on Windows, independent of overlay preferences. It reports `overlayAvailable` only when the game is foreground, notices and overlay visibility are enabled, the native overlay window is visible, and message delivery is set to `auto`.
  - It emits only `{ kind: "forensics" | "callMatch" }` to the `main` window, and only while that window's current URL passes the companion-origin check. No shortcut is emitted while Steam sign-in or another origin is loaded.
- **Opt-In Pickup and Drop Shortcuts:** `pickupBodyKey` defaults to `null` and stays off until explicitly configured. While enabled on Windows, the existing watcher checks the configured pickup key and fixed G drop key only while The Isle is foreground. Exact modifier matching also checks the fixed Ctrl, Shift, Alt, and Windows-key state; it does not scan unrelated character keys. Each action requires a release after arming, rebinding, or refocusing and emits once per press, even when the overlay is hidden. Pickup cannot use G. Foreground polling cannot tell an in-game chat keystroke from a gameplay press; choose a pickup binding that will not be used in chat.
  - It emits only `{ requestId, capturedAtMs, action }` as `pt-carry-action`, where `action` is `pickup` or `drop`, to the `main` window after checking the companion origin. The event contains no key text, player identity, target, or other action arguments. The backend must resolve and validate the current character and target before acting.
  - `get_desktop_info` exposes support, configured/armed/focus state, process-local capture and dispatch counts, and one fixed error code. These counters are not uploaded as telemetry and do not include key history or identities.
- **Process Focus Check (`game_only` mode):**
  - When "Only when The Isle is focused" is enabled, `is_the_isle_foreground()` inspects the foreground window's PID via `GetForegroundWindow`, `GetWindowThreadProcessId`, `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, ...)`, and `QueryFullProcessImageNameW` strictly to match the executable basename `TheIsleClient-Win64-Shipping.exe` (case-insensitively).
  - The watcher reuses that result only while the foreground window and PID still match and `GetExitCodeProcess` reports an active process. A missing foreground, failed image lookup or unavailable process never enables a shortcut. The watcher drops the handle when idle.
- **No Game File or Memory Modification:**
  - `fated-desktop` never opens The Isle with read/write memory rights (`PROCESS_VM_READ` / `PROCESS_VM_WRITE`), never injects DLLs, never hooks graphics APIs, and never reads or modifies The Isle's files, saves, or Easy Anti-Cheat protected binaries.

## Windows Audio Troubleshooter (`src-tauri/src/audio_diag.rs`)

- **Origin-Checked WASAPI Metadata & Bounded Signal Probes:**
  - `get_windows_audio_state`, `start_audio_troubleshooter_probe`, `stop_audio_troubleshooter_probe`, `apply_windows_mic_remediation`, and `open_windows_sound_settings` are gated to `main` and `voice-popout` on `https://fatedwilds.com` via `fated-remote` capabilities and explicit `is_companion_origin` checks.
  - Raw Windows endpoint GUIDs stay inside process memory; the companion page receives opaque per-process tokens (`ep_0`, `ep_1`, …) and sanitized device labels.
  - Parallel shared-mode capture probes (`AUDCLNT_SHAREMODE_SHARED | AUDCLNT_STREAMFLAGS_NOPERSIST`) run only on demand with a hard `15 s` maximum lease (and stop immediately on `/voice` navigation or popout close). PCM frames are discarded in memory after computing 100 ms scalar level/band summaries; per-process audio sessions (`IAudioSessionEnumerator`) are never inspected.
  - `open_windows_sound_settings` accepts only a closed Rust enum (`sound` or `microphone_privacy`) mapping to static `ms-settings:sound` or `ms-settings:privacy-microphone` URIs without relaxing `classify_navigation`'s `https://` web navigation block.

## Transparent Click-Through Voice Overlay (`dist/overlay.html`)

- **Isolated Local HUD Window:**
  - The overlay window (`overlay`) is a local static asset (`WebviewUrl::App("overlay.html")`) configured as `decorations(false)`, `transparent(true)`, `always_on_top(true)`, `skip_taskbar(true)`, `focused(false)`, and `set_ignore_cursor_events(true)` (plus CSS `pointer-events: none`) so it can never intercept mouse/keyboard input or steal game focus.
- **Safe Rendering & Transient Notices:**
  - `overlay.html` updates text strictly via `textContent` and CSS classes (`NOT CONNECTED`, `NOT TALKING`, `TALKING`, `DEAFENED`)—never `innerHTML`, `outerHTML`, `insertAdjacentHTML`, or dynamic script evaluation.
  - Transient in-game status/countdown notices (such as storage countdowns, vouchers, voice-required warnings, or muted/silent-mic warnings) use origin-checked IPC from `https://fatedwilds.com`, strict payload validation (allowed notice type, character/length limits, control-character stripping, automatic expiration), and `textContent`-only DOM rendering.
  - `set_overlay_notice` returns an error when the native event dispatch fails. A successful return means the event was accepted by Tauri's event dispatcher; there is no renderer acknowledgment, so it does not confirm that the overlay displayed the notice.

## Reporting a Vulnerability

If you find a security issue in `fated-desktop` (such as an origin bypass, IPC validation flaw, privilege/capability issue, or installer/WebView2 hardening gap), please report it privately before public disclosure:

1. **GitHub Security Advisories (Preferred):**  
   `https://github.com/nfollin/fated-desktop/security/advisories/new`
2. **Maintainer Contact:** Contact `@nfollin` privately via GitHub.

Please include your Windows version, `fated-desktop` version, reproduction steps or PoC, and whether the issue affects the WebView2 container, Tauri ACL/IPC layer, PTT watcher, or overlay window.
