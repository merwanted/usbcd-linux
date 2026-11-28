use anyhow::{Context, Result};
use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, EventType, InputEvent, KeyCode, PropType,
    SynchronizationCode, UinputAbsSetup,
};
use log::{debug, error, info};

pub struct InputManager {
    pen_device: VirtualDevice,
    touch_device: VirtualDevice,
    active_touches: [bool; 10],
}

impl InputManager {
    pub fn new() -> Result<Self> {
        info!("Initializing Linux uinput Pen and Touch devices...");

        // 1. Tablet Stylus / Pen Device (Digitizer)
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

        let pen_device = VirtualDevice::builder()
            .context("uinput VirtualDevice builder")?
            .name("USBCD Tablet Pen")
            .with_keys(&pen_keys)?
            .with_absolute_axis(&abs_x)?
            .with_absolute_axis(&abs_y)?
            .with_absolute_axis(&abs_p)?
            .with_absolute_axis(&abs_tx)?
            .with_absolute_axis(&abs_ty)?
            .with_properties(&pen_props)?
            .build()
            .context("Failed to build USBCD Tablet Pen device")?;

        // 2. Multi-Touch Screen Device
        let mut touch_keys = AttributeSet::<KeyCode>::new();
        touch_keys.insert(KeyCode::BTN_TOUCH);

        let mt_slot = UinputAbsSetup::new(AbsoluteAxisCode::ABS_MT_SLOT, AbsInfo::new(0, 0, 9, 0, 0, 0));
        let mt_tracking = UinputAbsSetup::new(AbsoluteAxisCode::ABS_MT_TRACKING_ID, AbsInfo::new(-1, -1, 65535, 0, 0, 0));
        let mt_x = UinputAbsSetup::new(AbsoluteAxisCode::ABS_MT_POSITION_X, AbsInfo::new(0, 0, 65535, 0, 0, 100));
        let mt_y = UinputAbsSetup::new(AbsoluteAxisCode::ABS_MT_POSITION_Y, AbsInfo::new(0, 0, 65535, 0, 0, 100));

        let mut touch_props = AttributeSet::<PropType>::new();
        touch_props.insert(PropType::DIRECT);

        let touch_device = VirtualDevice::builder()
            .context("uinput VirtualDevice builder")?
            .name("USBCD Tablet Touchscreen")
            .with_keys(&touch_keys)?
            .with_absolute_axis(&mt_slot)?
            .with_absolute_axis(&mt_tracking)?
            .with_absolute_axis(&mt_x)?
            .with_absolute_axis(&mt_y)?
            .with_properties(&touch_props)?
            .build()
            .context("Failed to build USBCD Tablet Touchscreen device")?;

        info!("Virtual input devices successfully created!");

        Ok(Self {
            pen_device,
            touch_device,
            active_touches: [false; 10],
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

        let mut evs = Vec::with_capacity(10);

        if in_range {
            if eraser {
                evs.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOOL_RUBBER.0, 1));
                evs.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOOL_PEN.0, 0));
            } else {
                evs.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOOL_PEN.0, 1));
                evs.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOOL_RUBBER.0, 0));
            }

            evs.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_X.0, x));
            evs.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_Y.0, y));
            evs.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_PRESSURE.0, pressure));
            evs.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_TILT_X.0, tilt_x));
            evs.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_TILT_Y.0, tilt_y));

            evs.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOUCH.0, if contact { 1 } else { 0 }));
            evs.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_STYLUS.0, if barrel { 1 } else { 0 }));
        } else {
            evs.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOUCH.0, 0));
            evs.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOOL_PEN.0, 0));
            evs.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOOL_RUBBER.0, 0));
            evs.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_STYLUS.0, 0));
            evs.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_PRESSURE.0, 0));
        }

        evs.push(InputEvent::new(EventType::SYNCHRONIZATION.0, SynchronizationCode::SYN_REPORT.0, 0));

        if let Err(e) = self.pen_device.emit(&evs) {
            error!("Failed to emit pen events: {e}");
        }
    }

    /// Touch packet: [count: u8] + per finger: [id: u8][flags: u8][x: u16 be][y: u16 be]
    /// flags: 1 = contact (down), 2 = canceled
    fn handle_touch(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let count = data[0] as usize;
        let mut idx = 1;
        let mut evs = Vec::with_capacity(count * 6 + 2);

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
                evs.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_MT_SLOT.0, id as i32));
                if down {
                    if !self.active_touches[id] {
                        evs.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_MT_TRACKING_ID.0, id as i32 + 100));
                        self.active_touches[id] = true;
                    }
                    evs.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_MT_POSITION_X.0, x));
                    evs.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_MT_POSITION_Y.0, y));
                } else if self.active_touches[id] {
                    evs.push(InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_MT_TRACKING_ID.0, -1));
                    self.active_touches[id] = false;
                }
            }
        }

        let any_active = self.active_touches.iter().any(|&v| v);
        evs.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOUCH.0, if any_active { 1 } else { 0 }));
        evs.push(InputEvent::new(EventType::SYNCHRONIZATION.0, SynchronizationCode::SYN_REPORT.0, 0));

        if let Err(e) = self.touch_device.emit(&evs) {
            error!("Failed to emit touch events: {e}");
        }
    }
}
