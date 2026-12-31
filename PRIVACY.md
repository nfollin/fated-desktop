# Privacy Policy

This policy explains what **Fated Wilds** Windows desktop companion app (`nfollin/fated-desktop`, `com.laserfate.thefated`) accesses on your PC, how it interacts with `https://fatedwilds.com` and The Isle, and what stays strictly local.

## 1. No Telemetry, Analytics, or Crash Uploads

`fated-desktop` does not collect, sell, or transmit usage analytics, behavioral telemetry, or automated crash reports. The desktop wrapper connects only to:
- `https://fatedwilds.com` (the companion site and WebRTC voice service), and
- `https://steamcommunity.com` / `https://login.steampowered.com` when you sign in via Steam OpenID 2.0.

All other HTTPS links open in your default web browser outside the app.

## 2. Keyboard & Mouse Input (Push to Talk and Encounter Shortcuts)

- **Configured Keys Only** — When you enable Push to Talk on `/voice`, `fated-desktop` uses Windows `GetAsyncKeyState` to check your configured Push to Talk and Whisper shortcuts (V and B by default). Each shortcut sends only its pressed or released state to the companion. The same loop checks configured map zoom and encounter bindings only while those features are active.
- **Off Outside Voice** — When Push to Talk is disarmed (Open Mic, muted, deafened, disconnected, or navigating away from `/voice`), the watcher stops checking both voice shortcuts. It sleeps when push to talk, map zoom, encounters, pickup/drop and reporting are all inactive.
- **Silence & report** checks F9 and Shift+R only while connected to Voice with The Isle in front. The desktop sends an action to the Voice window without the key text. These shortcuts also work when typing in game chat.
- **No Keylogging:** The app never records, stores, or transmits arbitrary keystrokes or key histories. It polls only the bindings for active features, including the optional pickup and drop shortcuts.
- **Encounter Shortcuts:** While The Isle is foreground, the watcher checks only the configured forensics and call-match bindings, even if the overlay is hidden. Each valid press emits one `{ kind: "forensics" | "callMatch" }` event to the companion window after confirming that the window is still on `https://fatedwilds.com`. Bindings and the `auto` or `system` message-delivery preference are stored in local overlay preferences. The desktop app does not send keystrokes or key histories to a server.
- **Opt-In Pickup and Drop Shortcuts:** `pickupBodyKey` defaults to `null` and is not polled until you configure it. While enabled, the watcher checks the configured pickup key and fixed G drop key only while The Isle is foreground, even if the overlay is hidden. Exact modifier matching also checks the fixed Ctrl, Shift, Alt, and Windows-key state; it does not scan unrelated character keys. It emits one `pt-carry-action` event per press with a random request ID, capture timestamp, and `pickup` or `drop` action. Pickup cannot use G. The event contains no key text, Steam ID, character identity, or target. Foreground polling cannot distinguish a gameplay press from typing in The Isle chat, so choose a pickup binding that will not be used there. The backend must resolve and validate your current character and target.
- The pickup shortcut's configured combo and bounded per-run status counters are available to the official companion page through the existing origin-checked desktop preferences/status IPC. The native watcher does not upload key history or diagnostic counters as telemetry.

## 3. Game Focus Detection ("Only when The Isle is focused")

- If you turn on **Only when The Isle is focused** in `/voice`, `fated-desktop` checks the currently focused Windows application using `GetForegroundWindow`, `GetWindowThreadProcessId`, `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`, and `QueryFullProcessImageNameW` solely to test whether its executable name is `TheIsleClient-Win64-Shipping.exe`.
- While shortcuts need a foreground check, the watcher reuses a limited-query process handle for the current window. It checks the window, process ID and process lifetime on each sample. Changing focus or disarming the watcher releases the handle.
- Window titles, paths of other applications, and running process lists are **never** logged, saved, or sent over the network.
- `fated-desktop` never reads or modifies The Isle's files or memory.

## 4. Microphone, Audio Troubleshooter & Voice Overlay (`overlay.html`)

- **Microphone Access:** Microphone permission in WebView2 is restricted exclusively to `https://fatedwilds.com`. Audio is streamed via WebRTC directly to the `voice-mcu` server on `amp.laserfate.com`, where it is processed in memory and **never recorded or saved to disk** (see `arc-companion`'s `PRIVACY.md` for full server-side audio details).
- **Local Windows Audio Troubleshooter (`audio_diag.rs`):** On `/voice`, `fated-desktop` inspects local Windows capture endpoints (default console/communications role, mute flag, input volume percentage, sample rate/channels, and Windows microphone privacy consent) so the app can display your Windows default microphone settings and warn when a selected/default mic is muted or silent while another connected microphone is picking up speech. Temporary multi-mic diagnostic probes discard audio samples immediately in memory after computing 100 ms scalar level meters (`dBFS` and speech-band ratio), auto-stop within 15 seconds or on leaving `/voice`, and never record audio or upload hardware identifiers to a server.
- **In-Game Overlay (`overlay.html`):** The transparent click-through overlay runs locally on your PC and displays only your local voice status (`NOT CONNECTED`, `NOT TALKING`, `TALKING`, `DEAFENED`)—and, when enabled, transient in-game status/countdown notices for your own session (such as a 60s dinosaur storage countdown, voucher code, voice-required warning, or muted/silent microphone warning). The overlay makes no network requests of its own and sends no data off your device. The separate Gateway mini-map can display numbered, approximate group positions when you and those group members share location in the companion site. These markers expire with the live sample and are kept in memory.

## 5. Local Data Stored on Your PC

`fated-desktop` itself creates no custom local database, key logs, or audio files. Standard WebView2 browser state for `https://fatedwilds.com` (such as your `__Host-arc_session` cookie and site settings like theme, voice sliders, and PTT keybind in `localStorage`) is stored by Microsoft Edge WebView2 under your Windows user profile (`%LocalAppData%\com.laserfate.thefated`). Overlay preferences, including an optional pickup-body combo, are stored locally by the desktop app in `overlay-prefs.json`; the combo defaults to off.

## 6. Uninstalling & Removing Local Data

- Uninstall **Fated Wilds** at any time from **Windows Settings → Apps → Installed apps**.
- To remove all local WebView2 cookies and cached site preferences, delete the `%LocalAppData%\com.laserfate.thefated` folder after quitting the app from the system tray.
- For privacy questions or feedback, contact `@nfollin` via `https://github.com/nfollin/fated-desktop`.
