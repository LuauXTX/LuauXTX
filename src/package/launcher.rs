//! The same locator code is linked into both launchers. The slot lives in
//! mapped read-only data, so signing may append bytes after the bundle.
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::File,
    io::{Read, Seek, SeekFrom},
};

pub const TARGET: &str = env!("XTX_TARGET");
// Keep the Luau revision in prebuilt launcher records as well as the index.
// A builder must reject old templates before emitting an unusable executable.
const REVISION: &[u8; 8] = b"0.736\0\0\0";
pub const LIMIT: usize = 256 * 1024 * 1024;
pub type Slot = [u8; 128];

pub const fn template(target: &str, shared: bool) -> Slot {
    let mut out = [0; 128];
    let mut i = 0;
    while i < 16 {
        out[i] = b"XTX_APP_SLOT_01!"[i];
        out[112 + i] = b"XTX_END_SLOT_01!"[i];
        i += 1;
    }
    out[16] = if shared { b'D' } else { b'S' };
    let bytes = target.as_bytes();
    assert!(bytes.len() < 39);
    i = 0;
    while i < bytes.len() {
        out[17 + i] = bytes[i];
        i += 1;
    }
    i = 0;
    while i < REVISION.len() {
        out[56 + i] = REVISION[i];
        i += 1;
    }
    out
}

pub fn read(slot: &Slot, shared: bool) -> Result<Option<Vec<u8>>, String> {
    let slot = std::hint::black_box(slot);
    let expected = template(TARGET, shared);
    if slot[..64] != expected[..64] || slot[112..] != expected[112..] {
        return Err("corrupt application bundle locator".into());
    }
    if slot[64..112].iter().all(|b| *b == 0) {
        return if shared {
            Err("shared launcher has no application bundle".into())
        } else {
            Ok(None)
        };
    }
    let start = u64::from_le_bytes(slot[64..72].try_into().unwrap());
    let len = u64::from_le_bytes(slot[72..80].try_into().unwrap());
    let mut file = env::current_exe()
        .and_then(File::open)
        .map_err(|e| e.to_string())?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    if start < 128
        || len == 0
        || len > LIMIT as u64
        || start.checked_add(len).is_none_or(|end| end > size)
    {
        return Err("missing or truncated application bundle (invalid offset or length)".into());
    }
    file.seek(SeekFrom::Start(start))
        .map_err(|e| e.to_string())?;
    let mut bytes = vec![0; len as usize];
    file.read_exact(&mut bytes)
        .map_err(|e| format!("cannot read bundle: {e}"))?;
    if Sha256::digest(&bytes)[..] != slot[80..112] {
        return Err("application bundle checksum mismatch".into());
    }
    Ok(Some(bytes))
}
