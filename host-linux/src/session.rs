use crate::adb::Adb;
use crate::audio::AudioSession;
use crate::auth;
use crate::display::VirtualDisplay;
use crate::input::InputManager;
use crate::proto::{self, Hello, T_HELLO, T_INPUT, T_KEY_REQUEST, T_PING, T_PONG, T_SETTINGS};
use crate::video::VideoEncoder;
use anyhow::{bail, Context, Result};
use log::{debug, error, info, warn};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

pub struct Session {
    pub adb: Adb,
    pub serial: String,
    pub video_port: u16,
    pub audio_port: u16,
}

impl Session {
    pub fn new(serial: String) -> Self {
        Self {
            adb: Adb::new(),
            serial,
            video_port: 27183,
            audio_port: 27184,
        }
    }

    pub fn run(&self, term: Arc<AtomicBool>) -> Result<()> {
        let enable_audio = std::env::var("USBCD_AUDIO")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let enable_input = std::env::var("USBCD_INPUT")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        info!("Setting up ADB port forwarding for {}...", self.serial);
        self.adb.forward(&self.serial, self.video_port)?;
        if enable_audio {
            self.adb.forward(&self.serial, self.audio_port)?;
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
        info!("Connecting to USBCD video channel (127.0.0.1:{})...", self.video_port);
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

        let codec_override = std::env::var("USBCD_CODEC").ok().map(|s| s.to_lowercase());
        let host_has_hevc = crate::video::has_hevc_encoder();
        let tablet_has_hevc = hello
            .modes
            .iter()
            .any(|m| m.codec == "hevc" && m.hw && m.fps >= 50.0);
        let prefer_hevc = match codec_override.as_deref() {
            Some("avc") | Some("h264") => false,
            Some("hevc") | Some("h265") => host_has_hevc,
            _ => host_has_hevc && tablet_has_hevc,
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
            let requested_fps = std::env::var("USBCD_FPS")
                .ok()
                .and_then(|v| v.parse::<u32>().ok())
                .map(|v| v.clamp(30, 120))
                .unwrap_or_else(|| {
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
            let (w, h) = std::env::var("USBCD_RES")
                .ok()
                .and_then(|s| {
                    let (ws, hs) = s.split_once('x')?;
                    Some((ws.parse::<u32>().ok()? / 16 * 16, hs.parse::<u32>().ok()? / 16 * 16))
                })
                .filter(|&(w, h)| w >= 640 && h >= 360)
                .unwrap_or((max_w, max_h));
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

        // Create a KWin virtual output via the screencast protocol helper.
        // It returns the PipeWire node, resolved to the serial GStreamer needs.
        let display = VirtualDisplay::create(stream_width, stream_height, stream_fps as f32)
            .context("Failed to create KWin virtual output")?;

        // Send initial tablet settings before starting the video writer thread.
        let show_stats = std::env::var("USBCD_STATS")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let settings = serde_json::json!({
            "brightness": 1.0,
            "input": enable_input,
            "stats": show_stats,
            "dnd": false,
            "volume_keys": false,
        });
        let _ = proto::write_frame(&mut video_sock, T_SETTINGS, settings.to_string().as_bytes());

        // GStreamer's pipewiresrc handles the DMA-BUF modifier negotiation natively,
        // so we pass the object serial and let it connect to the KWin stream.
        let video_sock_clone = video_sock.try_clone().context("Failed to clone video socket")?;
        let _encoder = VideoEncoder::start(
            video_sock_clone,
            display.output_serial()?,
            stream_width,
            stream_height,
            stream_fps,
            prefer_hevc,
            decoder,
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
            match InputManager::new() {
                Ok(im) => {
                    info!("Stylus and touch forwarding ready!");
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

        info!("*** USBCD Session Running! Tablet is now second monitor! ***");
        info!("Move your mouse to the right edge of your screen to enter the tablet.");

        // Read incoming packets from tablet (Touch, Pen, Ping, Keyframe requests)
        // Reuse a single buffer to avoid per-packet heap allocations at 240Hz stylus rates.
        let _ = video_sock.set_read_timeout(Some(Duration::from_millis(250)));
        let mut pkt_buf = Vec::with_capacity(256);

        while !term.load(Ordering::Relaxed) {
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
        let _ = self.adb.remove_forward(&self.serial, self.video_port);
        if enable_audio {
            let _ = self.adb.remove_forward(&self.serial, self.audio_port);
        }
        Ok(())
    }

    fn wait_connect_video(&self, term: &Arc<AtomicBool>) -> Result<TcpStream> {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline && !term.load(Ordering::Relaxed) {
            if let Ok(mut sock) = TcpStream::connect(("127.0.0.1", self.video_port)) {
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
            sleep(Duration::from_millis(300));
        }
        bail!("Timed out waiting for tablet app connection");
    }

    fn connect_audio(&self) -> Result<AudioSession> {
        let mut sock = TcpStream::connect(("127.0.0.1", self.audio_port))
            .context("Failed to connect to audio port")?;
        proto::set_low_latency_socket(&sock);
        let _ = sock.set_read_timeout(Some(Duration::from_secs(4)));
        let _ = sock.set_write_timeout(Some(Duration::from_secs(4)));
        auth::handshake(&mut sock, auth::token())
            .context("Audio channel auth handshake failed")?;
        AudioSession::start(sock)
    }
}
