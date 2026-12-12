mod adb;
mod audio;
mod auth;
mod config;
mod display;
mod input;
mod kwin_output;
mod kwin_protocol;
mod nal;
mod proto;
mod session;
mod video;

use adb::Adb;
use config::{CliAction, SessionConfig};
use log::{info, warn};
use session::Session;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::sleep;
use std::time::Duration;

fn main() -> anyhow::Result<()> {
    if std::env::var("RUST_LOG").is_err() {
        std::env::set_var("RUST_LOG", "info");
    }
    let _ = env_logger::try_init();
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--kwin-output-helper") {
        return kwin_output::run_helper(&args);
    }

    let (config, action, config_path) = config::resolve(&args)?;
    match action {
        CliAction::PrintHelp => {
            print!("{}", SessionConfig::help_text());
            return Ok(());
        }
        CliAction::PrintConfig => {
            print!("{}", toml::to_string_pretty(&config)?);
            return Ok(());
        }
        CliAction::InitConfig(path) => {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            std::fs::write(&path, SessionConfig::default_template_toml())?;
            println!("Wrote default config to {}", path.display());
            return Ok(());
        }
        CliAction::Run => {}
    }

    info!("=== USBCD Linux Host (KDE Plasma 6 / Wayland) ===");
    info!(
        "Config ({}): encoder={}, codec={}, quality={}, bitrate={} kbps, audio={}, touch={}, stylus={}, stats={}",
        if config_path.exists() {
            config_path.display().to_string()
        } else {
            "defaults".to_string()
        },
        config.encoder,
        config.codec,
        config.quality,
        config.effective_bitrate_kbps(),
        config.audio,
        config.touch,
        config.stylus,
        config.stats,
    );

    let term = Arc::new(AtomicBool::new(false));
    let t_clone = term.clone();

    ctrlc::set_handler(move || {
        info!("Received interrupt signal, shutting down...");
        t_clone.store(true, Ordering::Relaxed);
    })?;

    let adb = Adb::new();

    while !term.load(Ordering::Relaxed) {
        match adb.list_devices() {
            Ok(devices) => {
                let connected = devices.into_iter().find(|d| d.state == "device");
                if let Some(dev) = connected {
                    info!("Found connected Android device: {}", dev.serial);
                    let session = Session::new(dev.serial, config.clone());
                    if let Err(e) = session.run(term.clone()) {
                        warn!("Session error: {e:#}");
                    }
                } else {
                    info!("Waiting for Android tablet via USB (ADB)...");
                }
            }
            Err(e) => {
                warn!("ADB error: {e:#}");
            }
        }

        if !term.load(Ordering::Relaxed) {
            sleep(Duration::from_secs(2));
        }
    }

    info!("USBCD Linux Host exited cleanly.");
    Ok(())
}
