use crate::proto::{read_frame_max, write_frame, T_AUTH, T_AUTH_OK, T_CHALLENGE};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::io::{Read, Write};
use std::sync::OnceLock;

type HmacSha256 = Hmac<Sha256>;
pub const NONCE: usize = 32;
pub const TAG: usize = 32;

pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).expect("Random source unavailable");
    b
}

static TOKEN: OnceLock<[u8; 32]> = OnceLock::new();

pub fn token() -> &'static [u8; 32] {
    TOKEN.get_or_init(random::<32>)
}

pub fn token_hex() -> String {
    token().iter().map(|b| format!("{b:02x}")).collect()
}

fn mac(key: &[u8], label: &[u8], na: &[u8], np: &[u8]) -> HmacSha256 {
    let mut m = HmacSha256::new_from_slice(key).expect("HMAC accepts any key length");
    m.update(label);
    m.update(na);
    m.update(np);
    m
}

pub fn pc_tag(key: &[u8], na: &[u8], np: &[u8]) -> [u8; TAG] {
    mac(key, b"USBCD1 pc", na, np).finalize().into_bytes().into()
}

fn app_tag_ok(key: &[u8], na: &[u8], np: &[u8], tag: &[u8]) -> bool {
    mac(key, b"USBCD1 app", na, np).verify_slice(tag).is_ok()
}

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("App not responding / not open")]
    NoApp,
    #[error("App rejected authentication")]
    Rejected,
    #[error("Unexpected response / impostor")]
    Impostor,
}

pub fn handshake(s: &mut (impl Read + Write), key: &[u8]) -> Result<(), AuthError> {
    let (t, na) = read_frame_max(s, 4096).map_err(|_| AuthError::NoApp)?;
    if t != T_CHALLENGE || na.len() != NONCE {
        return Err(AuthError::Impostor);
    }
    let np = random::<NONCE>();
    let mut p = Vec::with_capacity(NONCE + TAG);
    p.extend_from_slice(&np);
    p.extend_from_slice(&pc_tag(key, &na, &np));
    write_frame(s, T_AUTH, &p).map_err(|_| AuthError::NoApp)?;
    let (t, tag) = read_frame_max(s, 4096).map_err(|_| AuthError::Rejected)?;
    if t != T_AUTH_OK || !app_tag_ok(key, &na, &np, &tag) {
        return Err(AuthError::Impostor);
    }
    Ok(())
}
