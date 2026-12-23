use super::*;
use mlua::UserDataMethods;
use std::io;
use tokio_util::sync::CancellationToken;

#[cfg(windows)]
mod platform {
    use super::*;
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };
    fn path(name: &str) -> String {
        format!(r"\\.\pipe\LuauXTX-{name}")
    }
    fn create(name: &str, first: bool) -> io::Result<NamedPipeServer> {
        use windows_sys::Win32::{
            Foundation::LocalFree,
            Security::{
                Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW,
                SECURITY_ATTRIBUTES,
            },
        };
        let acl: Vec<u16> = "D:P(A;;GA;;;OW)\0".encode_utf16().collect();
        let mut attr = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: 0,
        };
        // Owner only, non-inheritable. Windows copies the descriptor during CreateNamedPipe.
        unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                acl.as_ptr(),
                1,
                &mut attr.lpSecurityDescriptor,
                std::ptr::null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let result = ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(
                    path(name),
                    (&mut attr as *mut SECURITY_ATTRIBUTES).cast(),
                );
            LocalFree(attr.lpSecurityDescriptor);
            result
        }
    }
    pub struct Listener(String, NamedPipeServer);
    impl Listener {
        pub fn new(name: String) -> io::Result<Self> {
            let server = create(&name, true)?;
            Ok(Self(name, server))
        }
        pub async fn accept(&mut self) -> io::Result<NamedPipeServer> {
            self.1.connect().await?;
            Ok(std::mem::replace(&mut self.1, create(&self.0, false)?))
        }
    }
    pub async fn connect(name: String) -> io::Result<NamedPipeClient> {
        ClientOptions::new().open(path(&name))
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use tokio::net::{UnixListener, UnixStream};
    fn path(name: String) -> io::Result<PathBuf> {
        let uid = rustix::process::geteuid().as_raw();
        let dir = Path::new("/tmp").join(format!("luauxtx-{uid}"));
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => (),
        }
        let meta = dir.symlink_metadata()?;
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
            return Err(io::Error::other("unsafe IPC directory"));
        }
        Ok(dir.join(name))
    }
    pub struct Listener(PathBuf, UnixListener);
    impl Listener {
        pub fn new(name: String) -> io::Result<Self> {
            let p = path(name)?;
            let l = UnixListener::bind(&p)?;
            Ok(Self(p, l))
        }
        pub async fn accept(&mut self) -> io::Result<UnixStream> {
            Ok(self.1.accept().await?.0)
        }
    }
    impl Drop for Listener {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    pub async fn connect(name: String) -> io::Result<UnixStream> {
        UnixStream::connect(path(name)?).await
    }
}

struct Server(Mutex<Option<platform::Listener>>, CancellationToken);
fn check(name: &str) -> LuaResult<()> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(LuaError::runtime(
            "expected 1..64 letters, digits, _ or - for local IPC name",
        ));
    }
    Ok(())
}
fn pair(
    stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + 'static,
) -> (pipes::Reader, pipes::Writer) {
    let (r, w) = tokio::io::split(stream);
    (pipes::reader(r), pipes::writer(w))
}
impl UserData for Server {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_async_method("accept", |_, s, ()| async move {
            let mut lock = s.0.lock().await;
            let server = lock
                .as_mut()
                .ok_or_else(|| LuaError::runtime("IPC server closed"))?;
            tokio::select! {
                biased;
                _ = s.1.cancelled() => Err(LuaError::runtime("IPC server closed")),
                result = server.accept() => Ok(pair(result?)),
            }
        });
        m.add_async_method("close", |_, s, ()| async move {
            s.1.cancel();
            s.0.lock().await.take();
            Ok(())
        });
    }
}
pub(super) fn install(lua: &Lua, n: &Table) -> LuaResult<()> {
    n.set(
        "ipc_listen",
        lua.create_function(|_, name: String| {
            check(&name)?;
            Ok(Server(
                Mutex::new(Some(platform::Listener::new(name)?)),
                CancellationToken::new(),
            ))
        })?,
    )?;
    n.set(
        "ipc_connect",
        lua.create_async_function(|_, name: String| async move {
            check(&name)?;
            Ok(pair(platform::connect(name).await?))
        })?,
    )
}
