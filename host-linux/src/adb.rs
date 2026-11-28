use anyhow::{bail, Context, Result};
use log::info;
use std::process::Command;

pub struct Adb {
    pub bin: String,
}

#[derive(Debug, Clone)]
pub struct Device {
    pub serial: String,
    pub state: String,
}

impl Adb {
    pub fn new() -> Self {
        Self {
            bin: "adb".to_string(),
        }
    }

    pub fn run(&self, args: &[&str]) -> Result<String> {
        let output = Command::new(&self.bin)
            .args(args)
            .output()
            .with_context(|| format!("Failed to run adb command {:?}", args))?;

        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

        if !output.status.success() {
            bail!("adb {:?} failed: {} {}", args, stdout, stderr);
        }

        Ok(stdout)
    }

    pub fn on(&self, serial: &str, args: &[&str]) -> Result<String> {
        let mut full_args = vec!["-s", serial];
        full_args.extend_from_slice(args);
        self.run(&full_args)
    }

    pub fn list_devices(&self) -> Result<Vec<Device>> {
        let out = self.run(&["devices"])?;
        let mut devices = Vec::new();
        for line in out.lines().skip(1) {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            if let (Some(serial), Some(state)) = (parts.next(), parts.next()) {
                devices.push(Device {
                    serial: serial.to_string(),
                    state: state.to_string(),
                });
            }
        }
        Ok(devices)
    }

    pub fn forward(&self, serial: &str, port: u16) -> Result<()> {
        let port_str = format!("tcp:{port}");
        self.on(serial, &["forward", &port_str, &port_str])?;
        Ok(())
    }

    pub fn remove_forward(&self, serial: &str, port: u16) -> Result<()> {
        let port_str = format!("tcp:{port}");
        let _ = self.on(serial, &["forward", "--remove", &port_str]);
        Ok(())
    }

    pub fn is_app_installed(&self, serial: &str) -> bool {
        match self.on(serial, &["shell", "pm", "path", "de.samuel.usbcd"]) {
            Ok(out) => out.contains("package:"),
            Err(_) => false,
        }
    }

    pub fn install_apk(&self, serial: &str, apk_path: &str) -> Result<()> {
        info!("Installing USBCD app on tablet ({apk_path})...");
        self.on(serial, &["install", "-r", "-d", apk_path])?;
        info!("APK installation complete!");
        Ok(())
    }

    pub fn force_stop(&self, serial: &str) {
        let _ = self.on(serial, &["shell", "am", "force-stop", "de.samuel.usbcd"]);
    }

    pub fn start_app(&self, serial: &str, token_hex: &str) -> Result<()> {
        info!("Starting USBCD app on tablet (via .Connect)...");
        self.force_stop(serial);
        std::thread::sleep(std::time::Duration::from_millis(500));
        self.on(
            serial,
            &[
                "shell",
                "am",
                "start",
                "-n",
                "de.samuel.usbcd/.Connect",
                "--es",
                "usbcd_token",
                token_hex,
            ],
        )?;
        Ok(())
    }

    pub fn wake_screen(&self, serial: &str) {
        let _ = self.on(serial, &["shell", "input", "keyevent", "KEYCODE_WAKEUP"]);
    }
}
