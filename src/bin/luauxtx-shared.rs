//! Minimal prebuilt host. No static dependency on the Luau VM or the compiler.
#[cfg(windows)]
#[path = "../package/discovery.rs"]
mod discovery;
#[cfg(not(target_arch = "wasm32"))]
#[path = "../package/launcher.rs"]
mod launcher;
#[cfg(windows)]
#[path = "../winhost.rs"]
mod winhost;

#[cfg(not(target_arch = "wasm32"))]
fn run() -> Result<(), String> {
    use libloading::Library;
    use std::{
        env,
        ffi::{CStr, CString, c_char, c_void},
    };
    #[used]
    static SLOT: launcher::Slot = launcher::template(launcher::TARGET, true);
    let payload = launcher::read(&SLOT, true)?.ok_or("missing application bundle")?;
    let library = env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(format!(
            "{}luauxtx{}",
            env::consts::DLL_PREFIX,
            env::consts::DLL_SUFFIX
        ));
    let args = env::args_os()
        .skip(1)
        .map(|a| CString::new(a.to_string_lossy().as_bytes()).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let argv = args.iter().map(|a| a.as_ptr()).collect::<Vec<_>>();
    type Handle = *mut c_void;
    // SAFETY: only load trusted runtime locations, check the ABI before
    // resolving v1 functions and keep it loaded until the handle is destroyed.
    unsafe {
        #[cfg(windows)]
        let lib: Library = discovery::load(&library)?;
        #[cfg(not(windows))]
        let lib = Library::new(&library)
            .map_err(|e| format!("cannot load shared runtime {}: {e}", library.display()))?;
        let incompatible =
            |e: libloading::Error| format!("incompatible shared runtime (ABI 1 required): {e}");
        let version = lib
            .get::<unsafe extern "C" fn() -> u32>(b"luauxtx_abi_version")
            .map_err(incompatible)?();
        if version != 1 {
            return Err(format!(
                "incompatible shared runtime ABI {version}, expected 1"
            ));
        }
        let init = lib
            .get::<unsafe extern "C" fn() -> Handle>(b"luauxtx_init")
            .map_err(incompatible)?;
        let load = lib
            .get::<unsafe extern "C" fn(Handle, *const u8, usize) -> i32>(b"luauxtx_load_bundle")
            .map_err(incompatible)?;
        let execute = lib
            .get::<unsafe extern "C" fn(Handle, usize, *const *const c_char) -> i32>(
                b"luauxtx_execute",
            )
            .map_err(incompatible)?;
        let error = lib
            .get::<unsafe extern "C" fn(Handle) -> *const c_char>(b"luauxtx_last_error")
            .map_err(incompatible)?;
        let shutdown = lib
            .get::<unsafe extern "C" fn(Handle)>(b"luauxtx_shutdown")
            .map_err(incompatible)?;
        let handle = init();
        if handle.is_null() {
            return Err("shared runtime initialization failed".into());
        }
        let failed = load(handle, payload.as_ptr(), payload.len()) != 0;
        drop(payload);
        let result = if failed || execute(handle, argv.len(), argv.as_ptr()) != 0 {
            let message = error(handle);
            Err(if message.is_null() {
                "shared runtime failed".to_string()
            } else {
                CStr::from_ptr(message).to_string_lossy().into_owned()
            })
        } else {
            Ok(())
        };
        shutdown(handle);
        // Runtime libraries can register process-lifetime callbacks or TLS.
        // Keep the code mapped until process exit.
        std::mem::forget(lib);
        result
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    if let Err(e) = run() {
        eprintln!("luauxtx: {e}");
        std::process::exit(1)
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}
