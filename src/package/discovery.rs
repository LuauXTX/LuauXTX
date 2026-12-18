//! Windows-only runtime discovery for the small shared host.
use crate::{launcher, winhost};
use libloading::Library;
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom},
    os::windows::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf, Prefix},
};
use windows_sys::Win32::{
    Storage::FileSystem::FILE_SHARE_READ,
    System::LibraryLoader::{LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32},
};
use winreg::{RegKey, enums::*};

fn installed(root: &RegKey, subkey: &str) -> Result<PathBuf, String> {
    let key = root
        .open_subkey_with_flags(subkey, KEY_READ | KEY_WOW64_64KEY)
        .map_err(|e| e.to_string())?;
    let path: String = key.get_value("InstallPath").map_err(|e| e.to_string())?;
    let dir = PathBuf::from(path);
    if !disk(&dir) || dir.components().any(|c| c == Component::ParentDir) {
        return Err("InstallPath must be an absolute local drive directory".into());
    }
    let path = dir
        .join("luauxtx.dll")
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !disk(&path) {
        return Err("installed runtime must reside on a local drive".into());
    }
    Ok(path)
}
fn disk(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
}

fn machine(file: &mut fs::File) -> io::Result<u16> {
    let mut dos = [0; 64];
    file.read_exact(&mut dos)?;
    file.seek(SeekFrom::Start(
        u32::from_le_bytes(dos[60..].try_into().unwrap()) as u64,
    ))?;
    let mut header = [0; 24];
    file.read_exact(&mut header)?;
    if &dos[..2] != b"MZ" || &header[..4] != b"PE\0\0" || header[23] & 0x20 == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not a PE DLL"));
    }
    Ok(u16::from_le_bytes([header[4], header[5]]))
}

fn open(path: &Path, check_marker: bool) -> Result<Library, String> {
    // Pin the file against replacement through inspection and LoadLibraryEx.
    let mut file = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .map_err(|e| e.to_string())?;
    let arch = machine(&mut file).map_err(|e| e.to_string())?;
    if !matches!(
        (std::env::consts::ARCH, arch),
        ("x86_64", 0x8664) | ("aarch64", 0xaa64) | ("x86", 0x14c)
    ) {
        return Err(format!(
            "incompatible runtime architecture {arch:#x} for {}",
            launcher::TARGET
        ));
    }
    if check_marker {
        let mut marker = launcher::template(launcher::TARGET, true);
        marker[16] = b'R';
        let mut bytes = vec![0; 65536];
        let mut tail = 0;
        loop {
            let n = file.read(&mut bytes[tail..]).map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("missing compatible LuauXTX v1 runtime marker".into());
            }
            let end = tail + n;
            if memchr::memmem::find(&bytes[..end], &marker).is_some() {
                break;
            }
            tail = end.min(marker.len() - 1);
            bytes.copy_within(end - tail..end, 0);
        }
    }
    // SAFETY: absolute path in a trusted deployment location. Restrict
    // dependency search to this DLL's directory and Windows System32.
    unsafe {
        let lib: Library = libloading::os::windows::Library::load_with_flags(
            path,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .map_err(|e| e.to_string())?
        .into();
        let abi = lib
            .get::<unsafe extern "C" fn() -> u32>(b"luauxtx_abi_version")
            .map_err(|e| format!("incompatible shared runtime: {e}"))?();
        if abi != 1 {
            return Err(format!("incompatible shared runtime ABI {abi}, expected 1"));
        }
        Ok(lib)
    }
}

pub fn load(local: &Path) -> Result<Library, String> {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        v => v,
    };
    let key = format!(r"Software\LuauXTX\Runtime\v1\{arch}");
    // A failed token query must never opt us into user-controlled paths.
    load_from(local, &key, winhost::elevated().unwrap_or(true))
}

pub(crate) fn load_from(local: &Path, key: &str, elevated: bool) -> Result<Library, String> {
    let mut failures = vec![];
    match open(local, false) {
        Ok(lib) => return Ok(lib),
        Err(e) => failures.push(format!("{}: {e}", local.display())),
    }
    let arch = std::env::consts::ARCH;
    for (name, root) in [("HKCU", HKEY_CURRENT_USER), ("HKLM", HKEY_LOCAL_MACHINE)] {
        if elevated && name == "HKCU" {
            continue;
        }
        match installed(&RegKey::predef(root), key)
            .and_then(|path| open(&path, true).map_err(|e| format!("{}: {e}", path.display())))
        {
            Ok(lib) => return Ok(lib),
            Err(e) => failures.push(format!("{name}\\{key}: {e}")),
        }
    }
    Err(format!(
        "cannot load shared runtime (ABI 1, {arch}): {}",
        failures.join("; ")
    ))
}
