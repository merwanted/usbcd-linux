use crate::kwin_output::KWinOutput;
use anyhow::{bail, Context, Result};
use log::info;
use serde::Deserialize;
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

#[derive(Debug, Deserialize)]
struct KScreenOutput {
    name: String,
    pos: Option<KScreenPos>,
    size: Option<KScreenSize>,
    enabled: Option<bool>,
}
#[derive(Debug, Deserialize)]
struct KScreenPos { x: i32 }
#[derive(Debug, Deserialize)]
struct KScreenSize { width: i32 }
#[derive(Debug, Deserialize)]
struct KScreenConfig { outputs: Vec<KScreenOutput> }

pub struct VirtualDisplay {
    output: KWinOutput,
    pub name: String,
}

impl VirtualDisplay {
    pub fn create(width: u32, height: u32, refresh: f32) -> Result<Self> {
        let name = "USBCD".to_string();
        info!("Creating KWin virtual output via screencast protocol: {width}x{height} @ {refresh:.1}Hz...");
        let output = KWinOutput::create(&name, width, height, refresh.round() as u32)
            .context("Failed to request KWin virtual output")?;
        let display = Self { output, name: format!("Virtual-{name}") };
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if display.is_connected() {
                info!("KWin virtual output {} is ready", display.name);
                display.position_right(width, height, refresh);
                return Ok(display);
            }
            sleep(Duration::from_millis(100));
        }
        bail!("KWin virtual output {} did not appear in kscreen-doctor", display.name)
    }

    pub fn output_serial(&self) -> Result<u32> { crate::kwin_output::node_serial(self.output.node_id) }

    fn is_connected(&self) -> bool {
        Command::new("kscreen-doctor")
            .arg("-o")
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).contains(&self.name))
            .unwrap_or(false)
    }

    fn position_right(&self, width: u32, height: u32, refresh: f32) {
        let mut right_edge = 0;
        if let Ok(output) = Command::new("kscreen-doctor").arg("-j").output() {
            if let Ok(config) = serde_json::from_slice::<KScreenConfig>(&output.stdout) {
                for output in config.outputs {
                    if output.name != self.name && output.enabled.unwrap_or(true) {
                        if let (Some(pos), Some(size)) = (output.pos, output.size) {
                            right_edge = right_edge.max(pos.x + size.width);
                        }
                    }
                }
            }
        }
        let mode = format!("output.{}.mode.{}x{}@{}", self.name, width, height, refresh.round() as u32);
        let position = format!("output.{}.position.{right_edge},0", self.name);
        match Command::new("kscreen-doctor").arg(mode).arg(position).output() {
            Ok(out) if out.status.success() => info!("Positioned {} at x={right_edge}, mode {width}x{height}@{}", self.name, refresh.round()),
            Ok(out) => log::warn!("Could not configure virtual output: {}", String::from_utf8_lossy(&out.stderr).trim()),
            Err(e) => log::warn!("Could not run kscreen-doctor: {e}"),
        }
    }
}

impl Drop for VirtualDisplay {
    fn drop(&mut self) {
        info!("Removing KWin virtual output {}...", self.name);
    }
}
