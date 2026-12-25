# Rusty Steel

A lightweight, native Rust replacement for SteelSeries GG / Sonar on Windows 10 & 11.

Instead of running Electron, web views, and background telemetry services, **Rusty Steel** runs as a ~4 MB headless tray daemon and spawns its GPU-accelerated `egui` window only when you open it.

## Features

- **4-Channel Virtual Mixer (`Master`, `Game`, `Chat`, `Mic`)**
  - Routes `RSS Game` (`VB-Audio Hi-Fi Cable`) and `RSS Chat` (`VB-Audio Virtual Cable`) to independent physical output devices (e.g. speakers for Game, headset for Chat) via WASAPI loopback + real-time resampling.
  - Real-time peak meters, per-channel mute, and Master gain control.
- **Built-in Biquad EQ Presets & Real-Time Effects**
  - EQ presets: `Flat`, `Music: Deep`, `Clarity`, `FPS Footsteps`, and `Broadcast Mic`.
  - Dedicated **Effects** tab per channel (`Game` / `Chat` / `Mic`): Compressor, Brickwall Limiter, Noise Gate, Low-Cut (85 Hz), Bass Boost, Stereo Width, Headphone Crossfeed, Reverb, Echo, Robot Voice, Pitch Shift, and Walkie-Talkie/Radio.
- **SteelSeries Arctis 7+ Wireless Integration (No GG Required)**
  - Reads live battery percentage and hardware **ChatMix** wheel directly over USB HID (`1038:220E`).
- **Keyboard Volume Key Routing**
  - Choose whether Windows volume keys control `Master`, `Game`, or `Chat`.
- **One-Click Self-Setup & Clean Uninstall**
  - Automatically opens on the **Setup** tab if virtual audio drivers are missing.
  - Installs to `%LOCALAPPDATA%\Programs\RustySteel\rusty-steel.exe` with Start Menu shortcut and optional Windows startup (`HKCU\...\Run`).
  - Downloads and silently installs signed **VB-Audio Hi-Fi Cable** (`RSS Game`) and **VB-Audio Virtual Cable** (`RSS Chat`), hides duplicate pins, and sets Windows defaults.
  - Includes **Uninstall Drivers (Admin)** to cleanly remove VB-Audio drivers, restore physical default playback, and remove shortcuts.
- **RDP Standby**
  - Automatically pauses audio bridges and HID polling when connected over Remote Desktop (`SM_REMOTESESSION`), preserving all device bindings and resuming cleanly on local return.

## Quick Start

> **Important:** **SteelSeries GG / Sonar is not required** and should be **uninstalled first**. Rusty Steel replaces Sonar completely; keeping both installed causes conflicts over Windows default audio devices and `ChatMix`. Setup automatically detects active Sonar virtual devices and blocks driver installation until GG/Sonar is removed.

1. Uninstall **SteelSeries GG** (recommended) if it is currently installed.
2. Download `rusty-steel.exe` from [Releases](https://github.com/vmikhailov/rusty-steel/releases).
3. Run `rusty-steel.exe` (statically linked with `+crt-static` — no `.NET`, `WebView2`, or VC++ Redistributable required).
4. If virtual audio drivers are not installed yet, the **Setup** tab opens automatically. Click **Install & Configure Drivers (Admin)** and accept the UAC prompt.
5. Route your games/browser to **`RSS Game`** and Discord/Teams/voice apps to **`RSS Chat`**.

## Building from Source

Requires Rust (2024 edition) on Windows:

```powershell
cargo build --release
```

The release binary is output to `target\release\rusty-steel.exe`.

## Third-Party Drivers

Rusty Steel's **Setup** downloads and configures official WHQL-signed installers from [VB-Audio](https://vb-audio.com/) (`VB-Audio Hi-Fi Cable` and `VB-Audio Virtual Cable`). Those drivers remain subject to VB-Audio's own license terms.

## License

[MIT](LICENSE)
