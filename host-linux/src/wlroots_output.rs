use crate::display::DisplayBackend;
use anyhow::{bail, Context, Result};
use log::{info, warn};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::sleep;
use std::time::Duration;
use zbus::blocking::Connection;
use zbus::proxy;
use zbus::zvariant::{Array, ObjectPath, OwnedObjectPath, OwnedValue, Structure, Value};

static TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_token(prefix: &str) -> String {
    let seq = TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}_{}_{}", std::process::id(), seq)
}

#[proxy(
    default_service = "org.freedesktop.portal.Desktop",
    interface = "org.freedesktop.portal.ScreenCast",
    default_path = "/org/freedesktop/portal/desktop"
)]
trait PortalScreenCast {
    fn create_session(&self, options: HashMap<&str, Value<'_>>) -> zbus::Result<OwnedObjectPath>;
    fn select_sources(
        &self,
        session_handle: ObjectPath<'_>,
        options: HashMap<&str, Value<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;
    fn start(
        &self,
        session_handle: ObjectPath<'_>,
        parent_window: &str,
        options: HashMap<&str, Value<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;
}

#[proxy(
    default_service = "org.freedesktop.portal.Desktop",
    interface = "org.freedesktop.portal.Request"
)]
trait PortalRequest {
    #[zbus(signal)]
    fn response(&self, response: u32, results: HashMap<String, OwnedValue>) -> zbus::Result<()>;
}

#[proxy(
    default_service = "org.freedesktop.portal.Desktop",
    interface = "org.freedesktop.portal.Session"
)]
trait PortalSession {
    fn close(&self) -> zbus::Result<()>;
}

pub struct XdgPortalScreenCast {
    conn: Connection,
    session_handle: OwnedObjectPath,
    node_id: u32,
}

impl XdgPortalScreenCast {
    pub fn start(output_hint: &str) -> Result<Self> {
        info!("Opening xdg-desktop-portal ScreenCast stream for {output_hint}...");
        let conn = Connection::session()
            .context("Failed to connect to D-Bus session bus for xdg-desktop-portal")?;
        let unique = conn
            .unique_name()
            .context("D-Bus connection missing unique name")?
            .to_string();
        let sender = unique.trim_start_matches(':').replace('.', "_");

        let portal = PortalScreenCastProxyBlocking::new(&conn)
            .context("Failed to create org.freedesktop.portal.ScreenCast proxy")?;

        // 1. CreateSession
        let req_tok = next_token("usbcd_req");
        let sess_tok = next_token("usbcd_sess");
        let req_path = format!("/org/freedesktop/portal/desktop/request/{sender}/{req_tok}");
        let req_proxy = PortalRequestProxyBlocking::builder(&conn)
            .path(req_path.as_str())?
            .build()?;
        let mut resp_iter = req_proxy.receive_response()?;

        let mut opts = HashMap::new();
        opts.insert("handle_token", Value::from(req_tok));
        opts.insert("session_handle_token", Value::from(sess_tok));
        let _ = portal
            .create_session(opts)
            .context("Portal ScreenCast.CreateSession failed")?;

        let msg = resp_iter
            .next()
            .context("Portal CreateSession ended without Response")?;
        let args = msg.args()?;
        if *args.response() != 0 {
            bail!("Portal CreateSession rejected (code {})", args.response());
        }
        let session_val = args
            .results()
            .get("session_handle")
            .context("Portal CreateSession missing session_handle")?;
        let session_str = String::try_from(session_val.try_clone()?)
            .context("Invalid session_handle type from portal")?;
        let session_handle = OwnedObjectPath::try_from(session_str)
            .context("Invalid session_handle ObjectPath from portal")?;

        // 2. SelectSources (MONITOR = 1, EMBEDDED cursor = 2)
        let req_tok2 = next_token("usbcd_req");
        let req_path2 = format!("/org/freedesktop/portal/desktop/request/{sender}/{req_tok2}");
        let req_proxy2 = PortalRequestProxyBlocking::builder(&conn)
            .path(req_path2.as_str())?
            .build()?;
        let mut resp_iter2 = req_proxy2.receive_response()?;

        let mut sel_opts = HashMap::new();
        sel_opts.insert("handle_token", Value::from(req_tok2));
        sel_opts.insert("types", Value::U32(1));
        sel_opts.insert("multiple", Value::Bool(false));
        sel_opts.insert("cursor_mode", Value::U32(2));
        let _ = portal
            .select_sources(session_handle.as_ref(), sel_opts)
            .context("Portal ScreenCast.SelectSources failed")?;

        let msg2 = resp_iter2
            .next()
            .context("Portal SelectSources ended without Response")?;
        let args2 = msg2.args()?;
        if *args2.response() != 0 {
            bail!("Portal SelectSources rejected (code {})", args2.response());
        }

        // 3. Start (may open compositor picker if not auto-selected)
        let req_tok3 = next_token("usbcd_req");
        let req_path3 = format!("/org/freedesktop/portal/desktop/request/{sender}/{req_tok3}");
        let req_proxy3 = PortalRequestProxyBlocking::builder(&conn)
            .path(req_path3.as_str())?
            .build()?;
        let mut resp_iter3 = req_proxy3.receive_response()?;

        let mut start_opts = HashMap::new();
        start_opts.insert("handle_token", Value::from(req_tok3));
        let _ = portal
            .start(session_handle.as_ref(), "", start_opts)
            .context("Portal ScreenCast.Start failed")?;

        let msg3 = resp_iter3
            .next()
            .context("Portal Start ended without Response")?;
        let args3 = msg3.args()?;
        if *args3.response() != 0 {
            bail!(
                "Portal ScreenCast canceled or denied (code {})",
                args3.response()
            );
        }

        let streams_val = args3
            .results()
            .get("streams")
            .context("Portal ScreenCast response missing 'streams'")?;
        let streams = Array::try_from(streams_val.try_clone()?)
            .context("Invalid 'streams' array in portal response")?;
        let first_elem = streams
            .iter()
            .next()
            .context("Portal returned empty streams list")?;
        let first_struct = Structure::try_from(first_elem.try_clone()?)
            .context("Invalid stream tuple in portal response")?;
        let node_id = u32::try_from(&first_struct.fields()[0])
            .context("Invalid PipeWire node_id in portal stream tuple")?;

        info!("xdg-desktop-portal ScreenCast ready (PipeWire node {node_id})");
        Ok(Self {
            conn,
            session_handle,
            node_id,
        })
    }
}

impl Drop for XdgPortalScreenCast {
    fn drop(&mut self) {
        if let Ok(builder) = PortalSessionProxyBlocking::builder(&self.conn)
            .path(self.session_handle.clone())
        {
            if let Ok(sess) = builder.build() {
                let _ = sess.close();
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct HyprMonitor {
    name: String,
}

fn hypr_monitor_names() -> Result<Vec<String>> {
    let out = Command::new("hyprctl")
        .args(["monitors", "-j"])
        .output()
        .context("Failed to execute hyprctl monitors -j")?;
    if !out.status.success() {
        bail!(
            "hyprctl monitors -j failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let list: Vec<HyprMonitor> =
        serde_json::from_slice(&out.stdout).context("Failed to parse hyprctl monitors JSON")?;
    Ok(list.into_iter().map(|m| m.name).collect())
}

pub struct HyprlandBackend {
    name: String,
    portal: XdgPortalScreenCast,
}

impl HyprlandBackend {
    pub fn create(width: u32, height: u32, refresh: f32) -> Result<Self> {
        let hz = refresh.round() as u32;
        info!("Creating Hyprland headless virtual output ({width}x{height} @ {hz}Hz)...");
        let before: HashSet<String> = hypr_monitor_names()?.into_iter().collect();

        let create_out = Command::new("hyprctl")
            .args(["output", "create", "headless"])
            .output()
            .context("Failed to run hyprctl output create headless")?;
        if !create_out.status.success() {
            bail!(
                "hyprctl output create headless failed: {}",
                String::from_utf8_lossy(&create_out.stderr)
            );
        }

        let mut created_name: Option<String> = None;
        for _ in 0..30 {
            if let Ok(now) = hypr_monitor_names() {
                if let Some(found) = now
                    .into_iter()
                    .find(|n| !before.contains(n) && n.starts_with("HEADLESS-"))
                {
                    created_name = Some(found);
                    break;
                }
            }
            sleep(Duration::from_millis(100));
        }

        let name = created_name.context("Hyprland headless output did not appear in hyprctl")?;
        let rule = format!("{name},{width}x{height}@{hz},auto,1");
        let kw_out = Command::new("hyprctl")
            .args(["keyword", "monitor", &rule])
            .output()
            .context("Failed to configure Hyprland monitor mode")?;
        if !kw_out.status.success() {
            warn!(
                "hyprctl keyword monitor warning: {}",
                String::from_utf8_lossy(&kw_out.stderr)
            );
        } else {
            info!("Hyprland virtual output {name} configured ({rule})");
        }

        let portal = XdgPortalScreenCast::start(&name)?;
        Ok(Self { name, portal })
    }
}

impl DisplayBackend for HyprlandBackend {
    fn name(&self) -> &str {
        &self.name
    }

    fn pipewire_serial(&self) -> Result<u32> {
        crate::kwin_output::node_serial(self.portal.node_id)
    }
}

impl Drop for HyprlandBackend {
    fn drop(&mut self) {
        info!("Removing Hyprland headless output {}...", self.name);
        let _ = Command::new("hyprctl")
            .args(["output", "remove", &self.name])
            .output();
    }
}

#[derive(Debug, Deserialize)]
struct SwayRect {
    x: i32,
    #[allow(dead_code)]
    y: i32,
    width: i32,
    #[allow(dead_code)]
    height: i32,
}

#[derive(Debug, Deserialize)]
struct SwayOutput {
    name: String,
    active: Option<bool>,
    rect: Option<SwayRect>,
}

fn sway_outputs() -> Result<Vec<SwayOutput>> {
    let out = Command::new("swaymsg")
        .args(["-t", "get_outputs"])
        .output()
        .context("Failed to execute swaymsg -t get_outputs")?;
    if !out.status.success() {
        bail!(
            "swaymsg -t get_outputs failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    serde_json::from_slice(&out.stdout).context("Failed to parse swaymsg outputs JSON")
}

pub struct SwayBackend {
    name: String,
    portal: XdgPortalScreenCast,
}

impl SwayBackend {
    pub fn create(width: u32, height: u32, refresh: f32) -> Result<Self> {
        let hz = refresh.round() as u32;
        info!("Creating Sway headless virtual output ({width}x{height} @ {hz}Hz)...");
        let before = sway_outputs()?;
        let before_names: HashSet<String> = before.iter().map(|o| o.name.clone()).collect();
        let right_edge = before
            .iter()
            .filter(|o| o.active.unwrap_or(true))
            .filter_map(|o| o.rect.as_ref().map(|r| r.x + r.width))
            .max()
            .unwrap_or(0);

        let create_out = Command::new("swaymsg")
            .arg("create_output")
            .output()
            .context("Failed to run swaymsg create_output")?;
        if !create_out.status.success() {
            bail!(
                "swaymsg create_output failed: {}",
                String::from_utf8_lossy(&create_out.stderr)
            );
        }

        let mut created_name: Option<String> = None;
        for _ in 0..30 {
            if let Ok(now) = sway_outputs() {
                if let Some(found) = now
                    .into_iter()
                    .find(|o| !before_names.contains(&o.name) && o.name.starts_with("HEADLESS-"))
                {
                    created_name = Some(found.name);
                    break;
                }
            }
            sleep(Duration::from_millis(100));
        }

        let name = created_name.context("Sway headless output did not appear in swaymsg")?;
        let res_arg = format!("{width}x{height}@{hz}Hz");
        let pos_x = right_edge.to_string();
        let cfg_out = Command::new("swaymsg")
            .args([
                "output",
                &name,
                "resolution",
                &res_arg,
                "position",
                &pos_x,
                "0",
            ])
            .output()
            .context("Failed to configure Sway output resolution/position")?;
        if !cfg_out.status.success() {
            warn!(
                "swaymsg output config warning: {}",
                String::from_utf8_lossy(&cfg_out.stderr)
            );
        } else {
            info!("Sway virtual output {name} positioned at x={right_edge}, mode {res_arg}");
        }

        let portal = XdgPortalScreenCast::start(&name)?;
        Ok(Self { name, portal })
    }
}

impl DisplayBackend for SwayBackend {
    fn name(&self) -> &str {
        &self.name
    }

    fn pipewire_serial(&self) -> Result<u32> {
        crate::kwin_output::node_serial(self.portal.node_id)
    }
}

impl Drop for SwayBackend {
    fn drop(&mut self) {
        info!("Removing Sway headless output {}...", self.name);
        let _ = Command::new("swaymsg")
            .args(["output", &self.name, "unplug"])
            .output();
    }
}
