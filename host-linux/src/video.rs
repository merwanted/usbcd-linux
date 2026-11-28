use crate::nal::{AccessUnit, AnnexBSplitter, Codec};
use crate::proto::{self, StreamConfig, T_CONFIG, VF_CONFIG, VF_KEY};
use anyhow::{Context, Result};
use log::{debug, info};
use std::io::Read;
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

fn choose_encoder<'a>(candidates: &'a [(&'a str, &'a str, &'a str)]) -> Option<&'a (&'a str, &'a str, &'a str)> {
    candidates.iter().find(|(element, _, _)| {
        Command::new("gst-inspect-1.0")
            .arg(element)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    })
}

pub struct VideoEncoder {
    child: Child,
    running: Arc<AtomicBool>,
    thread_handle: Option<JoinHandle<()>>,
}

impl VideoEncoder {
    pub fn start(
        mut stream: TcpStream,
        pw_serial: u32,
        width: u32,
        height: u32,
        fps: u32,
        prefer_hevc: bool,
        decoder: Option<String>,
    ) -> Result<Self> {
        info!("Starting KWin/PipeWire → GStreamer video pipeline ({width}x{height} @ {fps}fps, PW serial {pw_serial})...");

        let cfg = StreamConfig {
            codec: if prefer_hevc { "hevc" } else { "avc" }.to_string(),
            width, height, fps, decoder,
        };
        proto::write_frame(&mut stream, T_CONFIG, &serde_json::to_vec(&cfg)?)?;
        let nal_codec = if prefer_hevc { Codec::Hevc } else { Codec::Avc };

        // GStreamer's pipewiresrc handles DMA-BUF modifier negotiation natively.
        let encoder = if prefer_hevc {
            choose_encoder(&[
                ("nvautogpuh265enc", "tune=ultra-low-latency,preset=p1,zerolatency=true,bitrate=25000", "video/x-h265,stream-format=byte-stream,alignment=au"),
            ])
        } else {
            choose_encoder(&[
                ("vah264enc", "bitrate=25000,key-int-max=60,target-usage=7,cpb-size=500,b-frames=0,ref-frames=1", "video/x-h264,stream-format=byte-stream,alignment=au"),
                ("nvautogpuh264enc", "tune=ultra-low-latency,preset=p1,zerolatency=true,bitrate=25000", "video/x-h264,stream-format=byte-stream,alignment=au"),
                ("x264enc", "tune=zerolatency,speed-preset=ultrafast,bitrate=25000,key-int-max=60", "video/x-h264,stream-format=byte-stream,alignment=au"),
            ])
        }
        .context("No usable GStreamer H.264/H.265 encoder found")?;
        info!("Selected encoder: {} ({})", encoder.0, encoder.1);

        // KWin's screencast node is matched by its PipeWire object serial via target.object.
        // The serial goes in the stream-properties structure, so no spaces are allowed in that token.
        // vah264enc already outputs Annex-B AUs; vapostproc converts BGRA on the GPU.
        // Other encoders keep the CPU converter and h264parse/h265parse.
        let parser = if prefer_hevc { "h265parse" } else { "h264parse" };
        let (converter, tail) = if encoder.0 == "vah264enc" {
            ("vapostproc ! video/x-raw,format=NV12".to_string(), String::new())
        } else {
            ("videoconvert".to_string(), format!("! {parser} config-interval=-1 ! {}", encoder.2))
        };
        let pipeline = format!(
            "pipewiresrc stream-properties=props,target.object={pw_serial} do-timestamp=true keepalive-time=100 max-buffers=2 \
             ! {converter} \
             ! {} {} {tail} \
             ! fdsink sync=false",
            encoder.0,
            encoder.1.replace(',', " "),
        );

        let mut child = Command::new("gst-launch-1.0")
            .arg("-q")
            .args(pipeline.split_whitespace())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("Failed to spawn GStreamer PipeWire capture pipeline")?;
        let mut stdout = child.stdout.take().expect("GStreamer stdout");
        let mut stderr = child.stderr.take().expect("GStreamer stderr");
        let running = Arc::new(AtomicBool::new(true));

        let err_running = running.clone();
        thread::Builder::new().name("gst-stderr".into()).spawn(move || {
            let mut buf = String::new();
            let _ = stderr.read_to_string(&mut buf);
            if !buf.trim().is_empty() && err_running.load(Ordering::Relaxed) {
                log::warn!("GStreamer: {}", buf.trim());
            }
        })?;

        let send_running = running.clone();
        let thread_handle = thread::Builder::new()
            .name("usbcd-video-sender".into())
            .spawn(move || {
                let mut splitter = AnnexBSplitter::new(nal_codec);
                let mut read_buf = [0u8; 65536];
                let mut frames: Vec<AccessUnit> = Vec::with_capacity(4);
                let start_time = Instant::now();
                let mut last_log = Instant::now();
                let mut sent = 0u32;
                while send_running.load(Ordering::Relaxed) {
                    match stdout.read(&mut read_buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            frames.clear();
                            splitter.push(&read_buf[..n], &mut frames);
                            for au in frames.drain(..) {
                                let pts = start_time.elapsed().as_micros() as u64;
                                if !au.config.is_empty()
                                    && proto::write_video(&mut stream, VF_CONFIG, pts, &au.config).is_err()
                                { return; }
                                let flags = if au.key { VF_KEY } else { 0 };
                                if proto::write_video(&mut stream, flags, pts, &au.data).is_err() { return; }
                                sent += 1;
                                if last_log.elapsed() >= Duration::from_secs(3) {
                                    info!("Video: {:.1} fps", sent as f64 / last_log.elapsed().as_secs_f64());
                                    sent = 0;
                                    last_log = Instant::now();
                                }
                            }
                        }
                        Err(e) => { debug!("GStreamer read error: {e}"); break; }
                    }
                }
            })?;

        Ok(Self { child, running, thread_handle: Some(thread_handle) })
    }
}

impl Drop for VideoEncoder {
    fn drop(&mut self) {
        info!("Stopping video encoder...");
        self.running.store(false, Ordering::Relaxed);
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(h) = self.thread_handle.take() { let _ = h.join(); }
    }
}
