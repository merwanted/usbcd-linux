use crate::proto::{self, AudioFmt, T_AFMT, T_PCM};
use anyhow::{bail, Context, Result};
use log::{debug, error, info};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

pub struct AudioSession {
    module_id: Option<String>,
    running: Arc<AtomicBool>,
    thread_handle: Option<JoinHandle<()>>,
}

impl AudioSession {
    pub fn start(mut stream: TcpStream) -> Result<Self> {
        info!("Setting up USBCD Tablet Speakers virtual sink in PipeWire...");

        // Load null-sink module
        let out = Command::new("pactl")
            .arg("load-module")
            .arg("module-null-sink")
            .arg("sink_name=USBCD_Speakers")
            .arg("sink_properties=device.description=\"USBCD Tablet Speakers\"")
            .arg("rate=48000")
            .arg("channels=2")
            .output()
            .context("Failed to load null sink in pactl")?;

        let module_id = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !out.status.success() || module_id.is_empty() {
            bail!("pactl load-module failed: {}", String::from_utf8_lossy(&out.stderr));
        }

        info!("Created audio sink: USBCD_Speakers (module {module_id}) — select \"USBCD Tablet Speakers\" in Plasma audio settings to route sound");

        // Send AFMT header to tablet
        let afmt = AudioFmt {
            rate: 48000,
            channels: 2,
        };
        let payload = serde_json::to_vec(&afmt)?;
        proto::write_frame(&mut stream, T_AFMT, &payload)?;

        let running = Arc::new(AtomicBool::new(true));
        let r_clone = running.clone();

        // Spawn parec process with explicit 5ms low-latency buffer
        let thread_handle = thread::spawn(move || {
            let cmd = Command::new("parec")
                .arg("--device=USBCD_Speakers.monitor")
                .arg("--format=s16le")
                .arg("--rate=48000")
                .arg("--channels=2")
                .arg("--latency-msec=5")
                .arg("--process-time-msec=5")
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn();

            let mut child = match cmd {
                Ok(c) => c,
                Err(e) => {
                    error!("Failed to spawn parec audio capture: {e}");
                    return;
                }
            };

            let mut stdout = child.stdout.take().expect("Child stdout");
            let mut buf = [0u8; 960]; // 5ms @ 48kHz stereo s16le
            let mut pkt = Vec::with_capacity(5 + 960);

            while r_clone.load(Ordering::Relaxed) {
                match stdout.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        pkt.clear();
                        pkt.push(T_PCM);
                        pkt.extend_from_slice(&(n as u32).to_be_bytes());
                        pkt.extend_from_slice(&buf[..n]);
                        if let Err(e) = stream.write_all(&pkt) {
                            debug!("Audio socket write error: {e}");
                            break;
                        }
                    }
                    Err(e) => {
                        debug!("Audio read error: {e}");
                        break;
                    }
                }
            }

            let _ = child.kill();
            let _ = child.wait();
        });

        Ok(Self {
            module_id: Some(module_id),
            running,
            thread_handle: Some(thread_handle),
        })
    }
}

impl Drop for AudioSession {
    fn drop(&mut self) {
        info!("Stopping audio session...");
        self.running.store(false, Ordering::Relaxed);
        if let Some(h) = self.thread_handle.take() {
            let _ = h.join();
        }
        if let Some(id) = self.module_id.take() {
            info!("Unloading audio sink module {id}...");
            let _ = Command::new("pactl").arg("unload-module").arg(&id).output();
        }
    }
}
