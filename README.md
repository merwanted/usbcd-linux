<p align="center">
  <img src="installer/USBCD-logo.png" width="120" height="120" alt="usbcd-linux logo">
</p>

# usbcd-linux — Turn an Android Tablet into a 120 Hz Second Monitor over USB-C (Linux Wayland)

*Türkçe dokümantasyon: [README.tr.md](README.tr.md) · Original German Windows docs: [README.de.md](README.de.md)*

**usbcd-linux** turns an Android tablet connected via a standard USB-C cable (ADB) into a native **virtual second monitor** on **Linux Wayland** (**KDE Plasma 6 / KWin**, **GNOME / Mutter**, **Hyprland**, and **Sway**). No Wi-Fi, no VNC/KRFB: frames are captured via zero-copy **DMA-BUF / PipeWire**, hardware-encoded on your GPU (NVIDIA NVENC, Intel VA-API / VDENC, or AMD VA-API), and streamed over USB with ultra-low latency.

Optionally, you can also enable **PipeWire virtual speakers** (`USBCD_AUDIO=1`), **multi-touch** (`USBCD_TOUCH=1`), and **pressure/tilt stylus input** (`USBCD_STYLUS=1`) locked to `Virtual-USBCD` via Linux `/dev/uinput` (`USBCD_INPUT=1` enables both).

---

## Key Features

- **Native Wayland Virtual Display (`KDE Plasma 6`, `GNOME`, `Hyprland`, `Sway`):** Primary live-tested target is KDE Plasma 6 (`zkde_screencast_unstable_v1` + automatic `kscreen-doctor` placement and **60 / 90 / 120 Hz** custom modes in the tablet's native aspect ratio), alongside Mutter ScreenCast, `hyprctl`, and `swaymsg` + `xdg-desktop-portal` backends.
- **Ultra-Low-Latency Architecture:**
  - `gdppay` Access-Unit framing dispatches every encoded frame over USB immediately without waiting for the next frame.
  - Bit-level H.264 and HEVC **SPS bitstream patching** (`max_dec_frame_buffering=1` / `SpsMaxLatencyPictures=0`) and Qualcomm Venus **Turbo clock locking** minimize hardware decode delay.
  - Linux TCP sockets configured with `TCP_NODELAY`, `TCP_QUICKACK`, and `SO_SNDBUF` clamping eliminate bufferbloat.
- **Multi-GPU Hardware Encoding:** Full support for NVIDIA (NVENC), Intel + NVIDIA Hybrid Laptops (Optimus), Intel UHD / Iris Xe / Arc (VA-API & dedicated fixed-function VDENC ASIC), AMD Radeon (Mesa VA-API), and multi-threaded CPU (`x264`) fallback.
- **Pure Display Mode by Default:** Audio and stylus/touch forwarding stay off by default for maximum streaming performance and can be enabled anytime via environment variables.
- **Mutual HMAC-SHA256 Authentication:** Ephemeral per-session secret exchanged over local ADB; zero internet traffic, zero telemetry.

---

## 1. Requirements & Installation

### System Requirements
- **Desktop Environment:** Wayland — KDE Plasma 6 (KWin), GNOME (Mutter), Hyprland, or Sway
- **Toolchain:** Rust (`rustup` / `cargo`)
- **Device:** Android 8.0+ tablet with a data-capable USB-C cable

### Package Installation by Distribution

#### Arch Linux / CachyOS / EndeavourOS / Manjaro
```bash
sudo pacman -S rust android-tools pipewire libpulse kscreen \
  gstreamer gst-plugin-pipewire gst-plugin-va \
  gst-plugins-base gst-plugins-good gst-plugins-bad gst-plugins-ugly
```
Install your GPU's hardware media driver:
- **Intel GPU (UHD / Iris Xe / Arc):** `sudo pacman -S intel-media-driver`
- **AMD Radeon GPU / APU:** `sudo pacman -S mesa libva-mesa-driver`
- **NVIDIA GPU (or Intel+NVIDIA Hybrid):** `sudo pacman -S nvidia-utils cuda` *(keep `intel-media-driver` installed on hybrid laptops for zero-copy DMA-BUF capture)*

#### Fedora
```bash
sudo dnf install cargo rust android-tools pipewire pulseaudio-utils kscreen \
  gstreamer1 gstreamer1-pipewire gstreamer1-vaapi \
  gstreamer1-plugins-base gstreamer1-plugins-good \
  gstreamer1-plugins-bad-free gstreamer1-plugins-ugly-free libva-intel-media-driver
```

#### Ubuntu / Debian
```bash
sudo apt install cargo rustc adb pipewire pulseaudio-utils kscreen \
  gstreamer1.0-tools gstreamer1.0-pipewire gstreamer1.0-vaapi \
  gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
  gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly intel-media-va-driver
```

---

## 2. Tablet Setup (One-Time)

1. Open **Settings → About tablet** and tap **Build number** 7 times to unlock Developer options.
2. Enable **Developer options → USB debugging**.
3. *(Samsung One UI 6+ devices)* Turn off **Settings → Security and privacy → Auto Blocker** (it blocks USB ADB commands while active).
4. Connect your tablet via USB-C and accept the prompt with **"Always allow from this computer"** (`adb devices` should list your tablet as `device`).
5. If `release-apk/USBCD.apk` is present, `usbcd-linux` installs it automatically on first connect (otherwise build/install once from the `android/` directory using Android Studio).

---

## 3. Quick Start

Clone the repository and run the launch script:

```bash
git clone https://github.com/merwanted/usbcd-linux.git
cd usbcd-linux
./run-linux.sh      # CLI / terminal mode
./run-gui.sh        # GTK4 desktop GUI + system tray mode
```

`run-linux.sh` compiles `host-linux` in optimized LTO `release` mode, detects your tablet over ADB, attaches `Virtual-USBCD` to the **right** of your main display, and starts streaming. Press `Ctrl+C` to exit cleanly; the virtual monitor and port forwards are removed automatically.

### Desktop Menu Installation
To install `usbcd-linux` to `~/.local/bin` and add **USBCD Linux** to your application launcher menu (KDE Plasma / GNOME / etc.):
```bash
./install.sh            # Install binary, icon, and desktop entry
./install.sh --uninstall
```

---

## 4. GPU-Specific Settings & Commands (`USBCD_ENCODER`)

By default (`USBCD_ENCODER=auto`), `usbcd-linux` automatically selects the fastest available hardware encoder. You can explicitly target a specific GPU backend using `USBCD_ENCODER`:

| GPU Configuration | GStreamer Pipeline | Command |
|---|---|---|
| **Auto (Recommended)** | Probes `NVENC` → `Intel VDENC` → `VA-API` → `x264` in order | `./run-linux.sh` |
| **Intel + NVIDIA Hybrid (Optimus)** *(e.g. Intel UHD/Iris + RTX 3050/4060)* | KWin `DMABuf` → Intel `vapostproc` → `cudaupload` → **NVIDIA NVENC** *(artifact-free surface isolation, offloads 3D iGPU)* | `USBCD_ENCODER=nvidia ./run-linux.sh` |
| **Dedicated Desktop / dGPU NVIDIA (GTX / RTX)** | Direct **NVIDIA NVENC** (`ultra-low-latency`, `preset=p1`, `zerolatency`) | `USBCD_ENCODER=nvidia ./run-linux.sh` |
| **Intel Integrated / Arc GPU** *(UHD, Iris Xe, Arc)* | **Intel VDENC** (`vah265lpenc` fixed-function ASIC, 0% 3D EU load) or zero-copy `VAMemory` VA-API | `USBCD_ENCODER=intel ./run-linux.sh` |
| **AMD Radeon (RX Series & Ryzen APU)** | **Mesa VA-API** (`vah265enc` / `vah264enc`, zero-copy `VAMemory`) | `USBCD_ENCODER=amd ./run-linux.sh` |
| **CPU Fallback (No HW Encoder)** | Multi-threaded **x264** (`tune=zerolatency`, `ultrafast`, `sliced-threads`) | `USBCD_ENCODER=software ./run-linux.sh` |

### GPU Tips
- **Intel + NVIDIA Hybrid Laptops:** KWin Wayland typically composites on the integrated Intel GPU. `USBCD_ENCODER=nvidia` captures via zero-copy Intel `DMABuf` and offloads encoding onto the discrete RTX GPU. To keep the NVIDIA dGPU asleep on battery power, run `USBCD_ENCODER=intel ./run-linux.sh`.
- **Entry-Level Integrated GPUs (e.g. 16-EU Intel UHD GT1):** For heavy full-screen desktop blur animations such as KDE Overview (`Super+W`), running at `1600x960 @ 90 Hz` keeps compositor load light:
  ```bash
  USBCD_ENCODER=intel USBCD_RES=1600x960 USBCD_FPS=90 ./run-linux.sh
  ```
- **AMD Radeon Systems:** Powered by Mesa `gst-plugin-va` (`USBCD_ENCODER=amd ./run-linux.sh`).

---

## 5. Configuration File, CLI Flags & Environment Variables

Settings follow this precedence order: **`~/.config/usbcd-linux/config.toml` < `USBCD_*` environment variables < CLI flags**.

Generate a starter config file or inspect the active settings:
```bash
./host-linux/target/release/usbcd-linux --init-config
./host-linux/target/release/usbcd-linux --print-config
./host-linux/target/release/usbcd-linux --help
```

| Variable | Default | Description & Options |
|---|---|---|
| `USBCD_CONFIG` | `~/.config/usbcd-linux/config.toml` | Custom TOML config file path (`--config <PATH>`) |
| `USBCD_BACKEND` | *(auto)* | Display backend override: `auto`, `kwin`, `gnome`, `hyprland`, `sway` |
| `USBCD_ENCODER` | `auto` | Encoder backend: `auto`, `nvidia` (`nvenc`), `intel`, `amd` (`vaapi`), `software` (`cpu`) |
| `USBCD_CODEC` | `auto` | Video codec: `auto` (prefers HEVC when supported), `hevc` (`h265`), `avc` (`h264`) |
| `USBCD_QUALITY` | `low-latency` | Preset: `low-latency` (12 Mbps), `balanced` (16 Mbps + Spatial AQ), `sharp` (24 Mbps + Spatial AQ) |
| `USBCD_RES` | *(auto)* | Stream resolution in native aspect ratio, e.g. `1856x1120`, `1600x960`, `1280x768` |
| `USBCD_FPS` | *(panel Hz)* | Virtual output refresh rate (`30`–`120`), e.g. `120`, `90`, `60` |
| `USBCD_BITRATE_KBPS` | *(from quality)* | Override target bitrate in kbps (`2000`–`60000`) |
| `USBCD_STATS` | `0` | Set `1` to display live **FPS, Mbit/s, decode ms, and USB RTT** on the tablet |
| `USBCD_AUDIO` | `0` | Set `1` to create `"USBCD Tablet Speakers"` in PipeWire and stream uncompressed PCM audio |
| `USBCD_TOUCH` | `0` | Set `1` (`--touch`) to enable `/dev/uinput` **multi-touch** locked to `Virtual-USBCD` |
| `USBCD_STYLUS` | `0` | Set `1` (`--stylus`) to enable `/dev/uinput` **pressure + tilt pen** locked to `Virtual-USBCD` |
| `USBCD_INPUT` | `0` | Legacy shortcut: set `1` (`--input`) to enable both touch and stylus together |
| `RUST_LOG` | `info` | Log verbosity: `debug`, `info`, `warn`, `error` |

---

## 6. Common Command Examples

```bash
# Run with live latency (decode ms / USB RTT) and FPS overlay on the tablet
USBCD_STATS=1 ./run-linux.sh

# Extra-sharp text mode for coding & design work (25 Mbit/s)
USBCD_BITRATE_KBPS=25000 ./run-linux.sh

# Separate audio, touch, or stylus modes
USBCD_AUDIO=1 ./run-linux.sh
USBCD_TOUCH=1 ./run-linux.sh
USBCD_STYLUS=1 ./run-linux.sh

# Full feature mode: Display + PipeWire Audio + Stylus & Touch
USBCD_AUDIO=1 USBCD_TOUCH=1 USBCD_STYLUS=1 ./run-linux.sh

# NVIDIA H.264 low-packet-size mode
USBCD_ENCODER=nvidia USBCD_CODEC=avc USBCD_BITRATE_KBPS=10000 ./run-linux.sh
```

---

## 7. Troubleshooting

- **`adb devices` shows `unauthorized`:** Unlock your tablet screen and accept the USB debugging prompt with *"Always allow from this computer"*.
- **`no element "pipewiresrc"` or `no element "vapostproc"`:** Make sure `gst-plugin-pipewire` and `gst-plugin-va` are installed (`gst-inspect-1.0 pipewiresrc`).
- **Stylus/touch doesn't move cursor when `USBCD_TOUCH=1` / `USBCD_STYLUS=1` (`Permission denied` on `/dev/uinput`):** Add your user to the `input` group and re-login:
  ```bash
  sudo usermod -aG input $USER
  ```
- **No hardware encoder found:** Test connectivity first with `USBCD_ENCODER=software ./run-linux.sh`.

---

## 8. Project Structure

```text
host-linux/   Linux (Wayland) Rust host (KWin/GNOME/Hyprland/Sway, PipeWire, GStreamer, uinput, GTK4 GUI)
android/      Android tablet app (Kotlin, zero third-party dependencies, low-latency MediaCodec)
host/         Original Windows 11 Rust host (reference implementation)
run-linux.sh  Helper script to build and launch the Linux host
run-gui.sh    Helper script to launch the GTK4 desktop GUI + system tray
install.sh    Install binary, icon, and desktop menu entry to ~/.local
```

---

## 9. Credits & License

Based on the open-source [USBCD](https://github.com/samuelgoestomars2607/USBCD) project by **Samuel E. Ramirez**, extended with the Linux (Wayland) host implementation (`usbcd-linux`).

Distributed as free software under the **GNU General Public License v3.0 or later ([LICENSE](LICENSE))**. See [installer/THIRD-PARTY.txt](installer/THIRD-PARTY.txt) for third-party component notices.
