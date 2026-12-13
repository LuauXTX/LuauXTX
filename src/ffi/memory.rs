use std::{
    ffi::{CStr, CString, c_void},
    ptr,
    rc::Rc,
};

use libloading::Library;
use mlua::{
    AnyUserData, Error, Lua, LuaString, Result, UserData, UserDataMethods, UserDataRefMut, Value,
};

use super::scalar::integer;

pub struct Memory {
    // Round up for alignment, but only expose the requested byte range.
    words: Option<Vec<u128>>,
    size: usize,
}

fn index(value: &Value) -> Result<usize> {
    usize::try_from(integer(value)?).map_err(|_| Error::runtime("invalid FFI byte count or offset"))
}

impl Memory {
    pub fn alloc(_: &Lua, size: Value) -> Result<Self> {
        let size = index(&size)?;
        if !(1..=64 * 1024 * 1024).contains(&size) {
            return Err(Error::runtime(
                "FFI allocation must be between 1 byte and 64 MiB",
            ));
        }
        let len = size.div_ceil(size_of::<u128>());
        let mut words = Vec::new();
        words.try_reserve_exact(len).map_err(Error::external)?;
        words.resize(len, 0);
        Ok(Self {
            words: Some(words),
            size,
        })
    }

    fn range(&mut self, offset: usize, len: usize) -> Result<&mut [u8]> {
        let words = self
            .words
            .as_mut()
            .ok_or_else(|| Error::runtime("FFI memory already freed"))?;
        if offset > self.size || len > self.size - offset {
            return Err(Error::runtime("FFI memory access out of bounds"));
        }
        // All bytes are initialized, u128 has no padding, and we have exclusive access.
        Ok(unsafe {
            std::slice::from_raw_parts_mut(words.as_mut_ptr().cast::<u8>().add(offset), len)
        })
    }
}

impl UserData for Memory {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_mut("read", |lua, mem, (offset, len): (Value, Value)| {
            lua.create_string(mem.range(index(&offset)?, index(&len)?)?)
        });
        methods.add_method_mut("write", |_, mem, (offset, bytes): (Value, LuaString)| {
            let bytes = bytes.as_bytes();
            mem.range(index(&offset)?, bytes.len())?
                .copy_from_slice(&bytes);
            Ok(())
        });
        methods.add_method_mut("free", |_, mem, ()| {
            mem.words
                .take()
                .ok_or_else(|| Error::runtime("FFI memory already freed"))?;
            Ok(())
        });
    }
}

enum Owner {
    Memory(AnyUserData),
    Text(Rc<CString>),
    Library(Rc<Library>),
}

struct Pointer {
    address: *mut c_void,
    owner: Owner,
}

impl UserData for Pointer {}

struct Pin {
    handle: AnyUserData,
    borrow: UserDataRefMut<Memory>,
    start: *mut c_void,
}

// A live mutable userdata borrow also blocks a reentrant free from a callback.
#[derive(Default)]
pub struct Pins {
    memory: Vec<Pin>,
    strings: Vec<Rc<CString>>,
    opaque: Vec<(*mut c_void, Rc<Library>)>,
}

impl Pins {
    fn pin(&mut self, handle: &AnyUserData) -> Result<*mut c_void> {
        if let Some(pin) = self.memory.iter().find(|p| p.handle == *handle) {
            return Ok(pin.start);
        }
        let mut borrow = handle.borrow_mut::<Memory>()?;
        let size = borrow.size;
        let start = borrow.range(0, size)?.as_mut_ptr().cast();
        self.memory.push(Pin {
            handle: handle.clone(),
            borrow,
            start,
        });
        Ok(start)
    }

    pub fn pointer(&mut self, value: &Value) -> Result<*mut c_void> {
        match value {
            Value::Nil => Ok(ptr::null_mut()),
            Value::UserData(handle) if handle.is::<Memory>() => self.pin(handle),
            Value::UserData(handle) if handle.is::<Pointer>() => {
                let pointer = handle.borrow::<Pointer>()?;
                match &pointer.owner {
                    Owner::Memory(memory) => {
                        // Derive the pointer from the current exclusive borrow.
                        return Ok(self.pin(memory)?.with_addr(pointer.address.addr()));
                    }
                    Owner::Text(string) => self.strings.push(string.clone()),
                    Owner::Library(lib) => self.opaque.push((pointer.address, lib.clone())),
                }
                Ok(pointer.address)
            }
            _ => Err(Error::runtime("expected FFI memory, opaque pointer or nil")),
        }
    }

    pub fn string(&mut self, value: &Value) -> Result<*mut c_void> {
        let s = value
            .as_string()
            .ok_or_else(|| Error::runtime("expected an FFI string"))?;
        let string = Rc::new(
            CString::new(&*s.as_bytes())
                .map_err(|_| Error::runtime("embedded NUL in FFI string"))?,
        );
        let address = string.as_ptr().cast_mut().cast();
        self.strings.push(string);
        Ok(address)
    }

    fn input(&self, address: *mut c_void) -> Option<(Owner, usize)> {
        for pin in &self.memory {
            let offset = address.addr().wrapping_sub(pin.start.addr());
            if let Some(left) = pin.borrow.size.checked_sub(offset) {
                return Some((Owner::Memory(pin.handle.clone()), left));
            }
        }
        for text in &self.strings {
            let offset = address.addr().wrapping_sub(text.as_ptr().addr());
            if let Some(left) = text.as_bytes_with_nul().len().checked_sub(offset) {
                return Some((Owner::Text(text.clone()), left));
            }
        }
        None
    }

    /// Outside known inputs the caller must guarantee a live, terminated C string.
    pub unsafe fn returned_string(&self, lua: &Lua, address: *mut c_void) -> Result<Value> {
        let text = if let Some((_, left)) = self.input(address) {
            let bytes = unsafe { std::slice::from_raw_parts(address.cast::<u8>(), left) };
            CStr::from_bytes_until_nul(bytes)
                .map_err(|_| Error::runtime("unterminated FFI string in input buffer"))?
        } else {
            unsafe { CStr::from_ptr(address.cast()) }
        };
        Ok(Value::String(lua.create_string(text.to_bytes())?))
    }

    // Preserve the owner when a function returns a pointer into an input buffer.
    pub fn returned(&self, lua: &Lua, address: *mut c_void, lib: &Rc<Library>) -> Result<Value> {
        let owner = if let Some((owner, _)) = self.input(address) {
            owner
        } else {
            let library = self
                .opaque
                .iter()
                .find(|(p, _)| *p == address)
                .map_or(lib, |(_, lib)| lib);
            Owner::Library(library.clone())
        };
        Ok(Value::UserData(
            lua.create_userdata(Pointer { address, owner })?,
        ))
    }
}
