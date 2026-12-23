// Raw addresses are never marshalled through a Luau number. The owner and any
// enclosing view handles travel with derived pointers, including native aliases.
use std::{
    ffi::{CStr, CString, c_void},
    ptr,
    rc::Rc,
};

use libloading::Library;
use mlua::{
    AnyUserData, Error, Lua, Result, Table, UserData, UserDataMethods, UserDataRef, UserDataRefMut,
    Value,
};

use super::scalar::integer;

const MAX_BYTES: usize = 64 * 1024 * 1024;

struct Memory {
    // Round up for alignment, but only expose the requested byte range.
    words: Option<Vec<u128>>,
    padding: usize,
    size: usize,
}

fn index(value: &Value) -> Result<usize> {
    usize::try_from(integer(value)?).map_err(|_| Error::runtime("invalid FFI byte count or offset"))
}

impl Memory {
    fn alloc(_: &Lua, (size, alignment): (Value, Option<Value>)) -> Result<Self> {
        let alignment = alignment
            .as_ref()
            .map(index)
            .transpose()?
            .unwrap_or(align_of::<u128>());
        if !alignment.is_power_of_two() || alignment > 65536 {
            return Err(Error::runtime(
                "FFI alignment must be a power of two up to 65536",
            ));
        }
        let size = index(&size)?;
        if !(1..=MAX_BYTES).contains(&size) {
            return Err(Error::runtime(
                "FFI allocation must be between 1 byte and 64 MiB",
            ));
        }
        let len = (size + alignment - 1).div_ceil(size_of::<u128>());
        let mut words = Vec::<u128>::new();
        words.try_reserve_exact(len).map_err(Error::external)?;
        words.resize(len, 0);
        Ok(Self {
            padding: words.as_ptr().cast::<u8>().align_offset(alignment),
            words: Some(words),
            size,
        })
    }
}

impl UserData for Memory {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_function("read", read);
        methods.add_function("write", write);
        methods.add_method_mut("free", |_, mem, ()| {
            mem.words
                .take()
                .ok_or_else(|| Error::runtime("FFI memory already freed"))?;
            Ok(())
        });
    }
}

struct View(Option<Pointer>);

impl UserData for View {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_function("read", read);
        methods.add_function("write", write);
        methods.add_method_mut("release", |_, view, ()| {
            view.0.take().ok_or_else(released)?;
            Ok(())
        });
    }
}

fn released() -> Error {
    Error::runtime("FFI view already released")
}
fn overflow() -> Error {
    Error::runtime("FFI pointer arithmetic overflow")
}
fn bounds() -> Error {
    Error::runtime("FFI memory access out of bounds")
}

#[derive(Clone)]
enum Owner {
    Memory(AnyUserData),
    Text(Rc<CString>),
    External,
    Library { _keep_alive: Rc<Library> },
}

#[derive(Clone)]
struct Pointer {
    address: *mut c_void,
    owner: Owner,
    // Inclusive address range for pointer arithmetic. End is one-past.
    region: Option<(usize, usize)>,
    // Each view holds its parent, so nested views share one lifetime chain.
    view: Option<AnyUserData>,
}

impl UserData for Pointer {}

impl Pointer {
    fn new(address: *mut c_void, owner: Owner, size: Option<usize>) -> Result<Self> {
        let mut p = Self {
            address,
            owner,
            region: None,
            view: None,
        };
        if let Some(size) = size {
            p.limit(size)?;
        }
        Ok(p)
    }
    fn limit(&mut self, size: usize) -> Result<()> {
        let start = self.address.addr();
        let end = start.checked_add(size).ok_or_else(overflow)?;
        self.check(start, end)?;
        self.region = Some((start, end));
        Ok(())
    }
    fn check(&self, start: usize, end: usize) -> Result<()> {
        if start == 0 {
            return Err(Error::runtime("null FFI pointer"));
        }
        if self
            .region
            .is_some_and(|(base, limit)| start < base || end > limit)
        {
            return Err(bounds());
        }
        Ok(())
    }
    fn range(&self, offset: usize, len: usize, write: bool) -> Result<*mut u8> {
        let start = self
            .address
            .addr()
            .checked_add(offset)
            .ok_or_else(overflow)?;
        let end = start.checked_add(len).ok_or_else(overflow)?;
        self.check(start, end)?;
        if len > isize::MAX as usize {
            return Err(overflow());
        }
        if write && matches!(self.owner, Owner::Text(_)) {
            return Err(Error::runtime("read-only FFI string memory"));
        }
        Ok(self.address.with_addr(start).cast())
    }
}

struct Pin {
    handle: AnyUserData,
    borrow: UserDataRefMut<Memory>,
    start: *mut c_void,
}

// Hold userdata borrows through calls (including callbacks). Deduplicate
// mutable pins so memmove and calls with two aliases can share an allocation.
#[derive(Default)]
pub struct Pins {
    memory: Vec<Pin>,
    views: Vec<UserDataRef<View>>,
    inputs: Vec<Pointer>,
}

impl Pins {
    fn pin(&mut self, handle: &AnyUserData) -> Result<(*mut c_void, usize)> {
        if let Some(pin) = self.memory.iter().find(|p| p.handle == *handle) {
            return Ok((pin.start, pin.borrow.size));
        }
        let mut borrow = handle.borrow_mut::<Memory>()?;
        let padding = borrow.padding;
        let start = borrow
            .words
            .as_mut()
            .ok_or_else(|| Error::runtime("FFI memory already freed"))?
            .as_mut_ptr()
            .cast::<u8>()
            .wrapping_add(padding)
            .cast();
        let size = borrow.size;
        self.memory.push(Pin {
            handle: handle.clone(),
            borrow,
            start,
        });
        Ok((start, size))
    }

    fn resolve(&mut self, value: &Value) -> Result<Pointer> {
        let mut p = match value {
            Value::Nil => return Err(Error::runtime("null FFI pointer")),
            Value::UserData(handle) if handle.is::<Memory>() => {
                let (start, size) = self.pin(handle)?;
                return Pointer::new(start, Owner::Memory(handle.clone()), Some(size));
            }
            Value::UserData(handle) if handle.is::<Pointer>() => {
                handle.borrow::<Pointer>()?.clone()
            }
            Value::UserData(handle) if handle.is::<View>() => {
                let mut p = handle.borrow::<View>()?.0.clone().ok_or_else(released)?;
                p.view = Some(handle.clone());
                p
            }
            _ => {
                return Err(Error::runtime(
                    "expected FFI memory, borrowed view or opaque pointer",
                ));
            }
        };
        let mut parent = p.view.clone();
        while let Some(view) = parent {
            let guard = view.borrow::<View>()?;
            parent = guard.0.as_ref().ok_or_else(released)?.view.clone();
            self.views.push(guard);
        }
        if let Owner::Memory(memory) = &p.owner {
            p.address = self.pin(memory)?.0.with_addr(p.address.addr());
        }
        Ok(p)
    }

    pub fn pointer(&mut self, value: &Value) -> Result<*mut c_void> {
        if value.is_nil() {
            return Ok(ptr::null_mut());
        }
        let p = self.resolve(value)?;
        let address = p.address;
        self.inputs.push(p);
        Ok(address)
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
        let size = string.as_bytes_with_nul().len();
        self.inputs
            .push(Pointer::new(address, Owner::Text(string), Some(size))?);
        Ok(address)
    }

    // Prefer the tightest known bounds if multiple arguments alias one region.
    fn input(&self, address: *mut c_void) -> Result<Option<&Pointer>> {
        let addr = address.addr();
        let known = self
            .inputs
            .iter()
            .filter(|p| p.region.is_some_and(|(a, b)| a <= addr && addr <= b))
            .min_by_key(|p| p.region.map(|(a, b)| b - a));
        if known.is_some() {
            return Ok(known);
        }
        // A view must not turn another address in a pinned allocation into
        // an unchecked, writable library pointer.
        for pin in &self.memory {
            if addr.wrapping_sub(pin.start.addr()) <= pin.borrow.size {
                return Err(bounds());
            }
        }
        for p in &self.inputs {
            if let Owner::Text(s) = &p.owner
                && addr.wrapping_sub(s.as_ptr().addr()) <= s.as_bytes_with_nul().len()
            {
                return Err(bounds());
            }
        }
        Ok(self.inputs.iter().find(|p| p.address == address))
    }

    /// Outside known inputs the caller must guarantee a live, terminated C string.
    pub unsafe fn returned_string(&self, lua: &Lua, address: *mut c_void) -> Result<Value> {
        let text = if let Some((_, end)) = self.input(address)?.and_then(|p| p.region) {
            let left = end - address.addr();
            if left > isize::MAX as usize {
                return Err(overflow());
            }
            let bytes = unsafe { std::slice::from_raw_parts(address.cast::<u8>(), left) };
            CStr::from_bytes_until_nul(bytes)
                .map_err(|_| Error::runtime("unterminated FFI string in input buffer"))?
        } else {
            unsafe { CStr::from_ptr(address.cast()) }
        };
        Ok(Value::String(lua.create_string(text.to_bytes())?))
    }

    pub fn returned(&self, lua: &Lua, address: *mut c_void, lib: &Rc<Library>) -> Result<Value> {
        let pointer = if let Some(input) = self.input(address)? {
            Pointer {
                address,
                ..input.clone()
            }
        } else {
            Pointer::new(
                address,
                Owner::Library {
                    _keep_alive: lib.clone(),
                },
                None,
            )?
        };
        Ok(Value::UserData(lua.create_userdata(pointer)?))
    }
}

fn read(lua: &Lua, (value, offset, length): (Value, Value, Value)) -> Result<mlua::LuaString> {
    let mut pins = Pins::default();
    let p = pins.resolve(&value)?;
    let len = index(&length)?;
    let src = p.range(index(&offset)?, len, false)?;
    if len > MAX_BYTES {
        return Err(Error::runtime("FFI read exceeds 64 MiB; read in chunks"));
    }
    // For external pointers the caller guarantees readable initialized bytes.
    lua.create_string(unsafe { std::slice::from_raw_parts(src, len) })
}

fn write(_: &Lua, (value, offset, data): (Value, Value, Value)) -> Result<()> {
    let mut pins = Pins::default();
    let p = pins.resolve(&value)?;
    let offset = index(&offset)?;
    let put = |bytes: &[u8]| -> Result<()> {
        let dst = p.range(offset, bytes.len(), true)?;
        // The caller guarantees external destinations are live and writable.
        unsafe { ptr::copy(bytes.as_ptr(), dst, bytes.len()) };
        Ok(())
    };
    match data {
        Value::String(s) => put(&s.as_bytes()),
        Value::Buffer(b) => put(&b.to_vec()),
        _ => Err(Error::runtime("expected an FFI byte string or buffer")),
    }
}

pub fn install(lua: &Lua, module: &Table) -> Result<()> {
    module.set("alloc", lua.create_function(Memory::alloc)?)?;
    module.set(
        "writePointer",
        lua.create_function(
            |lua, (slot, value, offset): (Value, Value, Option<Value>)| {
                let mut pins = Pins::default();
                let target = pins.resolve(&slot)?;
                let dst = target.range(
                    offset.as_ref().map(index).transpose()?.unwrap_or(0),
                    size_of::<*mut c_void>(),
                    true,
                )?;
                let address = pins.pointer(&value)?;
                // Weak references avoid self/cross-allocation ownership cycles. Never
                // reinterpret an expired managed target as an unchecked foreign address.
                if let Owner::Memory(owner) = &target.owner {
                    let key = format!("slot:{:p}", dst);
                    if address.is_null() {
                        owner.set_named_user_value(&key, Value::Nil)?;
                    } else {
                        let data = lua.create_table()?;
                        data.raw_set("bytes", lua.create_string(address.addr().to_ne_bytes())?)?;
                        data.raw_set("ref", value)?;
                        let meta = lua.create_table()?;
                        meta.set("__mode", "v")?;
                        data.set_metatable(Some(meta))?;
                        owner.set_named_user_value(&key, data)?;
                    }
                }
                // SAFETY: range checked the whole slot, including packed/unaligned fields.
                unsafe { dst.cast::<*mut c_void>().write_unaligned(address) }
                Ok(())
            },
        )?,
    )?;
    module.set(
        "readPointer",
        lua.create_function(|lua, (slot, offset): (Value, Option<Value>)| {
            let mut pins = Pins::default();
            let source = pins.resolve(&slot)?;
            let src = source.range(
                offset.as_ref().map(index).transpose()?.unwrap_or(0),
                size_of::<*mut c_void>(),
                false,
            )?;
            let address = unsafe { src.cast::<*mut c_void>().read_unaligned() };
            if address.is_null() {
                return Ok(None);
            }
            if let Owner::Memory(owner) = &source.owner
                && let Some(data) =
                    owner.named_user_value::<Option<Table>>(&format!("slot:{:p}", src))?
                && *data.raw_get::<mlua::LuaString>("bytes")?.as_bytes()
                    == address.addr().to_ne_bytes()
            {
                let v = data.raw_get::<Value>("ref")?;
                if v.is_nil() {
                    return Err(Error::runtime("expired pointer slot target"));
                }
                let p = pins.resolve(&v)?;
                if p.address != address {
                    return Err(Error::runtime("invalid pointer slot target"));
                }
                return Ok(Some(lua.create_userdata(p)?));
            }
            pins.inputs.push(source);
            let p = if let Some(p) = pins.input(address)? {
                Pointer {
                    address,
                    ..p.clone()
                }
            } else {
                Pointer::new(address, Owner::External, None)?
            };
            Ok(Some(lua.create_userdata(p)?))
        })?,
    )?;
    module.set("read", lua.create_function(read)?)?;
    module.set("write", lua.create_function(write)?)?;
    module.set(
        "copy",
        lua.create_function(|_, (dest, source, len): (Value, Value, Value)| {
            let mut pins = Pins::default();
            let size = index(&len)?;
            let dst = pins.resolve(&dest)?.range(0, size, true)?;
            let src = pins.resolve(&source)?.range(0, size, false)?;
            // Like memmove, overlapping ranges are permitted.
            unsafe { ptr::copy(src, dst, size) };
            Ok(())
        })?,
    )?;
    module.set(
        "offset",
        lua.create_function(|_, (value, bytes): (Value, Value)| {
            let mut pins = Pins::default();
            let mut p = pins.resolve(&value)?;
            let step = isize::try_from(integer(&bytes)?).map_err(|_| overflow())?;
            let addr = p
                .address
                .addr()
                .checked_add_signed(step)
                .ok_or_else(overflow)?;
            p.check(addr, addr)?;
            p.address = p.address.with_addr(addr);
            Ok(p)
        })?,
    )?;
    module.set(
        "borrow",
        lua.create_function(|_, (value, size): (Value, Value)| {
            let mut pins = Pins::default();
            let mut p = pins.resolve(&value)?;
            p.limit(index(&size)?)?;
            Ok(View(Some(p)))
        })?,
    )?;
    Ok(())
}
