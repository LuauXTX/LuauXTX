use super::*;
use mlua::UserDataMethods;
use std::{
    cell::RefCell,
    sync::atomic::{AtomicUsize, Ordering},
};
use tokio_util::sync::CancellationToken;
pub(super) static ACTIVE: AtomicUsize = AtomicUsize::new(0);
#[derive(Clone, Copy)]
pub(super) struct Config {
    pub mode: Mode,
    pub allow_ffi: bool,
    pub allow_ipc: bool,
}

// No VM references cross the boundary. A shared budget bounds cyclic graphs,
// repeated references, deep nesting and oversize binary messages.
enum Wire {
    Bool(bool),
    Number(f64),
    Bytes(Vec<u8>, bool),
    Table(Vec<(Wire, Wire)>),
}
impl Wire {
    fn encode(v: Value, depth: u8, budget: &mut usize) -> LuaResult<Self> {
        let len = match &v {
            Value::String(s) => s.as_bytes().len(),
            Value::Buffer(b) => b.len(),
            _ => 0,
        };
        *budget = budget
            .checked_sub(64 + len)
            .filter(|_| depth < 64)
            .ok_or_else(|| LuaError::runtime("worker message too large or cyclic"))?;
        Ok(match v {
            Value::Integer(n) => Self::Number(n as f64),
            Value::Number(n) => Self::Number(n),
            Value::Boolean(b) => Self::Bool(b),
            Value::Buffer(b) => Self::Bytes(b.to_vec(), true),
            Value::String(s) => Self::Bytes(s.as_bytes().to_vec(), false),
            Value::Table(t) if t.metatable().is_none() => {
                let mut out = Vec::new();
                for pair in t.pairs::<Value, Value>() {
                    let (k, v) = pair?;
                    if !matches!(
                        k,
                        Value::String(_) | Value::Integer(_) | Value::Boolean(_) | Value::Number(_)
                    ) {
                        return Err(LuaError::runtime("unsupported worker table key"));
                    }
                    out.push((
                        Self::encode(k, depth + 1, budget)?,
                        Self::encode(v, depth + 1, budget)?,
                    ))
                }
                Self::Table(out)
            }
            _ => {
                return Err(LuaError::runtime(
                    "expected a worker message (boolean, number, binary string, buffer or plain table)",
                ));
            }
        })
    }
    fn decode(self, lua: &Lua) -> LuaResult<Value> {
        Ok(match self {
            Self::Bool(b) => Value::Boolean(b),
            Self::Number(n) => Value::Number(n),
            Self::Bytes(b, true) => Value::Buffer(lua.create_buffer(b)?),
            Self::Bytes(b, false) => Value::String(lua.create_string(b)?),
            Self::Table(items) => {
                let t = lua.create_table()?;
                for (k, v) in items {
                    t.raw_set(k.decode(lua)?, v.decode(lua)?)?
                }
                Value::Table(t)
            }
        })
    }
}
// Pools capture a message on submission, even when its worker is busy.
struct Packet(Wire);
impl UserData for Packet {}
fn encode(v: Value) -> LuaResult<Wire> {
    Wire::encode(v, 0, &mut (16 * 1024 * 1024))
}
type Status = tokio::sync::watch::Receiver<Option<Result<(), String>>>;
struct Port {
    tx: RefCell<Option<mpsc::Sender<Wire>>>,
    rx: Mutex<mpsc::Receiver<Wire>>,
    cancel: CancellationToken,
    status: Option<Status>,
}
impl Drop for Port {
    fn drop(&mut self) {
        if self.status.is_some() {
            self.cancel.cancel()
        }
    }
}
async fn join(mut status: Status) -> LuaResult<()> {
    let done = status
        .wait_for(Option::is_some)
        .await
        .map_err(|_| LuaError::runtime("worker terminated unexpectedly"))?
        .clone()
        .unwrap();
    done.map_err(LuaError::runtime)
}
impl UserData for Port {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("send", |_, s, v: Value| {
            let packet = match v {
                Value::UserData(u) if u.is::<Packet>() => u.take::<Packet>()?.0,
                value => encode(value)?,
            };
            s.tx.borrow()
                .as_ref()
                .ok_or_else(|| LuaError::runtime("worker closed"))?
                .try_send(packet)
                .map_err(|e| LuaError::runtime(e.to_string()))
        });
        m.add_async_method("receive", |lua, s, ()| async move {
            let mut rx = s.rx.lock().await;
            match rx.recv().await {
                Some(v) => v.decode(&lua),
                None => {
                    if let Some(status) = &s.status {
                        join(status.clone()).await?
                    }
                    Ok(Value::Nil)
                }
            }
        });
        m.add_method("close", |_, s, ()| {
            s.tx.borrow_mut().take();
            Ok(())
        });
        m.add_method("cancel", |_, s, ()| {
            s.cancel.cancel();
            Ok(())
        });
        m.add_method("cancelled", |_, s, ()| Ok(s.cancel.is_cancelled()));
        m.add_async_method("join", |_, s, ()| async move {
            join(
                s.status
                    .clone()
                    .ok_or_else(|| LuaError::runtime("cannot join self"))?,
            )
            .await
        });
    }
}
// Keep native thread handles until VM teardown, including in a shared runtime.
// A dropped worker requests cancellation immediately. Never detach an executing
// worker when the host process unloads the runtime DLL.
#[derive(Default)]
struct Workers(RefCell<Vec<(CancellationToken, std::thread::JoinHandle<()>)>>);
impl Drop for Workers {
    fn drop(&mut self) {
        let list = self.0.get_mut();
        for (stop, _) in list.iter() {
            stop.cancel();
        }
        for (_, handle) in list.drain(..) {
            let _ = handle.join();
        }
    }
}
struct LocalPort(Option<Port>);
fn run(
    path: PathBuf,
    config: Config,
    bundle: Option<Arc<Bundle>>,
    port: Port,
) -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let cancel = port.cancel.clone();
    let lua = config.mode.new_vm().map_err(|e| e.to_string())?;
    lua.set_app_data(config);
    lua.set_app_data(LocalPort(Some(port)));
    if let Some(b) = bundle.clone() {
        lua.set_app_data(b);
    }
    let interrupt = cancel.clone();
    lua.set_interrupt(move |_| {
        if interrupt.is_cancelled() {
            Err(LuaError::runtime("worker cancelled"))
        } else {
            Ok(mlua::VmState::Continue)
        }
    });
    let local = LocalSet::new();
    rt.block_on(local.run_until(async {
        install_host_apis(&lua, &path, &[], config.allow_ffi)?;
        let work = async {
            let handler = load_script(&lua, &path, bundle.as_deref())?
                .call_async::<Value>(())
                .await?;
            if let Value::Function(handler) = handler {
                lua.load(
                    r#"
                    local thread = require("@xtx/thread")
                    local run = ...
                    while true do
                        local job = thread.receive():await()
                        if job == nil then break end
                        thread.send(run(job))
                    end
                "#,
                )
                .call_async::<()>(handler)
                .await?;
            }
            Ok::<(), LuaError>(())
        };
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(LuaError::runtime("worker cancelled")),
            result = work => result,
        }
    }))
    .map_err(|e| e.to_string())
}
pub(super) fn install(lua: &Lua, l: ModuleLoader, root: PathBuf) -> LuaResult<()> {
    let config = lua.app_data_ref::<Config>().map(|c| *c).unwrap_or(Config {
        mode: Mode::Disabled,
        allow_ffi: false,
        allow_ipc: false,
    });
    lua.set_app_data(Workers::default());
    let n = l.native.clone();
    n.set(
        "packet",
        lua.create_function(|_, v: Value| encode(v).map(Packet))?,
    )?;
    if config.allow_ipc {
        ipc::install(lua, &n)?;
    }
    n.set(
        "cores",
        std::thread::available_parallelism().map_or(1, usize::from),
    )?;
    if let Some(port) = lua.app_data_mut::<LocalPort>().and_then(|mut p| p.0.take()) {
        n.set("parent", port)?;
        let proc: Table = n.get("process")?;
        for name in ["chdir", "exit"] {
            proc.set(
                name,
                lua.create_function(|_, _: MultiValue| {
                    Err::<(), _>(LuaError::runtime(
                        "process-wide operation unavailable in worker",
                    ))
                })?,
            )?;
        }
        n.set("gfx", Value::Nil)?;
    }
    n.set(
        "worker",
        lua.create_function(move |lua, spec: String| {
            let key = modules::resolve(&l, &root, &spec)?;
            if key.starts_with("@luauxtx/") {
                return Err(LuaError::runtime("expected worker script"));
            }
            let (send, requests) = mpsc::channel(32);
            let (responses, recv) = mpsc::channel(32);
            let cancel = CancellationToken::new();
            let worker = Port {
                tx: RefCell::new(Some(responses)),
                rx: Mutex::new(requests),
                cancel: cancel.clone(),
                status: None,
            };
            let (done, status) = tokio::sync::watch::channel(None);
            let bundle = l.bundle.clone();
            let handle = std::thread::Builder::new()
                .name("luauxtx-worker".into())
                .stack_size(4 * 1024 * 1024)
                .spawn(move || {
                    ACTIVE.fetch_add(1, Ordering::Relaxed);
                    let result = run(key.into(), config, bundle, worker);
                    ACTIVE.fetch_sub(1, Ordering::Relaxed);
                    done.send_replace(Some(result));
                })?;
            let active = lua.app_data_ref::<Workers>().unwrap();
            let mut handles = active.0.borrow_mut();
            handles.retain(|(_, h)| !h.is_finished());
            handles.push((cancel.clone(), handle));
            Ok(Port {
                tx: RefCell::new(Some(send)),
                rx: Mutex::new(recv),
                cancel,
                status: Some(status),
            })
        })?,
    )
}
