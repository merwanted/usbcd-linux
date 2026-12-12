use anyhow::{Context, Result};
use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, EventType, InputEvent, KeyCode, PropType,
    UinputAbsSetup,
};
use log::{debug, error, info, warn};
use std::process::Command;
use std::thread;
use std::time::Duration;

pub struct InputManager {
    pen_device: Option<VirtualDevice>,
    touch_device: Option<VirtualDevice>,
    active_touches: [bool; 10],
    next_tracking_id: i32,
    ev_buf: Vec<InputEvent>,
}

fn spawn_kwin_output_binder(targets: Vec<&'static str>, output_name: String) {
    if targets.is_empty() {
        return;
    }
    let _ = thread::Builder::new()
        .name("kwin-input-bind".into())
        .spawn(move || {
            let mut remaining = targets;
            for attempt in 0..20 {
                if attempt > 0 {
                    thread::sleep(Duration::from_millis(100));
                }
                let Ok(tree) = Command::new("busctl")
                    .args(["--user", "tree", "--list", "org.kde.KWin"])
                    .output()
                else {
                    break;
                };
                if !tree.status.success() {
                    continue;
                }
                let tree_str = String::from_utf8_lossy(&tree.stdout);
                for raw_line in tree_str.lines() {
                    let path = raw_line.trim();
                    if !path.starts_with("/org/kde/KWin/InputDevice/") {
                        continue;
                    }
                    let Ok(prop) = Command::new("busctl")
                        .args([
                            "--user",
                            "get-property",
                            "org.kde.KWin",
                            path,
                            "org.kde.KWin.InputDevice",
                            "name",
                        ])
                        .output()
                    else {
                        continue;
                    };
                    if !prop.status.success() {
                        continue;
                    }
                    let val = String::from_utf8_lossy(&prop.stdout);
                    let Some(first_q) = val.find('"') else { continue; };
                    let Some(last_q) = val.rfind('"') else { continue; };
                    if last_q <= first_q {
                        continue;
                    }
                    let dev_name = &val[first_q + 1..last_q];
                    if let Some(pos) = remaining.iter().position(|&t| t == dev_name) {
                        if let Ok(set_out) = Command::new("busctl")
                            .args([
                                "--user",
                                "set-property",
                                "org.kde.KWin",
                                path,
                                "org.kde.KWin.InputDevice",
                                "outputName",
                                "s",
                                &output_name,
                            ])
                            .output()
                        {
                            if set_out.status.success() {
                                info!("Bound KWin input device \"{dev_name}\" ({path}) -> {output_name}");
                                remaining.remove(pos);
                                if remaining.is_empty() {
                                    return;
                                }
                            }
                        }
                    }
                }
            }
            if !remaining.is_empty() {
                warn!(
                    "Could not auto-bind KWin input device(s) {:?} to {output_name}; assign target screen manually in KDE System Settings if needed.",
                    remaining
                );
            }
        });
}

impl InputManager {
    pub fn new(enable_stylus: bool, enable_touch: bool, output_name: &str, is_kwin: bool) -> Result<Self> {
        info!(
            "Initializing Linux uinput input (stylus={}, touch={}, target={})...",
            enable_stylus, enable_touch, output_name
        );

        let mut bind_targets = Vec::new();

        let pen_device = if enable_stylus {
            let mut pen_keys = AttributeSet::<KeyCode>::new();
            pen_keys.insert(KeyCode::BTN_TOOL_PEN);
            pen_keys.insert(KeyCode::BTN_TOOL_RUBBER);
            pen_keys.insert(KeyCode::BTN_TOUCH);
            pen_keys.insert(KeyCode::BTN_STYLUS);
            pen_keys.insert(KeyCode::BTN_STYLUS2);

            let abs_x = UinputAbsSetup::new(AbsoluteAxisCode::ABS_X, AbsInfo::new(0, 0, 65535, 0, 0, 100));
            let abs_y = UinputAbsSetup::new(AbsoluteAxisCode::ABS_Y, AbsInfo::new(0, 0, 65535, 0, 0, 100));
            let abs_p = UinputAbsSetup::new(AbsoluteAxisCode::ABS_PRESSURE, AbsInfo::new(0, 0, 1024, 0, 0, 0));
            let abs_tx = UinputAbsSetup::new(AbsoluteAxisCode::ABS_TILT_X, AbsInfo::new(0, -90, 90, 0, 0, 0));
            let abs_ty = UinputAbsSetup::new(AbsoluteAxisCode::ABS_TILT_Y, AbsInfo::new(0, -90, 90, 0, 0, 0));

            let mut pen_props = AttributeSet::<PropType>::new();
            pen_props.insert(PropType::DIRECT);

            let dev = VirtualDevice::builder()
                .context("uinput VirtualDevice builder (check /dev/uinput access: sudo usermod -aG input $USER)")?
                .name("USBCD Tablet Pen")
                .with_keys(&pen_keys)?
                .with_absolute_axis(&abs_x)?
                .with_absolute_axis(&abs_y)?
                .with_absolute_axis(&abs_p)?
                .with_absolute_axis(&abs_tx)?
                .with_absolute_axis(&abs_ty)?
                .with_properties(&pen_props)?
                .build()
                .context("Failed to build USBCD Tablet Pen device (check /dev/uinput access: sudo usermod -aG input $USER)")?;
            bind_targets.push("USBCD Tablet Pen");
            Some(dev)
        } else {
            None
        };

        let touch_device = if enable_touch {
            let mut touch_keys = AttributeSet::<KeyCode>::new();
            touch_keys.insert(KeyCode::BTN_TOUCH);

            let mt_slot = UinputAbsSetup::new(AbsoluteAxisCode::ABS_MT_SLOT, AbsInfo::new(0, 0, 9, 0, 0, 0));
            let mt_tracking = UinputAbsSetup::new(AbsoluteAxisCode::ABS_MT_TRACKING_ID, AbsInfo::new(-1, -1, 65535, 0, 0, 0));
            let mt_x = UinputAbsSetup::new(AbsoluteAxisCode::ABS_MT_POSITION_X, AbsInfo::new(0, 0, 65535, 0, 0, 100));
            let mt_y = UinputAbsSetup::new(AbsoluteAxisCode::ABS_MT_POSITION_Y, AbsInfo::new(0, 0, 65535, 0, 0, 100));

            let mut touch_props = AttributeSet::<PropType>::new();
            touch_props.insert(PropType::DIRECT);

            let dev = VirtualDevice::builder()
                .context("uinput VirtualDevice builder (check /dev/uinput access: sudo usermod -aG input $USER)")?
                .name("USBCD Tablet Touchscreen")
                .with_keys(&touch_keys)?
                .with_absolute_axis(&mt_slot)?
                .with_absolute_axis(&mt_tracking)?
                .with_absolute_axis(&mt_x)?
                .with_absolute_axis(&mt_y)?
                .with_properties(&touch_props)?
                .build()
                .context("Failed to build USBCD Tablet Touchscreen device (check /dev/uinput access: sudo usermod -aG input $USER)")?;
            bind_targets.push("USBCD Tablet Touchscreen");
            Some(dev)
        } else {
            None
        };

        if is_kwin {
            spawn_kwin_output_binder(bind_targets, output_name.to_string());
        }
        info!("Virtual input device(s) ready!");

        Ok(Self {
            pen_device,
            touch_device,
            active_touches: [false; 10],
            next_tracking_id: 1,
            ev_buf: Vec::with_capacity(64),
        })
    }

    /// Process T_INPUT packet
    pub fn handle_packet(&mut self, payload: &[u8]) {
        if payload.is_empty() {
            return;
        }

        match payload[0] {
            1 => self.handle_pen(&payload[1..]),
            2 => self.handle_touch(&payload[1..]),
            other => debug!("Unknown input kind: {other}"),
        }
    }

    /// Pen packet: [flags: u8][x: u16 be][y: u16 be][pressure: u16 be][tilt_x: i8][tilt_y: i8]
    /// flags: 1 = in_range, 2 = contact, 4 = barrel (side button), 8 = eraser
    fn handle_pen(&mut self, data: &[u8]) {
        let Some(ref mut pen_device) = self.pen_device else {
            return;
        };
        if data.len() < 9 {
            return;
        }
        let flags = data[0];
        let in_range = (flags & 1) != 0;
        let contact = (flags & 2) != 0;
        let barrel = (flags & 4) != 0;
        let eraser = (flags & 8) != 0;

        let x = u16::from_be_bytes([data[1], data[2]]) as i32;
        let y = u16::from_be_bytes([data[3], data[4]]) as i32;
        let pressure = u16::from_be_bytes([data[5], data[6]]) as i32;
        let tilt_x = data[7] as i8 as i32;
        let tilt_y = data[8] as i8 as i32;

        self.ev_buf.clear();

        if in_range {
            if eraser {
                self.ev_buf.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOOL_RUBBER.0, 1));
                self.ev_buf.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOOL_PEN.0, 0));
            } else {
                self.ev_buf.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOOL_PEN.0, 1));
                self.ev_buf.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOOL_RUBBER.0, 0));
            }

            self.ev_buf.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_X.0, x));
            self.ev_buf.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_Y.0, y));
            self.ev_buf.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_PRESSURE.0, pressure));
            self.ev_buf.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_TILT_X.0, tilt_x));
            self.ev_buf.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_TILT_Y.0, tilt_y));

            self.ev_buf.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOUCH.0, if contact { 1 } else { 0 }));
            self.ev_buf.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_STYLUS.0, if barrel { 1 } else { 0 }));
        } else {
            self.ev_buf.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOUCH.0, 0));
            self.ev_buf.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOOL_PEN.0, 0));
            self.ev_buf.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOOL_RUBBER.0, 0));
            self.ev_buf.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_STYLUS.0, 0));
            self.ev_buf.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_PRESSURE.0, 0));
        }

        // VirtualDevice::emit automatically appends SYN_REPORT.
        if let Err(e) = pen_device.emit(&self.ev_buf) {
            error!("Failed to emit pen events: {e}");
        }
    }

    /// Touch packet: [count: u8] + per finger: [id: u8][flags: u8][x: u16 be][y: u16 be]
    /// flags: 1 = contact (down), 2 = canceled
    fn handle_touch(&mut self, data: &[u8]) {
        let Some(ref mut touch_device) = self.touch_device else {
            return;
        };
        if data.is_empty() {
            return;
        }
        let count = data[0] as usize;
        let mut idx = 1;
        self.ev_buf.clear();

        for _ in 0..count {
            if idx + 6 > data.len() {
                break;
            }
            let id = data[idx] as usize;
            let flags = data[idx + 1];
            let down = (flags & 1) != 0;
            let x = u16::from_be_bytes([data[idx + 2], data[idx + 3]]) as i32;
            let y = u16::from_be_bytes([data[idx + 4], data[idx + 5]]) as i32;
            idx += 6;

            if id < 10 {
                self.ev_buf.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_MT_SLOT.0, id as i32));
                if down {
                    if !self.active_touches[id] {
                        let tid = self.next_tracking_id;
                        self.next_tracking_id = if tid >= 65000 { 1 } else { tid + 1 };
                        self.ev_buf.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_MT_TRACKING_ID.0, tid));
                        self.active_touches[id] = true;
                    }
                    self.ev_buf.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_MT_POSITION_X.0, x));
                    self.ev_buf.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_MT_POSITION_Y.0, y));
                } else if self.active_touches[id] {
                    self.ev_buf.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_MT_TRACKING_ID.0, -1));
                    self.active_touches[id] = false;
                }
            }
        }

        let any_active = self.active_touches.iter().any(|&v| v);
        self.ev_buf.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOUCH.0, if any_active { 1 } else { 0 }));

        // VirtualDevice::emit automatically appends SYN_REPORT.
        if let Err(e) = touch_device.emit(&self.ev_buf) {
            error!("Failed to emit touch events: {e}");
        }
    }
}
