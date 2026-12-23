use libffi::{
    middle::{Cif, FfiAbi, Type},
    raw,
};
use mlua::{Error, Result, Table, Value};

use super::scalar::Scalar;

pub const MAX_FIELDS: usize = 32;
pub const MAX_ARGS: usize = 64;

pub struct Signature {
    pub cif: Cif,
    pub args: Vec<Kind>,
    pub result: Kind,
}

pub enum Kind {
    Scalar(Scalar),
    Struct(Vec<(usize, Scalar)>),
    String,
    Pointer,
    Callback(Box<Signature>),
    Void,
}

fn abi(value: Value) -> Result<FfiAbi> {
    if value.is_nil() {
        return Ok(raw::ffi_abi_FFI_DEFAULT_ABI);
    }
    let name = value
        .as_string()
        .ok_or_else(|| Error::runtime("abi must be a string"))?;
    match &*name.to_str()? {
        "c" | "cdecl" => Ok(raw::ffi_abi_FFI_DEFAULT_ABI),
        #[cfg(all(windows, target_arch = "x86"))]
        "system" | "stdcall" => Ok(raw::ffi_abi_FFI_STDCALL),
        #[cfg(not(all(windows, target_arch = "x86")))]
        "system" => Ok(raw::ffi_abi_FFI_DEFAULT_ABI),
        #[cfg(target_arch = "x86_64")]
        "win64" => Ok(raw::ffi_abi_FFI_WIN64),
        #[cfg(all(unix, target_arch = "x86_64"))]
        "sysv64" => Ok(raw::ffi_abi_FFI_UNIX64),
        other => Err(Error::runtime(format!(
            "unsupported FFI abi {other:?} on this target"
        ))),
    }
}

fn keys(table: &Table, allowed: &[&str]) -> Result<()> {
    table.for_each(|key: Value, _: Value| {
        if let Value::String(ref key) = key
            && allowed.contains(&&*key.to_str()?)
        {
            return Ok(());
        }
        Err(Error::runtime(format!(
            "unexpected FFI signature key {key:?}"
        )))
    })
}

// raw_len alone may silently truncate a sparse or mixed table.
pub fn array(value: &Value, limit: usize) -> Result<&Table> {
    let table = value
        .as_table()
        .ok_or_else(|| Error::runtime("expected an FFI array"))?;
    let len = table.raw_len();
    if len > limit {
        return Err(Error::runtime(format!(
            "FFI array exceeds {limit} elements"
        )));
    }
    let mut count = 0;
    table.for_each(|key: Value, _: Value| {
        if !matches!(key, Value::Integer(i) if i > 0 && i as usize <= len) {
            return Err(Error::runtime("expected a dense FFI array"));
        }
        count += 1;
        Ok(())
    })?;
    if count != len {
        return Err(Error::runtime("expected a dense FFI array"));
    }
    Ok(table)
}

impl Signature {
    pub fn parse(table: &Table, callback: bool) -> Result<Self> {
        keys(table, &["args", "returns", "abi"])?;
        let abi = abi(table.raw_get("abi")?)?;
        let args = table.raw_get::<Value>("args")?;
        let args = array(&args, MAX_ARGS)?;
        let mut kinds = Vec::new();
        let mut types = Vec::new();
        for i in 1..=args.raw_len() {
            let (kind, ty) = Kind::parse(args.raw_get(i)?, abi, callback, false)
                .map_err(|e| Error::runtime(format!("argument {i}: {e}")))?;
            kinds.push(kind);
            types.push(ty);
        }
        let (result, ty) = Kind::parse(table.raw_get("returns")?, abi, callback, true)
            .map_err(|e| Error::runtime(format!("return type: {e}")))?;
        let cif = Cif::try_new_with_abi(types, ty, abi)
            .map_err(|e| Error::runtime(format!("invalid FFI signature: {e:?}")))?;
        Ok(Self {
            cif,
            args: kinds,
            result,
        })
    }
}

impl Kind {
    fn parse(value: Value, abi: FfiAbi, callback: bool, result: bool) -> Result<(Self, Type)> {
        if let Value::String(name) = &value {
            match &*name.to_str()? {
                "void" if result => return Ok((Self::Void, Type::void())),
                "string" if !callback => return Ok((Self::String, Type::pointer())),
                "pointer" | "ptr" if !callback => return Ok((Self::Pointer, Type::pointer())),
                _ => {
                    let (scalar, ty) = Scalar::parse(&value)?;
                    return Ok((Self::Scalar(scalar), ty));
                }
            }
        }
        let Value::Table(desc) = value else {
            return Err(Error::runtime("expected an FFI type in args or returns"));
        };
        if callback {
            return Err(Error::runtime(
                "FFI callbacks only support scalar arguments and scalar or void returns",
            ));
        }
        if !result && let Value::Table(sig) = desc.raw_get("callback")? {
            keys(&desc, &["callback"])?;
            return Ok((
                Self::Callback(Box::new(Signature::parse(&sig, true)?)),
                Type::pointer(),
            ));
        }
        keys(&desc, &["struct"])?;
        let fields = desc.raw_get::<Value>("struct")?;
        let fields = array(&fields, MAX_FIELDS)?;
        if fields.raw_len() == 0 {
            return Err(Error::runtime("empty FFI struct"));
        }
        let mut scalars = Vec::new();
        let mut types = Vec::new();
        for i in 1..=fields.raw_len() {
            let (scalar, ty) = Scalar::parse(&fields.raw_get(i)?)
                .map_err(|e| Error::runtime(format!("struct field {i}: {e}")))?;
            scalars.push(scalar);
            types.push(ty);
        }
        let ty = Type::structure(types);
        let mut offsets = vec![0; scalars.len()];
        // libffi owns the platform layout rules. Supply exactly one offset per field.
        let status =
            unsafe { raw::ffi_get_struct_offsets(abi, ty.as_raw_ptr(), offsets.as_mut_ptr()) };
        if status != raw::ffi_status_FFI_OK || unsafe { (*ty.as_raw_ptr()).size } > super::SLOT_SIZE
        {
            return Err(Error::runtime("unsupported FFI struct layout"));
        }
        Ok((Self::Struct(offsets.into_iter().zip(scalars).collect()), ty))
    }
}

// Layout inspection is independent of the fixed-size by-value call slots.
fn layout(
    lua: &mlua::Lua,
    v: Value,
    abi: FfiAbi,
    depth: u8,
    budget: &mut usize,
) -> Result<(Type, Table)> {
    if depth >= 16 || *budget == 0 {
        return Err(Error::runtime("FFI layout too complex"));
    }
    *budget -= 1;
    let info = lua.create_table()?;
    let ty = if let Value::Table(desc) = v {
        let mut fields = Vec::new();
        if desc.contains_key("array")? {
            keys(&desc, &["array", "count"])?;
            let count = usize::try_from(super::scalar::integer(&desc.raw_get("count")?)?)
                .map_err(Error::external)?;
            if count == 0 || count > *budget {
                return Err(Error::runtime("invalid FFI array count"));
            }
            for i in 0..count {
                let (item, element) = layout(lua, desc.raw_get("array")?, abi, depth + 1, budget)?;
                if i == 0 {
                    info.set("element", element)?;
                }
                fields.push(item);
            }
        } else {
            keys(&desc, &["struct"])?;
            let raw = desc.raw_get::<Value>("struct")?;
            let members = array(&raw, 4096)?;
            if members.raw_len() == 0 {
                return Err(Error::runtime("empty FFI struct"));
            }
            let children = lua.create_table()?;
            for i in 1..=members.raw_len() {
                let (field, child) = layout(lua, members.raw_get(i)?, abi, depth + 1, budget)?;
                children.push(child)?;
                fields.push(field);
            }
            info.set("fields", children)?;
        }
        let mut offsets = vec![0; fields.len()];
        let ty = Type::structure(fields);
        // libffi fills exactly one offset per field, using this target ABI.
        if unsafe { raw::ffi_get_struct_offsets(abi, ty.as_raw_ptr(), offsets.as_mut_ptr()) }
            != raw::ffi_status_FFI_OK
        {
            return Err(Error::runtime("unsupported FFI layout"));
        }
        info.set("offsets", offsets)?;
        ty
    } else if v
        .as_string()
        .is_some_and(|s| matches!(&*s.as_bytes(), b"pointer" | b"ptr" | b"string"))
    {
        Type::pointer()
    } else {
        Scalar::parse(&v)?.1
    };
    let raw = unsafe { &*ty.as_raw_ptr() };
    info.set("size", raw.size)?;
    info.set("alignment", raw.alignment)?;
    Ok((ty, info))
}
pub(super) fn install_layout(lua: &mlua::Lua, m: &Table) -> Result<()> {
    m.set(
        "layout",
        lua.create_function(|lua, (spec, convention): (Value, Value)| {
            Ok(layout(lua, spec, abi(convention)?, 0, &mut 4096)?.1)
        })?,
    )
}
