use crate::config::{EncoderPref, QualityProfile, SessionConfig};
use crate::nal::{AccessUnit, AnnexBSplitter, Codec};
use crate::proto::{self, StreamConfig, T_CONFIG, VF_CONFIG, VF_KEY};
use anyhow::{Context, Result};
use log::{debug, info};
use std::io::{BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

static CLOCK: OnceLock<Instant> = OnceLock::new();
pub static LAST_RTT_US: AtomicU32 = AtomicU32::new(0);
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
pub static LAST_FPS_X10: AtomicU32 = AtomicU32::new(0);
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
pub static LAST_MBPS_X10: AtomicU32 = AtomicU32::new(0);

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
        config: &SessionConfig,
    ) -> Result<Self> {
        info!("Starting KWin/PipeWire → GStreamer video pipeline ({width}x{height} @ {fps}fps, PW serial {pw_serial})...");
        proto::set_low_latency_socket(&stream);

        // Select encoder FIRST so StreamConfig.codec always matches the actual chosen encoder
        // (e.g. if encoder=software falls back from HEVC to x264enc AVC).
        let bitrate_kbps = config.effective_bitrate_kbps();
        let max_bitrate_kbps = (bitrate_kbps * 2).min(45_000).max(bitrate_kbps + 2000);
        let vbv_kb = (bitrate_kbps / 4).clamp(1500, 6000);
        let cpb_kb = (bitrate_kbps / 10).clamp(500, 4000);
        let gop = fps.clamp(60, 120);

        let nv_quality = match config.quality {
            QualityProfile::LowLatency => "preset=p1,spatial-aq=true,aq-strength=4,qp-max-i=28,qp-max-p=30",
            QualityProfile::Balanced => "preset=p2,spatial-aq=true,aq-strength=6,qp-max-i=26,qp-max-p=28",
            QualityProfile::Sharp => "preset=p3,spatial-aq=true,aq-strength=8,qp-max-i=24,qp-max-p=26",
        };
        let (lp_qpi, lp_qpp) = match config.quality {
            QualityProfile::LowLatency => (26, 30),
            QualityProfile::Balanced => (22, 26),
            QualityProfile::Sharp => (18, 22),
        };

        let nv_hevc_opts = format!(
            "tune=ultra-low-latency,{nv_quality},zerolatency=true,rc-mode=vbr,bitrate={bitrate_kbps},max-bitrate={max_bitrate_kbps},vbv-buffer-size={vbv_kb},gop-size={gop},repeat-sequence-header=true,aud=false,bframes=0"
        );
        let nv_avc_opts = format!(
            "tune=ultra-low-latency,{nv_quality},zerolatency=true,rc-mode=vbr,bitrate={bitrate_kbps},max-bitrate={max_bitrate_kbps},vbv-buffer-size={vbv_kb},gop-size={gop},repeat-sequence-header=true,aud=false,cabac=false,bframes=0"
        );
        let va_lp_hevc_opts = format!(
            "rate-control=cqp,qpi={lp_qpi},qpp={lp_qpp},key-int-max={gop},target-usage=7,ref-frames=1,aud=false"
        );
        let va_lp_avc_opts = format!(
            "rate-control=cqp,qpi={lp_qpi},qpp={lp_qpp},key-int-max={gop},target-usage=7,ref-frames=1,cabac=false,aud=false"
        );
        let va_intel_hevc_opts = format!(
            "rate-control=vbr,bitrate={bitrate_kbps},cpb-size={cpb_kb},key-int-max={gop},target-usage=7,b-frames=0,ref-frames=1,mbbrc=disabled,aud=false"
        );
        let va_intel_avc_opts = format!(
            "rate-control=vbr,bitrate={bitrate_kbps},cpb-size={cpb_kb},key-int-max={gop},target-usage=7,b-frames=0,ref-frames=1,cabac=false,mbbrc=disabled,aud=false"
        );
        let va_amd_hevc_opts = format!(
            "rate-control=cbr,bitrate={bitrate_kbps},cpb-size={cpb_kb},key-int-max={gop},b-frames=0,aud=false"
        );
        let va_amd_avc_opts = format!(
            "rate-control=cbr,bitrate={bitrate_kbps},cpb-size={cpb_kb},key-int-max={gop},b-frames=0,cabac=false,aud=false"
        );
        let x264_opts = format!(
            "tune=zerolatency,speed-preset=ultrafast,sliced-threads=true,bitrate={bitrate_kbps},key-int-max={gop},bframes=0"
        );

        const H265_CAPS: &str = "video/x-h265,profile=main,stream-format=byte-stream,alignment=au";
        const H264_CAPS: &str = "video/x-h264,profile=constrained-baseline,stream-format=byte-stream,alignment=au";

        let mut candidates: Vec<(&str, &str, &str)> = Vec::new();
        match config.encoder {
            EncoderPref::Nvidia => {
                if prefer_hevc {
                    candidates.push(("nvautogpuh265enc", nv_hevc_opts.as_str(), H265_CAPS));
                }
                candidates.push(("nvautogpuh264enc", nv_avc_opts.as_str(), H264_CAPS));
            }
            EncoderPref::Intel => {
                if prefer_hevc {
                    candidates.push(("vah265lpenc", va_lp_hevc_opts.as_str(), H265_CAPS));
                    candidates.push(("vah265enc", va_intel_hevc_opts.as_str(), H265_CAPS));
                }
                candidates.push(("vah264enc", va_intel_avc_opts.as_str(), H264_CAPS));
                candidates.push(("vah264lpenc", va_lp_avc_opts.as_str(), H264_CAPS));
            }
            EncoderPref::Amd => {
                if prefer_hevc {
                    candidates.push(("vah265enc", va_amd_hevc_opts.as_str(), H265_CAPS));
                }
                candidates.push(("vah264enc", va_amd_avc_opts.as_str(), H264_CAPS));
            }
            EncoderPref::Software => {
                candidates.push(("x264enc", x264_opts.as_str(), H264_CAPS));
            }
            EncoderPref::Auto => {
                if prefer_hevc {
                    candidates.push(("nvautogpuh265enc", nv_hevc_opts.as_str(), H265_CAPS));
                    candidates.push(("vah265lpenc", va_lp_hevc_opts.as_str(), H265_CAPS));
                    candidates.push(("vah265enc", va_amd_hevc_opts.as_str(), H265_CAPS));
                }
                candidates.push(("nvautogpuh264enc", nv_avc_opts.as_str(), H264_CAPS));
                candidates.push(("vah264enc", va_amd_avc_opts.as_str(), H264_CAPS));
                candidates.push(("vah264lpenc", va_lp_avc_opts.as_str(), H264_CAPS));
                candidates.push(("x264enc", x264_opts.as_str(), H264_CAPS));
            }
        }

        let encoder = choose_encoder(&candidates)
            .with_context(|| format!("No usable GStreamer encoder found for encoder={}", config.encoder))?;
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
                format!("! vapostproc scale-method=fast qos=false ! video/x-raw,format=NV12,colorimetry=bt709{upload}"),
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
        let stdout = child.stdout.take().expect("GStreamer stdout");
        let mut stdout = BufReader::with_capacity(256 * 1024, stdout);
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
                struct RunningGuard(Arc<AtomicBool>);
                impl Drop for RunningGuard {
                    fn drop(&mut self) {
                        self.0.store(false, Ordering::Relaxed);
                        LAST_FPS_X10.store(0, Ordering::Relaxed);
                        LAST_MBPS_X10.store(0, Ordering::Relaxed);
                        LAST_RTT_US.store(0, Ordering::Relaxed);
                    }
                }
                let _guard = RunningGuard(send_running.clone());

                const GDP_HEADER_LEN: usize = 62;
                const GDP_PAYLOAD_BUFFER: u16 = 1;
                const MAX_GDP_PAYLOAD: usize = 16 << 20;

                let splitter = AnnexBSplitter::new(nal_codec);
                let mut gdp_hdr = [0u8; GDP_HEADER_LEN];
                let mut payload_buf = vec![0u8; 256 * 1024];
                let mut send_buf = Vec::with_capacity(256 * 1024);
                let mut au = AccessUnit::default();
                let start_time = Instant::now();
                let mut last_log = Instant::now();
                let mut last_stat = Instant::now();
                let mut last_ping = Instant::now();
                let mut sent = 0u32;
                let mut sent_bytes = 0u64;
                let mut stat_sent = 0u32;
                let mut stat_bytes = 0u64;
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
                        if proto::write_ping(&mut stream, clock_ns(), LAST_RTT_US.load(Ordering::Relaxed)).is_err() {
                            return;
                        }
                    }

                    if !splitter.parse_au(&payload_buf[..payload_len], &mut au) {
                        continue;
                    }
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
                    sent_bytes += send_buf.len() as u64;
                    stat_sent += 1;
                    stat_bytes += send_buf.len() as u64;

                    let stat_elapsed = last_stat.elapsed();
                    if stat_elapsed >= Duration::from_secs(1) {
                        let secs = stat_elapsed.as_secs_f64();
                        let fps_x10 = ((stat_sent as f64 / secs) * 10.0).round() as u32;
                        let mbps_x10 = (((stat_bytes as f64 * 8.0) / (secs * 1_000_000.0)) * 10.0).round() as u32;
                        LAST_FPS_X10.store(fps_x10, Ordering::Relaxed);
                        LAST_MBPS_X10.store(mbps_x10, Ordering::Relaxed);
                        stat_sent = 0;
                        stat_bytes = 0;
                        last_stat = Instant::now();
                    }

                    let elapsed = last_log.elapsed();
                    if elapsed >= Duration::from_secs(3) {
                        let secs = elapsed.as_secs_f64();
                        let fps_now = sent as f64 / secs;
                        let mbps = (sent_bytes as f64 * 8.0) / (secs * 1_000_000.0);
                        let rtt_ms = LAST_RTT_US.load(Ordering::Relaxed) as f64 / 1000.0;
                        info!("Video: {fps_now:.1} fps | {mbps:.1} Mbps | RTT {rtt_ms:.1} ms");
                        sent = 0;
                        sent_bytes = 0;
                        last_log = Instant::now();
                    }
                }
            })?;

        Ok(Self { child, running, thread_handle: Some(thread_handle) })
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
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
