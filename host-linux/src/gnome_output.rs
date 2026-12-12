use crate::display::DisplayBackend;
use anyhow::{Context, Result};
use log::info;
use std::collections::HashMap;
use zbus::blocking::Connection;
use zbus::proxy;
use zbus::zvariant::{OwnedObjectPath, Value};

#[proxy(
    default_service = "org.gnome.Mutter.ScreenCast",
    interface = "org.gnome.Mutter.ScreenCast",
    default_path = "/org/gnome/Mutter/ScreenCast"
)]
trait MutterScreenCast {
    fn create_session(&self, properties: HashMap<&str, Value<'_>>) -> zbus::Result<OwnedObjectPath>;
}

#[proxy(
    default_service = "org.gnome.Mutter.ScreenCast",
    interface = "org.gnome.Mutter.ScreenCast.Session"
)]
trait MutterScreenCastSession {
    fn start(&self) -> zbus::Result<()>;
    fn stop(&self) -> zbus::Result<()>;
    fn record_virtual(&self, properties: HashMap<&str, Value<'_>>) -> zbus::Result<OwnedObjectPath>;
}

#[proxy(
    default_service = "org.gnome.Mutter.ScreenCast",
    interface = "org.gnome.Mutter.ScreenCast.Stream"
)]
trait MutterScreenCastStream {
    #[zbus(signal)]
    fn pipe_wire_stream_added(&self, node_id: u32) -> zbus::Result<()>;
}

pub struct GnomeBackend {
    conn: Connection,
    session_path: OwnedObjectPath,
    node_id: u32,
    name: String,
}

impl GnomeBackend {
    pub fn create(width: u32, height: u32, refresh: f32) -> Result<Self> {
        info!("Creating GNOME/Mutter virtual output via ScreenCast D-Bus ({width}x{height} @ {refresh:.1}Hz)...");
        let conn = Connection::session()
            .context("Failed to connect to D-Bus session bus for GNOME ScreenCast")?;

        let screencast = MutterScreenCastProxyBlocking::new(&conn)
            .context("Failed to create Mutter ScreenCast proxy")?;
        let session_path = screencast
            .create_session(HashMap::new())
            .context("org.gnome.Mutter.ScreenCast.CreateSession failed (is GNOME Wayland running?)")?;

        let session = MutterScreenCastSessionProxyBlocking::builder(&conn)
            .path(session_path.clone())?
            .build()?;

        let mut props = HashMap::new();
        props.insert("cursor-mode", Value::U32(1)); // Embedded cursor

        let stream_path = session
            .record_virtual(props)
            .context("org.gnome.Mutter.ScreenCast.Session.RecordVirtual failed")?;

        let stream = MutterScreenCastStreamProxyBlocking::builder(&conn)
            .path(stream_path)?
            .build()?;
        let mut signals = stream
            .receive_pipe_wire_stream_added()
            .context("Failed to subscribe to Mutter PipeWireStreamAdded signal")?;

        session
            .start()
            .context("org.gnome.Mutter.ScreenCast.Session.Start failed")?;

        let sig = signals
            .next()
            .context("Mutter ScreenCast ended before emitting PipeWireStreamAdded")?;
        let args = sig
            .args()
            .context("Failed to decode Mutter PipeWireStreamAdded signal")?;
        let node_id = *args.node_id();
        info!("GNOME virtual display ready (PipeWire node {node_id})");

        Ok(Self {
            conn,
            session_path,
            node_id,
            name: "GNOME-Virtual-USBCD".to_string(),
        })
    }
}

impl DisplayBackend for GnomeBackend {
    fn name(&self) -> &str {
        &self.name
    }

    fn pipewire_serial(&self) -> Result<u32> {
        crate::kwin_output::node_serial(self.node_id)
    }
}

impl Drop for GnomeBackend {
    fn drop(&mut self) {
        info!("Stopping GNOME/Mutter virtual display...");
        if let Ok(builder) = MutterScreenCastSessionProxyBlocking::builder(&self.conn)
            .path(self.session_path.clone())
        {
            if let Ok(session) = builder.build() {
                let _ = session.stop();
            }
        }
    }
}
