//! Call-scoped libffi closures. Native code must finish all invocations before returning.
use std::{
    cell::RefCell,
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
    sync::atomic::{AtomicBool, Ordering},
    thread::{self, ThreadId},
};

use libffi::raw;
use mlua::{Error, Function, Lua, MultiValue, Result, Value};

use super::signature::{Kind, Signature};

pub struct Callback<'a> {
    closure: *mut c_void,
    pub code: *mut c_void,
    state: Box<State<'a>>,
}

struct State<'a> {
    thread: ThreadId,
    wrong_thread: AtomicBool,
    result_size: usize,
    lua: &'a Lua,
    function: Function,
    signature: &'a Signature,
    error: RefCell<Option<Error>>,
}

impl<'a> Callback<'a> {
    pub fn new(lua: &'a Lua, signature: &'a Signature, value: &Value) -> Result<Self> {
        let function = value
            .as_function()
            .ok_or_else(|| Error::runtime("expected a Luau callback"))?;
        let state = Box::new(State {
            thread: thread::current().id(),
            wrong_thread: AtomicBool::new(false),
            result_size: match signature.result {
                Kind::Scalar(s) => s.return_size(),
                Kind::Void => 0,
                _ => unreachable!(),
            },
            lua,
            function: function.clone(),
            signature,
            error: RefCell::new(None),
        });
        let mut code = ptr::null_mut();
        // libffi may provide distinct writable and executable mappings.
        let closure = unsafe { raw::ffi_closure_alloc(size_of::<raw::ffi_closure>(), &mut code) };
        if closure.is_null() {
            return Err(Error::runtime("could not allocate FFI callback"));
        }
        let callback = Self {
            closure,
            code,
            state,
        };
        // State is boxed at a stable address and the CIF outlives this closure.
        let status = unsafe {
            raw::ffi_prep_closure_loc(
                closure.cast(),
                signature.cif.as_raw_ptr(),
                Some(dispatch),
                ptr::from_ref(&*callback.state).cast_mut().cast(),
                code,
            )
        };
        if status != raw::ffi_status_FFI_OK {
            return Err(Error::runtime("could not prepare FFI callback"));
        }
        Ok(callback)
    }

    pub fn check(&self) -> Result<()> {
        if self.state.wrong_thread.load(Ordering::Acquire) {
            return Err(Error::runtime("FFI callback invoked on a different thread"));
        }
        if let Some(error) = self.state.error.take() {
            return Err(error);
        }
        Ok(())
    }
}

impl Drop for Callback<'_> {
    fn drop(&mut self) {
        unsafe { raw::ffi_closure_free(self.closure) }
    }
}

unsafe extern "C" fn dispatch(
    _: *mut raw::ffi_cif,
    result: *mut c_void,
    args: *mut *mut c_void,
    data: *mut c_void,
) {
    // On other threads touch only immutable metadata and the atomic flag.
    // All error paths leave a zero result and defer the error until ffi_call returns.
    let state = unsafe { &*data.cast::<State>() };
    if state.result_size != 0 {
        unsafe { result.write_bytes(0, state.result_size) };
    }
    if thread::current().id() != state.thread {
        state.wrong_thread.store(true, Ordering::Release);
        return;
    }
    if state.error.borrow().is_some() {
        return;
    }
    let outcome = catch_unwind(AssertUnwindSafe(|| -> Result<()> {
        let mut values = MultiValue::new();
        for (i, kind) in state.signature.args.iter().enumerate() {
            let Kind::Scalar(s) = kind else {
                unreachable!()
            };
            // libffi supplies one pointer per declared argument.
            values.push_back(unsafe { s.read(state.lua, (*args.add(i)).cast(), false)? });
        }
        let value: Value = state.function.call(values)?;
        if let Kind::Scalar(s) = state.signature.result {
            unsafe { s.write(result.cast(), &value, true)? };
        }
        Ok(())
    }));
    match outcome {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            state.error.replace(Some(error));
        }
        Err(_) => {
            state
                .error
                .replace(Some(Error::runtime("panic during FFI callback")));
        }
    }
}
