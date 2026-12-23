use super::*;
use mlua::UserDataMethods;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_util::sync::CancellationToken;

type ReadBox = Box<dyn AsyncRead + Unpin + Send>;
type WriteBox = Box<dyn AsyncWrite + Unpin + Send>;
pub(super) struct Reader(Mutex<Option<ReadBox>>, CancellationToken);
pub(super) struct Writer(Mutex<Option<WriteBox>>, CancellationToken);
pub(super) fn reader(r: impl AsyncRead + Unpin + Send + 'static) -> Reader {
    Reader(Mutex::new(Some(Box::new(r))), CancellationToken::new())
}
pub(super) fn writer(w: impl AsyncWrite + Unpin + Send + 'static) -> Writer {
    Writer(Mutex::new(Some(Box::new(w))), CancellationToken::new())
}
impl UserData for Reader {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_async_method("read", |lua, this, n: Option<usize>| async move {
            let mut lock = this.0.lock().await;
            let Some(r) = lock.as_mut() else {
                return Ok(None);
            };
            let mut b = vec![0; files::chunk(n)?];
            let len = tokio::select! {
                biased;
                _ = this.1.cancelled() => return Err(LuaError::runtime("read cancelled")),
                n = r.read(&mut b) => n?,
            };
            if len == 0 {
                lock.take();
                Ok(None)
            } else {
                Ok(Some(lua.create_string(&b[..len])?))
            }
        });
        m.add_async_method("close", |_, this, ()| async move {
            this.1.cancel();
            this.0.lock().await.take();
            Ok(())
        });
    }
}
impl UserData for Writer {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_async_method("write", |_, this, data: Value| async move {
            let data = filesystem::bytes(data)?;
            let mut lock = this.0.lock().await;
            let w = lock
                .as_mut()
                .ok_or_else(|| LuaError::runtime("write after close"))?;
            tokio::select! {
                biased;
                _ = this.1.cancelled() => return Err(LuaError::runtime("write cancelled")),
                result = w.write_all(&data) => result?,
            };
            Ok(data.len())
        });
        m.add_async_method("close", |_, this, ()| async move {
            this.1.cancel();
            if let Some(mut w) = this.0.lock().await.take() {
                w.shutdown().await?
            }
            Ok(())
        });
    }
}

type Exit = Result<(i32, bool, bool), String>;
struct Child(
    CancellationToken,
    tokio::sync::watch::Receiver<Option<Exit>>,
);
impl Drop for Child {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
impl UserData for Child {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("terminate", |_, this, ()| {
            this.0.cancel();
            Ok(())
        });
        m.add_async_method("wait", |lua, this, ()| async move {
            let mut rx = this.1.clone();
            let (code, timeout, terminated) = rx
                .wait_for(Option::is_some)
                .await
                .map_err(LuaError::external)?
                .clone()
                .unwrap()
                .map_err(LuaError::runtime)?;
            let t = lua.create_table()?;
            t.set("code", code)?;
            t.set("timedOut", timeout)?;
            t.set("terminated", terminated)?;
            Ok(t)
        });
    }
}
fn start(
    _: &Lua,
    (name, args, opts): (String, Option<Vec<String>>, Option<Table>),
) -> LuaResult<(Child, Option<u32>, Writer, Reader, Reader)> {
    let mut cmd = std::process::Command::new(name);
    cmd.args(args.unwrap_or_default());
    let mut timeout = None;
    if let Some(o) = &opts {
        timeout = o.get::<Option<u32>>("timeoutMs")?;
        if o.get::<Option<bool>>("clearEnv")?.unwrap_or(false) {
            cmd.env_clear();
        }
    }
    configure_process_command(&mut cmd, opts)?;
    use std::process::Stdio;
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = tokio::process::Command::from(cmd)
        .kill_on_drop(true)
        .spawn()?;
    let pid = child.id();
    let input = writer(child.stdin.take().unwrap());
    let output = reader(child.stdout.take().unwrap());
    let errors = reader(child.stderr.take().unwrap());
    let (tx, rx) = tokio::sync::watch::channel(None);
    let stop = CancellationToken::new();
    let cancel = stop.clone();
    tokio::spawn(async move {
        let deadline = Duration::from_millis(timeout.unwrap_or_default().into());
        let timed = tokio::select! {
            status = child.wait() => {
                tx.send_replace(Some(status.map(|s| (s.code().unwrap_or(-1),false,false)).map_err(|e| e.to_string())));
                return;
            }
            _ = cancel.cancelled() => false,
            _ = tokio::time::sleep(deadline), if timeout.is_some() => true,
        };
        let _ = child.start_kill();
        let result = child.wait().await;
        tx.send_replace(Some(
            result
                .map(|s| (s.code().unwrap_or(-1), timed, true))
                .map_err(|e| e.to_string()),
        ));
    });
    Ok((Child(stop, rx), pid, input, output, errors))
}
pub(super) fn install(lua: &Lua, n: &Table) -> LuaResult<()> {
    n.set("interactive", lua.create_function(start)?)
}
