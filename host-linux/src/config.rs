use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum EncoderPref {
    #[default]
    Auto,
    #[serde(alias = "nvenc")]
    Nvidia,
    Intel,
    #[serde(alias = "vaapi")]
    Amd,
    #[serde(alias = "cpu", alias = "x264")]
    Software,
}

impl FromStr for EncoderPref {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "nvidia" | "nvenc" => Ok(Self::Nvidia),
            "intel" => Ok(Self::Intel),
            "amd" | "vaapi" => Ok(Self::Amd),
            "software" | "cpu" | "x264" => Ok(Self::Software),
            other => bail!("Invalid encoder preference '{other}' (expected auto|nvidia|intel|amd|software)"),
        }
    }
}

impl fmt::Display for EncoderPref {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => f.write_str("auto"),
            Self::Nvidia => f.write_str("nvidia"),
            Self::Intel => f.write_str("intel"),
            Self::Amd => f.write_str("amd"),
            Self::Software => f.write_str("software"),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum CodecPref {
    #[default]
    Auto,
    #[serde(alias = "h265")]
    Hevc,
    #[serde(alias = "h264")]
    Avc,
}

impl FromStr for CodecPref {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "hevc" | "h265" => Ok(Self::Hevc),
            "avc" | "h264" => Ok(Self::Avc),
            other => bail!("Invalid codec preference '{other}' (expected auto|hevc|avc)"),
        }
    }
}

impl fmt::Display for CodecPref {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => f.write_str("auto"),
            Self::Hevc => f.write_str("hevc"),
            Self::Avc => f.write_str("avc"),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum QualityProfile {
    #[default]
    #[serde(alias = "low_latency", alias = "fast")]
    LowLatency,
    Balanced,
    #[serde(alias = "high")]
    Sharp,
}

impl FromStr for QualityProfile {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "low-latency" | "low_latency" | "fast" => Ok(Self::LowLatency),
            "balanced" => Ok(Self::Balanced),
            "sharp" | "high" => Ok(Self::Sharp),
            other => bail!("Invalid quality profile '{other}' (expected low-latency|balanced|sharp)"),
        }
    }
}

impl fmt::Display for QualityProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LowLatency => f.write_str("low-latency"),
            Self::Balanced => f.write_str("balanced"),
            Self::Sharp => f.write_str("sharp"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    Run,
    RunGui,
    PrintHelp,
    PrintConfig,
    InitConfig(PathBuf),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SessionConfig {
    pub video_port: u16,
    pub audio_port: u16,
    pub encoder: EncoderPref,
    pub codec: CodecPref,
    pub quality: QualityProfile,
    pub bitrate_kbps: Option<u32>,
    pub resolution: Option<String>,
    pub fps: Option<u32>,
    pub audio: bool,
    pub touch: bool,
    pub stylus: bool,
    pub stats: bool,
    pub brightness: f32,
    pub dnd: bool,
    pub volume_keys: bool,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            video_port: 27183,
            audio_port: 27184,
            encoder: EncoderPref::Auto,
            codec: CodecPref::Auto,
            quality: QualityProfile::LowLatency,
            bitrate_kbps: None,
            resolution: None,
            fps: None,
            audio: false,
            touch: false,
            stylus: false,
            stats: false,
            brightness: 1.0,
            dnd: false,
            volume_keys: false,
        }
    }
}

fn parse_bool_str(val: &str) -> Option<bool> {
    match val.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

impl SessionConfig {
    pub fn default_path() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("usbcd-linux/config.toml");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home).join(".config/usbcd-linux/config.toml");
            }
        }
        PathBuf::from("config.toml")
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read config file {}", path.display()))?;
        let mut cfg: Self = toml::from_str(&raw)
            .with_context(|| format!("Failed to parse TOML config {}", path.display()))?;
        cfg.brightness = cfg.brightness.clamp(0.05, 1.0);
        if let Some(fps) = cfg.fps {
            cfg.fps = Some(fps.clamp(30, 120));
        }
        Ok(cfg)
    }

    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).with_context(|| {
                    format!("Failed to create config directory {}", parent.display())
                })?;
            }
        }
        let body = toml::to_string_pretty(self).context("Failed to serialize config as TOML")?;
        std::fs::write(path, body)
            .with_context(|| format!("Failed to write config file {}", path.display()))?;
        Ok(())
    }

    pub fn default_template_toml() -> String {
        r#"# usbcd-linux configuration file
# Precedence: this file < USBCD_* environment variables < CLI flags

video_port = 27183
audio_port = 27184

# Encoder backend: "auto" | "nvidia" | "intel" | "amd" | "software"
encoder = "auto"

# Video codec: "auto" | "hevc" | "avc"
codec = "auto"

# Latency vs visual sharpness preset: "low-latency" | "balanced" | "sharp"
quality = "low-latency"

# Optional overrides (uncomment to set):
# bitrate_kbps = 12000
# resolution = "1856x1120"
# fps = 120

audio = false
touch = false
stylus = false
stats = false
brightness = 1.0
dnd = false
volume_keys = false
"#
        .to_string()
    }

    pub fn any_input_enabled(&self) -> bool {
        self.touch || self.stylus
    }

    pub fn effective_bitrate_kbps(&self) -> u32 {
        self.bitrate_kbps
            .unwrap_or(match self.quality {
                QualityProfile::LowLatency => 12_000,
                QualityProfile::Balanced => 16_000,
                QualityProfile::Sharp => 24_000,
            })
            .clamp(2_000, 60_000)
    }

    pub fn parsed_resolution(&self) -> Option<(u32, u32)> {
        let raw = self.resolution.as_deref()?.trim();
        let (ws, hs) = raw.split_once('x').or_else(|| raw.split_once('X'))?;
        let w = ws.trim().parse::<u32>().ok()? / 16 * 16;
        let h = hs.trim().parse::<u32>().ok()? / 16 * 16;
        if w >= 640 && h >= 360 {
            Some((w, h))
        } else {
            None
        }
    }

    pub fn apply_env(&mut self) {
        self.apply_env_with(|k| std::env::var(k).ok());
    }

    pub fn apply_env_with<F>(&mut self, get: F)
    where
        F: Fn(&str) -> Option<String>,
    {
        if let Some(v) = get("USBCD_ENCODER") {
            if let Ok(parsed) = v.parse() {
                self.encoder = parsed;
            }
        }
        if let Some(v) = get("USBCD_CODEC") {
            if let Ok(parsed) = v.parse() {
                self.codec = parsed;
            }
        }
        if let Some(v) = get("USBCD_QUALITY") {
            if let Ok(parsed) = v.parse() {
                self.quality = parsed;
            }
        }
        if let Some(v) = get("USBCD_BITRATE_KBPS") {
            if let Ok(parsed) = v.trim().parse::<u32>() {
                self.bitrate_kbps = Some(parsed);
            }
        }
        if let Some(v) = get("USBCD_RES") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                self.resolution = Some(trimmed.to_string());
            }
        }
        if let Some(v) = get("USBCD_FPS") {
            if let Ok(parsed) = v.trim().parse::<u32>() {
                self.fps = Some(parsed.clamp(30, 120));
            }
        }
        if let Some(v) = get("USBCD_AUDIO") {
            if let Some(b) = parse_bool_str(&v) {
                self.audio = b;
            }
        }
        if let Some(v) = get("USBCD_INPUT") {
            if let Some(b) = parse_bool_str(&v) {
                self.touch = b;
                self.stylus = b;
            }
        }
        if let Some(v) = get("USBCD_TOUCH") {
            if let Some(b) = parse_bool_str(&v) {
                self.touch = b;
            }
        }
        if let Some(v) = get("USBCD_STYLUS").or_else(|| get("USBCD_PEN")) {
            if let Some(b) = parse_bool_str(&v) {
                self.stylus = b;
            }
        }
        if let Some(v) = get("USBCD_STATS") {
            if let Some(b) = parse_bool_str(&v) {
                self.stats = b;
            }
        }
        if let Some(v) = get("USBCD_BRIGHTNESS") {
            if let Ok(parsed) = v.trim().parse::<f32>() {
                self.brightness = parsed.clamp(0.05, 1.0);
            }
        }
        if let Some(v) = get("USBCD_DND") {
            if let Some(b) = parse_bool_str(&v) {
                self.dnd = b;
            }
        }
    }

    pub fn apply_cli(&mut self, args: &[String]) -> Result<CliAction> {
        let mut action = CliAction::Run;
        let mut config_path_override: Option<PathBuf> = None;
        let mut i = 1usize;

        while i < args.len() {
            let arg = args[i].as_str();
            match arg {
                "-h" | "--help" => return Ok(CliAction::PrintHelp),
                "--gui" => action = CliAction::RunGui,
                "--print-config" => action = CliAction::PrintConfig,
                "--init-config" => {
                    let path = config_path_override
                        .clone()
                        .unwrap_or_else(Self::default_path);
                    action = CliAction::InitConfig(path);
                }
                "--config" => {
                    i += 1;
                    let val = args.get(i).context("Missing path after --config")?;
                    let p = PathBuf::from(val);
                    config_path_override = Some(p.clone());
                    if let CliAction::InitConfig(_) = action {
                        action = CliAction::InitConfig(p);
                    }
                }
                "--encoder" => {
                    i += 1;
                    let val = args.get(i).context("Missing value after --encoder")?;
                    self.encoder = val.parse()?;
                }
                "--codec" => {
                    i += 1;
                    let val = args.get(i).context("Missing value after --codec")?;
                    self.codec = val.parse()?;
                }
                "--quality" => {
                    i += 1;
                    let val = args.get(i).context("Missing value after --quality")?;
                    self.quality = val.parse()?;
                }
                "--bitrate" => {
                    i += 1;
                    let val = args.get(i).context("Missing value after --bitrate")?;
                    let kbps = val
                        .parse::<u32>()
                        .with_context(|| format!("Invalid bitrate '{val}'"))?;
                    self.bitrate_kbps = Some(kbps);
                }
                "--res" => {
                    i += 1;
                    let val = args.get(i).context("Missing value after --res")?;
                    self.resolution = Some(val.clone());
                    if self.parsed_resolution().is_none() {
                        bail!("Invalid resolution '{val}' (expected WxH with W>=640 and H>=360)");
                    }
                }
                "--fps" => {
                    i += 1;
                    let val = args.get(i).context("Missing value after --fps")?;
                    let fps = val
                        .parse::<u32>()
                        .with_context(|| format!("Invalid FPS '{val}'"))?;
                    self.fps = Some(fps.clamp(30, 120));
                }
                "--audio" => self.audio = true,
                "--no-audio" => self.audio = false,
                "--touch" => self.touch = true,
                "--no-touch" => self.touch = false,
                "--stylus" | "--pen" => self.stylus = true,
                "--no-stylus" | "--no-pen" => self.stylus = false,
                "--input" => {
                    self.touch = true;
                    self.stylus = true;
                }
                "--no-input" => {
                    self.touch = false;
                    self.stylus = false;
                }
                "--stats" => self.stats = true,
                "--no-stats" => self.stats = false,
                other => bail!("Unknown CLI option '{other}'. Run with --help for usage."),
            }
            i += 1;
        }

        Ok(action)
    }

    pub fn help_text() -> &'static str {
        "\
USBCD Linux Host — Android tablet as a low-latency USB-C second monitor

USAGE:
    usbcd-linux [OPTIONS]

OPTIONS:
    -h, --help                  Show this help message and exit
        --gui                   Launch GTK4 desktop GUI with system tray
        --config <PATH>         Load TOML config from <PATH> instead of default
        --init-config         Write default commented config file and exit
        --print-config        Print resolved configuration as TOML and exit
        --encoder <NAME>      auto | nvidia | intel | amd | software
        --codec <NAME>        auto | hevc | avc
        --quality <PROFILE>   low-latency | balanced | sharp
        --bitrate <KBPS>      Target video bitrate in kbps (2000..60000)
        --res <WxH>           Force stream resolution (aligned to 16px)
        --fps <FPS>           Target refresh rate (30..120)
        --audio / --no-audio    Enable or disable USB audio forwarding
        --touch / --no-touch    Enable or disable multi-touch forwarding
        --stylus / --no-stylus  Enable or disable pen/stylus forwarding (alias: --pen)
        --input / --no-input    Enable or disable both touch and stylus
        --stats / --no-stats    Enable or disable tablet latency overlay

ENVIRONMENT VARIABLES:
    USBCD_CONFIG, USBCD_ENCODER, USBCD_CODEC, USBCD_QUALITY,
    USBCD_BITRATE_KBPS, USBCD_RES, USBCD_FPS, USBCD_AUDIO,
    USBCD_TOUCH, USBCD_STYLUS, USBCD_INPUT, USBCD_STATS,
    USBCD_BRIGHTNESS, USBCD_DND
"
    }
}

pub fn resolve(args: &[String]) -> Result<(SessionConfig, CliAction, PathBuf)> {
    let mut config_path = std::env::var("USBCD_CONFIG")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(SessionConfig::default_path);

    let mut i = 1usize;
    while i < args.len() {
        if args[i] == "-h" || args[i] == "--help" {
            return Ok((SessionConfig::default(), CliAction::PrintHelp, config_path));
        }
        if args[i] == "--config" {
            let val = args.get(i + 1).context("Missing path after --config")?;
            config_path = PathBuf::from(val);
            i += 1;
        }
        i += 1;
    }

    let mut cfg = if config_path.exists() {
        SessionConfig::load_from(&config_path)?
    } else {
        SessionConfig::default()
    };

    cfg.apply_env();
    let action = cfg.apply_cli(args)?;
    let resolved_path = match &action {
        CliAction::InitConfig(p) => p.clone(),
        _ => config_path,
    };
    Ok((cfg, action, resolved_path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_config_path(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!("usbcd_test_{tag}_{nanos}.toml"))
    }

    #[test]
    fn defaults_and_toml_round_trip() {
        let mut cfg = SessionConfig::default();
        assert_eq!(cfg.video_port, 27183);
        assert_eq!(cfg.audio_port, 27184);
        assert_eq!(cfg.encoder, EncoderPref::Auto);
        assert_eq!(cfg.codec, CodecPref::Auto);
        assert_eq!(cfg.quality, QualityProfile::LowLatency);
        assert_eq!(cfg.effective_bitrate_kbps(), 12_000);

        cfg.encoder = EncoderPref::Nvidia;
        cfg.quality = QualityProfile::Balanced;
        cfg.bitrate_kbps = Some(18_500);
        cfg.resolution = Some("1856x1120".to_string());
        cfg.fps = Some(120);
        cfg.stats = true;

        let path = temp_config_path("roundtrip");
        cfg.save_to(&path).expect("save_to");
        let loaded = SessionConfig::load_from(&path).expect("load_from");
        let _ = std::fs::remove_file(&path);
        assert_eq!(cfg, loaded);
    }

    #[test]
    fn precedence_file_then_env_then_cli() {
        let path = temp_config_path("precedence");
        std::fs::write(
            &path,
            "encoder = \"intel\"\nquality = \"low-latency\"\naudio = true\nbitrate_kbps = 9000\n",
        )
        .unwrap();

        let mut cfg = SessionConfig::load_from(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(cfg.encoder, EncoderPref::Intel);
        assert!(cfg.audio);

        let mut env_map = HashMap::new();
        env_map.insert("USBCD_ENCODER", "nvidia");
        env_map.insert("USBCD_QUALITY", "balanced");
        env_map.insert("USBCD_AUDIO", "0");
        env_map.insert("USBCD_STATS", "true");
        cfg.apply_env_with(|k| env_map.get(k).map(|s| (*s).to_string()));

        assert_eq!(cfg.encoder, EncoderPref::Nvidia);
        assert_eq!(cfg.quality, QualityProfile::Balanced);
        assert!(!cfg.audio);
        assert!(cfg.stats);

        let args = vec![
            "usbcd-linux".to_string(),
            "--quality".to_string(),
            "sharp".to_string(),
            "--bitrate".to_string(),
            "28000".to_string(),
            "--no-stats".to_string(),
            "--codec".to_string(),
            "hevc".to_string(),
        ];
        let action = cfg.apply_cli(&args).unwrap();
        assert_eq!(action, CliAction::Run);
        assert_eq!(cfg.quality, QualityProfile::Sharp);
        assert_eq!(cfg.bitrate_kbps, Some(28_000));
        assert!(!cfg.stats);
        assert_eq!(cfg.codec, CodecPref::Hevc);
    }

    #[test]
    fn resolution_parsing_and_alignment() {
        let mut cfg = SessionConfig::default();
        cfg.resolution = Some("1856x1120".to_string());
        assert_eq!(cfg.parsed_resolution(), Some((1856, 1120)));

        cfg.resolution = Some("1925X1085".to_string());
        assert_eq!(cfg.parsed_resolution(), Some((1920, 1072)));

        cfg.resolution = Some("320x240".to_string());
        assert_eq!(cfg.parsed_resolution(), None);

        cfg.resolution = Some("invalid".to_string());
        assert_eq!(cfg.parsed_resolution(), None);
    }

    #[test]
    fn quality_profile_effective_bitrate_and_clamp() {
        let mut cfg = SessionConfig::default();
        assert_eq!(cfg.effective_bitrate_kbps(), 12_000);

        cfg.quality = QualityProfile::Balanced;
        assert_eq!(cfg.effective_bitrate_kbps(), 16_000);

        cfg.quality = QualityProfile::Sharp;
        assert_eq!(cfg.effective_bitrate_kbps(), 24_000);

        cfg.bitrate_kbps = Some(500);
        assert_eq!(cfg.effective_bitrate_kbps(), 2_000);

        cfg.bitrate_kbps = Some(90_000);
        assert_eq!(cfg.effective_bitrate_kbps(), 60_000);
    }

    #[test]
    fn independent_touch_and_stylus_precedence() {
        let mut cfg = SessionConfig::default();
        assert!(!cfg.any_input_enabled());

        let mut env_map = HashMap::new();
        env_map.insert("USBCD_INPUT", "1");
        env_map.insert("USBCD_TOUCH", "0");
        cfg.apply_env_with(|k| env_map.get(k).map(|s| (*s).to_string()));
        assert!(!cfg.touch);
        assert!(cfg.stylus);
        assert!(cfg.any_input_enabled());

        let args = vec![
            "usbcd-linux".to_string(),
            "--touch".to_string(),
            "--no-stylus".to_string(),
        ];
        cfg.apply_cli(&args).unwrap();
        assert!(cfg.touch);
        assert!(!cfg.stylus);
        assert!(cfg.any_input_enabled());
    }
}
