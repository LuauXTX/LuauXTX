//! Host ABI for a trusted launcher, also declared in include/luauxtx.h.
//! Callers own input buffers and must serialize access to each opaque handle.
use super::{Bundle, launcher};
use std::{
    ffi::{CStr, CString, c_char},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice,
    sync::Arc,
};

pub struct Runtime {
    bundle: Option<Arc<Bundle>>,
    error: CString,
}

// Searchable without loading or executing a possibly foreign architecture.
#[unsafe(no_mangle)]
pub static luauxtx_runtime_template_v1: launcher::Slot =
    launcher::runtime_template(launcher::TARGET);

#[unsafe(no_mangle)]
pub static luauxtx_runtime_info_v1: [u8; 96] = launcher::runtime_info();

#[unsafe(no_mangle)]
pub extern "C" fn luauxtx_abi_version() -> u32 {
    launcher::ABI_VERSION
}

#[unsafe(no_mangle)]
pub extern "C" fn luauxtx_runtime_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn luauxtx_luau_version() -> *const c_char {
    launcher::REVISION.as_ptr().cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn luauxtx_bundle_version() -> u32 {
    launcher::BUNDLE_VERSION
}

#[unsafe(no_mangle)]
pub extern "C" fn luauxtx_bytecode_version() -> u32 {
    launcher::BYTECODE[0].into()
}

#[unsafe(no_mangle)]
pub extern "C" fn luauxtx_bytecode_type_version() -> u32 {
    launcher::BYTECODE[1].into()
}

#[unsafe(no_mangle)]
pub extern "C" fn luauxtx_init() -> *mut Runtime {
    Box::into_raw(Box::new(Runtime {
        bundle: None,
        error: CString::default(),
    }))
}

// SAFETY: callers of the C interface supply a live, exclusively held handle.
unsafe fn invoke(
    handle: *mut Runtime,
    action: impl FnOnce(&mut Runtime) -> Result<(), String>,
) -> i32 {
    let Some(runtime) = (unsafe { handle.as_mut() }) else {
        return 1;
    };
    runtime.error = CString::default();
    match catch_unwind(AssertUnwindSafe(|| action(runtime)))
        .unwrap_or_else(|_| Err("runtime panic".into()))
    {
        Ok(()) => 0,
        Err(e) => {
            runtime.error = CString::new(e.replace('\0', "\\0")).unwrap_or_default();
            1
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn luauxtx_load_bundle(
    handle: *mut Runtime,
    bytes: *const u8,
    len: usize,
) -> i32 {
    // SAFETY: a trusted host provides len initialized bytes for this call.
    unsafe {
        invoke(handle, |rt| {
            rt.bundle = None;
            if bytes.is_null() || len == 0 || len > launcher::LIMIT {
                return Err("invalid bundle buffer".into());
            }
            let bytes = slice::from_raw_parts(bytes, len);
            rt.bundle = Some(Arc::new(Bundle::decode(bytes.to_vec(), true)?));
            Ok(())
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn luauxtx_execute(
    handle: *mut Runtime,
    argc: usize,
    argv: *const *const c_char,
) -> i32 {
    // SAFETY: argv is an array of argc nonnull terminated UTF-8 strings.
    unsafe {
        invoke(handle, |rt| {
            let app = rt.bundle.clone().ok_or("no application bundle loaded")?;
            if argc > 1_000_000 || (argc > 0 && argv.is_null()) {
                return Err("invalid argument array".into());
            }
            let mut args = Vec::with_capacity(argc);
            for i in 0..argc {
                let p = *argv.add(i);
                if p.is_null() {
                    return Err("null argument".into());
                }
                args.push(
                    CStr::from_ptr(p)
                        .to_str()
                        .map_err(|e| e.to_string())?
                        .to_owned(),
                );
            }
            app.execute(args)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn luauxtx_last_error(handle: *const Runtime) -> *const c_char {
    // SAFETY: the handle and its error storage remain owned by the runtime.
    unsafe { handle.as_ref() }.map_or(ptr::null(), |rt| rt.error.as_ptr())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn luauxtx_shutdown(handle: *mut Runtime) {
    if !handle.is_null() {
        // SAFETY: takes ownership of one live handle returned by init.
        drop(unsafe { Box::from_raw(handle) });
    }
}
