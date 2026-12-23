use super::*;
use mlua::UserDataMethods;
use notify::{Event, EventKind, RecursiveMode, Watcher, event::ModifyKind};
use tokio::io::AsyncSeekExt;
use tokio_util::sync::CancellationToken;

pub(super) fn chunk(n: Option<usize>) -> LuaResult<usize> {
    let n = n.unwrap_or(65536);
    if !(1..=16 * 1024 * 1024).contains(&n) {
        return Err(LuaError::runtime("expected chunk size 1..16777216"));
    }
    Ok(n)
}
struct Handle(Mutex<Option<tokio::fs::File>>);
fn opened(file: &mut Option<tokio::fs::File>) -> LuaResult<&mut tokio::fs::File> {
    file.as_mut()
        .ok_or_else(|| LuaError::runtime("file is closed"))
}
impl UserData for Handle {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_async_method("read", |lua, this, n: Option<Value>| async move {
            let n = n
                .map(|v| {
                    usize::try_from(byte_position(v)?)
                        .map_err(|_| LuaError::runtime("invalid read length"))
                })
                .transpose()?;
            let mut bytes = vec![0; chunk(n)?];
            let mut lock = this.0.lock().await;
            let count = opened(&mut lock)?.read(&mut bytes).await?;
            if count == 0 {
                Ok(None)
            } else {
                Ok(Some(lua.create_string(&bytes[..count])?))
            }
        });
        m.add_async_method("write", |_, this, data: Value| async move {
            let data = filesystem::bytes(data)?;
            let mut lock = this.0.lock().await;
            let file = opened(&mut lock)?;
            file.write_all(&data).await?;
            file.flush().await?;
            Ok(data.len())
        });
        m.add_async_method(
            "seek",
            |_, this, (offset, origin): (Value, Option<String>)| async move {
                let offset = byte_position(offset)?;
                use std::io::SeekFrom::*;
                let pos = match origin.as_deref().unwrap_or("start") {
                    "start" if offset >= 0 => Start(offset as u64),
                    "current" => Current(offset),
                    "end" => End(offset),
                    _ => return Err(LuaError::runtime("invalid seek origin or position")),
                };
                let mut lock = this.0.lock().await;
                Ok(opened(&mut lock)?.seek(pos).await?)
            },
        );
        m.add_async_method("truncate", |_, this, size: Value| async move {
            let size = u64::try_from(byte_position(size)?)
                .map_err(|_| LuaError::runtime("invalid truncate size"))?;
            let mut lock = this.0.lock().await;
            Ok(opened(&mut lock)?.set_len(size).await?)
        });
        m.add_async_method("flush", |_, this, ()| async move {
            let mut lock = this.0.lock().await;
            Ok(opened(&mut lock)?.sync_data().await?)
        });
        m.add_async_method("close", |_, this, ()| async move {
            if let Some(mut f) = this.0.lock().await.take() {
                f.flush().await?
            }
            Ok(())
        });
    }
}

fn byte_position(v: Value) -> LuaResult<i64> {
    match v {
        Value::Integer(n) => Ok(n.into()),
        Value::Number(n) if n.fract() == 0.0 && n.abs() <= 9007199254740991.0 => Ok(n as i64),
        _ => Err(LuaError::runtime("expected exact integer file position")),
    }
}
struct Mapping(Option<memmap2::Mmap>);
impl UserData for Mapping {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("size", |_, this, ()| {
            this.0
                .as_ref()
                .map(|m| m.len())
                .ok_or_else(|| LuaError::runtime("mapping closed"))
        });
        m.add_method("read", |lua, this, (offset, n): (Value, Value)| {
            let index = |v| {
                usize::try_from(byte_position(v)?)
                    .map_err(|_| LuaError::runtime("invalid mapping range"))
            };
            let offset = index(offset)?;
            let n = index(n)?;
            let map = this
                .0
                .as_ref()
                .ok_or_else(|| LuaError::runtime("mapping closed"))?;
            let range = offset
                .checked_add(n)
                .and_then(|end| map.get(offset..end))
                .ok_or_else(|| LuaError::runtime("mapping range out of bounds"))?;
            lua.create_string(range)
        });
        m.add_method_mut("close", |_, this, ()| {
            this.0 = None;
            Ok(())
        });
    }
}
fn map_file(path: String) -> std::io::Result<Mapping> {
    let mut source = fs::File::open(path)?;
    if !source.metadata()?.is_file() {
        return Err(std::io::Error::other("expected regular file"));
    }
    // Never expose an mmap backed by a file other code can truncate (SIGBUS).
    let mut private = tempfile::tempfile()?;
    std::io::copy(&mut source, &mut private)?;
    // SAFETY: the anonymous backing file has no exported handle or writers.
    Ok(Mapping(Some(unsafe { memmap2::Mmap::map(&private)? })))
}

struct Watch {
    handle: std::cell::RefCell<Option<notify::RecommendedWatcher>>,
    rx: Mutex<mpsc::Receiver<notify::Result<Event>>>,
    stop: CancellationToken,
}
impl UserData for Watch {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("close", |_, this, ()| {
            this.stop.cancel();
            this.handle.borrow_mut().take();
            Ok(())
        });
        m.add_async_method("next", |lua, this, ()| async move {
            let mut rx = this.rx.lock().await;
            loop {
                let result =
                    tokio::select! {biased;_=this.stop.cancelled()=>return Ok(None),r=rx.recv()=>r};
                let event = result
                    .ok_or_else(|| LuaError::runtime("watch queue overflow or disconnected"))?
                    .map_err(LuaError::external)?;
                let kind = match event.kind {
                    EventKind::Create(_) => "create",
                    EventKind::Remove(_) => "delete",
                    EventKind::Modify(ModifyKind::Name(_)) => "rename",
                    EventKind::Modify(_) => "modify",
                    _ if event.need_rescan() => "rescan",
                    _ => continue,
                };
                let t = lua.create_table()?;
                t.set("kind", kind)?;
                let paths: Vec<_> = event
                    .paths
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                t.set("path", paths.last().cloned())?;
                if paths.len() > 1 {
                    t.set("oldPath", paths[0].clone())?;
                }
                t.set("paths", paths)?;
                return Ok(Some(t));
            }
        });
    }
}
pub(super) fn install(lua: &Lua, n: &Table) -> LuaResult<()> {
    n.set(
        "file_open",
        lua.create_async_function(|_, (path, mode): (String, String)| async move {
            let mut opts = tokio::fs::OpenOptions::new();
            match mode.as_str() {
                "r" => opts.read(true),
                "r+" => opts.read(true).write(true),
                "w" => opts.write(true).create(true).truncate(true),
                "wx" => opts.write(true).create_new(true),
                "w+" => opts.read(true).write(true).create(true).truncate(true),
                "a" => opts.append(true).create(true),
                _ => return Err(LuaError::runtime("invalid file mode")),
            };
            Ok(Handle(Mutex::new(Some(opts.open(path).await?))))
        })?,
    )?;
    n.set(
        "file_map",
        lua.create_async_function(|_, path: String| async move {
            Ok(tokio::task::spawn_blocking(move || map_file(path))
                .await
                .map_err(LuaError::external)??)
        })?,
    )?;
    n.set(
        "file_watch",
        lua.create_function(|_, (path, recursive): (String, bool)| {
            let (tx, rx) = mpsc::channel(1024);
            let mut sender = Some(tx);
            let mut handle = notify::recommended_watcher(move |e| {
                if sender.as_ref().is_some_and(|s| s.try_send(e).is_err()) {
                    sender = None;
                }
            })
            .map_err(LuaError::external)?;
            handle
                .watch(
                    Path::new(&path),
                    if recursive {
                        RecursiveMode::Recursive
                    } else {
                        RecursiveMode::NonRecursive
                    },
                )
                .map_err(LuaError::external)?;
            Ok(Watch {
                handle: std::cell::RefCell::new(Some(handle)),
                rx: Mutex::new(rx),
                stop: CancellationToken::new(),
            })
        })?,
    )?;
    Ok(())
}
