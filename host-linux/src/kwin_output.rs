use crate::kwin_protocol::screencast::v1::client::{

    zkde_screencast_stream_unstable_v1::{self, ZkdeScreencastStreamUnstableV1},
    zkde_screencast_unstable_v1::{self as screencast, Pointer, ZkdeScreencastUnstableV1},
};
use anyhow::{bail, Context, Result};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::Duration;
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, QueueHandle};

/// KWin only exposes zkde_screencast_unstable_v1 to apps whose desktop file
/// lists it. Write that entry once so a fresh install does not need a manual step.
fn ensure_kwin_permission() -> Result<()> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share")))
        .context("neither XDG_DATA_HOME nor HOME is set")?;
    let dir = data_home.join("applications");
    std::fs::create_dir_all(&dir).context("create user applications directory")?;
    let file = dir.join("usbcd-linux.desktop");
    let existing = std::fs::read_to_string(&file).unwrap_or_default();
    if existing.contains("X-KDE-Wayland-Interfaces=zkde_screencast_unstable_v1") {
        return Ok(());
    }
    let exe = std::env::current_exe().context("resolve executable")?;
    let text = if existing.trim().is_empty() {
        format!(
            "[Desktop Entry]\nType=Application\nName=USBCD Linux\nExec={}\nNoDisplay=true\nX-KDE-Wayland-Interfaces=zkde_screencast_unstable_v1\n",
            exe.display()
        )
    } else {
        format!("{existing}\nX-KDE-Wayland-Interfaces=zkde_screencast_unstable_v1\n")
    };
    std::fs::write(&file, text).context("write KWin screencast permission file")?;
    log::info!("Registered KWin screencast permission at {}", file.display());
    // KWin caches desktop files; give it a moment before the helper connects.
    thread::sleep(Duration::from_secs(2));
    Ok(())
}

#[derive(Default)]
struct State {
    screencast: Option<ZkdeScreencastUnstableV1>,
    stream: Option<ZkdeScreencastStreamUnstableV1>,
    node_id: Option<u32>,
    failure: Option<String>,
}
impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(s: &mut Self, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, q: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, version } = e {
            if interface == "zkde_screencast_unstable_v1" {
                s.screencast = Some(r.bind(name, version.min(4), q, ()))
            }
        }
    }
}
impl Dispatch<screencast::ZkdeScreencastUnstableV1, ()> for State {
    fn event(_: &mut Self, _: &screencast::ZkdeScreencastUnstableV1, _: screencast::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<ZkdeScreencastStreamUnstableV1, ()> for State {
    fn event(s: &mut Self, _: &ZkdeScreencastStreamUnstableV1, e: zkde_screencast_stream_unstable_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            zkde_screencast_stream_unstable_v1::Event::Created { node } => s.node_id = Some(node),
            zkde_screencast_stream_unstable_v1::Event::Failed { error } => s.failure = Some(error),
            zkde_screencast_stream_unstable_v1::Event::Closed => s.failure = Some("KWin closed virtual output".into()),
        }
    }
}

pub fn run_helper(args: &[String]) -> Result<()> {
    ensure_kwin_permission()?;
    let name = args.get(2).context("virtual output name missing")?;
    let size = args.get(3).context("virtual output size missing")?;
    let (width, height) = size.split_once('x').context("size must be WIDTHxHEIGHT")?;
    let width: i32 = width.parse()?;
    let height: i32 = height.parse()?;
    let _refresh: i32 = args.get(4).context("refresh rate missing")?.parse()?;
    let conn = Connection::connect_to_env().context("connect to Wayland compositor")?;
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    let mut state = State::default();
    let _registry = conn.display().get_registry(&qh, ());
    queue.roundtrip(&mut state).context("registry roundtrip")?;
    let global = state.screencast.as_ref().context("KWin screencast protocol not available")?;
    let stream = global.stream_virtual_output(
        name.to_string(), width, height, 1.0, Pointer::Embedded as u32, &qh, (),
    );
    state.stream = Some(stream);
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    while state.node_id.is_none() && state.failure.is_none() && std::time::Instant::now() < deadline {
        queue.blocking_dispatch(&mut state).context("waiting for virtual-output creation")?;
    }
    if let Some(error) = state.failure.take() { bail!("KWin virtual output creation failed: {error}"); }
    let node = state.node_id.context("KWin did not return the virtual output PipeWire node")?;
    println!("{node}");
    use std::io::Write;
    std::io::stdout().flush()?;
    loop {
        queue.blocking_dispatch(&mut state).context("dispatch KWin output events")?;
        if let Some(error) = state.failure.take() { bail!("KWin virtual output stopped: {error}"); }
    }
}

pub struct KWinOutput { child: Child, pub node_id: u32 }
impl KWinOutput {
    pub fn create(name: &str, width: u32, height: u32, refresh: u32) -> Result<Self> {
        ensure_kwin_permission()?;
        let exe = std::env::current_exe().context("resolve executable")?;
        let mut child = Command::new(exe)
            .args(["--kwin-output-helper", name, &format!("{width}x{height}"), &refresh.to_string()])
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::inherit())
            .spawn().context("spawn KWin virtual-output helper")?;
        let stdout = child.stdout.take().context("helper stdout unavailable")?;
        let mut line = String::new();
        if let Err(e) = BufReader::new(stdout).read_line(&mut line) {
            let _ = child.kill(); let _ = child.wait();
            return Err(e).context("read KWin virtual-output node id");
        }
        let node_id = match line.trim().parse::<u32>() {
            Ok(id) => id,
            Err(_) => { let _ = child.kill(); let _ = child.wait(); bail!("KWin output helper returned invalid node id: {line:?}"); }
        };
        Ok(Self { child, node_id })
    }
}

/// GStreamer's pipewiresrc matches target.object against object.serial, not the
/// registry node id returned by the KWin protocol.
pub fn node_serial(node_id: u32) -> Result<u32> {
    let output = Command::new("pw-cli")
        .args(["info", &node_id.to_string()])
        .output()
        .context("run pw-cli to resolve PipeWire node serial")?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .find_map(|line| {
            // pw-cli marks changed properties with a leading '*' and tabs.
            let (_, rest) = line.split_once("object.serial = \"")?;
            let (value, _) = rest.split_once('"')?;
            value.parse().ok()
        })
        .with_context(|| format!("PipeWire node {node_id} has no object.serial"))
}
impl Drop for KWinOutput {
    fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); }
}
