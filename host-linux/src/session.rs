use crate::adb::Adb;
use crate::audio::AudioSession;
use crate::auth;
use crate::display::VirtualDisplay;
use crate::input::InputManager;
use crate::proto::{self, Hello, T_HELLO, T_INPUT, T_KEY_REQUEST, T_PING, T_PONG};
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
        info!("Setting up ADB port forwarding for {}...", self.serial);
        self.adb.forward(&self.serial, self.video_port)?;
        self.adb.forward(&self.serial, self.audio_port)?;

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
            .unwrap_or_else(|| "/home/merwanted/Projects/USBCD/release-apk/USBCD.apk".to_string());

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

        // Explicit initial profile requested for this tablet: 1920x1080 at 60 fps.
        // The Android app scales this 16:9 stream to its native 2508x1504 display.
        const STREAM_WIDTH: u32 = 1920;
        const STREAM_HEIGHT: u32 = 1080;
        const STREAM_FPS: u32 = 60;
        info!(
            "Using requested stream profile: {STREAM_WIDTH}x{STREAM_HEIGHT} @ {STREAM_FPS} fps (tablet panel: {}x{} @ {:.1} Hz)",
            hello.width, hello.height, hello.refresh
        );

        // H.264 is the most compatible 1080p60 choice. Select a decoder name advertised
        // by the tablet so Android uses the Qualcomm low-latency hardware decoder.
        let decoder = hello
            .modes
            .iter()
            .filter(|m| m.codec == "avc" && m.hw && m.fps >= 50.0)
            .max_by(|a, b| {
                let a_low_latency = a.decoder.contains("low_latency");
                let b_low_latency = b.decoder.contains("low_latency");
                a_low_latency
                    .cmp(&b_low_latency)
                    .then_with(|| a.fps.total_cmp(&b.fps))
                    .then_with(|| {
                        (a.width as u64 * a.height as u64)
                            .cmp(&(b.width as u64 * b.height as u64))
                    })
            })
            .map(|m| m.decoder.clone());
        if let Some(name) = &decoder {
            info!("Selected tablet decoder: {name}");
        } else {
            warn!("Tablet advertised no H.264 hardware decoder mode at 50+ fps; using Android's default AVC decoder");
        }
        let prefer_hevc = false;

        // Create a KWin virtual output via the screencast protocol helper.
        // It returns the PipeWire node, resolved to the serial GStreamer needs.
        let display = VirtualDisplay::create(STREAM_WIDTH, STREAM_HEIGHT, STREAM_FPS as f32)
            .context("Failed to create KWin virtual output")?;

        // GStreamer's pipewiresrc handles the DMA-BUF modifier negotiation natively,
        // so we pass the object serial and let it connect to the KWin stream.
        let video_sock_clone = video_sock.try_clone().context("Failed to clone video socket")?;
        let _encoder = VideoEncoder::start(
            video_sock_clone,
            display.output_serial()?,
            STREAM_WIDTH,
            STREAM_HEIGHT,
            STREAM_FPS,
            prefer_hevc,
            decoder,
        )
        .context("Failed to start video encoder")?;

        // 3. Connect Audio Channel
        let _audio = match self.connect_audio() {
            Ok(audio) => {
                info!("Tablet audio streaming active!");
                Some(audio)
            }
            Err(e) => {
                warn!("Could not initialize audio channel: {e}");
                None
            }
        };

        // 4. Initialize Linux Virtual Input (Digitizer Stylus & Touchscreen)
        let mut input_manager = match InputManager::new() {
            Ok(im) => {
                info!("Stylus and touch forwarding ready!");
                Some(im)
            }
            Err(e) => {
                error!("Could not initialize uinput devices: {e}");
                None
            }
        };

        info!("*** USBCD Session Running! Tablet is now second monitor! ***");
        info!("Move your mouse to the right edge of your screen to enter the tablet.");

        // Read incoming packets from tablet (Touch, Pen, Ping, Keyframe requests)
        let _ = video_sock.set_read_timeout(Some(Duration::from_millis(500)));

        while !term.load(Ordering::Relaxed) {
            match proto::read_frame_max(&mut video_sock, 65536) {
                Ok((T_INPUT, data)) => {
                    if let Some(ref mut im) = input_manager {
                        im.handle_packet(&data);
                    }
                }
                Ok((T_PING, data)) => {
                    let pong_data = if data.len() >= 8 { &data[..8] } else { &data };
                    let _ = proto::write_frame(&mut video_sock, T_PONG, pong_data);
                }
                Ok((T_KEY_REQUEST, _)) => {
                    debug!("Tablet requested keyframe");
                }
                Ok((other, _)) => {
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
        let _ = self.adb.remove_forward(&self.serial, self.audio_port);
        Ok(())
    }

    fn wait_connect_video(&self, term: &Arc<AtomicBool>) -> Result<TcpStream> {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline && !term.load(Ordering::Relaxed) {
            if let Ok(mut sock) = TcpStream::connect(("127.0.0.1", self.video_port)) {
                let _ = sock.set_nodelay(true);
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
        let _ = sock.set_nodelay(true);
        let _ = sock.set_read_timeout(Some(Duration::from_secs(4)));
        let _ = sock.set_write_timeout(Some(Duration::from_secs(4)));
        auth::handshake(&mut sock, auth::token())
            .context("Audio channel auth handshake failed")?;
        AudioSession::start(sock)
    }
}
