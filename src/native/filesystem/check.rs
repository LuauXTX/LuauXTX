use std::{io, path::Path};

struct Policy {
    links: bool,
    reparse: bool,
    missing: bool,
    recursive: bool,
}

pub(super) fn check(
    path: &Path,
    links: bool,
    reparse: bool,
    missing: bool,
    recursive: bool,
) -> io::Result<bool> {
    if path.as_os_str().is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty path"));
    }
    walk(
        path,
        Policy {
            links,
            reparse,
            missing,
            recursive,
        },
    )
}

fn refused(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!(
            "refusing symbolic link or reparse point at {}",
            path.display()
        ),
    )
}

#[cfg(windows)]
fn walk(path: &Path, policy: Policy) -> io::Result<bool> {
    use std::{
        fs,
        os::windows::fs::OpenOptionsExt,
        path::{Component, PathBuf, Prefix},
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    // Keep ancestors open without delete sharing while descending. This
    // prevents ordinary directory renames during inspection. It does not
    // prevent in-place reparse changes or protect a later operation.
    let open = |name: &Path| {
        fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(name)
    };
    let safe = |name: &Path, meta: &fs::Metadata, intermediate: bool| -> io::Result<bool> {
        let point = super::reparse(meta);
        if (policy.links && meta.is_symlink())
            || (policy.reparse && point)
            || (intermediate && (point || meta.is_symlink()))
        {
            return Err(refused(name));
        }
        Ok(!point && !meta.is_symlink() && meta.is_dir())
    };
    // Inspect original components before GetFullPathName can elide "..".
    if path.components().any(|part| part == Component::ParentDir) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "parent components are not allowed in checkPath",
        ));
    }
    let absolute = std::path::absolute(path)?;
    let mut parts = absolute.components().peekable();
    let mut current = PathBuf::new();
    match parts.next() {
        Some(Component::Prefix(p))
            if matches!(
                p.kind(),
                Prefix::Disk(_)
                    | Prefix::UNC(..)
                    | Prefix::VerbatimDisk(_)
                    | Prefix::VerbatimUNC(..)
            ) =>
        {
            current.push(p.as_os_str())
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a drive or UNC path",
            ));
        }
    }
    current.push(r"\");
    if parts.peek() == Some(&Component::RootDir) {
        parts.next();
    }
    let mut guards = Vec::new();
    loop {
        let handle = match open(&current) {
            Err(e)
                if policy.missing && e.kind() == io::ErrorKind::NotFound && !guards.is_empty() =>
            {
                return Ok(false);
            }
            result => result?,
        };
        let directory = safe(&current, &handle.metadata()?, parts.peek().is_some())?;
        guards.push(handle);
        let Some(part) = parts.next() else {
            if !policy.recursive || !directory {
                return Ok(true);
            }
            break;
        };
        if !directory {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                current.display().to_string(),
            ));
        }
        current.push(part);
    }
    let mut stack = vec![(fs::read_dir(&current)?, guards.pop().unwrap())];
    while let Some((dir, _)) = stack.last_mut() {
        let Some(next) = dir.next() else {
            stack.pop();
            continue;
        };
        let entry = next?;
        let name = entry.path();
        if safe(&name, &entry.metadata()?, false)? {
            let handle = open(&name)?;
            if safe(&name, &handle.metadata()?, false)? {
                stack.push((fs::read_dir(&name)?, handle));
            }
        }
    }
    Ok(true)
}

#[cfg(unix)]
fn walk(path: &Path, policy: Policy) -> io::Result<bool> {
    use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, open, openat, statat};
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt, path::Component};
    let _ = policy.reparse; // No Windows reparse attributes on Unix.
    let flags = OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW;
    #[cfg(target_os = "linux")]
    let search = flags | OFlags::PATH;
    #[cfg(not(target_os = "linux"))]
    let search = flags | OFlags::RDONLY;
    let mut fd = open(
        if path.is_absolute() { "/" } else { "." },
        search,
        Mode::empty(),
    )?;
    let mut parts = path.components().peekable();
    while let Some(part) = parts.next() {
        if matches!(part, Component::RootDir | Component::CurDir) {
            continue;
        }
        let name = part.as_os_str();
        let info = match statat(&fd, name, AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) if policy.missing => return Ok(false),
            result => result?,
        };
        let kind = FileType::from_raw_mode(info.st_mode);
        if kind == FileType::Symlink && (policy.links || parts.peek().is_some()) {
            return Err(refused(Path::new(name)));
        }
        if parts.peek().is_none() && (!policy.recursive || kind != FileType::Directory) {
            return Ok(true);
        }
        fd = openat(&fd, name, search, Mode::empty())?;
    }
    if !policy.recursive {
        return Ok(true);
    }
    let root = openat(&fd, ".", flags | OFlags::RDONLY, Mode::empty())?;
    let mut stack = vec![Dir::new(root)?];
    while let Some(dir) = stack.last_mut() {
        let Some(next) = dir.next() else {
            stack.pop();
            continue;
        };
        let entry = next?;
        let name = entry.file_name();
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        let info = statat(dir.fd()?, name, AtFlags::SYMLINK_NOFOLLOW)?;
        match FileType::from_raw_mode(info.st_mode) {
            FileType::Symlink if policy.links => {
                return Err(refused(Path::new(OsStr::from_bytes(name.to_bytes()))));
            }
            FileType::Directory => {
                let child = openat(dir.fd()?, name, flags | OFlags::RDONLY, Mode::empty())?;
                stack.push(Dir::new(child)?);
            }
            _ => {}
        }
    }
    Ok(true)
}
