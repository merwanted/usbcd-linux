<p align="center">
  <img src="installer/USBCD-logo.png" width="120" height="120" alt="usbcd-linux logo">
</p>

# usbcd-linux — Android Tableti USB-C ile 120 Hz İkinci Monitör Olarak Kullanın (Linux / KDE Plasma 6 Wayland)

*English version: [README.en.md](README.en.md) · Original Windows upstream docs: [README.de.md](README.de.md)*

**usbcd-linux**, bir Android tableti yalnızca bir USB-C kablosu (ADB) üzerinden **KDE Plasma 6 (Wayland)** altında çalışan gerçek bir **sanal ikinci monitöre** dönüştürür. Wi-Fi gerektirmez, VNC/KRFB kullanmaz; görüntüyü doğrudan KWin `zkde_screencast_unstable_v1` protokolünden **DMA-BUF / PipeWire** üzerinden sıfır-kopya yakalar, ekran kartında (NVIDIA NVENC, Intel VA-API / VDENC veya AMD VA-API) donanımsal olarak kodlar ve USB üzerinden ultra düşük gecikmeyle tablete aktarır.

İsteğe bağlı olarak tabletin **hoparlörlerini** PipeWire ses çıkışı olarak ve **dokunmatik ekranı + basınç/eğim destekli kalemini (Stylus)** Linux `/dev/uinput` çizim tableti olarak da kullanabilirsiniz.

---

## Öne Çıkan Özellikler

- **Gerçek Wayland Sanal Ekran (`Virtual-USBCD`):** KWin screencast protokolü ve `kscreen-doctor` ile ana ekranın sağına otomatik yerleşir, **60 / 90 / 120 Hz** özel yenileme hızlarını destekler.
- **Ultra Düşük Gecikme Mimarisi:**
  - `gdppay` çerçeveleme ile kodlanan her kare bir sonraki kareyi beklemeden anında USB'ye basılır.
  - H.264/HEVC **SPS bit-akışı yaması** (`max_dec_frame_buffering=1` / `SpsMaxLatencyPictures=0`) ve Qualcomm Venus **Turbo saat kilidi** ile donanım dekoder gecikmesi minimize edilir.
  - Linux soketlerinde `TCP_NODELAY`, `TCP_QUICKACK` ve `SO_SNDBUF` tampon sınırı ile kuyruk birikmesi (bufferbloat) engellenir.
- **Tüm Ekran Kartlarıyla Uyumlu:** NVIDIA (NVENC), Intel + NVIDIA Hibrit Laptoplar (Optimus), Intel UHD / Iris Xe / Arc (VA-API & sabit donanım bloğu VDENC), AMD Radeon (Mesa VA-API) ve CPU (`x264`) desteği.
- **Saf Ekran Modu (Varsayılan):** Maksimum performans için varsayılan olarak yalnızca ekran yansıtır; ses (`USBCD_AUDIO=1`) ve kalem/dokunmatik (`USBCD_INPUT=1`) tek parametreyle açılabilir.
- **Güvenli Bağlantı:** Her oturumda rastgele üretilen anahtarla PC ↔ Tablet arasında karşılıklı **HMAC-SHA256** doğrulaması yapılır; internet bağlantısı gerekmez.

---

## 1. Gereksinimler ve Kurulum

### Sistem Gereksinimleri
- **Masaüstü Ortamı:** KDE Plasma 6 (Wayland oturumu)
- **Derleme:** Rust (`rustup` / `cargo`)
- **Tablet:** Android 8.0+ tablet ve veri destekli USB-C kablosu

### Dağıtıma Göre Paket Kurulumu

#### Arch Linux / CachyOS / EndeavourOS / Manjaro
```bash
sudo pacman -S rust android-tools pipewire kscreen \
  gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad gst-plugins-ugly
```
Ekran kartınıza göre donanım kodlayıcı sürücüsünü de kurun:
- **Intel GPU (8. nesil ve üzeri UHD / Iris Xe / Arc):** `sudo pacman -S intel-media-driver libva-utils`
- **AMD Radeon GPU:** `sudo pacman -S mesa libva-mesa-driver`
- **NVIDIA GPU (veya Intel+NVIDIA Hibrit):** `sudo pacman -S nvidia-utils cuda` *(hibrit laptoplarda `intel-media-driver` da kurulu olmalıdır)*

#### Fedora (KDE Spin)
```bash
sudo dnf install cargo rust android-tools pipewire kscreen \
  gstreamer1 gstreamer1-plugins-base gstreamer1-plugins-good \
  gstreamer1-plugins-bad-free gstreamer1-plugins-ugly-free libva-intel-media-driver
```

#### Ubuntu / Debian / KDE Neon
```bash
sudo apt install cargo rustc adb pipewire kscreen pulseaudio-utils \
  gstreamer1.0-tools gstreamer1.0-pipewire gstreamer1.0-vaapi \
  gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
  gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly intel-media-va-driver
```

---

## 2. Tablet Hazırlığı (Tek Seferlik)

1. Tablette **Ayarlar → Tablet Hakkında → Derleme Numarası (Build Number)** üzerine **7 kez** dokunarak Geliştirici Seçeneklerini açın.
2. **Geliştirici Seçenekleri → USB Hata Ayıklama (USB Debugging)** seçeneğini aktif edin.
3. *(Samsung One UI 6+ kullanıyorsanız)* **Ayarlar → Güvenlik ve Gizlilik → Otomatik Engelleyici (Auto Blocker)** özelliğini kapatın.
4. Tableti USB-C kablosuyla bilgisayara bağlayın ve tablet ekranına gelen izne **"Bu bilgisayara her zaman izin ver"** diyerek onaylayın (`adb devices` yazdığınızda cihaz `device` olarak görünmelidir).
5. `release-apk/USBCD.apk` dosyası mevcutsa ilk çalıştırmada tablete otomatik kurulur (yoksa `android/` klasörünü Android Studio ile açıp bir kez tablete yükleyebilirsiniz).

---

## 3. Hızlı Başlangıç

Depoyu klonlayıp çalıştırma betiğini başlatın:

```bash
git clone https://github.com/<kullanici-adin>/usbcd-linux.git
cd usbcd-linux
./run-linux.sh
```

Betik `host-linux` projesini `release` modunda derler, tableti ADB üzerinden algılar, KWin sanal ekranını ana ekranınızın **sağına** ekler ve yayını başlatır. Durdurmak için terminalde `Ctrl+C` yapmanız yeterlidir; sanal ekran otomatik kaldırılır.

---

## 4. Ekran Kartlarına (GPU) Göre Ayarlar ve Komutlar

`usbcd-linux` varsayılan olarak (`USBCD_ENCODER=auto`) sistemdeki en hızlı donanım kodlayıcısını otomatik seçer. Ekran kartınıza özel modları `USBCD_ENCODER` ortam değişkeni ile doğrudan belirleyebilirsiniz:

| Ekran Kartı (GPU) Tipi | Kullanılan GStreamer Hattı | Çalıştırma Komutu |
|---|---|---|
| **Otomatik (Önerilen)** | `NVENC` → `Intel VDENC` → `VA-API` → `x264` sırasıyla dener | `./run-linux.sh` |
| **Intel + NVIDIA Hibrit Laptop (Optimus)** *(ör. Intel UHD/Iris + RTX 3050/4060)* | KWin `DMABuf` → Intel `vapostproc` → `cudaupload` → **NVIDIA `nvautogpuh265enc` / `nvautogpuh264enc`** *(3D iGPU'yu yormaz, lekesiz aktarım)* | `USBCD_ENCODER=nvidia ./run-linux.sh` |
| **Harici / Masaüstü NVIDIA (GTX / RTX)** | Doğrudan **NVIDIA NVENC** (`ultra-low-latency`, `p1`, `zerolatency`) | `USBCD_ENCODER=nvidia ./run-linux.sh` |
| **Intel Dahili veya Arc GPU** *(UHD, Iris Xe, Arc)* | **Intel VDENC** (`vah265lpenc` sabit donanım ASIC bloğu, %0 3D GPU yükü) veya `vah265enc` / `vah264enc` sıfır-kopya `VAMemory` | `USBCD_ENCODER=intel ./run-linux.sh` |
| **AMD Radeon (RX Serisi & Ryzen APU)** | **Mesa VA-API** (`vah265enc` / `vah264enc`, sıfır-kopya `VAMemory`) | `USBCD_ENCODER=amd ./run-linux.sh` |
| **Donanım Kodlayıcısız / Sadece CPU** | Çok çekirdekli **x264** (`tune=zerolatency`, `ultrafast`, `sliced-threads`) | `USBCD_ENCODER=software ./run-linux.sh` |

### Ekran Kartına Göre İpuçları

#### A) Intel + NVIDIA Hibrit Laptoplar (Optimus)
Wayland oturumu (KWin) genellikle dahili Intel GPU üzerinde çalışır.
- **Kodlama yükünü RTX ekran kartına yıkmak için (Varsayılan):**
  ```bash
  USBCD_ENCODER=nvidia ./run-linux.sh
  ```
  *(Bu modda görüntü Intel'den sıfır-kopya `DMABuf` olarak alınıp `cudaupload` üzerinden RTX NVENC'e aktarılır; KDE masaüstü efektleri akıcı kalır.)*
- **NVIDIA kartı uyku modunda tutmak / pil tasarrufu için sadece Intel VDENC kullanmak isterseniz:**
  ```bash
  USBCD_ENCODER=intel ./run-linux.sh
  ```

#### B) Sadece Intel UHD / Iris Xe Ekran Kartlı Laptoplar
16–32 çekirdekli giriş seviyesi Intel UHD iGPU'larda KDE Genel Bakış (`Super+W`) gibi ağır masaüstü bulanıklık efektlerinde tam akıcılık için 90 Hz veya `1600x960` çözünürlük kullanabilirsiniz:
```bash
USBCD_ENCODER=intel USBCD_RES=1600x960 USBCD_FPS=90 ./run-linux.sh
```

#### C) AMD Radeon GPU / APU Sistemler
Mesa `libgstva` sürücüsü üzerinden H.265 (veya tabletiniz H.264 tercih ediyorsa `USBCD_CODEC=avc`) ile sıfır-kopya çalışır:
```bash
USBCD_ENCODER=amd ./run-linux.sh
```

---

## 5. Tüm Ortam Değişkenleri ve Parametreler

İstediğiniz parametreleri komutun başına ekleyerek davranışı özelleştirebilirsiniz:

| Değişken | Varsayılan | Açıklama ve Seçenekler |
|---|---|---|
| `USBCD_ENCODER` | `auto` | Kodlayıcı seçimi: `auto`, `nvidia` (`nvenc`), `intel`, `amd` (`vaapi`), `software` (`cpu`) |
| `USBCD_CODEC` | `auto` | Video kodeği: `auto` (destekleniyorsa HEVC tercih eder), `hevc` (`h265`), `avc` (`h264`) |
| `USBCD_RES` | *(otomatik)* | Çözünürlük (tabletin doğal en-boy oranında seçilir). Örn: `1856x1120`, `1600x960`, `1280x768` |
| `USBCD_FPS` | *(tablet Hz)* | Sanal ekran yenileme hızı (`30`–`120`). Örn: `120`, `90`, `60` |
| `USBCD_BITRATE_KBPS` | `10000` | Hedef video veri hızı (kbps). Düşük gecikme için `5000`–`10000`, ekstra keskin metinler için `25000`–`35000` |
| `USBCD_STATS` | `0` | `1` yapıldığında tabletin sol üst köşesinde canlı **FPS, Mbit/s, decode ms ve USB ms** kutusunu açar |
| `USBCD_AUDIO` | `0` | `1` yapıldığında PipeWire üzerinde **"USBCD Tablet Speakers"** sanal hoparlörünü açar ve sesi tablete iletir |
| `USBCD_INPUT` | `0` | `1` yapıldığında `/dev/uinput` üzerinden **dokunmatik ekran + basınç/eğim destekli kalem (Stylus)** girişini açar |
| `RUST_LOG` | `info` | Log detayı: `debug`, `info`, `warn`, `error` |

---

## 6. Sık Kullanılan Hazır Komut Örnekleri

**1. Canlı Gecikme ve FPS Göstergesi Açık Çalıştırma:**
```bash
USBCD_STATS=1 ./run-linux.sh
```

**2. Tasarım / Kodlama İçin Ekstra Keskin Görüntü (25 Mbit/s):**
```bash
USBCD_BITRATE_KBPS=25000 ./run-linux.sh
```

**3. Tam Özellikli Mod (Ekran + Ses + Basınç Hassasiyetli Kalem & Dokunmatik):**
```bash
USBCD_AUDIO=1 USBCD_INPUT=1 ./run-linux.sh
```
*(Not: `USBCD_INPUT=1` için kullanıcınızın `/dev/uinput` yazma izni olmalı; gerekirse `input` grubuna ekleyin veya bir udev kuralı tanımlayın.)*

**4. NVIDIA H.264 Düşük Paket Boyutu Modu:**
```bash
USBCD_ENCODER=nvidia USBCD_CODEC=avc USBCD_BITRATE_KBPS=10000 ./run-linux.sh
```

---

## 7. Proje Yapısı

```text
host-linux/   Linux (KDE Plasma 6 / Wayland) Rust istemcisi (KWin screencast, PipeWire, GStreamer, uinput)
android/      Android tablet uygulaması (Kotlin, sıfır üçüncü parti bağımlılık, düşük gecikmeli MediaCodec)
host/         Orijinal Windows 11 Rust istemcisi (referans)
run-linux.sh  Linux istemcisini derleyip başlatan yardımcı betik
```

---

## 8. Kaynak ve Lisans (Credits & License)

Bu proje, **Samuel E. Ramirez** tarafından geliştirilen açık kaynaklı [USBCD](https://github.com/samuelgoestomars2607/USBCD) projesini temel alır ve Linux (KDE Plasma 6 / Wayland) ortamı için geliştirilmiş `usbcd-linux` uyarlamasını içerir.

**GNU General Public License v3.0 veya sonraki sürümleri ([LICENSE](LICENSE))** altında özgür yazılım olarak sunulmaktadır. Üçüncü parti bileşen bildirimleri için [installer/THIRD-PARTY.txt](installer/THIRD-PARTY.txt) dosyasına bakabilirsiniz.
