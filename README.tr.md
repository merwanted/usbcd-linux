<p align="center">
  <img src="installer/USBCD-logo.png" width="120" height="120" alt="usbcd-linux logo">
</p>

# usbcd-linux — Android Tableti USB-C ile 120 Hz İkinci Monitör Olarak Kullanın (Linux Wayland)

*English documentation: [README.md](README.md) · Original German Windows docs: [README.de.md](README.de.md)*

**usbcd-linux**, bir Android tableti yalnızca bir USB-C kablosu (ADB) üzerinden **Linux Wayland** (**KDE Plasma 6 / KWin**, **GNOME / Mutter**, **Hyprland** ve **Sway**) altında çalışan gerçek bir **sanal ikinci monitöre** dönüştürür. Wi-Fi gerektirmez, VNC veya KRFB kullanmaz; görüntüyü **DMA-BUF / PipeWire** üzerinden sıfır-kopya (zero-copy) yakalar, ekran kartında (NVIDIA NVENC, Intel VA-API / VDENC veya AMD VA-API) donanımsal olarak kodlar ve USB üzerinden ultra düşük gecikmeyle tablete aktarır.

İsteğe bağlı olarak tabletin **hoparlörlerini** PipeWire sanal ses çıkışı olarak (`USBCD_AUDIO=1`), **dokunmatik ekranı** (`USBCD_TOUCH=1`) ve **basınç/eğim destekli kalemini (Stylus)** (`USBCD_STYLUS=1`) yalnızca `Virtual-USBCD` ekranına kilitlenmiş şekilde ayrı ayrı açabilirsiniz (`USBCD_INPUT=1` ikisini birden açar).

---

## Öne Çıkan Özellikler

- **Gerçek Wayland Sanal Ekran (`KDE Plasma 6`, `GNOME`, `Hyprland`, `Sway`):** Ana canlı test edilen ortam KDE Plasma 6 (`zkde_screencast_unstable_v1` + `kscreen-doctor` ile ana ekranın sağına otomatik yerleşim ve tabletin doğal en-boy oranında **60 / 90 / 120 Hz** özel yenileme hızları) olup GNOME Mutter ScreenCast, `hyprctl` ve `swaymsg` + `xdg-desktop-portal` arka uçlarını da içerir.
- **Ultra Düşük Gecikme Mimarisi:**
  - `gdppay` paket çerçeveleme ile kodlanan her kare bir sonraki kareyi beklemeden anında USB hattına iletilir.
  - H.264 ve HEVC **SPS bit-akışı yaması** (`max_dec_frame_buffering=1` / `SpsMaxLatencyPictures=0`) ve Qualcomm Venus **Turbo saat kilidi** ile donanım dekoder gecikmesi minimize edilir.
  - Linux TCP soketlerinde `TCP_NODELAY`, `TCP_QUICKACK` ve `SO_SNDBUF` tampon sınırı ile kuyruk birikmesi (bufferbloat) engellenir.
- **Çoklu GPU Desteği:** NVIDIA (NVENC), Intel + NVIDIA Hibrit Laptoplar (Optimus), Intel UHD / Iris Xe / Arc (VA-API & bağımsız VDENC ASIC bloğu), AMD Radeon (Mesa VA-API) ve CPU (`x264`) desteği.
- **Saf Ekran Modu (Varsayılan):** Maksimum performans için varsayılan olarak yalnızca ekran yansıtır; ses ve dokunmatik/kalem istendiğinde tek ortam değişkeniyle açılır.
- **Güvenli Bağlantı:** Her oturumda rastgele üretilen anahtarla PC ↔ Tablet arasında karşılıklı **HMAC-SHA256** kimlik doğrulaması yapılır; internet bağlantısı gerekmez, telemetri barındırmaz.

---

## 1. Gereksinimler ve Kurulum

### Sistem Gereksinimleri
- **Masaüstü Ortamı:** Wayland — KDE Plasma 6 (KWin), GNOME (Mutter), Hyprland veya Sway
- **Derleme Aracı:** Rust (`rustup` / `cargo`)
- **Cihaz:** Android 8.0+ tablet ve veri aktarım destekli USB-C kablosu

### Dağıtıma Göre Paket Kurulumu

#### Arch Linux / CachyOS / EndeavourOS / Manjaro
```bash
sudo pacman -S rust android-tools pipewire libpulse kscreen \
  gstreamer gst-plugin-pipewire gst-plugin-va \
  gst-plugins-base gst-plugins-good gst-plugins-bad gst-plugins-ugly
```
Ekran kartınıza göre ilgili donanım sürücüsünü de kurun:
- **Intel GPU (UHD / Iris Xe / Arc):** `sudo pacman -S intel-media-driver`
- **AMD Radeon GPU / APU:** `sudo pacman -S mesa libva-mesa-driver`
- **NVIDIA GPU (veya Intel+NVIDIA Hibrit):** `sudo pacman -S nvidia-utils cuda` *(hibrit laptoplarda DMA-BUF yakalama için `intel-media-driver` da kurulu olmalıdır)*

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

## 2. Tablet Hazırlığı (Tek Seferlik)

1. Tablette **Ayarlar → Tablet Hakkında → Derleme Numarası (Build Number)** üzerine **7 kez** dokunarak Geliştirici Seçeneklerini açın.
2. **Geliştirici Seçenekleri → USB Hata Ayıklama (USB Debugging)** seçeneğini aktif edin.
3. *(Samsung One UI 6+ cihazlarda)* **Ayarlar → Güvenlik ve Gizlilik → Otomatik Engelleyici (Auto Blocker)** özelliğini kapatın (açıkken USB üzerinden ADB komutlarını engeller).
4. Tableti USB-C kablosuyla bilgisayara bağlayın ve ekrana gelen izne **"Bu bilgisayara her zaman izin ver"** diyerek onaylayın (`adb devices` çıktısında `device` görünmelidir).
5. `release-apk/USBCD.apk` dosyası mevcutsa ilk çalıştırmada tablete otomatik yüklenir (yoksa `android/` klasörünü Android Studio ile açıp bir kez tablete kurabilirsiniz).

---

## 3. Hızlı Başlangıç

Depoyu klonlayıp başlatma betiğini çalıştırın:

```bash
git clone https://github.com/merwanted/usbcd-linux.git
cd usbcd-linux
./run-linux.sh      # Terminal / CLI modu
./run-gui.sh        # GTK4 masaüstü arayüzü + sistem tepsisi
```

Betik `host-linux` uygulamasını `release` profilinde (LTO aktif) derler, tableti ADB üzerinden bulur, `Virtual-USBCD` ekranını ana monitörünüzün **sağına** yerleştirir ve akışı başlatır. Kapatmak için terminalde `Ctrl+C` tuşlarına basın; sanal monitör ve port yönlendirmeleri otomatik temizlenir.

### Başlat Menüsüne Kurulum
`usbcd-linux` ikili dosyasını `~/.local/bin` içine ve **USBCD Linux** kısayolunu uygulama menüsüne kurmak için:
```bash
./install.sh            # İkili dosya, logo ve masaüstü kısayolunu kurar
./install.sh --uninstall
```

---

## 4. Ekran Kartlarına (GPU) Göre Ayarlar ve Komutlar

`usbcd-linux` varsayılan olarak (`USBCD_ENCODER=auto`) sistemdeki en uygun donanım kodlayıcısını otomatik seçer. Ekran kartınıza özel hattı `USBCD_ENCODER` değişkeniyle doğrudan belirleyebilirsiniz:

| Ekran Kartı (GPU) Tipi | Kullanılan GStreamer Hattı | Çalıştırma Komutu |
|---|---|---|
| **Otomatik Seçim (Önerilen)** | `NVENC` → `Intel VDENC` → `VA-API` → `x264` sırasıyla dener | `./run-linux.sh` |
| **Intel + NVIDIA Hibrit Laptop (Optimus)** *(ör. Intel UHD/Iris + RTX 3050/4060)* | KWin `DMABuf` → Intel `vapostproc` → `cudaupload` → **NVIDIA NVENC** *(iGPU 3D çekirdeklerini yormaz, yüzey çakışmasız lekesiz aktarım)* | `USBCD_ENCODER=nvidia ./run-linux.sh` |
| **Harici / Masaüstü NVIDIA (GTX / RTX)** | Doğrudan **NVIDIA NVENC** (`ultra-low-latency`, `preset=p1`, `zerolatency`) | `USBCD_ENCODER=nvidia ./run-linux.sh` |
| **Intel Dahili veya Arc GPU** *(UHD, Iris Xe, Arc)* | **Intel VDENC** (`vah265lpenc` sabit donanım ASIC bloğu, %0 3D GPU yükü) veya `vah265enc` / `vah264enc` sıfır-kopya `VAMemory` | `USBCD_ENCODER=intel ./run-linux.sh` |
| **AMD Radeon (RX Serisi & Ryzen APU)** | **Mesa VA-API** (`vah265enc` / `vah264enc`, sıfır-kopya `VAMemory`) | `USBCD_ENCODER=amd ./run-linux.sh` |
| **Donanım Kodlayıcısız / Sadece CPU** | Çok iş parçacıklı **x264** (`tune=zerolatency`, `ultrafast`, `sliced-threads`) | `USBCD_ENCODER=software ./run-linux.sh` |

### Ekran Kartına Özel Notlar

- **Intel + NVIDIA Hibrit Laptoplar:** Wayland (KWin) genellikle dahili Intel GPU üzerinde çalışır. `USBCD_ENCODER=nvidia` kodlama yükünü harici RTX kartına taşır. Pilde çalışırken NVIDIA kartını uykuda tutmak isterseniz `USBCD_ENCODER=intel ./run-linux.sh` kullanabilirsiniz.
- **Giriş Seviyesi Dahili GPU'lar (Intel UHD GT1 vb.):** KDE Genel Bakış (`Super+W`) gibi çift ekran ağır bulanıklık efektlerinde masaüstünün tam akıcı kalması için 90 Hz ve `1600x960` önerilir:
  ```bash
  USBCD_ENCODER=intel USBCD_RES=1600x960 USBCD_FPS=90 ./run-linux.sh
  ```
- **AMD Radeon Sistemler:** Mesa `gst-plugin-va` üzerinden çalışır (`USBCD_ENCODER=amd ./run-linux.sh`).

---

## 5. Yapılandırma Dosyası, CLI Parametreleri ve Ortam Değişkenleri

Ayarlar şu öncelik sırasıyla uygulanır: **`~/.config/usbcd-linux/config.toml` < `USBCD_*` ortam değişkenleri < CLI bayrakları**.

Başlangıç yapılandırma dosyası oluşturmak veya etkin ayarları görmek için:
```bash
./host-linux/target/release/usbcd-linux --init-config
./host-linux/target/release/usbcd-linux --print-config
./host-linux/target/release/usbcd-linux --help
```

| Değişken | Varsayılan | Açıklama ve Seçenekler |
|---|---|---|
| `USBCD_CONFIG` | `~/.config/usbcd-linux/config.toml` | Özel TOML yapılandırma dosyası yolu (`--config <YOL>`) |
| `USBCD_BACKEND` | *(otomatik)* | Ekran arka ucu seçimi: `auto`, `kwin`, `gnome`, `hyprland`, `sway` |
| `USBCD_ENCODER` | `auto` | Kodlayıcı seçimi: `auto`, `nvidia` (`nvenc`), `intel`, `amd` (`vaapi`), `software` (`cpu`) |
| `USBCD_CODEC` | `auto` | Video kodeği: `auto` (destekleniyorsa HEVC seçer), `hevc` (`h265`), `avc` (`h264`) |
| `USBCD_QUALITY` | `low-latency` | Kalite/gecikme profili: `low-latency` (12 Mbps), `balanced` (16 Mbps + Spatial AQ), `sharp` (24 Mbps + Spatial AQ) |
| `USBCD_RES` | *(otomatik)* | Çözünürlük (tabletin doğal en-boy oranında seçilir). Örn: `1856x1120`, `1600x960`, `1280x768` |
| `USBCD_FPS` | *(panel Hz)* | Sanal ekran yenileme hızı (`30`–`120`). Örn: `120`, `90`, `60` |
| `USBCD_BITRATE_KBPS` | *(profile göre)* | Hedef video veri hızını elle belirle (kbps, `2000`–`60000`) |
| `USBCD_STATS` | `0` | `1` yapıldığında tabletin sol üst köşesinde canlı **FPS, Mbit/s, decode ms ve USB ms** göstergesini açar |
| `USBCD_AUDIO` | `0` | `1` yapıldığında PipeWire üzerinde **"USBCD Tablet Speakers"** sanal hoparlörünü oluşturur |
| `USBCD_TOUCH` | `0` | `1` (`--touch`) yapıldığında `Virtual-USBCD` ekranına kilitli **çoklu dokunmatik** girişini açar |
| `USBCD_STYLUS` | `0` | `1` (`--stylus`) yapıldığında `Virtual-USBCD` ekranına kilitli **basınç/eğim destekli kalem** girişini açar |
| `USBCD_INPUT` | `0` | Kısayol: `1` (`--input`) yapıldığında hem dokunmatik hem kalemi birlikte açar |
| `RUST_LOG` | `info` | Günlük (log) seviyesi: `debug`, `info`, `warn`, `error` |

---

## 6. Sık Kullanılan Komut Örnekleri

```bash
# Canlı gecikme (decode ms / usb ms) ve FPS göstergesi ile başlatma
USBCD_STATS=1 ./run-linux.sh

# Tasarım ve kodlama için yüksek keskinlik (25 Mbit/s)
USBCD_BITRATE_KBPS=25000 ./run-linux.sh

# Ses, dokunmatik ve kalemi ayrı ayrı açma
USBCD_AUDIO=1 ./run-linux.sh
USBCD_TOUCH=1 ./run-linux.sh
USBCD_STYLUS=1 ./run-linux.sh

# Hepsi bir arada: Ekran + PipeWire Ses + Kalem & Dokunmatik
USBCD_AUDIO=1 USBCD_TOUCH=1 USBCD_STYLUS=1 ./run-linux.sh

# NVIDIA H.264 düşük paket boyutu modu
USBCD_ENCODER=nvidia USBCD_CODEC=avc USBCD_BITRATE_KBPS=10000 ./run-linux.sh
```

---

## 7. Sorun Giderme (Troubleshooting)

- **`adb devices` çıktısında `unauthorized` yazıyor:** Tablet ekranını uyandırıp USB hata ayıklama onay penceresinde *"Her zaman izin ver"* seçeneğini işaretleyin.
- **`no element "pipewiresrc"` veya `no element "vapostproc"` hatası:** Dağıtımınızda `gst-plugin-pipewire` ve `gst-plugin-va` paketlerinin kurulu olduğundan emin olun (`gst-inspect-1.0 pipewiresrc` ile doğrulayabilirsiniz).
- **`USBCD_TOUCH=1` / `USBCD_STYLUS=1` iken kalem/dokunmatik çalışmıyor (`Permission denied` / `/dev/uinput`):** Kullanıcınızı `input` grubuna ekleyip oturumu yenileyin:
  ```bash
  sudo usermod -aG input $USER
  ```
- **Görüntü gelmiyor veya kodlayıcı bulunamadı:** Sisteminizde donanım kodlayıcı sürücüsü eksikse `USBCD_ENCODER=software ./run-linux.sh` ile bağlantıyı doğrulayın.

---

## 8. Proje Yapısı

```text
host-linux/   Linux (Wayland) Rust istemcisi (KWin/GNOME/Hyprland/Sway, PipeWire, GStreamer, uinput, GTK4 GUI)
android/      Android tablet uygulaması (Kotlin, sıfır üçüncü parti bağımlılık, düşük gecikmeli MediaCodec)
host/         Orijinal Windows 11 Rust istemcisi (referans)
run-linux.sh  Linux istemcisini derleyip başlatan yardımcı betik
run-gui.sh    GTK4 masaüstü arayüzü ve sistem tepsisini başlatan betik
install.sh    Uygulamayı, ikonu ve başlat menüsü kısayolunu ~/.local altına kuran betik
```

---

## 9. Kaynak ve Lisans (Credits & License)

Bu proje, **Samuel E. Ramirez** tarafından geliştirilen açık kaynaklı [USBCD](https://github.com/samuelgoestomars2607/USBCD) projesini temel alır ve Linux (Wayland) ortamı için geliştirilmiş `usbcd-linux` uyarlamasını içerir.

**GNU General Public License v3.0 veya sonraki sürümleri ([LICENSE](LICENSE))** altında özgür yazılım olarak sunulmaktadır. Üçüncü parti bileşen bildirimleri için [installer/THIRD-PARTY.txt](installer/THIRD-PARTY.txt) dosyasına bakabilirsiniz.
