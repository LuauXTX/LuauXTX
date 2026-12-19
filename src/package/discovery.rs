//! Windows discovery is read-only. All paths must resolve to local files.
#[path = "trust.rs"]
mod trust;
use crate::{launcher, winhost};
use libloading::Library;
use std::{
    fs, io,
    os::windows::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf, Prefix},
};
use windows_sys::Win32::{
    Storage::FileSystem::{FILE_SHARE_READ, GetDriveTypeW},
    System::{
        LibraryLoader::{LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32},
        WindowsProgramming::DRIVE_REMOTE,
    },
};
use winreg::{RegKey, enums::*};

struct Candidate {
    path: PathBuf,
    release: Option<String>,
}

pub(crate) fn registration(arch: &str) -> String {
    format!(
        r"Software\LuauXTX\Runtime\v{}\{}",
        launcher::ABI_VERSION,
        arch
    )
}

fn string(key: &RegKey, name: &str) -> Result<String, String> {
    let value = key
        .get_raw_value(name)
        .map_err(|e| format!("{name}: {e}"))?;
    if value.vtype != REG_SZ || !value.bytes.len().is_multiple_of(2) {
        return Err(format!("expected REG_SZ for {name}"));
    }
    let mut words = value
        .bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect::<Vec<_>>();
    if words.last() == Some(&0) {
        words.pop();
    }
    if words.is_empty() || words.contains(&0) {
        return Err(format!("invalid {name}"));
    }
    String::from_utf16(&words).map_err(|_| format!("invalid UTF-16 in {name}"))
}

fn installed(root: &RegKey, subkey: &str) -> Result<Candidate, String> {
    let key = root
        .open_subkey_with_flags(subkey, KEY_QUERY_VALUE | KEY_WOW64_64KEY)
        .map_err(|e| e.to_string())?;
    let path = PathBuf::from(string(&key, "InstallPath")?);
    if drive(&path).is_none()
        || path.components().any(|c| {
            matches!(c, Component::ParentDir)
                || matches!(c, Component::Normal(s) if s.to_string_lossy().contains(':'))
        })
    {
        return Err("InstallPath must be an absolute local drive directory".into());
    }
    // Old registrations contain only InstallPath. Never accept a partial or
    // inconsistent modern registration as a legacy one.
    let legacy = ["Architecture", "AbiVersion", "RuntimeVersion"]
        .iter()
        .all(|field| {
            key.get_raw_value(field)
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        });
    let release = if legacy {
        None
    } else {
        let value = key
            .get_raw_value("AbiVersion")
            .map_err(|e| format!("AbiVersion must be REG_DWORD: {e}"))?;
        if value.vtype != REG_DWORD || value.bytes.len() != 4 {
            return Err("AbiVersion must be REG_DWORD".into());
        }
        let abi = u32::from_le_bytes(value.bytes.try_into().unwrap());
        if abi != launcher::ABI_VERSION {
            return Err(format!("incompatible registered ABI {abi}"));
        }
        if string(&key, "Architecture")? != launcher::architecture() {
            return Err("registered architecture mismatch".into());
        }
        Some(string(&key, "RuntimeVersion")?)
    };
    Ok(Candidate {
        path: path.join("luauxtx.dll"),
        release,
    })
}

fn drive(path: &Path) -> Option<u8> {
    let Component::Prefix(prefix) = path.components().next()? else {
        return None;
    };
    match prefix.kind() {
        Prefix::Disk(d) | Prefix::VerbatimDisk(d) if path.is_absolute() => Some(d),
        _ => None,
    }
}

fn require_local(path: &Path) -> Result<(), String> {
    let drive = drive(path).ok_or("runtime path must be absolute on a local disk")?;
    let root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
    // SAFETY: terminated drive root such as C:\.
    if unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_REMOTE {
        return Err("mapped network drive is not a local runtime location".into());
    }
    Ok(())
}

fn open(candidate: &Candidate, elevated: bool) -> Result<Library, String> {
    require_local(&candidate.path)?;
    let path = candidate.path.canonicalize().map_err(|e| e.to_string())?;
    require_local(&path)?;
    // Keep the checked file open without write/delete sharing until LoadLibraryEx.
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&path)
        .map_err(|e| e.to_string())?;
    let _dirs = if elevated {
        trust::guard(&path, &file)?
    } else {
        Vec::new()
    };
    let cache = object::read::ReadCache::new(&file);
    let release = launcher::inspection::inspect(&cache)?;
    if candidate.release.is_some() && release != candidate.release {
        return Err("RuntimeVersion does not match the DLL release".into());
    }
    // SAFETY: absolute path, checked PE and ABI marker. Never use PATH or
    // current-directory lookup. A compatibility check is not a signature.
    unsafe {
        libloading::os::windows::Library::load_with_flags(
            &path,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .map(Into::into)
        .map_err(|e| e.to_string())
    }
}

pub fn load<T>(
    local: &Path,
    prepare: impl FnMut(Library) -> Result<T, String>,
) -> Result<T, String> {
    load_from(
        local,
        &RegKey::predef(HKEY_CURRENT_USER),
        &RegKey::predef(HKEY_LOCAL_MACHINE),
        &registration(launcher::architecture()),
        winhost::elevated().unwrap_or(true),
        prepare,
    )
}

// Inject roots in tests without overriding real machine or user registrations.
pub(crate) fn load_from<T>(
    local: &Path,
    user: &RegKey,
    machine: &RegKey,
    key: &str,
    elevated: bool,
    mut prepare: impl FnMut(Library) -> Result<T, String>,
) -> Result<T, String> {
    let mut failures = vec![];
    let mut attempt = |candidate: Candidate| {
        open(&candidate, elevated)
            .and_then(&mut prepare)
            .map_err(|e| format!("{}: {e}", candidate.path.display()))
    };
    match attempt(Candidate {
        path: local.to_owned(),
        release: None,
    }) {
        Ok(runtime) => return Ok(runtime),
        Err(e) => failures.push(e),
    }
    for (name, root) in [("HKCU", user), ("HKLM", machine)] {
        if elevated && name == "HKCU" {
            continue;
        }
        match installed(root, key).and_then(&mut attempt) {
            Ok(runtime) => return Ok(runtime),
            Err(e) => failures.push(format!("{name}\\{key}: {e}")),
        }
    }
    Err(format!(
        "LuauXTX Runtime Required\n\nThis application requires the LuauXTX Runtime Redistributable (ABI v{}, {}).\nPlease install a compatible runtime and try again.\n\ncannot load shared runtime:\n{}",
        launcher::ABI_VERSION,
        launcher::architecture(),
        failures.join("\n")
    ))
}

pub fn graphical(executable: &Path) -> bool {
    use object::read::pe::{ImageNtHeaders, ImageOptionalHeader, NativePeFile};
    let Ok(file) = fs::File::open(executable) else {
        return false;
    };
    let cache = object::read::ReadCache::new(file);
    NativePeFile::parse(&cache).is_ok_and(|pe| {
        pe.nt_headers().optional_header().subsystem() == object::pe::IMAGE_SUBSYSTEM_WINDOWS_GUI
    })
}

pub fn report(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    if std::env::current_exe().is_ok_and(|exe| graphical(&exe)) {
        let (title, body) = message
            .split_once("\n\n")
            .filter(|(title, _)| *title == "LuauXTX Runtime Required")
            .unwrap_or(("LuauXTX", message));
        let wide = |s: &str| {
            s.replace('\0', " ")
                .encode_utf16()
                .chain([0])
                .collect::<Vec<_>>()
        };
        // SAFETY: both UTF-16 strings live for the synchronous dialog.
        if unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                wide(body).as_ptr(),
                wide(title).as_ptr(),
                MB_ICONERROR | MB_OK,
            )
        } != 0
        {
            return;
        }
    }
    eprintln!("luauxtx: {message}");
}
