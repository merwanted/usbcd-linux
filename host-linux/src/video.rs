use crate::nal::{AccessUnit, AnnexBSplitter, Codec};
use crate::proto::{self, StreamConfig, T_CONFIG, T_PING, VF_CONFIG, VF_KEY};
use anyhow::{Context, Result};
use log::{debug, info};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

static CLOCK: OnceLock<Instant> = OnceLock::new();
pub static LAST_RTT_US: AtomicU32 = AtomicU32::new(0);

pub fn clock_ns() -> u64 {
    CLOCK.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

pub fn on_pong(payload: &[u8]) {
    if payload.len() >= 8 {
        let sent = u64::from_be_bytes(payload[..8].try_into().unwrap_or_default());
        let rtt = clock_ns().saturating_sub(sent) / 1000;
        if rtt < 10_000_000 {
            LAST_RTT_US.store(rtt as u32, Ordering::Relaxed);
        }
    }
}

fn has_element(element: &str) -> bool {
    Command::new("gst-inspect-1.0")
        .arg(element)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn has_hevc_encoder() -> bool {
    has_element("nvautogpuh265enc") || has_element("vah265lpenc") || has_element("vah265enc")
}

fn choose_encoder<'a>(candidates: &'a [(&'a str, &'a str, &'a str)]) -> Option<&'a (&'a str, &'a str, &'a str)> {
    candidates.iter().find(|(element, _, _)| has_element(element))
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
        proto::set_low_latency_socket(&stream);

        // Select encoder FIRST so StreamConfig.codec always matches the actual chosen encoder
        // (e.g. if USBCD_ENCODER=software falls back from HEVC to x264enc AVC).
        let encoder_pref = std::env::var("USBCD_ENCODER")
            .unwrap_or_else(|_| "auto".to_string())
            .to_lowercase();
        let bitrate_kbps: u32 = std::env::var("USBCD_BITRATE_KBPS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(10_000);
        let max_bitrate_kbps = (bitrate_kbps * 3 / 2).max(bitrate_kbps + 2000);
        let cpb_kb = (bitrate_kbps / 10).clamp(500, 4000);

        let nv_hevc_opts = format!(
            "tune=ultra-low-latency,preset=p1,zerolatency=true,rc-mode=vbr,bitrate={bitrate_kbps},max-bitrate={max_bitrate_kbps},vbv-buffer-size={bitrate_kbps},gop-size=120,repeat-sequence-header=true,aud=false,bframes=0"
        );
        let nv_avc_opts = format!(
            "tune=ultra-low-latency,preset=p1,zerolatency=true,rc-mode=vbr,bitrate={bitrate_kbps},max-bitrate={max_bitrate_kbps},vbv-buffer-size={bitrate_kbps},gop-size=120,repeat-sequence-header=true,aud=false,cabac=false,bframes=0"
        );
        let va_intel_hevc_opts = format!(
            "rate-control=vbr,bitrate={bitrate_kbps},cpb-size={cpb_kb},key-int-max=60,target-usage=7,b-frames=0,ref-frames=1,mbbrc=disabled,aud=false"
        );
        let va_intel_avc_opts = format!(
            "rate-control=vbr,bitrate={bitrate_kbps},cpb-size={cpb_kb},key-int-max=60,target-usage=7,b-frames=0,ref-frames=1,cabac=false,mbbrc=disabled,aud=false"
        );
        let va_amd_hevc_opts = format!(
            "rate-control=cbr,bitrate={bitrate_kbps},cpb-size={cpb_kb},key-int-max=60,b-frames=0,aud=false"
        );
        let va_amd_avc_opts = format!(
            "rate-control=cbr,bitrate={bitrate_kbps},cpb-size={cpb_kb},key-int-max=60,b-frames=0,cabac=false,aud=false"
        );
        let x264_opts = format!(
            "tune=zerolatency,speed-preset=ultrafast,sliced-threads=true,bitrate={bitrate_kbps},key-int-max=60,bframes=0"
        );

        const H265_CAPS: &str = "video/x-h265,profile=main,stream-format=byte-stream,alignment=au";
        const H264_CAPS: &str = "video/x-h264,profile=constrained-baseline,stream-format=byte-stream,alignment=au";

        let mut candidates: Vec<(&str, &str, &str)> = Vec::new();
        match encoder_pref.as_str() {
            "nvidia" | "nvenc" => {
                if prefer_hevc {
                    candidates.push(("nvautogpuh265enc", nv_hevc_opts.as_str(), H265_CAPS));
                }
                candidates.push(("nvautogpuh264enc", nv_avc_opts.as_str(), H264_CAPS));
            }
            "intel" => {
                if prefer_hevc {
                    candidates.push(("vah265lpenc", "rate-control=cqp,qpi=26,qpp=30,key-int-max=60,target-usage=7,ref-frames=1,aud=false", H265_CAPS));
                    candidates.push(("vah265enc", va_intel_hevc_opts.as_str(), H265_CAPS));
                }
                candidates.push(("vah264enc", va_intel_avc_opts.as_str(), H264_CAPS));
                candidates.push(("vah264lpenc", "rate-control=cqp,qpi=26,qpp=30,key-int-max=60,target-usage=7,ref-frames=1,cabac=false,aud=false", H264_CAPS));
            }
            "amd" | "vaapi" => {
                if prefer_hevc {
                    candidates.push(("vah265enc", va_amd_hevc_opts.as_str(), H265_CAPS));
                }
                candidates.push(("vah264enc", va_amd_avc_opts.as_str(), H264_CAPS));
            }
            "software" | "cpu" | "x264" => {
                candidates.push(("x264enc", x264_opts.as_str(), H264_CAPS));
            }
            _ => {
                if prefer_hevc {
                    candidates.push(("nvautogpuh265enc", nv_hevc_opts.as_str(), H265_CAPS));
                    candidates.push(("vah265lpenc", "rate-control=cqp,qpi=26,qpp=30,key-int-max=60,target-usage=7,ref-frames=1,aud=false", H265_CAPS));
                    candidates.push(("vah265enc", va_amd_hevc_opts.as_str(), H265_CAPS));
                }
                candidates.push(("nvautogpuh264enc", nv_avc_opts.as_str(), H264_CAPS));
                candidates.push(("vah264enc", va_amd_avc_opts.as_str(), H264_CAPS));
                candidates.push(("vah264lpenc", "rate-control=cqp,qpi=26,qpp=30,key-int-max=60,target-usage=7,ref-frames=1,cabac=false,aud=false", H264_CAPS));
                candidates.push(("x264enc", x264_opts.as_str(), H264_CAPS));
            }
        }

        let encoder = choose_encoder(&candidates)
            .with_context(|| format!("No usable GStreamer encoder found for USBCD_ENCODER={encoder_pref}"))?;
        let actual_hevc = encoder.2.starts_with("video/x-h265");
        info!("Selected encoder: {} ({})", encoder.0, encoder.1);

        let cfg = StreamConfig {
            codec: if actual_hevc { "hevc" } else { "avc" }.to_string(),
            width,
            height,
            fps: fps.max(480),
            decoder: if actual_hevc == prefer_hevc { decoder } else { None },
        };
        proto::write_frame(&mut stream, T_CONFIG, &serde_json::to_vec(&cfg)?)?;
        let nal_codec = if actual_hevc { Codec::Hevc } else { Codec::Avc };

        let parser = if actual_hevc { "h265parse" } else { "h264parse" };
        let is_va = encoder.0.starts_with("va");
        let is_nv = encoder.0.starts_with("nv");
        let has_vapostproc = has_element("vapostproc");
        let has_cudaupload = has_element("cudaupload");
        let (converter, tail) = if is_nv && has_vapostproc {
            let upload = if has_cudaupload { " ! cudaupload" } else { "" };
            (
                format!("! vapostproc scale-method=fast qos=false ! video/x-raw,format=NV12{upload}"),
                format!("! {}", encoder.2),
            )
        } else if is_nv {
            (String::new(), format!("! {}", encoder.2))
        } else if is_va {
            (
                "! vapostproc scale-method=fast qos=false ! video/x-raw(memory:VAMemory),format=NV12,colorimetry=bt709".to_string(),
                format!("! {}", encoder.2),
            )
        } else {
            ("! videoconvert qos=false".to_string(), format!("! {parser} config-interval=-1 ! {}", encoder.2))
        };
        let pipeline = format!(
            "pipewiresrc stream-properties=props,target.object={pw_serial} do-timestamp=true keepalive-time=100 min-buffers=3 max-buffers=6 always-copy=false \
             ! queue max-size-buffers=1 max-size-bytes=0 max-size-time=0 leaky=downstream \
             {converter} \
             ! {} {} {tail} \
             ! gdppay ! fdsink sync=false",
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
                const GDP_HEADER_LEN: usize = 62;
                const GDP_PAYLOAD_BUFFER: u16 = 1;
                const MAX_GDP_PAYLOAD: usize = 16 << 20;

                let mut splitter = AnnexBSplitter::new(nal_codec);
                let mut gdp_hdr = [0u8; GDP_HEADER_LEN];
                let mut payload_buf = vec![0u8; 256 * 1024];
                let mut send_buf = Vec::with_capacity(256 * 1024);
                let mut frames: Vec<AccessUnit> = Vec::with_capacity(4);
                let start_time = Instant::now();
                let mut last_log = Instant::now();
                let mut last_ping = Instant::now();
                let mut sent = 0u32;
                while send_running.load(Ordering::Relaxed) {
                    if let Err(e) = stdout.read_exact(&mut gdp_hdr) {
                        if e.kind() != std::io::ErrorKind::UnexpectedEof {
                            debug!("GStreamer GDP header read ended: {e}");
                        }
                        break;
                    }
                    let payload_type = u16::from_be_bytes([gdp_hdr[4], gdp_hdr[5]]);
                    let payload_len = u32::from_be_bytes([gdp_hdr[6], gdp_hdr[7], gdp_hdr[8], gdp_hdr[9]]) as usize;
                    if payload_len > MAX_GDP_PAYLOAD {
                        log::warn!("Oversized GDP packet ({payload_len} bytes), stopping video reader");
                        break;
                    }
                    if payload_buf.len() < payload_len {
                        payload_buf.resize(payload_len, 0);
                    }
                    if let Err(e) = stdout.read_exact(&mut payload_buf[..payload_len]) {
                        debug!("GStreamer GDP payload read ended: {e}");
                        break;
                    }
                    if payload_type != GDP_PAYLOAD_BUFFER || payload_len == 0 {
                        continue;
                    }

                    if last_ping.elapsed() >= Duration::from_secs(1) {
                        last_ping = Instant::now();
                        let mut ping = [0u8; 12];
                        ping[..8].copy_from_slice(&clock_ns().to_be_bytes());
                        ping[8..12].copy_from_slice(&LAST_RTT_US.load(Ordering::Relaxed).to_be_bytes());
                        if proto::write_frame(&mut stream, T_PING, &ping).is_err() {
                            return;
                        }
                    }

                    frames.clear();
                    splitter.push(&payload_buf[..payload_len], &mut frames);
                    splitter.flush_pending(&mut frames);
                    for au in frames.drain(..) {
                        let pts = start_time.elapsed().as_micros() as u64;
                        send_buf.clear();
                        if !au.config.is_empty() {
                            proto::append_video_packet(&mut send_buf, VF_CONFIG, pts, &au.config);
                        }
                        let flags = if au.key { VF_KEY } else { 0 };
                        proto::append_video_packet(&mut send_buf, flags, pts, &au.data);
                        if stream.write_all(&send_buf).is_err() {
                            return;
                        }
                        sent += 1;
                        if last_log.elapsed() >= Duration::from_secs(3) {
                            info!("Video: {:.1} fps", sent as f64 / last_log.elapsed().as_secs_f64());
                            sent = 0;
                            last_log = Instant::now();
                        }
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
