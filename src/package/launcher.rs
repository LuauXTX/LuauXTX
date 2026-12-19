//! The same locator code is linked into both launchers. The slot lives in
//! mapped read-only data, so signing may append bytes after the bundle.
use sha2::{Digest, Sha256};
#[cfg(windows)]
#[path = "inspection.rs"]
pub mod inspection;
use std::{
    env,
    fs::File,
    io::{Read, Seek, SeekFrom},
};

pub const TARGET: &str = env!("XTX_TARGET");
pub const ABI_VERSION: u32 = 1;
pub const BUNDLE_VERSION: u32 = 1;
// Bytecode instruction stream and serialized type encoding, respectively.
pub const BYTECODE: [u8; 2] = [9, 3];
pub const RELEASE: &str = env!("CARGO_PKG_VERSION");
pub const fn architecture() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x64"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        env::consts::ARCH
    }
}
// Keep the Luau revision in prebuilt launcher records as well as the index.
// A builder must reject old templates before emitting an unusable executable.
pub const REVISION: &[u8; 8] = b"0.736\0\0\0";
pub const LIMIT: usize = 256 * 1024 * 1024;
pub type Slot = [u8; 128];

pub const fn runtime_template(target: &str) -> Slot {
    let mut slot = template(target, true);
    slot[16] = b'R';
    slot
}

// Readable as raw data in a PE export, before LoadLibrary can run DllMain.
// Keep the old 128-byte template intact for existing builders and hosts.
pub const fn runtime_info() -> [u8; 96] {
    let mut bytes = [0; 96];
    bytes
        .first_chunk_mut::<16>()
        .unwrap()
        .copy_from_slice(b"XTX_RUNTIME_V1!!");
    let mut i = 0;
    while i < 4 {
        bytes[16 + i] = ABI_VERSION.to_le_bytes()[i];
        bytes[20 + i] = BUNDLE_VERSION.to_le_bytes()[i];
        i += 1;
    }
    bytes[24] = BYTECODE[0];
    bytes[25] = BYTECODE[1];
    assert!(RELEASE.len() < 70);
    i = 0;
    while i < RELEASE.len() {
        bytes[26 + i] = RELEASE.as_bytes()[i];
        i += 1;
    }
    bytes
}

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
