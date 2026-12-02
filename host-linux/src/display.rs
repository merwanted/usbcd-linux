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
struct KScreenPos { x: i32, #[serde(default)] y: i32 }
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

    fn has_mode(&self, width: u32, height: u32, refresh_hz: u32) -> bool {
        let Ok(out) = Command::new("kscreen-doctor").arg("-o").output() else {
            return false;
        };
        let text = String::from_utf8_lossy(&out.stdout);
        // Check only within the section for `self.name`
        let mut in_self = false;
        let prefix = format!("{width}x{height}@");
        for line in text.lines() {
            if line.starts_with("Output:") {
                in_self = line.contains(&self.name);
                continue;
            }
            if in_self && line.trim_start().starts_with("Modes:") {
                for token in line.split_whitespace() {
                    if let Some((_, mode_str)) = token.split_once(':') {
                        let clean = mode_str.trim_end_matches(['*', '!']);
                        if let Some(rate_str) = clean.strip_prefix(&prefix) {
                            if let Ok(rate) = rate_str.parse::<f32>() {
                                if (rate.round() as u32) == refresh_hz {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
        }
        false
    }

    fn position_right(&self, width: u32, height: u32, refresh: f32) {
        let target_hz = refresh.round() as u32;
        if target_hz > 60 && !self.has_mode(width, height, target_hz) {
            let mhz = target_hz * 1000;
            let add_arg = format!("output.{}.addCustomMode.{width}.{height}.{mhz}.reduced", self.name);
            if let Ok(out) = Command::new("kscreen-doctor").arg(&add_arg).output() {
                if out.status.success() {
                    info!("Added {target_hz} Hz custom mode on {}", self.name);
                }
            }
        }

        let mut outputs = Vec::new();
        if let Ok(output) = Command::new("kscreen-doctor").arg("-j").output() {
            if let Ok(config) = serde_json::from_slice::<KScreenConfig>(&output.stdout) {
                outputs = config.outputs;
            }
        }

        // KWin drops a new virtual output at x=0 and shifts the real output right.
        // Move the real outputs back so no dead gap is left on the left edge.
        let others: Vec<&KScreenOutput> = outputs
            .iter()
            .filter(|o| o.name != self.name && o.enabled.unwrap_or(true) && o.pos.is_some() && o.size.is_some())
            .collect();
        let min_x = others.iter().filter_map(|o| o.pos.as_ref().map(|p| p.x)).min().unwrap_or(0);
        let shift = min_x.max(0);
        let right_edge = others
            .iter()
            .filter_map(|o| match (&o.pos, &o.size) {
                (Some(pos), Some(size)) => Some(pos.x - shift + size.width),
                _ => None,
            })
            .max()
            .unwrap_or(0);

        let apply_mode = |hz: u32| -> bool {
            let mut cmd = Command::new("kscreen-doctor");
            if shift > 0 {
                for output in &others {
                    if let Some(pos) = &output.pos {
                        cmd.arg(format!("output.{}.position.{},{}", output.name, pos.x - shift, pos.y));
                    }
                }
            }
            cmd.arg(format!("output.{}.mode.{}x{}@{}", self.name, width, height, hz));
            cmd.arg(format!("output.{}.position.{right_edge},0", self.name));
            match cmd.output() {
                Ok(out) if out.status.success() => {
                    info!("Positioned {} at x={right_edge}, mode {width}x{height}@{hz}", self.name, );
                    true
                }
                _ => false,
            }
        };

        if !apply_mode(target_hz) && target_hz != 60 && !apply_mode(60) {
            log::warn!("Could not configure mode/position on {}", self.name);
        }
    }
}

impl Drop for VirtualDisplay {
    fn drop(&mut self) {
        info!("Removing KWin virtual output {}...", self.name);
    }
}
