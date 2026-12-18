//! Synchronous, view-specific registry handles. Dropping the userdata closes HKEY.
use super::filesystem::error_parts;
use mlua::{AnyUserData, IntoLua, IntoLuaMulti, Lua, MultiValue, Result, Table, UserData, Value};
use std::io::{self, Error, ErrorKind};
use winreg::{RegKey, RegValue, enums::*};

struct Key(Option<RegKey>);
impl UserData for Key {}
impl Key {
    fn live(&self) -> io::Result<&RegKey> {
        self.0.as_ref().ok_or_else(|| Error::from_raw_os_error(6))
    }
}

fn invalid(s: &str) -> Error {
    Error::new(ErrorKind::InvalidInput, s.to_owned())
}
fn checked(s: &str) -> io::Result<&str> {
    if s.contains('\0') {
        Err(invalid("registry strings may not contain NUL"))
    } else {
        Ok(s)
    }
}
fn result<T: IntoLuaMulti>(lua: &Lua, value: io::Result<T>) -> Result<MultiValue> {
    match value {
        Ok(value) => (true, value).into_lua_multi(lua),
        Err(err) => (false, error_parts(err)).into_lua_multi(lua),
    }
}

fn access(op: &str, root: &str, path: &str, opts: Table) -> io::Result<Option<Key>> {
    let root = RegKey::predef(match root {
        "HKCU" | "HKEY_CURRENT_USER" => HKEY_CURRENT_USER,
        "HKLM" | "HKEY_LOCAL_MACHINE" => HKEY_LOCAL_MACHINE,
        "HKCR" | "HKEY_CLASSES_ROOT" => HKEY_CLASSES_ROOT,
        "HKU" | "HKEY_USERS" => HKEY_USERS,
        "HKCC" | "HKEY_CURRENT_CONFIG" => HKEY_CURRENT_CONFIG,
        _ => return Err(invalid("unknown registry hive")),
    });
    let path = checked(path)?.replace('/', "\\");
    if path.split('\\').any(|s| matches!(s, "" | "." | "..")) {
        return Err(invalid("expected a nonempty registry subkey"));
    }
    let view = match opts
        .raw_get::<Value>("view")
        .map_err(|_| invalid("invalid options"))?
    {
        Value::Nil => 0,
        Value::Integer(32) => KEY_WOW64_32KEY,
        Value::Integer(64) => KEY_WOW64_64KEY,
        _ => return Err(invalid("registry view must be 32 or 64")),
    };
    let flag = |option| match opts
        .raw_get::<Value>(option)
        .map_err(|_| invalid("invalid options"))?
    {
        Value::Nil => Ok(false),
        Value::Boolean(b) => Ok(b),
        _ => Err(invalid("expected a boolean registry option")),
    };
    let access = view | KEY_READ | if flag("readOnly")? { 0 } else { KEY_SET_VALUE };
    match op {
        "open" => Ok(Some(Key(Some(root.open_subkey_with_flags(path, access)?)))),
        "create" => Ok(Some(Key(Some(
            root.create_subkey_with_flags(path, access)?.0,
        )))),
        "deleteKey" => {
            if flag("recursive")? {
                // RegDeleteTree inherits the view of its open parent.
                let (parent, leaf) = path.rsplit_once('\\').unwrap_or(("", &path));
                let parent =
                    root.open_subkey_with_flags(parent, view | KEY_READ | KEY_WRITE | 0x10000)?;
                parent.delete_subkey_all(leaf)?;
            } else {
                root.delete_subkey_with_flags(path, view)?;
            }
            Ok(None)
        }
        _ => Err(invalid("invalid registry operation")),
    }
}

const MAX_EXACT: u64 = (1u64 << 53) - 1;
fn number(value: &Value) -> io::Result<u64> {
    match value {
        Value::Integer(n) if *n >= 0 => Ok(*n as u64),
        Value::Number(n) if n.fract() == 0. && *n >= 0. && *n <= MAX_EXACT as f64 => Ok(*n as u64),
        Value::String(s) => s
            .to_str()
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| invalid("invalid unsigned integer")),
        _ => Err(invalid(
            "expected an exact unsigned integer or decimal string",
        )),
    }
}
fn encode(value: Value, kind: Option<String>) -> io::Result<RegValue> {
    let default = match &value {
        Value::String(_) => "string",
        Value::Table(_) => "multiString",
        Value::Buffer(_) => "binary",
        _ => "dword",
    };
    let mut units = Vec::new();
    let mut add = |s: &str| -> io::Result<()> {
        units.extend(checked(s)?.encode_utf16().chain([0]));
        Ok(())
    };
    let (vtype, bytes) = match kind.as_deref().unwrap_or(default) {
        "string" | "multiString" => {
            let multi = kind.as_deref().unwrap_or(default) == "multiString";
            if multi {
                let t = value
                    .as_table()
                    .ok_or_else(|| invalid("expected an array of strings"))?;
                let len = t.raw_len();
                if t.clone().pairs::<Value, Value>().count() != len {
                    return Err(invalid("expected a dense array"));
                }
                for i in 1..=len {
                    let s = t
                        .raw_get::<Value>(i)
                        .map_err(|_| invalid("invalid string list"))?;
                    let s = s.as_string().ok_or_else(|| invalid("expected a string"))?;
                    if s.as_bytes().is_empty() {
                        return Err(invalid("empty multi-string entry"));
                    }
                    add(&s.to_str().map_err(|_| invalid("invalid UTF-8"))?)?;
                }
                if len == 0 {
                    add("")?;
                }
                add("")?;
            } else {
                let s = value
                    .as_string()
                    .ok_or_else(|| invalid("expected a string"))?;
                add(&s.to_str().map_err(|_| invalid("invalid UTF-8"))?)?;
            }
            (
                if multi { REG_MULTI_SZ } else { REG_SZ },
                units.into_iter().flat_map(u16::to_le_bytes).collect(),
            )
        }
        "dword" => (
            REG_DWORD,
            u32::try_from(number(&value)?)
                .map_err(|_| invalid("DWORD overflow"))?
                .to_le_bytes()
                .to_vec(),
        ),
        "qword" => (REG_QWORD, number(&value)?.to_le_bytes().to_vec()),
        "binary" => (
            REG_BINARY,
            match value {
                Value::String(s) => s.as_bytes().to_vec(),
                Value::Buffer(b) => b.to_vec(),
                _ => return Err(invalid("binary data requires a string or buffer")),
            },
        ),
        _ => return Err(invalid("unknown registry value type")),
    };
    Ok(RegValue { bytes, vtype })
}

fn decode(lua: &Lua, v: RegValue) -> io::Result<(Value, &'static str)> {
    let data = v.bytes;
    let malformed = || invalid("invalid registry value encoding");
    Ok(match v.vtype {
        REG_SZ | REG_EXPAND_SZ | REG_MULTI_SZ => {
            if data.len() % 2 != 0 {
                return Err(malformed());
            }
            let words: Vec<_> = data
                .chunks_exact(2)
                .map(|s| u16::from_le_bytes([s[0], s[1]]))
                .collect();
            let s = String::from_utf16(&words).map_err(|_| malformed())?;
            let s = s.trim_end_matches('\0');
            if v.vtype == REG_MULTI_SZ {
                let strings = s.split('\0').filter(|s| !s.is_empty());
                (
                    Value::Table(lua.create_sequence_from(strings).map_err(|_| malformed())?),
                    "multiString",
                )
            } else {
                (s.into_lua(lua).map_err(|_| malformed())?, "string")
            }
        }
        REG_BINARY => (
            Value::String(lua.create_string(data).map_err(|_| malformed())?),
            "binary",
        ),
        REG_DWORD => (
            Value::Number(u32::from_le_bytes(data.try_into().map_err(|_| malformed())?) as f64),
            "dword",
        ),
        REG_QWORD => {
            let n = u64::from_le_bytes(data.try_into().map_err(|_| malformed())?);
            (
                if n > MAX_EXACT {
                    n.to_string().into_lua(lua).map_err(|_| malformed())?
                } else {
                    Value::Number(n as f64)
                },
                "qword",
            )
        }
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "unsupported registry value type",
            ));
        }
    })
}

pub(super) fn install(lua: &Lua, native: &Table) -> Result<()> {
    let api = lua.create_table()?;
    api.set(
        "access",
        lua.create_function(
            |lua, (op, root, path, opts): (String, String, String, Table)| {
                result(lua, access(&op, &root, &path, opts))
            },
        )?,
    )?;
    api.set(
        "close",
        lua.create_function(|_, h: AnyUserData| {
            h.borrow_mut::<Key>()?.0.take();
            Ok(())
        })?,
    )?;
    api.set(
        "get",
        lua.create_function(|lua, (h, name): (AnyUserData, String)| {
            result(
                lua,
                h.borrow::<Key>()?
                    .live()
                    .and_then(|k| k.get_raw_value(checked(&name)?))
                    .and_then(|v| decode(lua, v)),
            )
        })?,
    )?;
    api.set(
        "set",
        lua.create_function(
            |lua, (h, name, v, t): (AnyUserData, String, Value, Option<String>)| {
                result(
                    lua,
                    h.borrow::<Key>()?
                        .live()
                        .and_then(|k| k.set_raw_value(checked(&name)?, &encode(v, t)?)),
                )
            },
        )?,
    )?;
    api.set(
        "deleteValue",
        lua.create_function(|lua, (h, name): (AnyUserData, String)| {
            result(
                lua,
                h.borrow::<Key>()?
                    .live()
                    .and_then(|k| k.delete_value(checked(&name)?)),
            )
        })?,
    )?;
    api.set(
        "keys",
        lua.create_function(|lua, h: AnyUserData| {
            result(
                lua,
                h.borrow::<Key>()?
                    .live()
                    .and_then(|k| k.enum_keys().collect::<io::Result<Vec<_>>>()),
            )
        })?,
    )?;
    api.set(
        "values",
        lua.create_function(|lua, h: AnyUserData| {
            result(
                lua,
                h.borrow::<Key>()?.live().and_then(|k| {
                    k.enum_values()
                        .map(|r| r.map(|(name, _)| name))
                        .collect::<io::Result<Vec<_>>>()
                }),
            )
        })?,
    )?;
    native.set("registry", api)
}
