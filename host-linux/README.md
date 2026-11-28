# USBCD Linux Host (KDE Plasma 6 / Wayland)

Bu modül, USBCD'nin Linux (KDE Plasma 6 + Wayland) ortamında çalışan Rust implementasyonudur.

## Desteklenen Özellikler

1. **Sanal Monitör (Virtual Display):**
   - KWin `zkde_screencast_unstable_v1` protokolü ile 1920×1080 @ 60 Hz sanal çıkış oluşturur ve `kscreen-doctor` ile ana ekranın sağına yerleştirir.
   - Görüntü KWin'den doğrudan PipeWire üzerinden alınır; KRFB/VNC kullanılmaz.

2. **Düşük Gecikmeli Donanım Kodlama:**
   - Öncelik Intel VA-API (`vah264enc`), sonra NVIDIA NVENC (`nvautogpuh264enc`), en son `x264enc`.
   - GStreamer `pipewiresrc` DMA-BUF format pazarlığını kendisi yapar.

3. **Stylus (Honor Choice Kalem) & Dokunmatik Entegrasyonu:**
   - Linux çekirdeğine `/dev/uinput` üzerinden gerçek bir Wacom/Digitizer çizim tableti tanıtır.
   - Koordinatlar (X/Y), **basınç hassasiyeti (pressure: 0-1024)**, **eğim açıları (tilt X/Y)** ve kalem butonları Krita, GIMP, Blender, Inkscape veya Xournal++ gibi Linux uygulamalarında doğrudan çalışır.
   - Multi-touch (çoklu dokunmatik) parmak hareketlerini iletir.

4. **Sanal Hoparlör (PipeWire Audio Sink):**
   - PipeWire üzerinden "USBCD Tablet Speakers" adında sanal bir ses çıkışı oluşturur ve PCM sesini sıkıştırmasız olarak tablete aktarır.

5. **Otomatik Bağlantı (Plug & Play):**
   - ADB üzerinden tableti otomatik algılar, portları yönlendirir, tablet uygulamasını başlatır ve karşılıklı HMAC-SHA256 doğrulamasını yapar.

## Gereksinimler

- KDE Plasma 6 / Wayland
- GStreamer: `pipewiresrc` (gst-plugins-bad) ve `vah264enc` (gst-plugin-va) veya NVENC
- `pipewire`, `kscreen`, `adb`, `pactl` / `parec`

## Kullanım

1. Tabletinizde (Honor Pad X9):
   - **Geliştirici Seçenekleri -> USB Hata Ayıklama (USB Debugging)** açık olsun.
   - Tableti USB-C kablosu ile bilgisayara bağlayın ve ekranda çıkan izin istemine "Bu bilgisayara her zaman izin ver" deyin.

2. Programı başlatın:
   ```bash
   ./run-linux.sh
   ```
   veya KDE uygulama menüsünden **USBCD Linux** ikonuna tıklayın.

3. Tabletiniz otomatik olarak algılanacak, ekran açılacak ve fare imlecinizi ana ekranın sağına sürüklediğinizde tablet ekranına geçecektir!
