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
#[path = "../package/shared.rs"]
mod shared;

#[cfg(not(target_arch = "wasm32"))]
fn run() -> Result<(), String> {
    use std::{env, ffi::CString};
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
    #[cfg(windows)]
    let runtime = discovery::load(&library, |lib| shared::Runtime::prepare(lib, &payload))?;
    #[cfg(not(windows))]
    let runtime = {
        // SAFETY: explicit application-local path in a trusted installation.
        let lib = unsafe { libloading::Library::new(&library) }
            .map_err(|e| format!("cannot load shared runtime {}: {e}", library.display()))?;
        shared::Runtime::prepare(lib, &payload)?
    };
    drop(payload);
    // Once execution starts we must never retry and run application code twice.
    runtime.execute(&args)
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    if let Err(e) = run() {
        #[cfg(windows)]
        discovery::report(&e);
        #[cfg(not(windows))]
        eprintln!("luauxtx: {e}");
        std::process::exit(1)
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}
