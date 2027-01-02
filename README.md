# Fated Wilds — Windows Desktop Companion

**Fated Wilds** (`com.laserfate.thefated`) is the official Windows desktop companion app for [**Fated Wilds**](https://fatedwilds.com/) (*The Isle: Evrima*). Built with [Tauri v2](https://v2.tauri.app/) and Microsoft Edge WebView2 in Rust and JavaScript, it wraps the live companion web app with OS-wide Push-to-Talk, click-through in-game HUD overlays, system tray controls, and verified in-app updates—without touching game files, game memory, or Easy Anti-Cheat (EAC).

---

## Key Features

- **Friends overlay** opens an interactive, always-on-top window from the tray. Sign in to the companion and enable **Show overlays**. Exchange a one-use code, approve a friend request, then invite a friend to a same-species group from anywhere on the map. Turning off overlays closes this window.

- **OS-Wide Global Push-to-Talk (PTT):** Hold your bound key or mouse button to transmit on proximity voice while *The Isle: Evrima* is focused or fullscreen—something standard web browsers block once the browser loses window focus.
  - Supports single keys (`A`–`Z`, `0`–`9`, `F1`–`F12`, `Space`, `Tab`, `Caps Lock`, punctuation, `Numpad +`/`-`), side mouse buttons (`Mouse 4`, `Mouse 5`), standalone left/right modifiers, and `Ctrl` / `Shift` / `Alt` combinations (for example, `Ctrl + Shift + V` or `Shift + Mouse 4`).
- **"Only When The Isle Is Focused" Mic Gate:** Optional foreground check (`TheIsleClient-Win64-Shipping.exe`) that ignores your PTT key when you `Alt+Tab` to another window and immediately releases the mic on focus loss.
- **Click-Through In-Game Overlays:** Borderless, transparent, always-on-top HUD windows (`set_ignore_cursor_events(true)`) that appear **only while *The Isle* is open and focused** and never intercept mouse clicks or steal focus:
  - **Voice Status Pill:** Live indicator (`NOT CONNECTED`, `NOT TALKING`, `TALKING`, `MUTED`, `DEAFENED`) plus an automatic `NEEDS UPDATE` badge when a new desktop build is published. Placeable in any screen corner (`Top Left`, `Top Right`, `Bottom Left`, `Bottom Right`).
  - **Transient Action & Countdown Notices:** Live-ticking dinosaur storage countdowns, storage voucher codes, and voice-required alerts.
  - **Gateway Mini-Map:** Follow your dinosaur on a north-up view of the 3D map’s Woodland terrain. Changes to roads, bridges, structures, place names, food and zones in the desktop Map tab follow you into the game. The HUD retains your nearest landmark, heading, direction cone, optional trail and zoom hotkeys (`=` / `-` across `1.5×`–`11×`). Choose its screen corner in Account or the tray menu. Broadcast Cloak hides the map.
- **System Tray & Close Behavior:** Closing the main window follows the **When Closing Window** tray setting. **Exit App** is the default; choose **Minimize to Tray** to keep the app and an active voice session running.
- **Verified One-Click Updates:** Periodically checks `https://fatedwilds.com/voice-config.json`, verifies the installer's binary header and full `SHA-256` digest, and runs a passive Windows Installer upgrade (`msiexec /i ... /passive`).
- **Locked Origin & EAC-Safe Design:** All native Tauri commands and microphone access are restricted strictly to `https://fatedwilds.com`. No global `SetWindowsHookEx` keyboard hooks, no DLL injection, no graphics API hooks, and no game memory reads or writes.

### Companion Features (Player-Facing)

Inside the app window, **Fated Wilds** gives you access to the player companion features for *The Isle: Evrima*:

- **Nearby Proximity Voice (`/voice`):** 48 kHz spatial voice with directional **Stereo** (default), opt-in **3D Binaural (headphones)**, and **Mono** modes; Open Mic or Push-to-Talk, Mute, Deafen, **Auto-join voice on connect**, fast **Silence & report** (`F9` or `Shift+R`), live **Talking now** indicator, and a **Pop out mixer** window that stays usable across companion tabs. Includes a native **Windows Audio Troubleshooter** that shows your resolved Windows Default microphone and OS volume/mute status, alerts you with 1-click switching when your selected mic is silent while another connected mic hears your voice, offers a one-time **5-second Auto-Tune** wizard (with 1-click Revert), and provides an optional speech-gated **Auto-adjust mic gain** toggle.
- **Skin Catalog (`/skins`):** 2D illustrations and interactive 3D habitat viewer (SkinForge / Three.js) across playable species, growth preview, lighting controls, synchronized palettes, copyable Evrima Skin Creator preset codes, and **spawn-screen skin loadouts** for owned skins (applied automatically on the spawn-in screen; cannot be changed once spawned).
- **Current Dinosaur & Storage (`/my-dinos`):** Live species, growth, health, vitals, and **Prime** objective tracker; in-game **Store** and **Load** snapshots with movement-cancellation notices; searchable saved dinosaur slots; extra storage slots unlockable with Coins of Fate (`250` per slot); and **species reservations** for capped species.
- **Gateway Field Map (`/map`):** Interactive 4096 × 4096 Gateway basemap with toggleable roads, place names, structures, food, sanctuary, migration, and patrol-zone layers; searchable landmarks directory; private pins with copyable HUD coordinates; and opt-in live position, heading cone, and path trail.
- **Friends & Group (`/friends`):** Steam friends sync filtered by *The Isle*, same-species groups synced into in-game packs/herds, automatic leadership transfer, and **Regroup tokens** (free token recharges every 90 minutes; bonus tokens cost `90` Coins of Fate) to move consenting out-of-combat groups together to a random Gateway location.
- **Notifications (`/notifications`):** Unread bell badge (`99+` cap), filterable inbox (All, Invites, Updates & Clips, Messages), and inline **Join** / **Decline** buttons for pending group invites.
- **Black Box, Campfire & Field Encounters (`/tapestry`, `/campfire`):** Post-mortem **Black Box Tapestry** life replays (unlocked 15 minutes after death) with downloadable/deletable dinosaur journals on `/account`; **Campfire** creator streams, clips, landmark memories (**Fossilized Moments**), and multi-generational **Living Genealogy** trees; blind 1.5 km **Call-Match** (`F7`) and proximity-gated **Carcass Forensics** (`F8` or `!inspect`); and life-bound **`!slay`** / **`!slay confirm`** self-slay in game chat.
- **Account & Rewards (`/account`):** Steam profile and **Coins of Fate** balance/ledger, optional Twitch linking, **playtime rewards** (`12` coins per 10 min spawned; `72/hr`) and verified **stream watch rewards** (`24` coins per 10 min = `144/hr`, or `48` per 10 min = `288/hr` with the 2× subscriber bonus), **Broadcast Cloak**, **Custom message delivery** preference (**Automatic** overlay vs. **In-game system message**), overlay/hotkey settings, and an opt-in Pteranodon carry shortcut. Press G once to pick up and again to drop.

---

## Audio Stack & Bandwidth Recommendations

Proximity voice runs through a dedicated low-latency WebRTC audio server (`voice-mcu`) using **48 kHz / 20 ms** frames and **Opus** coding:

| Component | Details |
| --- | --- |
| **Transport** | WebRTC over UDP (`3478/udp`) with HTTPS/WSS signaling |
| **Codec** | Opus Fullband (`RestrictedLowDelay` CELT, `complexity = 6`, `packet_loss_perc = 2`) with harmonic pitch comb prefiltering/postfiltering enabled for clear speech |
| **Uplink (your mic → server)** | Mono Opus; browser noise suppression is turned off during live calls so server RNNoise doesn't double-process your voice |
| **Downlink (server → your PC)** | Forced 2-channel stereo Opus: **`64 kbps`** default for **Stereo (directional)**, **`80 kbps`** default for opt-in **3D Binaural (headphones)** |
| **Client-side processing** | Input gain, optional speech-gated **Auto-adjust mic gain**, multi-channel stereo/XLR-to-mono summing, optional peak limiter (**Soften loud peaks**), **Echo Cancellation**, local **Noise Gate** preview in headphone monitoring, and subtle environmental reflections (**Scene Audio**) with no world coordinates sent to your PC |
| **Server-side processing** | `80 Hz` high-pass filter, **RNNoise** neural noise suppression + VAD threshold, click & keyboard transient guard, RMS noise gate, opt-in speech-gated **Auto Gain Control**, proximity rolloff (50 m base cutoff, up to 70 m for larger species/growth, 1.5 s **Dying Breath** fade), and top-16 simultaneous speaker mixing |
| **Silence gating** | When nobody is audible nearby, the server stops sending downlink audio frames, so quiet periods use near-zero bandwidth |

### Recommended Bandwidth per Player

| Mode | Audio bitrate | Est. total w/ WebRTC/UDP headers | Est. data while actively listening |
| --- | ---: | ---: | ---: |
| **Stereo (directional)** *(default)* | `64 kbps` | `~72 kbps` down | `~32 MB/hr` |
| **3D Binaural (headphones)** *(opt-in)* | `80 kbps` | `~88 kbps` down | `~40 MB/hr` |
| **Your mic uplink** *(while talking)* | mono Opus | `~32–56 kbps` up | only while transmitting |

- **Minimum free headroom (in addition to *The Isle*):** `~100 kbps` sustained download / `~64 kbps` sustained upload on a stable, low-jitter connection with UDP allowed.
- **Recommended:** `250 kbps+` free download / `128 kbps+` free upload (wired Ethernet or strong 5 GHz Wi-Fi).
- **What happens if your connection can't keep up or drops packets:**
  - The server sends a fixed-bitrate, real-time `20 ms` CELT stream **without in-band FEC** and does not dynamically downshift bitrate per individual listener.
  - Under packet loss or congestion, you may hear **brief clipped syllables, robotic/metallic concealment glitches, or short dropouts** (packet-loss concealment fades out after 3 consecutive missing frames / `60 ms`).
  - If UDP audio stalls completely, WebRTC disconnects after about `5 seconds` and automatically retries up to **5 times** (exponential backoff from `1 s` to `8 s`).
  - **Tips on weak connections:** Switch **Nearby sound** from **3D Binaural** (`80 kbps`) to **Stereo (directional)** (`64 kbps`), switch from Wi-Fi to Ethernet if possible, and ensure your router/firewall allows outbound UDP.

---

## System Requirements

| Requirement | Details |
| --- | --- |
| **Operating System** | Windows 10 (version 1809 or newer) or Windows 11, **64-bit (`x64`)** |
| **WebView2 Runtime** | [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/en-us/microsoft-edge/webview2/) *(pre-installed on Windows 11 and up-to-date Windows 10 PCs)* |
| **Display Mode (for Overlays)** | Run *The Isle: Evrima* in **Windowed Fullscreen (Borderless)** or **Windowed** mode so Windows DWM can composite topmost transparent overlays over the game |
| **Audio & Account** | Microphone/headphones for `/voice` and a Steam account (signed in via Steam OpenID 2.0) |

---

## Installation

### Option 1: Install from GitHub Releases (Recommended)

1. Open the [**Latest Release**](https://github.com/nfollin/fated-desktop/releases/latest) page on GitHub.
2. Under **Assets**, download **`TheFated-<version>-x64.msi`** (for example, `TheFated-0.1.5-x64.msi`).
3. *(Optional)* Verify the installer checksum or GitHub build provenance attestation using the commands in [Verifying Your Download](#verifying-your-download-optional) below.
4. Double-click the downloaded `.msi` file and step through the Windows Installer wizard.
5. Launch **Fated Wilds** from the Windows Start Menu or Desktop shortcut.

### Option 2: Download from Fated Wilds Companion Site

1. Visit [**https://fatedwilds.com/**](https://fatedwilds.com/) in your browser and sign in with Steam.
2. Open the **Account** or **Voice** setup panel and click **Download Windows App** (which links directly to the latest verified release).
3. Run the downloaded `.msi` installer and launch **Fated Wilds**.

### Windows Defender SmartScreen Note

Release installers are built and attested automatically on GitHub Actions (`windows-latest`), without a commercial EV Authenticode signing certificate. On first run of a newly published `.msi`, Windows Defender SmartScreen may display **"Windows protected your PC"**:

1. Confirm you downloaded the installer from `https://github.com/nfollin/fated-desktop/releases` or `https://fatedwilds.com`.
2. Click **More info**, verify the file name (`TheFated-<version>-x64.msi`), and click **Run anyway**.

### Verifying Your Download (Optional)

Every GitHub Release publishes `SHA256SUMS.txt`, `TheFated-Setup.json`, and a cryptographic [GitHub Artifact Attestation](https://docs.github.com/en/actions/security-for-github-actions/using-artifact-attestations) proving the `.msi` was built directly from this repository's workflow.

**Verify SHA-256 hash in PowerShell:**

```powershell
Get-FileHash .\TheFated-0.1.5-x64.msi -Algorithm SHA256
```

Compare the printed `Hash` (case-insensitive) against `SHA256SUMS.txt` on the release page or `desktopSha256` in [`https://fatedwilds.com/voice-config.json`](https://fatedwilds.com/voice-config.json).

**Verify GitHub build provenance with GitHub CLI (`gh`):**

```powershell
gh attestation verify .\TheFated-0.1.5-x64.msi --repo nfollin/fated-desktop
```

---

## Updating & Uninstalling

### Updating

**Fated Wilds** checks [`https://fatedwilds.com/voice-config.json`](https://fatedwilds.com/voice-config.json) 5 seconds after startup and every 5 minutes thereafter:

1. When a newer release is available, a **Needs update · vX.Y.Z** button appears in the companion header (alongside a `NEEDS UPDATE` badge on the overlay and **Needs Update — Reinstall vX.Y.Z** in the system tray menu).
2. Click **Needs update** (or the tray menu item). The app downloads the new installer into `%LocalAppData%\com.laserfate.thefated\updates\`, verifies the MSI header bytes and full `SHA-256` digest, launches `msiexec.exe /i <installer> /passive`, and exits cleanly so the upgrade can complete.
3. You can also download and run a newer `.msi` manually at any time; upgrading in place preserves your Steam sign-in session and saved preferences.

### Uninstalling

1. Quit **Fated Wilds** completely by right-clicking its icon in the Windows system tray and choosing **Quit**.
2. Open **Windows Settings → Apps → Installed apps**, locate **Fated Wilds**, click the `⋯` menu, and select **Uninstall**.
3. *(Optional)* To also delete local WebView2 cookies, cached site settings, `overlay-prefs.json`, and downloaded update packages, remove the app's local data directory in PowerShell:

```powershell
Remove-Item -Recurse -Force "$env:LOCALAPPDATA\com.laserfate.thefated"
```

---

## Quick Start & Usage

### 1. Sign In & Configure Global Push-to-Talk

1. Open **Fated Wilds** and select **Sign in with Steam**. Authentication happens directly on Valve's `steamcommunity.com` / `login.steampowered.com` OpenID 2.0 pages—your Steam password and Steam Guard codes are never visible to Fated Wilds.
2. Go to **Voice** (`/voice`), pick your input microphone and output device, verify your mic level meter, and connect to voice.
3. Select **Push to Talk**, click the keybind button, and press any supported key, mouse button (`Mouse 4` / `Mouse 5`), or `Ctrl` / `Shift` / `Alt` combination.
4. Hold **Whisper** (B by default) for a light whisper effect at half the usual volume and hearing distance. The voice overlay shows **WHISPERING** during whispered speech, including on a second PC signed in with the same account. Choose a different key in **Voice** if B is already in use. Give each voice shortcut its own primary key.
5. *(Recommended)* Enable **Only when The Isle is focused** so pressing either key while typing or browsing outside *The Isle* never opens your mic.

> **Note:** Navigating away from `/voice` (when `/voice` is no longer the top-level page) automatically disarms PTT and puts the key watcher thread back to sleep. Embedded tab views opened inside `/voice` keep PTT and overlays active.

### 2. Customize In-Game Overlays & Hotkeys

Overlays automatically show when *The Isle* (`TheIsleClient-Win64-Shipping.exe`) is the active foreground window and hide as soon as you `Alt+Tab` away. You can adjust them from your **Account** settings in the app or by right-clicking the **system tray icon**:

| Setting | Default | Description |
| --- | --- | --- |
| **Show In-Game Overlays** | Enabled | Master visibility switch for all in-game overlay windows |
| **Voice Status** | Enabled | Shows `NOT CONNECTED`, `NOT TALKING`, `TALKING`, `MUTED`, or `DEAFENED` |
| **Action Notices** | Enabled | Shows live-ticking storage countdowns, voucher codes, and voice warnings |
| **Gateway Mini-Map** | Enabled | Shows the Gateway mini-map, nearest landmark, heading cone, and zoom level. It stays click-through while you play. |
| **Mini-Map Position** | `Top Right` | Choose any screen corner in **Account → Overlays & Hotkeys** or from the system tray. **Reset Mini-Map to Top Right** restores the default; your choice follows your Steam account. Use **Unlock Mini-Map** in the tray, drag the preview and select **Lock** to save a custom position on this PC. |
| **Mini-Map Trail** | Enabled | Draws a short breadcrumb trail behind your dinosaur on the mini-map (resets on species change) |
| **Call-Match / Forensics** | `F7` / `F8` | Set the keys in Account. Both work with the companion in the background and the overlay hidden while The Isle has focus. |
| **Broadcast Cloak** | Disabled | Hides the live mini-map and location overlays while streaming (*Account settings*) |
| **Silence & report** | F9 or Shift+R | While joined to Voice and The Isle is focused, silence incoming audio and send a report. Existing active bindings take priority. These keys also work in game chat. Rebind both keys in **Account → Overlays & Hotkeys**. |
| **Pteranodon carry** | Off (G suggested) | Enable the shortcut in **Account**. Keep *The Isle* focused with the companion running in the background. Tap G near an eligible passenger, then release and press G again to drop. You can also bind a separate pickup key. |
| **Voice Overlay Corner** | `Top Left` | Positions the Voice & Notices HUD (`Top Left`, `Top Right`, `Bottom Left`, `Bottom Right`; stacks clear of the mini-map when both use the same corner) |
| **Mini-Map Zoom In / Out** | `=` / `-` | Steps mini-map zoom across `1.5×`, `2.25×`, `3.5×` *(default)*, `5×`, `7.5×`, and `11×` while *The Isle* is focused (`Numpad +` / `Numpad -` also work with default `=` / `-` bindings) |

After switching back to The Isle, release any held gameplay shortcut and press it again. The companion checks game focus on each input cycle, independently of the overlay refresh. Map zoom requires the mini-map to be enabled and Broadcast Cloak off. Push-to-talk follows your voice settings.

### 3. System Tray Controls

- **Left-click** the tray icon (or launch **Fated Wilds** again) to restore and focus the existing window.
- **Closing the main window (`×`)** follows **When Closing Window** (default **Exit App**). Choose **Minimize to Tray** to keep Fated Wilds running and preserve an active voice call.
- **Right-click** the tray icon for quick controls:
  - **Show** — Restore and focus the main companion window
  - **Toggle Mute** / **Toggle Deafen** / **Leave Voice** *(enabled while connected to voice)*
  - **Show In-Game Overlays** — Master overlay toggle
  - **Overlay Elements** — Individual checkboxes for *Voice Status*, *Action Notices*, and *Gateway Mini-Map*
  - **Voice Overlay Corner** — *Top Left*, *Top Right*, *Bottom Left*, *Bottom Right*
  - **Mini-Map Position** — *Top Left*, *Top Right*, *Bottom Left*, *Bottom Right*, or **Reset Mini-Map to Top Right**
  - **When Closing Window** — **Exit App** (default) or **Minimize to Tray**
  - **Up to Date** / **Needs Update — Reinstall vX.Y.Z** — Trigger verified in-app update
  - **Quit** — Disconnect and exit **Fated Wilds** completely

---

## Security, Privacy & Anti-Cheat Compatibility

For complete details, read [**SECURITY.md**](SECURITY.md) and [**PRIVACY.md**](PRIVACY.md).

- **Strict Companion Origin ACL:** Tauri capabilities (`src-tauri/capabilities/fated-remote.json`) and explicit Rust origin checks (`is_companion_origin` in `src-tauri/src/security.rs`) allow desktop IPC commands and microphone permissions **only** from `https://fatedwilds.com` (clean HTTPS, default port, no URL credentials).
- **Safe Navigation:** Only `https://fatedwilds.com`, `https://steamcommunity.com`, and `https://login.steampowered.com` can load inside the app window. Other clean `https://` links open in your default external browser; `http://`, `file://`, `javascript:`, `data:`, `blob:`, and credentialed URLs are blocked outright.
- **No Keylogging:** When Push-to-Talk or mini-map zoom hotkeys are armed, `fated-ptt-watcher` polls **only** your configured virtual key(s) via `GetAsyncKeyState` and sleeps on a `Condvar` at 0% CPU whenever disarmed. Arbitrary keys are never read, buffered, or transmitted.
- **Easy Anti-Cheat (EAC) Safe:** *Fated Wilds* never opens *The Isle* with `PROCESS_VM_READ` or `PROCESS_VM_WRITE`, never reads or modifies game files, and never injects DLLs or graphics hooks. Foreground detection uses `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `QueryFullProcessImageNameW` solely to check whether the focused window is `TheIsleClient-Win64-Shipping.exe`.
- **Zero Telemetry:** No analytics SDKs, crash uploaders, or audio recordings.

---

## Building from Source

### Prerequisites

1. **Windows 10 or 11 (x64)** with **Microsoft Edge WebView2 Runtime**
2. [**Node.js 22+**](https://nodejs.org/) (includes `npm`)
3. [**Rust (stable)**](https://rustup.rs/) targeting `x86_64-pc-windows-msvc`
4. [**Visual Studio C++ Build Tools**](https://visualstudio.microsoft.com/visual-cpp-build-tools/) (*Desktop development with C++* workload + Windows 10/11 SDK)
5. *(Optional)* [**WiX Toolset v3**](https://wixtoolset.org/) — if not already installed on `PATH`, `@tauri-apps/cli` downloads and caches the WiX binaries automatically during MSI bundling.

### Clone, Test, Run & Package

```powershell
git clone https://github.com/nfollin/fated-desktop.git
cd fated-desktop

# Install locked CLI dependencies without running lifecycle scripts
npm ci --ignore-scripts

# Check the mini-map with synthetic game events (installed Chrome on Windows)
node --test tests/map-overlay.test.mjs

# Run the Rust unit test suite (PTT state machine, URL/origin security, overlay sanitization, updater SHA-256/header checks)
cargo test --manifest-path src-tauri/Cargo.toml

# Launch in development mode
npm run tauri dev

# Build a release Windows x64 MSI installer
npm run tauri build -- --bundles msi
```

The compiled MSI installer is written to:

```text
src-tauri/target/release/bundle/msi/Fated Wilds_<version>_x64_en-US.msi
```

Map and voice popouts are created on background workers and serialized by window label so repeated requests reuse the same window. Tauri documents that `WebviewWindowBuilder` deadlocks when called from synchronous commands and event handlers on Windows ([Tauri API note](https://docs.rs/tauri/latest/tauri/webview/struct.WebviewWindowBuilder.html)). Rust regression tests cover request serialization and close preference defaults.

### Repository Layout

```text
fated-desktop/
├── .github/
│   ├── dependabot.yml             # Automated Cargo, npm, and GitHub Actions updates
│   └── workflows/
│       ├── release.yml            # Builds Windows MSI, SHA256SUMS.txt, provenance attestation & GitHub Release
│       ├── codeql.yml             # CodeQL static analysis (Rust, JS/TS, GitHub Actions)
│       └── security.yml           # cargo-audit, npm audit, and Gitleaks secret scanning
├── dist/                          # Local static assets bundled for click-through HUD windows
│   ├── index.html                 # Minimal local fallback shell
│   ├── overlay.html / overlay.js  # Voice status pill & transient action/countdown notice HUD
│   ├── map-overlay.html / .js     # Gateway mini-map HUD
│   ├── gateway-data.json          # Gateway landmarks, summit and zones
│   ├── gateway-reference.json     # Public routes, structures and resources
│   └── gateway-woodland.jpg       # North-up render of the 3D terrain
├── src-tauri/
│   ├── capabilities/
│   │   ├── fated-remote.json      # Grants desktop bridge commands strictly to https://fatedwilds.com/*
│   │   └── overlay-local.json     # Grants read-only event listening to local overlay windows
│   ├── icons/                     # Application & system tray icons
│   ├── permissions/               # Tauri v2 command permission manifests
│   ├── src/
│   │   ├── main.rs                # Windows subsystem entry point
│   │   ├── lib.rs                 # Window setup, navigation/permission guards, and IPC command handlers
│   │   ├── ptt.rs                 # Condvar-backed GetAsyncKeyState PTT & map-zoom watcher + foreground check
│   │   ├── security.rs            # Origin/URL classification, notice sanitization, semver & installer URL rules
│   │   ├── tray.rs                # System tray menu, overlay placement/visibility, and overlay-prefs.json
│   │   └── updater.rs             # Periodic /voice-config.json check, streaming SHA-256 + magic-byte verifier, msiexec launcher
│   ├── Cargo.toml
│   └── tauri.conf.json
├── PRIVACY.md
├── SECURITY.md
└── package.json
```

### Versioning & Releases

1. Bump the version (`0.1.x`) identically in all three manifests—enforced by the `manifests_declare_identical_desktop_version` unit test:
   - `package.json`
   - `src-tauri/Cargo.toml` (and `Cargo.lock` via `cargo check --manifest-path src-tauri/Cargo.toml`)
   - `src-tauri/tauri.conf.json`
2. Push the commit to `main` and push a matching annotated or lightweight tag `v0.1.x`:
   ```powershell
   git tag v0.1.x
   git push origin main v0.1.x
   ```
3. `.github/workflows/release.yml` runs the Rust unit tests, builds `TheFated-0.1.x-x64.msi`, generates `TheFated-Setup.json` and `SHA256SUMS.txt`, attests build provenance, and publishes the GitHub Release. `https://fatedwilds.com/voice-config.json` automatically picks up the latest release so installed clients offer a verified in-app upgrade.

---

## Troubleshooting

- **Push-to-Talk does not activate while *The Isle* is focused:**
  - Make sure Steam and *The Isle* are **not** running as Administrator (`Run this program as an administrator` unchecked). Windows User Interface Privilege Isolation (UIPI) blocks standard-privilege apps from reading key state while an elevated window has focus.
  - Confirm you are on the **Voice** (`/voice`) page (or an embedded tab inside `/voice`), connected to voice, and set to **Push to Talk** rather than Open Mic.
  - Try binding a key or mouse button that does not conflict with an active system-wide shortcut.
- **In-game overlays are not showing:**
  - Overlays intentionally hide whenever *The Isle* (`TheIsleClient-Win64-Shipping.exe`) is not the focused foreground window—click back into *The Isle* to view them.
  - Set *The Isle*'s video display mode to **Windowed Fullscreen (Borderless)** rather than exclusive fullscreen.
  - Right-click **Fated Wilds** in the system tray and verify **Show In-Game Overlays** and the desired **Overlay Elements** (*Voice Status*, *Action Notices*, *Gateway Mini-Map*) are checked. Use **Mini-Map Position** to choose a corner or reset it to the top right.
  - If only the mini-map is hidden, check your **Account** settings to ensure **Broadcast Cloak** is turned off (and that your character is spawned in-game on Gateway).
- **Microphone is silent or unavailable:**
  - Open **Windows Settings → Privacy & security → Microphone** and ensure both **Microphone access** and **Let desktop apps access your microphone** are enabled.
  - Select the desired input device on `/voice` and check your input gain and noise-gate threshold.
- **Launching the app appears to do nothing:**
  - Single-instance mode prevents duplicate windows. Check the Windows system tray (including the `^` hidden icons menu) and click **Fated Wilds** icon to bring the existing window forward.
