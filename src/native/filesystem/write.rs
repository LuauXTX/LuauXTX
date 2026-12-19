use std::{
    fs,
    io::{self, Write},
    path::Path,
};

#[cfg(windows)]
fn no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let mut units: Vec<_> = path.as_os_str().encode_wide().collect();
        if units.contains(&0) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "NUL in path"));
        }
        units.push(0);
        Ok(units)
    }
    let from = wide(from)?;
    let to = wide(to)?;
    // SAFETY: both inputs are live, NUL-terminated UTF-16 strings. Neither
    // MOVEFILE_REPLACE_EXISTING nor MOVEFILE_COPY_ALLOWED is set.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    // renameat2(RENAME_NOREPLACE) or renameatx_np(RENAME_EXCL).
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)?;
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn no_replace(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "atomic no-replace rename unavailable",
    ))
}

pub(crate) fn rename_path(from: &Path, to: &Path, overwrite: bool) -> io::Result<()> {
    let attempt = || {
        if overwrite {
            fs::rename(from, to)
        } else {
            no_replace(from, to)
        }
    };
    // Preserve package installs' retries for brief sharing locks. This runs
    // exclusively on the blocking pool, never on the VM executor.
    #[cfg(windows)]
    for delay in [25, 50, 100, 200, 400, 800] {
        match attempt() {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                std::thread::sleep(std::time::Duration::from_millis(delay))
            }
            result => return result,
        }
    }
    attempt()
}

pub(super) fn write(path: &Path, data: &[u8], overwrite: bool, atomic: bool) -> io::Result<()> {
    if !atomic {
        if overwrite {
            return fs::write(path, data);
        }
        return fs::File::create_new(path)?.write_all(data);
    }
    atomic_write(path, overwrite, |file| file.write_all(data))
}

pub(super) fn atomic_write(
    path: &Path,
    overwrite: bool,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    // Never clean up a name that we failed to reserve.
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "expected file path"))?;
    let temp = parent.join(format!(".luauxtx-{}.tmp", uuid::Uuid::new_v4()));
    let mut file = fs::File::create_new(&temp)?;
    let written = write(&mut file);
    drop(file);
    let result = written.and_then(|()| rename_path(&temp, path, overwrite));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}
