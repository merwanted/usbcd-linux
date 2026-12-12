#![allow(dead_code)]

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::os::fd::AsRawFd;

extern "C" {
    fn setsockopt(
        socket: i32,
        level: i32,
        name: i32,
        value: *const core::ffi::c_void,
        option_len: u32,
    ) -> i32;
}

/// Disable delayed ACKs (`TCP_QUICKACK`), Nagle (`TCP_NODELAY`), bufferbloat (`SO_SNDBUF`/`SO_RCVBUF`),
/// and stalled USB/ADB connections (`TCP_USER_TIMEOUT`).
pub fn set_low_latency_socket(sock: &TcpStream) {
    let _ = sock.set_nodelay(true);
    enable_quickack(sock);
    const SOL_SOCKET: i32 = 1;
    const SO_SNDBUF: i32 = 7;
    const SO_RCVBUF: i32 = 8;
    const IPPROTO_TCP: i32 = 6;
    const TCP_USER_TIMEOUT: i32 = 18;
    let sndbuf: i32 = 131_072;
    let rcvbuf: i32 = 65_536;
    let user_timeout_ms: i32 = 5_000;
    let fd = sock.as_raw_fd();
    let len = core::mem::size_of::<i32>() as u32;
    unsafe {
        let _ = setsockopt(fd, SOL_SOCKET, SO_SNDBUF, (&sndbuf as *const i32).cast(), len);
        let _ = setsockopt(fd, SOL_SOCKET, SO_RCVBUF, (&rcvbuf as *const i32).cast(), len);
        let _ = setsockopt(fd, IPPROTO_TCP, TCP_USER_TIMEOUT, (&user_timeout_ms as *const i32).cast(), len);
    }
}

#[inline]
pub fn enable_quickack(sock: &TcpStream) {
    const IPPROTO_TCP: i32 = 6;
    const TCP_QUICKACK: i32 = 12;
    let one: i32 = 1;
    unsafe {
        let _ = setsockopt(
            sock.as_raw_fd(),
            IPPROTO_TCP,
            TCP_QUICKACK,
            (&one as *const i32).cast(),
            core::mem::size_of::<i32>() as u32,
        );
    }
}

pub const T_HELLO: u8 = 0x01;
pub const T_CONFIG: u8 = 0x02;
pub const T_VIDEO: u8 = 0x03;
pub const T_SETTINGS: u8 = 0x04;
pub const T_AUTH: u8 = 0x05;
pub const T_CHALLENGE: u8 = 0x06;
pub const T_AUTH_OK: u8 = 0x07;
pub const T_INPUT: u8 = 0x08;
pub const T_PING: u8 = 0x09;
pub const T_PONG: u8 = 0x0A;
pub const T_AFMT: u8 = 0x10;
pub const T_PCM: u8 = 0x11;
pub const T_CAM: u8 = 0x12;
pub const T_CAM_STATE: u8 = 0x13;
pub const T_CAM_DATA: u8 = 0x14;
pub const T_VOLUME_KEY: u8 = 0x15;
pub const T_VOLUME: u8 = 0x16;
pub const T_DECODER: u8 = 0x17;
pub const T_KEY_REQUEST: u8 = 0x18;
pub const T_STILL: u8 = 0x19;

pub const VF_KEY: u8 = 1;
pub const VF_CONFIG: u8 = 2;

pub const MAX_FRAME: usize = 64 << 20;

pub fn write_frame(w: &mut impl Write, t: u8, payload: &[u8]) -> io::Result<()> {
    let mut v = Vec::with_capacity(5 + payload.len());
    v.push(t);
    v.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    v.extend_from_slice(payload);
    w.write_all(&v)
}

pub fn write_ping(w: &mut impl Write, ts_ns: u64, rtt_us: u32) -> io::Result<()> {
    let mut pkt = [0u8; 17];
    pkt[0] = T_PING;
    pkt[1..5].copy_from_slice(&12u32.to_be_bytes());
    pkt[5..13].copy_from_slice(&ts_ns.to_be_bytes());
    pkt[13..17].copy_from_slice(&rtt_us.to_be_bytes());
    w.write_all(&pkt)
}

pub fn append_video_packet(buf: &mut Vec<u8>, flags: u8, pts_us: u64, data: &[u8]) {
    let len = 9 + data.len();
    buf.reserve(5 + len);
    buf.push(T_VIDEO);
    buf.extend_from_slice(&(len as u32).to_be_bytes());
    buf.push(flags);
    buf.extend_from_slice(&pts_us.to_be_bytes());
    buf.extend_from_slice(data);
}

pub fn write_video(w: &mut impl Write, flags: u8, pts_us: u64, data: &[u8]) -> io::Result<()> {
    let mut v = Vec::with_capacity(14 + data.len());
    append_video_packet(&mut v, flags, pts_us, data);
    w.write_all(&v)
}

pub fn read_frame_into(r: &mut impl Read, buf: &mut Vec<u8>, max: usize) -> io::Result<u8> {
    let mut h = [0u8; 5];
    r.read_exact(&mut h)?;
    let len = u32::from_be_bytes([h[1], h[2], h[3], h[4]]) as usize;
    if len > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Frame too large: {len} > {max}"),
        ));
    }
    buf.resize(len, 0);
    r.read_exact(buf)?;
    Ok(h[0])
}

pub fn read_frame_max(r: &mut impl Read, max: usize) -> io::Result<(u8, Vec<u8>)> {
    let mut p = Vec::new();
    let t = read_frame_into(r, &mut p, max)?;
    Ok((t, p))
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct DecoderMode {
    pub codec: String,
    pub decoder: String,
    pub hw: bool,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct CodecCaps {
    pub supported: bool,
    pub hardware: bool,
    pub name: String,
    pub max_fps: f32,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Hello {
    pub proto: u32,
    pub model: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub refresh: f32,
    pub density_dpi: u32,
    pub codecs: HashMap<String, CodecCaps>,
    pub modes: Vec<DecoderMode>,
    pub app_version: u64,
    pub build: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamConfig {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decoder: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioFmt {
    pub rate: u32,
    pub channels: u32,
}
