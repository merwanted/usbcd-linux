use crate::config::{CodecPref, EncoderPref, QualityProfile, SessionConfig};
use crate::session;
use crate::video::{LAST_FPS_X10, LAST_MBPS_X10, LAST_RTT_US};
use anyhow::Result;
use gtk4::gdk;
use gtk4::gdk::prelude::*;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, DropDown, Frame, Grid,
    HeaderBar, Label, Orientation, Separator, SpinButton, Switch,
};
use ksni::blocking::{Handle as TrayHandle, TrayMethods};
use ksni::menu::{MenuItem, StandardItem};
use log::{info, warn};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
enum TrayCmd {
    ToggleWindow,
    ToggleSession,
    Quit,
}

struct UsbcdTray {
    tx: mpsc::Sender<TrayCmd>,
    active: Arc<AtomicBool>,
    visible: Arc<AtomicBool>,
}

impl ksni::Tray for UsbcdTray {
    fn id(&self) -> String {
        "usbcd-linux".into()
    }

    fn icon_name(&self) -> String {
        "video-display".into()
    }

    fn title(&self) -> String {
        "USBCD Linux".into()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.send(TrayCmd::ToggleWindow);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let show_label = if self.visible.load(Ordering::Relaxed) {
            "Hide Window"
        } else {
            "Show Window"
        };
        let session_label = if self.active.load(Ordering::Relaxed) {
            "Stop Stream"
        } else {
            "Start Stream"
        };
        vec![
            StandardItem {
                label: show_label.into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(TrayCmd::ToggleWindow);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: session_label.into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(TrayCmd::ToggleSession);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(TrayCmd::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

struct Runner {
    term: Option<Arc<AtomicBool>>,
    handle: Option<JoinHandle<()>>,
    active: Arc<AtomicBool>,
}

impl Runner {
    fn new(active: Arc<AtomicBool>) -> Self {
        Self {
            term: None,
            handle: None,
            active,
        }
    }

    fn is_running(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    fn start(&mut self, cfg: SessionConfig) {
        self.stop();
        let term = Arc::new(AtomicBool::new(false));
        let t_clone = term.clone();
        self.active.store(true, Ordering::Relaxed);
        session::set_status("Waiting for tablet...");
        let handle = thread::Builder::new()
            .name("usbcd-gui-session".into())
            .spawn(move || {
                session::run_device_loop(&cfg, &t_clone);
            })
            .expect("spawn session thread");
        self.term = Some(term);
        self.handle = Some(handle);
    }

    fn stop(&mut self) {
        if let Some(term) = self.term.take() {
            term.store(true, Ordering::Relaxed);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        self.active.store(false, Ordering::Relaxed);
        session::set_status("Stopped");
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.stop();
    }
}

fn select_or_append(options: &mut Vec<String>, current: Option<&str>) -> u32 {
    if let Some(cur) = current {
        if let Some(idx) = options.iter().position(|o| o == cur) {
            return idx as u32;
        }
        options.push(cur.to_string());
        return (options.len() - 1) as u32;
    }
    0
}

pub fn run(initial_cfg: SessionConfig, config_path: PathBuf) -> Result<()> {
    let app = Application::builder()
        .application_id("de.samuel.usbcd.linux")
        .build();

    let cfg_cell = Rc::new(RefCell::new(initial_cfg));
    let path_cell = Rc::new(config_path);

    app.connect_activate(move |app| {
        // Prevent duplicate windows if activate fires twice
        if let Some(win) = app.active_window() {
            win.set_visible(true);
            win.present();
            return;
        }

        let initial = cfg_cell.borrow().clone();
        let session_active = Arc::new(AtomicBool::new(false));
        let win_visible = Arc::new(AtomicBool::new(true));
        let (tray_tx, tray_rx) = mpsc::channel::<TrayCmd>();

        let tray_handle: Rc<Option<TrayHandle<UsbcdTray>>> = Rc::new(
            match (UsbcdTray {
                tx: tray_tx,
                active: session_active.clone(),
                visible: win_visible.clone(),
            })
            .spawn()
            {
                Ok(h) => {
                    info!("System tray icon initialized");
                    Some(h)
                }
                Err(e) => {
                    warn!("System tray unavailable ({e}); continuing with window only");
                    None
                }
            },
        );

        let runner = Rc::new(RefCell::new(Runner::new(session_active.clone())));

        let window = ApplicationWindow::builder()
            .application(app)
            .title("USBCD Linux")
            .default_width(470)
            .default_height(590)
            .build();

        let header = HeaderBar::new();
        let tray_btn = Button::with_label("Minimize to Tray");
        tray_btn.set_tooltip_text(Some("Hide window to the system tray while keeping the stream active"));
        header.pack_start(&tray_btn);
        window.set_titlebar(Some(&header));

        let root = GtkBox::new(Orientation::Vertical, 14);
        root.set_margin_top(16);
        root.set_margin_bottom(16);
        root.set_margin_start(16);
        root.set_margin_end(16);

        // Status Card
        let status_frame = Frame::new(None);
        let status_box = GtkBox::new(Orientation::Vertical, 8);
        status_box.set_margin_top(12);
        status_box.set_margin_bottom(12);
        status_box.set_margin_start(12);
        status_box.set_margin_end(12);

        let status_top = GtkBox::new(Orientation::Horizontal, 10);
        let status_labels = GtkBox::new(Orientation::Vertical, 4);
        status_labels.set_hexpand(true);

        let status_label = Label::new(Some("Stopped"));
        status_label.set_halign(Align::Start);
        status_label.set_wrap(true);

        let stats_label = Label::new(Some("0.0 fps  |  0.0 Mbps  |  RTT 0.0 ms"));
        stats_label.set_halign(Align::Start);
        stats_label.add_css_class("dim-label");

        status_labels.append(&status_label);
        status_labels.append(&stats_label);

        let toggle_btn = Button::with_label("Start Stream");
        toggle_btn.add_css_class("suggested-action");
        toggle_btn.set_valign(Align::Center);

        status_top.append(&status_labels);
        status_top.append(&toggle_btn);
        status_box.append(&status_top);
        status_frame.set_child(Some(&status_box));
        root.append(&status_frame);

        // Stream Settings Grid
        let settings_title = Label::new(Some("Stream Settings"));
        settings_title.set_halign(Align::Start);
        settings_title.add_css_class("heading");
        root.append(&settings_title);

        let grid = Grid::new();
        grid.set_row_spacing(10);
        grid.set_column_spacing(14);

        let add_row = |row: i32, label_text: &str, widget: &gtk4::Widget| {
            let lbl = Label::new(Some(label_text));
            lbl.set_halign(Align::Start);
            lbl.set_hexpand(true);
            widget.set_hexpand(true);
            grid.attach(&lbl, 0, row, 1, 1);
            grid.attach(widget, 1, row, 1, 1);
        };

        let encoders = ["auto", "nvidia", "intel", "amd", "software"];
        let encoder_labels = [
            "Auto (Recommended)",
            "NVIDIA NVENC (Hybrid / dGPU)",
            "Intel (VA-API / VDENC)",
            "AMD (VA-API)",
            "Software (CPU x264)",
        ];
        let encoder_dd = DropDown::from_strings(&encoder_labels);
        let enc_str = initial.encoder.to_string();
        encoder_dd.set_selected(
            encoders
                .iter()
                .position(|&s| s == enc_str)
                .unwrap_or(0) as u32,
        );
        add_row(0, "Encoder GPU", encoder_dd.upcast_ref());

        let codecs = ["auto", "hevc", "avc"];
        let codec_labels = ["Auto (HEVC / H.265)", "HEVC (H.265)", "AVC (H.264)"];
        let codec_dd = DropDown::from_strings(&codec_labels);
        let codec_str = initial.codec.to_string();
        codec_dd.set_selected(
            codecs
                .iter()
                .position(|&s| s == codec_str)
                .unwrap_or(0) as u32,
        );
        add_row(1, "Video Codec", codec_dd.upcast_ref());

        let qualities = ["low-latency", "balanced", "sharp"];
        let quality_labels = [
            "Low Latency (12 Mbps)",
            "Balanced (16 Mbps)",
            "Sharp (24 Mbps)",
        ];
        let quality_dd = DropDown::from_strings(&quality_labels);
        let qual_str = initial.quality.to_string();
        quality_dd.set_selected(
            qualities
                .iter()
                .position(|&s| s == qual_str)
                .unwrap_or(0) as u32,
        );
        add_row(2, "Quality Profile", quality_dd.upcast_ref());

        let mut res_opts: Vec<String> = vec![
            "Auto (Native)".into(),
            "1856x1120".into(),
            "1600x960".into(),
            "1280x768".into(),
        ];
        let res_idx = select_or_append(&mut res_opts, initial.resolution.as_deref());
        let res_refs: Vec<&str> = res_opts.iter().map(String::as_str).collect();
        let res_dd = DropDown::from_strings(&res_refs);
        res_dd.set_selected(res_idx);
        add_row(3, "Resolution", res_dd.upcast_ref());

        let mut fps_opts: Vec<String> = vec![
            "Auto (Panel Hz)".into(),
            "120".into(),
            "90".into(),
            "60".into(),
        ];
        let fps_cur = initial.fps.map(|f| f.to_string());
        let fps_idx = select_or_append(&mut fps_opts, fps_cur.as_deref());
        let fps_refs: Vec<&str> = fps_opts.iter().map(String::as_str).collect();
        let fps_dd = DropDown::from_strings(&fps_refs);
        fps_dd.set_selected(fps_idx);
        add_row(4, "Refresh Rate (Hz)", fps_dd.upcast_ref());

        let bitrate_spin = SpinButton::with_range(0.0, 60000.0, 1000.0);
        bitrate_spin.set_value(initial.bitrate_kbps.unwrap_or(0) as f64);
        bitrate_spin.set_tooltip_text(Some("0 = use profile default (12000 / 16000 / 24000 kbps)"));
        add_row(5, "Bitrate kbps (0 = auto)", bitrate_spin.upcast_ref());

        root.append(&grid);
        root.append(&Separator::new(Orientation::Horizontal));

        // Independent Features
        let feat_title = Label::new(Some("Peripherals & Overlay"));
        feat_title.set_halign(Align::Start);
        feat_title.add_css_class("heading");
        root.append(&feat_title);

        let feat_grid = Grid::new();
        feat_grid.set_row_spacing(8);
        feat_grid.set_column_spacing(14);

        let add_switch = |row: i32, label_text: &str, active: bool| -> Switch {
            let lbl = Label::new(Some(label_text));
            lbl.set_halign(Align::Start);
            lbl.set_hexpand(true);
            let sw = Switch::new();
            sw.set_active(active);
            sw.set_halign(Align::End);
            feat_grid.attach(&lbl, 0, row, 1, 1);
            feat_grid.attach(&sw, 1, row, 1, 1);
            sw
        };

        let audio_sw = add_switch(0, "USB Audio (USBCD Tablet Speakers)", initial.audio);
        let touch_sw = add_switch(1, "Multi-Touch (Auto-bound to Virtual-USBCD)", initial.touch);
        let stylus_sw = add_switch(2, "Stylus / Pen (Pressure & Tilt)", initial.stylus);
        let stats_sw = add_switch(3, "Tablet Latency Stats Overlay", initial.stats);

        root.append(&feat_grid);

        // Footer bar
        let footer = GtkBox::new(Orientation::Horizontal, 10);
        footer.set_valign(Align::End);
        footer.set_vexpand(true);

        let info_hint = Label::new(Some("Settings auto-save. Closing or minimizing keeps the app in the system tray."));
        info_hint.set_halign(Align::Start);
        info_hint.set_hexpand(true);
        info_hint.set_wrap(true);
        info_hint.add_css_class("dim-label");

        let quit_btn = Button::with_label("Quit");
        quit_btn.add_css_class("destructive-action");

        footer.append(&info_hint);
        footer.append(&quit_btn);
        root.append(&footer);

        window.set_child(Some(&root));

        let collect_cfg = {
            let cfg_cell = cfg_cell.clone();
            let res_opts = res_opts.clone();
            let fps_opts = fps_opts.clone();
            let encoder_dd = encoder_dd.clone();
            let codec_dd = codec_dd.clone();
            let quality_dd = quality_dd.clone();
            let res_dd = res_dd.clone();
            let fps_dd = fps_dd.clone();
            let bitrate_spin = bitrate_spin.clone();
            let audio_sw = audio_sw.clone();
            let touch_sw = touch_sw.clone();
            let stylus_sw = stylus_sw.clone();
            let stats_sw = stats_sw.clone();
            move || -> SessionConfig {
                let mut cfg = cfg_cell.borrow().clone();
                let enc_val = encoders
                    .get(encoder_dd.selected() as usize)
                    .copied()
                    .unwrap_or("auto");
                cfg.encoder = enc_val.parse().unwrap_or(EncoderPref::Auto);
                let codec_val = codecs
                    .get(codec_dd.selected() as usize)
                    .copied()
                    .unwrap_or("auto");
                cfg.codec = codec_val.parse().unwrap_or(CodecPref::Auto);
                let qual_val = qualities
                    .get(quality_dd.selected() as usize)
                    .copied()
                    .unwrap_or("low-latency");
                cfg.quality = qual_val.parse().unwrap_or(QualityProfile::LowLatency);

                let r_idx = res_dd.selected() as usize;
                cfg.resolution = if r_idx == 0 {
                    None
                } else {
                    res_opts.get(r_idx).cloned()
                };

                let f_idx = fps_dd.selected() as usize;
                cfg.fps = if f_idx == 0 {
                    None
                } else {
                    fps_opts.get(f_idx).and_then(|s| s.parse::<u32>().ok())
                };

                let br = bitrate_spin.value().round() as u32;
                cfg.bitrate_kbps = if br == 0 {
                    None
                } else {
                    Some(br.clamp(2_000, 60_000))
                };

                cfg.audio = audio_sw.is_active();
                cfg.touch = touch_sw.is_active();
                cfg.stylus = stylus_sw.is_active();
                cfg.stats = stats_sw.is_active();
                *cfg_cell.borrow_mut() = cfg.clone();
                cfg
            }
        };

        let sync_tray = {
            let tray_handle = tray_handle.clone();
            move || {
                if let Some(ref h) = *tray_handle {
                    h.update(|_| {});
                }
            }
        };

        let sync_controls_sensitivity = {
            let runner = runner.clone();
            let toggle_btn = toggle_btn.clone();
            let encoder_dd = encoder_dd.clone();
            let codec_dd = codec_dd.clone();
            let quality_dd = quality_dd.clone();
            let res_dd = res_dd.clone();
            let fps_dd = fps_dd.clone();
            let bitrate_spin = bitrate_spin.clone();
            let audio_sw = audio_sw.clone();
            let touch_sw = touch_sw.clone();
            let stylus_sw = stylus_sw.clone();
            let stats_sw = stats_sw.clone();
            move || {
                let active = runner.borrow().is_running();
                if active {
                    toggle_btn.set_label("Stop Stream");
                    toggle_btn.remove_css_class("suggested-action");
                    toggle_btn.add_css_class("destructive-action");
                } else {
                    toggle_btn.set_label("Start Stream");
                    toggle_btn.remove_css_class("destructive-action");
                    toggle_btn.add_css_class("suggested-action");
                }
                let editable = !active;
                encoder_dd.set_sensitive(editable);
                codec_dd.set_sensitive(editable);
                quality_dd.set_sensitive(editable);
                res_dd.set_sensitive(editable);
                fps_dd.set_sensitive(editable);
                bitrate_spin.set_sensitive(editable);
                audio_sw.set_sensitive(editable);
                touch_sw.set_sensitive(editable);
                stylus_sw.set_sensitive(editable);
                stats_sw.set_sensitive(editable);
            }
        };

        let toggle_session: Rc<dyn Fn()> = Rc::new({
            let runner = runner.clone();
            let collect_cfg = collect_cfg.clone();
            let path_cell = path_cell.clone();
            let info_hint = info_hint.clone();
            let sync_controls_sensitivity = sync_controls_sensitivity.clone();
            let sync_tray = sync_tray.clone();
            move || {
                let running = runner.borrow().is_running();
                if running {
                    runner.borrow_mut().stop();
                } else {
                    let cfg = collect_cfg();
                    if let Err(e) = cfg.save_to(&path_cell) {
                        info_hint.set_text(&format!("Config save warning: {e}"));
                    }
                    runner.borrow_mut().start(cfg);
                }
                sync_controls_sensitivity();
                sync_tray();
            }
        });

        let hide_to_tray: Rc<dyn Fn()> = Rc::new({
            let window = window.clone();
            let win_visible = win_visible.clone();
            let sync_tray = sync_tray.clone();
            move || {
                win_visible.store(false, Ordering::Relaxed);
                window.set_visible(false);
                sync_tray();
            }
        });

        let toggle_window: Rc<dyn Fn()> = Rc::new({
            let window = window.clone();
            let win_visible = win_visible.clone();
            let sync_tray = sync_tray.clone();
            move || {
                let currently_visible = window.is_visible();
                if currently_visible {
                    win_visible.store(false, Ordering::Relaxed);
                    window.set_visible(false);
                } else {
                    win_visible.store(true, Ordering::Relaxed);
                    window.set_visible(true);
                    window.present();
                }
                sync_tray();
            }
        });

        let quit_app: Rc<dyn Fn()> = Rc::new({
            let app = app.clone();
            let runner = runner.clone();
            let tray_handle = tray_handle.clone();
            move || {
                runner.borrow_mut().stop();
                if let Some(ref h) = *tray_handle {
                    h.shutdown();
                }
                app.quit();
            }
        });

        let auto_save: Rc<dyn Fn()> = Rc::new({
            let collect_cfg = collect_cfg.clone();
            let path_cell = path_cell.clone();
            let info_hint = info_hint.clone();
            move || {
                let cfg = collect_cfg();
                if let Err(e) = cfg.save_to(&path_cell) {
                    info_hint.set_text(&format!("Failed to save config: {e}"));
                }
            }
        });

        for dd in [&encoder_dd, &codec_dd, &quality_dd, &res_dd, &fps_dd] {
            let auto_save = auto_save.clone();
            dd.connect_selected_notify(move |_| auto_save());
        }
        bitrate_spin.connect_value_changed({
            let auto_save = auto_save.clone();
            move |_| auto_save()
        });
        for sw in [&audio_sw, &touch_sw, &stylus_sw, &stats_sw] {
            let auto_save = auto_save.clone();
            sw.connect_active_notify(move |_| auto_save());
        }

        toggle_btn.connect_clicked({
            let toggle_session = toggle_session.clone();
            move |_| toggle_session()
        });

        tray_btn.connect_clicked({
            let hide_to_tray = hide_to_tray.clone();
            move |_| hide_to_tray()
        });

        quit_btn.connect_clicked({
            let quit_app = quit_app.clone();
            move |_| quit_app()
        });

        // Closing the window hides it to the system tray instead of stopping the stream
        window.connect_close_request({
            let hide_to_tray = hide_to_tray.clone();
            move |_| {
                hide_to_tray();
                glib::Propagation::Stop
            }
        });

        // Clicking the OS window minimize button also hides the window to the system tray
        window.connect_realize({
            let hide_to_tray = hide_to_tray.clone();
            let win_visible = win_visible.clone();
            move |win| {
                if let Some(surface) = win.surface() {
                    if let Ok(toplevel) = surface.downcast::<gdk::Toplevel>() {
                        let hide_to_tray = hide_to_tray.clone();
                        let win_visible = win_visible.clone();
                        toplevel.connect_state_notify(move |tl| {
                            if win_visible.load(Ordering::Relaxed)
                                && tl.state().contains(gdk::ToplevelState::MINIMIZED)
                            {
                                hide_to_tray();
                            }
                        });
                    }
                }
            }
        });

        // Poll tray actions & live stats on the GTK main loop
        glib::timeout_add_local(Duration::from_millis(250), {
            let status_label = status_label.clone();
            let stats_label = stats_label.clone();
            let toggle_window = toggle_window.clone();
            let toggle_session = toggle_session.clone();
            let quit_app = quit_app.clone();
            move || {
                while let Ok(cmd) = tray_rx.try_recv() {
                    match cmd {
                        TrayCmd::ToggleWindow => toggle_window(),
                        TrayCmd::ToggleSession => toggle_session(),
                        TrayCmd::Quit => {
                            quit_app();
                            return glib::ControlFlow::Break;
                        }
                    }
                }
                status_label.set_text(&session::current_status());
                let fps = LAST_FPS_X10.load(Ordering::Relaxed) as f64 / 10.0;
                let mbps = LAST_MBPS_X10.load(Ordering::Relaxed) as f64 / 10.0;
                let rtt = LAST_RTT_US.load(Ordering::Relaxed) as f64 / 1000.0;
                stats_label.set_text(&format!("{fps:.1} fps  |  {mbps:.1} Mbps  |  RTT {rtt:.1} ms"));
                glib::ControlFlow::Continue
            }
        });

        window.present();
    });

    app.run_with_args::<&str>(&[]);
    Ok(())
}
