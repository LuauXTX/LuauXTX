//! Trusted native CLI only. The caller must provide the actual exported ABI and
//! respect pointer and callback lifetimes. A dynamic loader cannot verify either.
mod callback;
mod memory;
mod parser;
mod scalar;
mod signature;

use std::{ffi::c_void, mem::MaybeUninit, rc::Rc};

use libffi::raw;
use libloading::Library;
use mlua::{
    Error, Function, Lua, MetaMethod, MultiValue, Result, Table, UserData, UserDataMethods, Value,
};

use callback::Callback;
use memory::Pins;
use signature::{Kind, Signature};

type Export = unsafe extern "C" fn();

thread_local! {
    static LAST_ERROR: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[inline]
fn capture_error() {
    // Read the OS slot before even looking up our own thread-local storage.
    #[cfg(windows)]
    let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
    #[cfg(not(windows))]
    let code = std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32;
    LAST_ERROR.set(code);
}

struct Handle {
    library: Rc<Library>,
    bindings: Table,
}

pub fn module(lua: &Lua) -> Result<Table> {
    let module = lua.create_table()?;
    memory::install(lua, &module)?;
    signature::install_layout(lua,&module)?;
    module.set(
        "lastError",
        lua.create_function(|_, ()| Ok(LAST_ERROR.get()))?,
    )?;
    module.set(
        "load",
        lua.create_function(|lua, (path, specs): (String, Option<Table>)| {
            if path.is_empty() || path.contains('\0') {
                return Err(Error::runtime("invalid FFI library path"));
            }
            // Loading alone can run arbitrary library initialization code.
            let lib = unsafe { Library::new(&path) }
                .map_err(|e| Error::runtime(format!("cannot load library {path:?}: {e}")))?;
            let handle = Handle {
                library: Rc::new(lib),
                bindings: lua.create_table()?,
            };
            if let Some(specs) = specs {
                specs.for_each(|name: Value, spec: Value| {
                    let name = name
                        .as_string()
                        .ok_or_else(|| Error::runtime("FFI binding names must be strings"))?;
                    let name = name.to_str()?;
                    if &*name == "bind" {
                        return Err(Error::runtime(
                            "FFI binding name 'bind' is reserved for lib:bind",
                        ));
                    }
                    let function = handle.bind(lua, &name, spec)?;
                    handle.bindings.raw_set(&*name, function)
                })?;
            }
            Ok(handle)
        })?,
    )?;
    Ok(module)
}

impl UserData for Handle {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("bind", |lua, handle, (name, spec): (String, Value)| {
            handle.bind(lua, &name, spec)
        });
        methods.add_meta_method(MetaMethod::Index, |_, handle, key: Value| {
            handle.bindings.raw_get::<Value>(key)
        });
    }
}

impl Handle {
    fn bind(&self, lua: &Lua, name: &str, spec: Value) -> Result<Function> {
        if name.is_empty() || name.contains('\0') {
            return Err(Error::runtime("invalid FFI symbol name"));
        }
        let descriptor = match spec {
            Value::Table(table) => Ok(table),
            Value::String(text) => parser::parse(lua, &text.to_str()?),
            _ => Err(Error::runtime("expected a signature string or table")),
        };
        let signature = descriptor
            .and_then(|table| Signature::parse(&table, false))
            .map_err(|e| Error::runtime(format!("invalid signature for {name:?}: {e}")))?;
        let library = self.library.clone();
        // The bound function keeps its library alive even after the handle is collected.
        let function = unsafe { library.get::<Option<Export>>(name.as_bytes()) }
            .map_err(|e| Error::runtime(format!("cannot resolve symbol {name:?}: {e}")))?
            .lift_option()
            .ok_or_else(|| Error::runtime(format!("null FFI symbol {name:?}")))?;
        let function = *function;
        let symbol = name.to_owned();
        lua.create_function(move |lua, values: MultiValue| {
            signature
                .call(lua, function, &library, values)
                .map_err(|e| Error::runtime(format!("FFI call {symbol:?}: {e}")))
        })
    }
}

// All supported fields are <= 8 bytes, with the final layout checked at bind time.
// Never read struct padding, which may be uninitialized on return.
const SLOT_SIZE: usize = signature::MAX_FIELDS * 8;
#[derive(Clone)]
#[repr(C, align(16))]
struct Slot([MaybeUninit<u8>; SLOT_SIZE]);

impl Slot {
    fn data(&mut self) -> *mut u8 {
        self.0.as_mut_ptr().cast()
    }
}

impl Signature {
    fn call(
        &self,
        lua: &Lua,
        function: Export,
        library: &Rc<Library>,
        values: MultiValue,
    ) -> Result<MultiValue> {
        if values.len() != self.args.len() {
            return Err(Error::runtime(format!(
                "expected {} FFI arguments, got {}",
                self.args.len(),
                values.len()
            )));
        }
        let mut pins = Pins::default();
        let mut callbacks = Vec::new();
        let mut slots = vec![Slot([MaybeUninit::new(0); SLOT_SIZE]); values.len()];
        let mut args = Vec::with_capacity(values.len());
        for (i, ((kind, value), slot)) in self.args.iter().zip(&values).zip(&mut slots).enumerate()
        {
            let dst = slot.data();
            // Each slot is aligned and sized for any validated argument.
            let mut marshal = || -> Result<()> {
                match kind {
                    Kind::Scalar(s) => unsafe { s.write(dst, value, false)? },
                    Kind::Struct(fields) => {
                        let table = signature::array(value, fields.len())?;
                        if table.raw_len() != fields.len() {
                            return Err(Error::runtime("wrong number of FFI struct fields"));
                        }
                        for (index, (offset, scalar)) in fields.iter().enumerate() {
                            let field = table.raw_get(index + 1)?;
                            unsafe { scalar.write(dst.add(*offset), &field, false)? };
                        }
                    }
                    Kind::String => unsafe { dst.cast::<*mut c_void>().write(pins.string(value)?) },
                    Kind::Pointer => unsafe {
                        dst.cast::<*mut c_void>().write(pins.pointer(value)?)
                    },
                    Kind::Callback(signature) => {
                        let callback = Callback::new(lua, signature, value)?;
                        unsafe { dst.cast::<*mut c_void>().write(callback.code) };
                        callbacks.push(callback);
                    }
                    Kind::Void => unreachable!(),
                }
                Ok(())
            };
            marshal().map_err(|e| {
                Error::runtime(format!("argument {} ({}): {e}", i + 1, value.type_name()))
            })?;
            args.push(dst.cast());
        }

        let mut output = Slot([MaybeUninit::new(0); SLOT_SIZE]);
        let src = output.data();
        // The trusted script declares the export's ABI. libffi may rewrite the
        // argument pointer array. Slots, pins and callback code live through return.
        unsafe {
            raw::ffi_call(
                self.cif.as_raw_ptr(),
                Some(function),
                src.cast(),
                args.as_mut_ptr(),
            )
        };
        capture_error();
        for callback in &callbacks {
            callback.check()?;
        }
        let value = match &self.result {
            Kind::Void => return Ok(MultiValue::new()),
            Kind::Scalar(s) => unsafe { s.read(lua, src, true)? },
            Kind::Struct(fields) => {
                let table = lua.create_table()?;
                for (i, (offset, scalar)) in fields.iter().enumerate() {
                    table.raw_set(i + 1, unsafe { scalar.read(lua, src.add(*offset), false)? })?;
                }
                Value::Table(table)
            }
            Kind::String | Kind::Pointer => {
                let address = unsafe { src.cast::<*mut c_void>().read() };
                if address.is_null() {
                    Value::Nil
                } else if matches!(self.result, Kind::String) {
                    // The library promises a readable NUL-terminated string.
                    unsafe { pins.returned_string(lua, address)? }
                } else {
                    pins.returned(lua, address, library)?
                }
            }
            Kind::Callback(_) => unreachable!(),
        };
        Ok(MultiValue::from_vec(vec![value]))
    }
}

#[cfg(all(test, windows))]
#[test]
fn native_error_snapshots_are_thread_local() {
    fn record(code: u32) -> Lua {
        let lua = Lua::new();
        lua.globals().set("ffi", module(&lua).unwrap()).unwrap();
        lua.load(
            r#"
            local api = ffi.load("kernel32.dll", {SetLastError = "system(u32) -> void"})
            api.SetLastError(...)
        "#,
        )
        .call::<()>(code)
        .unwrap();
        lua
    }
    fn snapshot(lua: &Lua) -> u32 {
        lua.load("return ffi.lastError()").eval().unwrap()
    }
    let first = record(123);
    std::thread::spawn(|| assert_eq!(snapshot(&record(456)), 456))
        .join()
        .unwrap();
    assert_eq!(snapshot(&first), 123);
}
