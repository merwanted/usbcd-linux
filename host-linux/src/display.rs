use crate::gnome_output::GnomeBackend;
use crate::kwin_output::KWinOutput;
use crate::wlroots_output::{HyprlandBackend, SwayBackend};
use anyhow::{bail, Context, Result};
use log::info;
use serde::Deserialize;
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopBackend {
    KWin,
    Gnome,
    Hyprland,
    Sway,
}

impl DesktopBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::KWin => "kwin",
            Self::Gnome => "gnome",
            Self::Hyprland => "hyprland",
            Self::Sway => "sway",
        }
    }
}

pub trait DisplayBackend: Send {
    fn name(&self) -> &str;
    fn pipewire_serial(&self) -> Result<u32>;
}

pub fn detect_backend() -> DesktopBackend {
    detect_backend_with(|k| std::env::var(k).ok())
}

pub fn detect_backend_with<F>(get: F) -> DesktopBackend
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(pref) = get("USBCD_BACKEND") {
        match pref.trim().to_ascii_lowercase().as_str() {
            "kwin" | "kde" | "plasma" => return DesktopBackend::KWin,
            "gnome" | "mutter" => return DesktopBackend::Gnome,
            "hyprland" | "hypr" => return DesktopBackend::Hyprland,
            "sway" | "wlroots" => return DesktopBackend::Sway,
            _ => {}
        }
    }

    if get("HYPRLAND_INSTANCE_SIGNATURE")
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
    {
        return DesktopBackend::Hyprland;
    }

    if get("SWAYSOCK")
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
    {
        return DesktopBackend::Sway;
    }

    for var in ["XDG_CURRENT_DESKTOP", "DESKTOP_SESSION"] {
        if let Some(val) = get(var) {
            let lower = val.to_ascii_lowercase();
            if lower.contains("kde") || lower.contains("plasma") {
                return DesktopBackend::KWin;
            }
            if lower.contains("gnome") {
                return DesktopBackend::Gnome;
            }
            if lower.contains("hyprland") {
                return DesktopBackend::Hyprland;
            }
            if lower.contains("sway") {
                return DesktopBackend::Sway;
            }
        }
    }

    DesktopBackend::KWin
}

pub struct VirtualDisplay {
    backend: Box<dyn DisplayBackend>,
    kind: DesktopBackend,
}

impl VirtualDisplay {
    pub fn create(width: u32, height: u32, refresh: f32) -> Result<Self> {
        let kind = detect_backend();
        info!("Using display backend: {}", kind.as_str());
        let backend: Box<dyn DisplayBackend> = match kind {
            DesktopBackend::KWin => Box::new(KWinBackend::create(width, height, refresh)?),
            DesktopBackend::Gnome => Box::new(GnomeBackend::create(width, height, refresh)?),
            DesktopBackend::Hyprland => Box::new(HyprlandBackend::create(width, height, refresh)?),
            DesktopBackend::Sway => Box::new(SwayBackend::create(width, height, refresh)?),
        };
        Ok(Self { backend, kind })
    }

    pub fn name(&self) -> &str {
        self.backend.name()
    }

    pub fn output_serial(&self) -> Result<u32> {
        self.backend.pipewire_serial()
    }

    pub fn is_kwin(&self) -> bool {
        self.kind == DesktopBackend::KWin
    }
}

#[derive(Debug, Deserialize)]
struct KScreenOutput {
    name: String,
    pos: Option<KScreenPos>,
    size: Option<KScreenSize>,
    enabled: Option<bool>,
}
#[derive(Debug, Deserialize)]
struct KScreenPos {
    x: i32,
    #[serde(default)]
    y: i32,
}
#[derive(Debug, Deserialize)]
struct KScreenSize {
    width: i32,
    #[serde(default)]
    height: i32,
}
#[derive(Debug, Deserialize)]
struct KScreenConfig {
    outputs: Vec<KScreenOutput>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputRegion {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub total_width: i32,
    pub total_height: i32,
}

#[allow(dead_code)]
impl OutputRegion {
    pub fn map_normalized(&self, raw_x: u16, raw_y: u16) -> (i32, i32) {
        if self.total_width <= 0 || self.total_height <= 0 || self.width <= 0 || self.height <= 0 {
            return (raw_x as i32, raw_y as i32);
        }
        let mx = ((self.x.max(0) as u64 * 65535 + raw_x as u64 * self.width as u64)
            / self.total_width as u64)
            .min(65535) as i32;
        let my = ((self.y.max(0) as u64 * 65535 + raw_y as u64 * self.height as u64)
            / self.total_height as u64)
            .min(65535) as i32;
        (mx, my)
    }
}

pub struct KWinBackend {
    output: KWinOutput,
    name: String,
    #[allow(dead_code)]
    region: OutputRegion,
}

impl KWinBackend {
    pub fn create(width: u32, height: u32, refresh: f32) -> Result<Self> {
        let name = "USBCD".to_string();
        info!("Creating KWin virtual output via screencast protocol: {width}x{height} @ {refresh:.1}Hz...");
        let output = KWinOutput::create(&name, width, height, refresh.round() as u32)
            .context("Failed to request KWin virtual output")?;
        let mut display = Self {
            output,
            name: format!("Virtual-{name}"),
            region: OutputRegion {
                x: 0,
                y: 0,
                width: width as i32,
                height: height as i32,
                total_width: width as i32,
                total_height: height as i32,
            },
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if display.is_connected() {
                info!("KWin virtual output {} is ready", display.name);
                display.region = display.position_right(width, height, refresh);
                return Ok(display);
            }
            sleep(Duration::from_millis(100));
        }
        bail!("KWin virtual output {} did not appear in kscreen-doctor", display.name)
    }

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

    fn position_right(&self, width: u32, height: u32, refresh: f32) -> OutputRegion {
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
                    info!("Positioned {} at x={right_edge}, mode {width}x{height}@{hz}", self.name);
                    true
                }
                _ => false,
            }
        };

        if !apply_mode(target_hz) && target_hz != 60 && !apply_mode(60) {
            log::warn!("Could not configure mode/position on {}", self.name);
        }

        let min_y = others
            .iter()
            .filter_map(|o| o.pos.as_ref().map(|p| p.y))
            .min()
            .unwrap_or(0)
            .min(0);
        let virtual_y = -min_y;
        let total_width = (right_edge + width as i32).max(width as i32);
        let mut total_height = virtual_y + height as i32;
        for o in &others {
            if let (Some(pos), Some(size)) = (&o.pos, &o.size) {
                if size.height > 0 {
                    total_height = total_height.max((pos.y - min_y) + size.height);
                }
            }
        }
        OutputRegion {
            x: right_edge,
            y: virtual_y,
            width: width as i32,
            height: height as i32,
            total_width,
            total_height: total_height.max(height as i32),
        }
    }
}

impl DisplayBackend for KWinBackend {
    fn name(&self) -> &str {
        &self.name
    }

    fn pipewire_serial(&self) -> Result<u32> {
        crate::kwin_output::node_serial(self.output.node_id)
    }
}

impl Drop for KWinBackend {
    fn drop(&mut self) {
        info!("Removing KWin virtual output {}...", self.name);
    }
}

#[cfg(test)]
mod tests {
    use super::{detect_backend_with, DesktopBackend, OutputRegion};
    use std::collections::HashMap;

    #[test]
    fn maps_normalized_coords_to_virtual_output_region() {
        let region = OutputRegion {
            x: 1920,
            y: 0,
            width: 1856,
            height: 1120,
            total_width: 3776,
            total_height: 1120,
        };
        assert_eq!(region.map_normalized(0, 0), (33322, 0));
        assert_eq!(region.map_normalized(65535, 65535), (65535, 65535));
    }

    #[test]
    fn detects_compositor_backends_with_override() {
        let mut kde = HashMap::new();
        kde.insert("XDG_CURRENT_DESKTOP", "KDE");
        assert_eq!(
            detect_backend_with(|k| kde.get(k).map(|s| (*s).to_string())),
            DesktopBackend::KWin
        );

        let mut gnome = HashMap::new();
        gnome.insert("XDG_CURRENT_DESKTOP", "ubuntu:GNOME");
        assert_eq!(
            detect_backend_with(|k| gnome.get(k).map(|s| (*s).to_string())),
            DesktopBackend::Gnome
        );

        let mut hypr = HashMap::new();
        hypr.insert("HYPRLAND_INSTANCE_SIGNATURE", "abc123");
        assert_eq!(
            detect_backend_with(|k| hypr.get(k).map(|s| (*s).to_string())),
            DesktopBackend::Hyprland
        );

        let mut sway = HashMap::new();
        sway.insert("SWAYSOCK", "/run/user/1000/sway-ipc.sock");
        assert_eq!(
            detect_backend_with(|k| sway.get(k).map(|s| (*s).to_string())),
            DesktopBackend::Sway
        );

        let mut forced = HashMap::new();
        forced.insert("XDG_CURRENT_DESKTOP", "KDE");
        forced.insert("USBCD_BACKEND", "gnome");
        assert_eq!(
            detect_backend_with(|k| forced.get(k).map(|s| (*s).to_string())),
            DesktopBackend::Gnome
        );
    }
}
