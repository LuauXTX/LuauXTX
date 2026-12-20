use super::{Bundle, filesystem};
use mlua::{Error, Function, Lua, Result, Table};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Write},
    path::Path,
    sync::Arc,
};
use tokio::sync::watch;

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg.to_owned())
}
#[cfg(not(windows))]
fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "this operation requires Windows",
    )
}

#[cfg(windows)]
fn valid_windows_output(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    // Exclude device namespaces, drive-relative paths, alternate streams
    // and names that Win32 normalizes before using the filesystem.
    path.components().all(|component| match component {
        Component::Prefix(prefix) => {
            path.is_absolute()
                && matches!(
                    prefix.kind(),
                    Prefix::Disk(_)
                        | Prefix::VerbatimDisk(_)
                        | Prefix::UNC(..)
                        | Prefix::VerbatimUNC(..)
                )
        }
        Component::Normal(part) => {
            let part = part.to_string_lossy();
            let stem = part
                .split('.')
                .next()
                .unwrap_or("")
                .trim_end()
                .to_ascii_uppercase();
            let port = stem
                .strip_prefix("COM")
                .or_else(|| stem.strip_prefix("LPT"));
            !part.contains(':')
                && !part.ends_with([' ', '.'])
                && !matches!(
                    stem.as_str(),
                    "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                )
                && !port.is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))
        }
        Component::ParentDir => false,
        _ => true,
    })
}

fn extract(
    bundle: &Bundle,
    name: &str,
    path: &Path,
    overwrite: bool,
    digest: Option<&str>,
    progress: Option<watch::Sender<(usize, usize)>>,
) -> io::Result<usize> {
    if !crate::package::valid_key(name) {
        return Err(invalid("expected a normalized project-relative asset path"));
    }
    let asset = bundle
        .asset(name)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "unknown embedded asset"))?;
    if let Some(hash) = digest {
        if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(invalid("expected a SHA-256 hex digest"));
        }
    }
    let total = asset.size();
    filesystem::extract(path, overwrite, |file| {
        let mut hash = digest.map(|_| Sha256::new());
        let mut written = 0;
        asset.chunks(|chunk| {
            file.write_all(chunk)?;
            if let Some(h) = &mut hash {
                h.update(chunk);
            }
            written += chunk.len();
            if written < total {
                if let Some(tx) = &progress {
                    let _ = tx.send((written, total));
                }
            }
            Ok(())
        })?;
        if let (Some(expected), Some(hash)) = (digest, hash) {
            if !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(expected) {
                return Err(invalid("asset SHA-256 checksum mismatch"));
            }
        }
        Ok(())
    })?;
    Ok(total)
}

// Only counters cross threads. A watch channel coalesces intermediate updates
// while a slow/yielding observer is busy. Completion follows the atomic rename.
fn run_extract(
    ok: Function,
    err: Function,
    callback: Option<Function>,
    work: impl FnOnce(Option<watch::Sender<(usize, usize)>>) -> io::Result<usize> + Send + 'static,
) -> Result<()> {
    let Some(callback) = callback else {
        return filesystem::run(ok, err, move || work(None).map(|_| ()));
    };
    tokio::task::spawn_local(async move {
        let (tx, mut rx) = watch::channel((0, 0));
        let job = tokio::task::spawn_blocking(move || work(Some(tx)));
        let mut observing = true;
        while rx.changed().await.is_ok() {
            let counters = *rx.borrow_and_update();
            if let Err(e) = callback.call_async::<()>(counters).await {
                eprintln!("luauxtx: assets.extract progress callback failed: {e}");
                observing = false;
                break;
            }
        }
        match job.await.unwrap_or_else(|e| Err(io::Error::other(e))) {
            Ok(total) => {
                if observing {
                    if let Err(e) = callback.call_async::<()>((total, total)).await {
                        eprintln!("luauxtx: assets.extract progress callback failed: {e}");
                    }
                }
                super::settle(ok.call(()));
            }
            Err(e) => super::settle(err.call(filesystem::error_parts(e))),
        }
    });
    Ok(())
}

pub(super) fn install(lua: &Lua, native: &Table, process: &Table) -> Result<()> {
    if let Some(bundle) = lua.app_data_ref::<Arc<Bundle>>().map(|b| b.clone()) {
        let index = bundle.clone();
        native.set(
            "asset_exists",
            lua.create_function(move |_, name: String| Ok(index.asset(&name).is_some()))?,
        )?;
        let index = bundle.clone();
        native.set(
            "asset_stat",
            lua.create_function(move |lua, name: String| {
                let asset = index
                    .asset(&name)
                    .ok_or_else(|| Error::runtime("unknown embedded asset"))?;
                let info = lua.create_table()?;
                info.set("path", name)?;
                info.set("size", asset.size())?;
                info.set("storedSize", asset.stored_size())?;
                info.set("compressed", asset.compressed())?;
                Ok(info)
            })?,
        )?;
        let index = bundle.clone();
        native.set(
            "asset_size",
            lua.create_function(move |_, name: String| {
                Ok(index.asset(&name).map(|asset| asset.size()))
            })?,
        )?;
        let index = bundle.clone();
        native.set(
            "asset_hash",
            lua.create_function(move |_, (name, algorithm): (String, String)| {
                let asset = index
                    .asset(&name)
                    .ok_or_else(|| Error::runtime("unknown embedded asset"))?;
                asset.hash(&algorithm).map_err(Error::external)
            })?,
        )?;
        let index = bundle.clone();
        native.set(
            "asset_range",
            lua.create_function(move |lua, (name, offset, length): (String, usize, usize)| {
                let asset = index
                    .asset(&name)
                    .ok_or_else(|| Error::runtime("unknown embedded asset"))?;
                let end = offset
                    .checked_add(length)
                    .ok_or_else(|| Error::runtime("asset range overflow"))?;
                lua.create_string(asset.read(offset..end).map_err(Error::external)?)
            })?,
        )?;
        native.set(
            "asset_extract",
            lua.create_function(
                move |_,
                      (name, path, overwrite, digest, progress, ok, err): (
                    String,
                    String,
                    bool,
                    Option<String>,
                    Option<Function>,
                    Function,
                    Function,
                )| {
                    let bundle = bundle.clone();
                    // Resolve against the caller's cwd before yielding. Never derive
                    // the output filename from an untrusted resource key.
                    let valid = !path.is_empty()
                        && !path.contains('\0')
                        && !path.split(['/', '\\']).any(|p| p == "..")
                        && Path::new(&path).file_name().is_some();
                    #[cfg(windows)]
                    let valid = valid && valid_windows_output(Path::new(&path));
                    let absolute = if valid {
                        std::path::absolute(path)
                    } else {
                        Err(invalid("invalid extraction path"))
                    };
                    run_extract(ok, err, progress, move |updates| {
                        extract(
                            &bundle,
                            &name,
                            &absolute?,
                            overwrite,
                            digest.as_deref(),
                            updates,
                        )
                    })
                },
            )?,
        )?;
    }

    let os = lua.create_table()?;
    os.set(
        "platform",
        lua.create_function(|_, ()| Ok(std::env::consts::OS))?,
    )?;
    os.set(
        "arch",
        lua.create_function(|_, ()| {
            Ok(match std::env::consts::ARCH {
                "x86_64" => "x64",
                "aarch64" => "arm64",
                other => other,
            })
        })?,
    )?;
    os.set(
        "version",
        lua.create_function(|_, ()| -> Result<String> {
            #[cfg(windows)]
            {
                windows::version().map_err(Error::external)
            }
            #[cfg(not(windows))]
            {
                Err(Error::external(unsupported()))
            }
        })?,
    )?;
    os.set(
        "knownFolder",
        lua.create_function(|_, _name: String| -> Result<String> {
            #[cfg(windows)]
            {
                crate::winhost::folder(&_name).map_err(Error::external)
            }
            #[cfg(not(windows))]
            {
                Err(Error::external(unsupported()))
            }
        })?,
    )?;
    native.set("system_os", os)?;
    process.set(
        "isElevated",
        lua.create_function(|_, ()| -> Result<bool> {
            #[cfg(windows)]
            {
                crate::winhost::elevated().map_err(Error::external)
            }
            #[cfg(not(windows))]
            {
                Err(Error::external(unsupported()))
            }
        })?,
    )?;
    native.set(
        "inspect_runtime",
        lua.create_function(|_, (path, ok, err): (String, Function, Function)| {
            let absolute = std::path::absolute(path);
            filesystem::run(ok, err, move || inspect_runtime(&absolute?))
        })?,
    )?;
    native.set(
        "elevate",
        lua.create_function(
            |_, (_exe, _args, _wait, ok, err): (String, Vec<String>, bool, Function, Function)| {
                filesystem::run(ok, err, move || -> io::Result<(u32, Option<u32>)> {
                    #[cfg(windows)]
                    {
                        windows::elevate(_exe, _args, _wait)
                    }
                    #[cfg(not(windows))]
                    {
                        Err(unsupported())
                    }
                })
            },
        )?,
    )
}

// Inspect data only. Never load an unverified installation into the host.
type Inspection = (
    u64,
    String,
    Option<String>,
    Option<String>,
    bool,
    Option<u32>,
);

fn inspect_runtime(_path: &Path) -> io::Result<Inspection> {
    #[cfg(not(windows))]
    {
        Err(unsupported())
    }
    #[cfg(windows)]
    {
        use crate::package::launcher;
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };

        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(_path)?;
        let meta = file.metadata()?;
        if !meta.is_file()
            || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || meta.len() > launcher::LIMIT as u64
        {
            return Err(invalid("expected a regular runtime file up to 256 MiB"));
        }
        let mut hash = Sha256::new();
        let size = io::copy(&mut file, &mut hash)?;
        let digest = format!("{:x}", hash.finalize());
        let cache = object::read::ReadCache::new(file);
        match launcher::inspection::inspect(&cache) {
            Ok(version) => Ok((
                size,
                digest,
                version,
                None,
                true,
                Some(launcher::ABI_VERSION),
            )),
            Err(reason) => {
                // Distinguish an unrelated or foreign PE from a truncated installation.
                use object::read::pe::{PeFile32, PeFile64};
                let pe = PeFile32::parse(&cache).is_ok() || PeFile64::parse(&cache).is_ok();
                Ok((size, digest, None, Some(reason), pe, None))
            }
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{mem::size_of, ptr::null};
    use windows_sys::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::{
            Foundation::{CloseHandle, WAIT_OBJECT_0},
            System::{Com::*, SystemInformation::OSVERSIONINFOW, Threading::*},
            UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
        },
    };

    pub fn version() -> io::Result<String> {
        let mut info = OSVERSIONINFOW {
            dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
            ..Default::default()
        };
        // SAFETY: initialized version structure has the required size.
        if unsafe { RtlGetVersion(&mut info) } < 0 {
            return Err(io::Error::other("RtlGetVersion failed"));
        }
        Ok(format!(
            "{}.{}.{}",
            info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber
        ))
    }
    // Quote every argument according to the Windows CRT backslash rules.
    fn quote(s: &str) -> String {
        let mut out = String::from("\"");
        let mut slashes = 0;
        for c in s.chars() {
            if c == '\\' {
                slashes += 1;
                continue;
            }
            out.extend(std::iter::repeat_n(
                '\\',
                if c == '"' { 2 * slashes + 1 } else { slashes },
            ));
            out.push(c);
            slashes = 0;
        }
        out.extend(std::iter::repeat_n('\\', 2 * slashes));
        out.push('"');
        out
    }
    pub fn elevate(exe: String, args: Vec<String>, wait: bool) -> io::Result<(u32, Option<u32>)> {
        let path = Path::new(&exe);
        if !path.is_absolute()
            || !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            || exe.contains('\0')
            || args.iter().any(|a| a.contains('\0'))
        {
            return Err(invalid(
                "expected an absolute .exe path and NUL-free arguments",
            ));
        }
        if !path.metadata()?.is_file() {
            return Err(invalid("expected an executable file"));
        }
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
        let params = wide(&args.iter().map(|s| quote(s)).collect::<Vec<_>>().join(" "));
        let exe = wide(&exe);
        let verb = wide("runas");
        // SAFETY: all buffers live through ShellExecuteExW. The shell handles
        // consent. This job runs on the blocking pool, never the UI thread.
        unsafe {
            let hr = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
            if hr < 0 {
                return Err(io::Error::other(format!(
                    "COM initialization failed: {hr:#x}"
                )));
            }
            let mut info = SHELLEXECUTEINFOW {
                cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                lpVerb: verb.as_ptr(),
                lpFile: exe.as_ptr(),
                lpParameters: params.as_ptr(),
                fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
                nShow: SW_SHOWNORMAL,
                ..Default::default()
            };
            let started = ShellExecuteExW(&mut info);
            let error = io::Error::last_os_error();
            CoUninitialize();
            if started == 0 {
                return Err(error);
            }
            let handle = info.hProcess;
            if handle.is_null() {
                return Err(io::Error::other("shell returned no process handle"));
            }
            let pid = GetProcessId(handle);
            let mut code = 0;
            let result = if pid == 0
                || (wait
                    && (WaitForSingleObject(handle, INFINITE) != WAIT_OBJECT_0
                        || GetExitCodeProcess(handle, &mut code) == 0))
            {
                Err(io::Error::last_os_error())
            } else {
                Ok((pid, wait.then_some(code)))
            };
            CloseHandle(handle);
            result
        }
    }
    #[test]
    fn roundtrip_arguments() {
        use windows_sys::Win32::Foundation::LocalFree;
        let args = [
            "demo.exe", "", r#"abc"d"#, r#"a b\"#, "x y", r#"x\\"q"#, "雪",
        ];
        let line: Vec<_> = args
            .iter()
            .map(|s| quote(s))
            .collect::<Vec<_>>()
            .join(" ")
            .encode_utf16()
            .chain([0])
            .collect();
        unsafe {
            let mut count = 0;
            let argv = CommandLineToArgvW(line.as_ptr(), &mut count);
            assert!(!argv.is_null());
            assert_eq!(count as usize, args.len());
            for (i, expected) in args.iter().enumerate() {
                let wide: Vec<_> = expected.encode_utf16().chain([0]).collect();
                assert_eq!(std::slice::from_raw_parts(*argv.add(i), wide.len()), wide);
            }
            LocalFree(argv.cast());
        }
    }
}
