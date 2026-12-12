use crate::adb::Adb;
use crate::audio::AudioSession;
use crate::auth;
use crate::config::{CodecPref, SessionConfig};
use crate::display::VirtualDisplay;
use crate::input::InputManager;
use crate::proto::{self, Hello, T_HELLO, T_INPUT, T_KEY_REQUEST, T_PING, T_PONG, T_SETTINGS};
use crate::video::VideoEncoder;
use anyhow::{bail, Context, Result};
use log::{debug, error, info, warn};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::sleep;
use std::time::{Duration, Instant};

static STATUS: OnceLock<Mutex<String>> = OnceLock::new();

pub fn set_status(msg: impl Into<String>) {
    let lock = STATUS.get_or_init(|| Mutex::new("Stopped".to_string()));
    if let Ok(mut guard) = lock.lock() {
        *guard = msg.into();
    }
}

#[cfg(feature = "gui")]
pub fn current_status() -> String {
    let lock = STATUS.get_or_init(|| Mutex::new("Stopped".to_string()));
    lock.lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| "Stopped".to_string())
}

pub fn run_device_loop(config: &SessionConfig, term: &Arc<AtomicBool>) {
    let adb = Adb::new();
    let mut waiting_logged = false;

    while !term.load(Ordering::Relaxed) {
        match adb.list_devices() {
            Ok(devices) => {
                let connected = devices.into_iter().find(|d| d.state == "device");
                if let Some(dev) = connected {
                    waiting_logged = false;
                    info!("Found connected Android device: {}", dev.serial);
                    let session = Session::new(dev.serial, config.clone());
                    if let Err(e) = session.run(term.clone()) {
                        warn!("Session error: {e:#}");
                    }
                } else {
                    set_status("Waiting for tablet...");
                    if !waiting_logged {
                        info!("Waiting for Android tablet via USB (ADB)...");
                        waiting_logged = true;
                    }
                }
            }
            Err(e) => {
                set_status("ADB error");
                warn!("ADB error: {e:#}");
            }
        }

        if !term.load(Ordering::Relaxed) {
            for _ in 0..20 {
                if term.load(Ordering::Relaxed) {
                    break;
                }
                sleep(Duration::from_millis(100));
            }
        }
    }

    set_status("Stopped");
}

pub struct Session {
    pub adb: Adb,
    pub serial: String,
    pub config: SessionConfig,
}

impl Session {
    pub fn new(serial: String, config: SessionConfig) -> Self {
        Self {
            adb: Adb::new(),
            serial,
            config,
        }
    }

    pub fn run(&self, term: Arc<AtomicBool>) -> Result<()> {
        set_status(format!("Connecting to {}...", self.serial));
        let enable_audio = self.config.audio;
        let enable_touch = self.config.touch;
        let enable_stylus = self.config.stylus;
        let enable_input = self.config.any_input_enabled();

        info!("Setting up ADB port forwarding for {}...", self.serial);
        self.adb.forward(&self.serial, self.config.video_port)?;
        if enable_audio {
            self.adb.forward(&self.serial, self.config.audio_port)?;
        }

        // Ensure app is installed
        let apk_candidates = [
            "release-apk/USBCD.apk".to_string(),
            "../release-apk/USBCD.apk".to_string(),
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|p| p.join("release-apk/USBCD.apk").to_string_lossy().to_string()))
                .unwrap_or_default(),
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().and_then(|p| p.parent()).map(|p| p.join("release-apk/USBCD.apk").to_string_lossy().to_string()))
                .unwrap_or_default(),
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().and_then(|p| p.parent()).and_then(|p| p.parent()).map(|p| p.join("release-apk/USBCD.apk").to_string_lossy().to_string()))
                .unwrap_or_default(),
        ];

        let apk_path = apk_candidates
            .into_iter()
            .find(|p| !p.is_empty() && std::path::Path::new(p).exists())
            .unwrap_or_else(|| "release-apk/USBCD.apk".to_string());

        if !self.adb.is_app_installed(&self.serial) {
            info!("USBCD app not found on tablet. Installing from {}...", apk_path);
            if let Err(e) = self.adb.install_apk(&self.serial, &apk_path) {
                warn!("APK auto-install failed ({e}). Assuming app was installed manually.");
            }
        }

        // Wake screen
        self.adb.wake_screen(&self.serial);

        // Start app with session token
        let token_hex = auth::token_hex();
        self.adb.start_app(&self.serial, &token_hex)?;

        // Connect and perform handshake on Video port
        info!("Connecting to USBCD video channel (127.0.0.1:{})...", self.config.video_port);
        let mut video_sock = self.wait_connect_video(&term)?;

        // Read HELLO packet from tablet
        let (t, payload) = proto::read_frame_max(&mut video_sock, 65536)
            .context("Failed to read HELLO packet from tablet")?;
        if t != T_HELLO {
            bail!("Expected HELLO frame (0x01), got 0x{t:02x}");
        }

        let hello: Hello = serde_json::from_slice(&payload)
            .context("Failed to parse HELLO JSON")?;

        info!(
            "Tablet connected: {} ({}) - Native Display: {}x{} @ {:.1}Hz",
            hello.name, hello.model, hello.width, hello.height, hello.refresh
        );

        let host_has_hevc = crate::video::has_hevc_encoder();
        let tablet_has_hevc = hello
            .modes
            .iter()
            .any(|m| m.codec == "hevc" && m.hw && m.fps >= 50.0);
        let prefer_hevc = match self.config.codec {
            CodecPref::Avc => false,
            CodecPref::Hevc => host_has_hevc,
            CodecPref::Auto => host_has_hevc && tablet_has_hevc,
        };
        let target_codec = if prefer_hevc { "hevc" } else { "avc" };

        let best_mode = hello
            .modes
            .iter()
            .filter(|m| m.codec == target_codec && m.hw && m.fps >= 50.0)
            .max_by(|a, b| {
                let area_a = a.width as u64 * a.height as u64;
                let area_b = b.width as u64 * b.height as u64;
                area_a
                    .cmp(&area_b)
                    .then_with(|| a.decoder.contains("low_latency").cmp(&b.decoder.contains("low_latency")))
                    .then_with(|| a.fps.total_cmp(&b.fps))
            });

        let (stream_width, stream_height, stream_fps, decoder) = if let Some(m) = best_mode {
            let panel_hz = (hello.refresh.round() as u32).clamp(60, 120);
            let requested_fps = self.config.fps.map(|v| v.clamp(30, 120)).unwrap_or_else(|| {
                // Snap to tablet native 120/90/60 Hz when hardware decoding is active
                if panel_hz >= 115 {
                    120
                } else if panel_hz >= 88 {
                    90
                } else {
                    60
                }
            });
            // Use full native-aspect hardware decoder resolution (e.g. 1856x1120) since decode
            // latency on Qualcomm is independent of resolution up to the 1080p tier.
            let max_w = (m.width / 16 * 16).max(640);
            let max_h = (m.height / 16 * 16).max(360);
            let (w, h) = self.config.parsed_resolution().unwrap_or((max_w, max_h));
            (w, h, requested_fps, Some(m.decoder.clone()))
        } else {
            (1600u32, 960u32, 60u32, None)
        };

        info!(
            "Using stream profile: {} {}x{} @ {} fps (tablet panel: {}x{} @ {:.1} Hz, decoder: {:?})",
            target_codec.to_uppercase(),
            stream_width,
            stream_height,
            stream_fps,
            hello.width,
            hello.height,
            hello.refresh,
            decoder.as_deref().unwrap_or("default"),
        );

        // Create virtual output via the active compositor backend (KWin, GNOME, Hyprland, or Sway)
        // and resolve the PipeWire object serial GStreamer needs.
        let display = VirtualDisplay::create(stream_width, stream_height, stream_fps as f32)
            .context("Failed to create virtual output")?;

        // Send initial tablet settings before starting the video writer thread.
        let settings = serde_json::json!({
            "brightness": self.config.brightness,
            "input": enable_input,
            "stats": self.config.stats,
            "dnd": self.config.dnd,
            "volume_keys": self.config.volume_keys,
        });
        let _ = proto::write_frame(&mut video_sock, T_SETTINGS, settings.to_string().as_bytes());

        // GStreamer's pipewiresrc handles the DMA-BUF modifier negotiation natively,
        // so we pass the object serial and let it connect to the KWin stream.
        let video_sock_clone = video_sock.try_clone().context("Failed to clone video socket")?;
        let encoder = VideoEncoder::start(
            video_sock_clone,
            display.output_serial()?,
            stream_width,
            stream_height,
            stream_fps,
            prefer_hevc,
            decoder,
            &self.config,
        )
        .context("Failed to start video encoder")?;

        let _audio = if enable_audio {
            match self.connect_audio() {
                Ok(audio) => {
                    info!("Tablet audio streaming active!");
                    Some(audio)
                }
                Err(e) => {
                    warn!("Could not initialize audio channel: {e}");
                    None
                }
            }
        } else {
            None
        };

        let mut input_manager = if enable_input {
            match InputManager::new(enable_stylus, enable_touch, display.name(), display.is_kwin()) {
                Ok(im) => {
                    let mode_label = match (enable_stylus, enable_touch) {
                        (true, true) => "Stylus and touch",
                        (true, false) => "Stylus",
                        (false, true) => "Touch",
                        (false, false) => unreachable!(),
                    };
                    info!("{mode_label} forwarding ready (target {})!", display.name());
                    Some(im)
                }
                Err(e) => {
                    error!("Could not initialize uinput devices: {e}");
                    None
                }
            }
        } else {
            None
        };

        set_status(format!(
            "Connected: {} ({} {}x{} @ {} Hz)",
            hello.model,
            target_codec.to_uppercase(),
            stream_width,
            stream_height,
            stream_fps,
        ));
        info!("*** USBCD Session Running! Tablet is now second monitor! ***");
        info!("Move your mouse to the right edge of your screen to enter the tablet.");

        // Read incoming packets from tablet (Touch, Pen, Ping, Keyframe requests)
        // Reuse a single buffer to avoid per-packet heap allocations at 240Hz stylus rates.
        let _ = video_sock.set_read_timeout(Some(Duration::from_millis(250)));
        let mut pkt_buf = Vec::with_capacity(256);

        while !term.load(Ordering::Relaxed) {
            if !encoder.is_running() {
                warn!("Video encoder stopped unexpectedly; ending session to reconnect...");
                break;
            }
            proto::enable_quickack(&video_sock);
            match proto::read_frame_into(&mut video_sock, &mut pkt_buf, 65536) {
                Ok(T_INPUT) => {
                    if let Some(ref mut im) = input_manager {
                        im.handle_packet(&pkt_buf);
                    }
                }
                Ok(T_PONG) => {
                    crate::video::on_pong(&pkt_buf);
                }
                Ok(T_PING) => {}
                Ok(T_KEY_REQUEST) => {
                    debug!("Tablet requested keyframe");
                }
                Ok(other) => {
                    debug!("Received packet: 0x{other:02x}");
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock => {
                    // Normal timeout, continue loop
                }
                Err(e) => {
                    info!("Connection ended: {e}");
                    break;
                }
            }
        }

        info!("Session finishing, cleaning up...");
        set_status("Stopping...");
        let _ = self.adb.remove_forward(&self.serial, self.config.video_port);
        if enable_audio {
            let _ = self.adb.remove_forward(&self.serial, self.config.audio_port);
        }
        Ok(())
    }

    fn wait_connect_video(&self, term: &Arc<AtomicBool>) -> Result<TcpStream> {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline && !term.load(Ordering::Relaxed) {
            if let Ok(mut sock) = TcpStream::connect(("127.0.0.1", self.config.video_port)) {
                proto::set_low_latency_socket(&sock);
                let _ = sock.set_read_timeout(Some(Duration::from_secs(4)));
                let _ = sock.set_write_timeout(Some(Duration::from_secs(4)));
                match auth::handshake(&mut sock, auth::token()) {
                    Ok(()) => {
                        info!("Handshake successful!");
                        return Ok(sock);
                    }
                    Err(e) => {
                        debug!("Handshake attempt: {e:?}");
                    }
                }
            }
            sleep(Duration::from_millis(100));
        }
        bail!("Timed out waiting for tablet app connection");
    }

    fn connect_audio(&self) -> Result<AudioSession> {
        let mut sock = TcpStream::connect(("127.0.0.1", self.config.audio_port))
            .context("Failed to connect to audio port")?;
        proto::set_low_latency_socket(&sock);
        let _ = sock.set_read_timeout(Some(Duration::from_secs(4)));
        let _ = sock.set_write_timeout(Some(Duration::from_secs(4)));
        auth::handshake(&mut sock, auth::token())
            .context("Audio channel auth handshake failed")?;
        AudioSession::start(sock)
    }
}
