//! Keep VM values on the local executor. Each operation, including a whole
//! directory scan, uses one blocking job and one Promise completion.
use mlua::{Error, Function, IntoLua, IntoLuaMulti, Lua, Result, Table, Value};
use std::{fs, io, path::Path, time::UNIX_EPOCH};

mod check;
mod write;
pub(super) use write::rename_path;

pub(super) fn error_parts(e: io::Error) -> (&'static str, Option<i32>, String) {
    use io::ErrorKind::*;
    let raw = e.raw_os_error();
    let code = match e.kind() {
        NotFound => "ENOENT",
        AlreadyExists => "EEXIST",
        NotADirectory => "ENOTDIR",
        IsADirectory => "EISDIR",
        DirectoryNotEmpty => "ENOTEMPTY",
        CrossesDevices => "EXDEV",
        StorageFull => "ENOSPC",
        ResourceBusy | ExecutableFileBusy => "EBUSY",
        InvalidInput | InvalidData => "EINVAL",
        Unsupported => "ENOTSUP",
        PermissionDenied => "EACCES",
        _ => "EIO",
    };
    #[cfg(windows)]
    let code = match raw {
        Some(1314) => "EPERM",
        Some(1223) => "ECANCELED",
        Some(6) => "EBADF",
        Some(32 | 33) => "EBUSY",
        Some(1921) => "ELOOP",
        Some(17) => "EXDEV",
        Some(39 | 112) => "ENOSPC",
        Some(145) => "ENOTEMPTY",
        Some(267) => "ENOTDIR",
        Some(123 | 161) => "EINVAL",
        _ => code,
    };
    #[cfg(unix)]
    let code = match raw.map(rustix::io::Errno::from_raw_os_error) {
        Some(rustix::io::Errno::PERM) => "EPERM",
        Some(rustix::io::Errno::LOOP) => "ELOOP",
        _ => code,
    };
    let message = if code == "EXDEV" {
        format!("Cannot rename across filesystems: {e}")
    } else {
        e.to_string()
    };
    (code, raw, message)
}

pub(super) fn run<T: IntoLuaMulti + Send + 'static>(
    resolve: Function,
    reject: Function,
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<()> {
    tokio::task::spawn_local(async move {
        let result = tokio::task::spawn_blocking(work)
            .await
            .unwrap_or_else(|e| Err(io::Error::other(e)));
        super::settle(match result {
            Ok(value) => resolve.call(value),
            Err(e) => reject.call(error_parts(e)),
        });
    });
    Ok(())
}

pub(super) fn extract(
    path: &Path,
    overwrite: bool,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    check::check(path, true, true, true, false)?;
    write::atomic_write(path, overwrite, write)
}

pub(super) fn bytes(value: Value) -> Result<Vec<u8>> {
    match value {
        Value::Buffer(buf) => Ok(buf.to_vec()),
        Value::String(s) => Ok(s.as_bytes().to_vec()),
        _ => Err(Error::runtime("expected string or buffer contents")),
    }
}

pub(super) fn install(lua: &Lua, native: &Table) -> Result<()> {
    native.set(
        "fs_read",
        lua.create_function(|_, (path, ok, err): (String, Function, Function)| {
            run(ok, err, move || fs::read_to_string(path))
        })?,
    )?;
    native.set(
        "fs_write",
        lua.create_function(
            |_,
             (path, data, overwrite, atomic, ok, err): (
                String,
                Value,
                bool,
                bool,
                Function,
                Function,
            )| {
                let data = bytes(data)?;
                run(ok, err, move || {
                    write::write(Path::new(&path), &data, overwrite, atomic)
                })
            },
        )?,
    )?;
    native.set(
        "fs_read_sync",
        lua.create_function(|lua, path: String| match fs::read_to_string(path) {
            Ok(data) => data.into_lua_multi(lua),
            Err(e) => (Value::Nil, error_parts(e)).into_lua_multi(lua),
        })?,
    )?;
    native.set(
        "fs_write_sync",
        lua.create_function(|lua, (path, data): (String, Value)| {
            match fs::write(path, bytes(data)?) {
                Ok(()) => ().into_lua_multi(lua),
                Err(e) => error_parts(e).into_lua_multi(lua),
            }
        })?,
    )?;
    native.set(
        "fs_exists",
        lua.create_function(|_, path: String| Ok(Path::new(&path).exists()))?,
    )?;
    native.set(
        "fs_mkdir",
        lua.create_function(
            |_, (path, recursive, ok, err): (String, bool, Function, Function)| {
                run(ok, err, move || {
                    if recursive {
                        fs::create_dir_all(path)
                    } else {
                        fs::create_dir(path)
                    }
                })
            },
        )?,
    )?;
    native.set(
        "fs_rename",
        lua.create_function(
            |_, (from, to, overwrite, ok, err): (String, String, bool, Function, Function)| {
                run(ok, err, move || {
                    rename_path(Path::new(&from), Path::new(&to), overwrite)
                })
            },
        )?,
    )?;
    native.set(
        "fs_symlink",
        lua.create_function(
            |_, (target, path, ok, err): (String, String, Function, Function)| {
                run(ok, err, move || {
                    create_symlink(Path::new(&target), Path::new(&path))
                })
            },
        )?,
    )?;
    native.set(
        "fs_remove",
        lua.create_function(
            |_, (path, recursive, ok, err): (String, bool, Function, Function)| {
                run(ok, err, move || {
                    let metadata = fs::symlink_metadata(&path)?;
                    #[cfg(windows)]
                    if reparse(&metadata)
                        && metadata.file_attributes()
                            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY
                            != 0
                    {
                        return fs::remove_dir(path);
                    }
                    if !metadata.is_dir() {
                        fs::remove_file(path)
                    } else if recursive {
                        fs::remove_dir_all(path)
                    } else {
                        fs::remove_dir(path)
                    }
                })
            },
        )?,
    )?;
    native.set(
        "fs_copy",
        lua.create_function(
            |_, (from, to, recursive, ok, err): (String, String, bool, Function, Function)| {
                run(ok, err, move || {
                    copy_path(Path::new(&from), Path::new(&to), recursive)
                })
            },
        )?,
    )?;
    native.set(
        "fs_read_dir",
        lua.create_function(
            |_, (path, metadata, follow, ok, err): (String, bool, bool, Function, Function)| {
                if !metadata {
                    return run(ok, err, move || {
                        fs::read_dir(path)?
                            .map(|item| Ok(item?.file_name().to_string_lossy().into_owned()))
                            .collect::<io::Result<Vec<_>>>()
                    });
                }
                run(ok, err, move || {
                    fs::read_dir(path)?
                        .map(|item| {
                            let entry = item?;
                            let name = entry.file_name().to_string_lossy().into_owned();
                            let mut info = entry.metadata()?;
                            if follow && (info.is_symlink() || reparse(&info)) {
                                info = fs::metadata(entry.path())?;
                            }
                            Ok(Stat {
                                name: Some(name),
                                info,
                            })
                        })
                        .collect::<io::Result<Vec<_>>>()
                })
            },
        )?,
    )?;
    native.set(
        "fs_stat",
        lua.create_function(
            |_, (path, follow, ok, err): (String, bool, Function, Function)| {
                run(ok, err, move || {
                    if follow {
                        fs::metadata(path)
                    } else {
                        fs::symlink_metadata(path)
                    }
                    .map(|info| Stat { name: None, info })
                })
            },
        )?,
    )?;
    native.set(
        "fs_check_path",
        lua.create_function(
            |_,
             (path, links, reparse, missing, recursive, ok, err): (
                String,
                bool,
                bool,
                bool,
                bool,
                Function,
                Function,
            )| {
                run(ok, err, move || {
                    check::check(Path::new(&path), links, reparse, missing, recursive)
                })
            },
        )?,
    )?;
    native.set(
        "fs_realpath",
        lua.create_function(|_, (path, ok, err): (String, Function, Function)| {
            run(ok, err, move || {
                fs::canonicalize(path).map(|p| p.to_string_lossy().into_owned())
            })
        })?,
    )?;
    Ok(())
}

#[cfg(windows)]
use std::os::windows::fs::MetadataExt;

fn reparse(info: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        info.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
    }
    #[cfg(not(windows))]
    {
        let _ = info;
        false
    }
}

struct Stat {
    name: Option<String>,
    info: fs::Metadata,
}

impl IntoLua for Stat {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        let m = self.info;
        let t = lua.create_table_with_capacity(0, 9)?;
        if let Some(name) = self.name {
            t.raw_set("name", name)?;
        }
        t.raw_set("isFile", m.is_file())?;
        t.raw_set("isDirectory", m.is_dir())?;
        t.raw_set("isSymlink", m.is_symlink())?;
        t.raw_set("isReparsePoint", reparse(&m))?;
        t.raw_set("size", m.len())?;
        for (key, time) in [
            ("createdAt", m.created()),
            ("modifiedAt", m.modified()),
            ("accessedAt", m.accessed()),
        ] {
            if let Ok(time) = time {
                let seconds = time
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs_f64())
                    .unwrap_or_else(|e| -e.duration().as_secs_f64());
                t.raw_set(key, seconds)?;
            }
        }
        Ok(Value::Table(t))
    }
}

fn copy_path(source: &Path, destination: &Path, recursive: bool) -> io::Result<()> {
    if fs::metadata(source)?.is_file() {
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(source, destination)?;
        return Ok(());
    }
    if !recursive {
        return Err(io::Error::new(
            io::ErrorKind::IsADirectory,
            "source is a directory; pass recursive=true",
        ));
    }
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        copy_path(&entry.path(), &destination.join(entry.file_name()), true)?;
    }
    Ok(())
}

#[cfg(windows)]
fn create_symlink(target: &Path, path: &Path) -> io::Result<()> {
    if target.is_dir() {
        std::os::windows::fs::symlink_dir(target, path)
    } else {
        std::os::windows::fs::symlink_file(target, path)
    }
}
#[cfg(unix)]
fn create_symlink(target: &Path, path: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, path)
}
