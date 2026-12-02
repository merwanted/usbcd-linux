<p align="center">
  <img src="installer/USBCD-logo.png" width="120" height="120" alt="usbcd-linux logo">
</p>

# usbcd-linux — Turn an Android Tablet into a 120 Hz Second Monitor over USB-C (Linux / KDE Plasma 6 Wayland)

*Türkçe rehber: [README.md](README.md) · Original German Windows docs: [README.de.md](README.de.md)*

**usbcd-linux** turns an Android tablet connected via USB-C (ADB) into a native **virtual second monitor** on **KDE Plasma 6 (Wayland)**. No Wi-Fi, no VNC/KRFB: frames are captured directly from KWin's `zkde_screencast_unstable_v1` protocol via **DMA-BUF / PipeWire**, hardware-encoded on your GPU (NVIDIA NVENC, Intel VA-API / VDENC, or AMD VA-API), and streamed over USB with ultra-low latency.

Optionally, you can also enable **PipeWire virtual speakers** (`USBCD_AUDIO=1`) and **multi-touch + pressure/tilt stylus forwarding** via Linux `/dev/uinput` (`USBCD_INPUT=1`).

---

## Quick Start

### 1. Install Dependencies (Arch Linux example)
```bash
sudo pacman -S rust android-tools pipewire kscreen \
  gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad gst-plugins-ugly
# Plus your GPU driver:
# Intel:  sudo pacman -S intel-media-driver
# AMD:    sudo pacman -S mesa libva-mesa-driver
# NVIDIA: sudo pacman -S nvidia-utils cuda
```

### 2. Prepare Tablet
Enable **Developer options → USB debugging** on your Android 8.0+ tablet, connect it via USB-C, and accept **"Always allow from this computer"**. Ensure the USBCD Android app (`release-apk/USBCD.apk` or built from `android/`) is installed.

### 3. Build & Run
```bash
./run-linux.sh
```

---

## GPU-Specific Settings & Commands (`USBCD_ENCODER`)

| GPU Configuration | Pipeline Used | Command |
|---|---|---|
| **Auto (Recommended)** | Tries `NVENC` → `Intel VDENC` → `VA-API` → `x264` | `./run-linux.sh` |
| **Intel + NVIDIA Hybrid (Optimus)** | KWin `DMABuf` → Intel `vapostproc` → `cudaupload` → **NVIDIA NVENC** | `USBCD_ENCODER=nvidia ./run-linux.sh` |
| **Dedicated NVIDIA (GTX / RTX)** | Direct **NVIDIA NVENC** (`ultra-low-latency`, `p1`, `zerolatency`) | `USBCD_ENCODER=nvidia ./run-linux.sh` |
| **Intel iGPU / Arc** | **Intel VDENC** (`vah265lpenc` fixed-function ASIC) or zero-copy `VAMemory` VA-API | `USBCD_ENCODER=intel ./run-linux.sh` |
| **AMD Radeon (RX / APU)** | **Mesa VA-API** (`vah265enc` / `vah264enc`, zero-copy `VAMemory`) | `USBCD_ENCODER=amd ./run-linux.sh` |
| **CPU Fallback (No HW Encoder)** | Multi-threaded **x264** (`tune=zerolatency`, `ultrafast`) | `USBCD_ENCODER=software ./run-linux.sh` |

---

## Environment Variables

| Variable | Default | Description |
|---|---|---|
| `USBCD_ENCODER` | `auto` | `auto`, `nvidia` (`nvenc`), `intel`, `amd` (`vaapi`), `software` (`cpu`) |
| `USBCD_CODEC` | `auto` | `auto` (prefers HEVC), `hevc`, `avc` |
| `USBCD_RES` | *(auto)* | Stream resolution, e.g. `1856x1120`, `1600x960`, `1280x768` |
| `USBCD_FPS` | *(panel Hz)* | Refresh rate (`30`–`120`), e.g. `120`, `90`, `60` |
| `USBCD_BITRATE_KBPS` | `10000` | Target bitrate in kbps (`5000`–`10000` for lowest latency, `25000`+ for sharpest text) |
| `USBCD_STATS` | `0` | Set `1` to display live FPS, Mbit/s, decode ms, and USB RTT on the tablet |
| `USBCD_AUDIO` | `0` | Set `1` to stream PipeWire virtual speaker audio to the tablet |
| `USBCD_INPUT` | `0` | Set `1` to enable `/dev/uinput` stylus (pressure + tilt) and multi-touch input |

---

## Credits & License

Based on [USBCD](https://github.com/samuelgoestomars2607/USBCD) by **Samuel E. Ramirez**.
Licensed under the **GNU General Public License v3.0 or later ([LICENSE](LICENSE))**.
