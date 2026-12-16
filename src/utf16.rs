use mlua::{Buffer, Error, Lua, LuaString, Result, Table, Value};

#[derive(Default)]
struct Options {
    big: Option<bool>,
    bom: bool,
    terminated: bool,
}

impl Options {
    fn parse(table: Option<Table>) -> Result<Self> {
        let Some(t) = table else {
            return Ok(Self::default());
        };
        let flag = |key: &str| match t.get::<Value>(key)? {
            Value::Nil => Ok(false),
            Value::Boolean(v) => Ok(v),
            _ => Err(Error::runtime(format!("utf16: {key} must be boolean"))),
        };
        let big = match t.get::<Option<String>>("endian")?.as_deref() {
            None => None,
            Some("big") => Some(true),
            Some("little") => Some(false),
            _ => return Err(Error::runtime("utf16: endian must be 'little' or 'big'")),
        };
        Ok(Self {
            big,
            bom: flag("bom")?,
            terminated: flag("nullTerminated")?,
        })
    }
}

pub fn module(lua: &Lua) -> Result<Table> {
    let module = lua.create_table()?;
    module.set(
        "encode",
        lua.create_function(|lua, (input, options): (LuaString, Option<Table>)| {
            let opts = Options::parse(options)?;
            let text = input
                .to_str()
                .map_err(|_| Error::runtime("utf16.encode: invalid UTF-8"))?;
            let mut bytes = Vec::with_capacity(text.len() * 2 + 4);
            for unit in opts
                .bom
                .then_some(0xfeff)
                .into_iter()
                .chain(text.encode_utf16())
                .chain(opts.terminated.then_some(0))
            {
                bytes.extend(if opts.big.unwrap_or(false) {
                    unit.to_be_bytes()
                } else {
                    unit.to_le_bytes()
                });
            }
            lua.create_buffer(bytes)
        })?,
    )?;
    module.set(
        "decode",
        lua.create_function(|_, (input, options): (Buffer, Option<Table>)| {
            let opts = Options::parse(options)?;
            let bytes = input.to_vec();
            if bytes.len() % 2 != 0 {
                return Err(Error::runtime("utf16.decode: odd byte length"));
            }
            let mut data = bytes.as_slice();
            let big = if opts.bom {
                let marked = match data {
                    [0xfe, 0xff, ..] => true,
                    [0xff, 0xfe, ..] => false,
                    _ => return Err(Error::runtime("utf16.decode: missing BOM")),
                };
                if opts.big.is_some_and(|big| big != marked) {
                    return Err(Error::runtime("utf16.decode: BOM conflicts with endian"));
                }
                data = &data[2..];
                marked
            } else {
                opts.big.unwrap_or(false)
            };
            if opts.terminated {
                data = data
                    .strip_suffix(&[0, 0])
                    .ok_or_else(|| Error::runtime("utf16.decode: missing null terminator"))?;
            }
            let units = data.chunks_exact(2).map(|pair| {
                if big {
                    u16::from_be_bytes([pair[0], pair[1]])
                } else {
                    u16::from_le_bytes([pair[0], pair[1]])
                }
            });
            char::decode_utf16(units)
                .collect::<std::result::Result<String, _>>()
                .map_err(|e| Error::runtime(format!("utf16.decode: {e}")))
        })?,
    )?;
    Ok(module)
}
