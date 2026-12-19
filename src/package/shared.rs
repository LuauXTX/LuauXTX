//! Check and decode the bundle before committing to a candidate. Any
//! rejection before execute is safe to retry with the next installation.
use crate::launcher;
use libloading::Library;
use std::ffi::{CStr, CString, c_char, c_void};

type Handle = *mut c_void;
type Execute = unsafe extern "C" fn(Handle, usize, *const *const c_char) -> i32;
type ErrorFn = unsafe extern "C" fn(Handle) -> *const c_char;
type Shutdown = unsafe extern "C" fn(Handle);
type Version = unsafe extern "C" fn() -> u32;
type StringVersion = unsafe extern "C" fn() -> *const c_char;

pub struct Runtime {
    _lib: Library,
    handle: Handle,
    execute: Execute,
    error: ErrorFn,
    shutdown: Shutdown,
}

impl Runtime {
    pub fn prepare(lib: Library, payload: &[u8]) -> Result<Self, String> {
        let incompatible = |e: libloading::Error| format!("incompatible shared runtime: {e}");
        // SAFETY: trusted runtime, exact signatures from include/luauxtx.h.
        // Resolve every operation before init. The library owns the handle
        // and copies the bundle while the input slice is alive.
        unsafe {
            let abi = lib
                .get::<Version>(b"luauxtx_abi_version")
                .map_err(incompatible)?();
            if abi != launcher::ABI_VERSION {
                return Err(format!(
                    "incompatible shared runtime ABI {abi}, expected {}",
                    launcher::ABI_VERSION
                ));
            }
            if let Ok(release) = lib.get::<StringVersion>(b"luauxtx_runtime_version") {
                let version = release();
                let luau = lib
                    .get::<StringVersion>(b"luauxtx_luau_version")
                    .map_err(incompatible)?();
                if version.is_null()
                    || CStr::from_ptr(version).is_empty()
                    || luau.is_null()
                    || CStr::from_ptr(luau)
                        != CStr::from_bytes_until_nul(launcher::REVISION).unwrap()
                {
                    return Err("incompatible Luau revision or invalid release".into());
                }
                for (name, expected) in [
                    ("luauxtx_bundle_version", launcher::BUNDLE_VERSION),
                    ("luauxtx_bytecode_version", launcher::BYTECODE[0].into()),
                    (
                        "luauxtx_bytecode_type_version",
                        launcher::BYTECODE[1].into(),
                    ),
                ] {
                    let found = lib.get::<Version>(name.as_bytes()).map_err(incompatible)?();
                    if found != expected {
                        return Err(format!("incompatible {name}: {found}, expected {expected}"));
                    }
                }
            }
            let init = *lib
                .get::<unsafe extern "C" fn() -> Handle>(b"luauxtx_init")
                .map_err(incompatible)?;
            let load = *lib
                .get::<unsafe extern "C" fn(Handle, *const u8, usize) -> i32>(
                    b"luauxtx_load_bundle",
                )
                .map_err(incompatible)?;
            let execute = *lib
                .get::<Execute>(b"luauxtx_execute")
                .map_err(incompatible)?;
            let error = *lib
                .get::<ErrorFn>(b"luauxtx_last_error")
                .map_err(incompatible)?;
            let shutdown = *lib
                .get::<Shutdown>(b"luauxtx_shutdown")
                .map_err(incompatible)?;
            let handle = init();
            if handle.is_null() {
                return Err("shared runtime initialization failed".into());
            }
            let runtime = Self {
                _lib: lib,
                handle,
                execute,
                error,
                shutdown,
            };
            if load(handle, payload.as_ptr(), payload.len()) != 0 {
                return Err(runtime.message());
            }
            Ok(runtime)
        }
    }

    fn message(&self) -> String {
        // SAFETY: the library and handle are live until drop.
        unsafe {
            let p = (self.error)(self.handle);
            if p.is_null() {
                "shared runtime failed".into()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
    }

    pub fn execute(self, args: &[CString]) -> Result<(), String> {
        let argv = args.iter().map(|a| a.as_ptr()).collect::<Vec<_>>();
        // SAFETY: execute borrows the strings for the duration of this call.
        let status = unsafe { (self.execute)(self.handle, argv.len(), argv.as_ptr()) };
        let result = if status == 0 {
            Ok(())
        } else {
            Err(self.message())
        };
        // Execution may install process-lifetime callbacks/TLS. Keep the DLL
        // mapped, but always release its handle exactly once.
        unsafe { (self.shutdown)(self.handle) };
        std::mem::forget(self);
        result
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        // SAFETY: a prepared but unexecuted handle still owns the library.
        unsafe { (self.shutdown)(self.handle) };
    }
}
