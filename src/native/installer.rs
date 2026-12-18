use super::{Bundle, filesystem};
use mlua::{Error, Function, Lua, Result, Table};
use sha2::{Digest, Sha256};
use std::{io, path::Path, sync::Arc};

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
) -> io::Result<()> {
    if !crate::package::valid_key(name) {
        return Err(invalid("expected a normalized project-relative asset path"));
    }
    let bytes = bundle
        .asset(name)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "unknown embedded asset"))?;
    if let Some(hash) = digest {
        if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(invalid("expected a SHA-256 hex digest"));
        }
        if !format!("{:x}", Sha256::digest(bytes)).eq_ignore_ascii_case(hash) {
            return Err(invalid("asset SHA-256 checksum mismatch"));
        }
    }
    filesystem::extract(path, bytes, overwrite)
}

pub(super) fn install(lua: &Lua, native: &Table, process: &Table) -> Result<()> {
    if let Some(bundle) = lua.app_data_ref::<Arc<Bundle>>().map(|b| b.clone()) {
        let index = bundle.clone();
        native.set(
            "asset_exists",
            lua.create_function(move |_, name: String| Ok(index.asset(&name).is_some()))?,
        )?;
        native.set(
            "asset_extract",
            lua.create_function(
                move |_,
                      (name, path, overwrite, digest, ok, err): (
                    String,
                    String,
                    bool,
                    Option<String>,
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
                    filesystem::run(ok, err, move || {
                        extract(&bundle, &name, &absolute?, overwrite, digest.as_deref())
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
                windows::folder(&_name).map_err(Error::external)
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

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        mem::size_of,
        ptr::{null, null_mut},
    };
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
    pub fn folder(name: &str) -> io::Result<String> {
        let id = match name {
            "ProgramFiles" => FOLDERID_ProgramFiles,
            "ProgramFilesX86" => FOLDERID_ProgramFilesX86,
            "ProgramData" => FOLDERID_ProgramData,
            "LocalAppData" => FOLDERID_LocalAppData,
            "RoamingAppData" => FOLDERID_RoamingAppData,
            "StartMenu" => FOLDERID_StartMenu,
            "CommonStartMenu" => FOLDERID_CommonStartMenu,
            "Programs" => FOLDERID_Programs,
            "CommonPrograms" => FOLDERID_CommonPrograms,
            "Desktop" => FOLDERID_Desktop,
            "PublicDesktop" => FOLDERID_PublicDesktop,
            "Documents" => FOLDERID_Documents,
            "Downloads" => FOLDERID_Downloads,
            "Profile" => FOLDERID_Profile,
            "Windows" => FOLDERID_Windows,
            "System" => FOLDERID_System,
            _ => return Err(invalid("unknown Windows known folder")),
        };
        // SAFETY: the shell allocates a terminated path with the COM allocator.
        unsafe {
            let mut path = null_mut();
            let hr = SHGetKnownFolderPath(&id, KF_FLAG_DONT_VERIFY as u32, null_mut(), &mut path);
            let result = if hr < 0 || path.is_null() {
                Err(io::Error::other(format!(
                    "SHGetKnownFolderPath({name}) failed: {hr:#x}"
                )))
            } else {
                let mut len = 0;
                while *path.add(len) != 0 {
                    len += 1;
                }
                String::from_utf16(std::slice::from_raw_parts(path, len))
                    .map_err(|_| invalid("invalid UTF-16 folder name"))
            };
            CoTaskMemFree(path.cast());
            result
        }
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
