use libffi::middle::Type;
use mlua::{Error, Lua, Result, Value};

const MAX_EXACT: i128 = (1 << 53) - 1;

#[derive(Clone, Copy, Debug)]
pub enum Scalar {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
    Bool,
}

pub fn integer(value: &Value) -> Result<i128> {
    match value {
        Value::Integer(i) if (*i as i128).abs() <= MAX_EXACT => Ok(*i as i128),
        Value::Number(n) if n.fract() == 0.0 && n.abs() <= MAX_EXACT as f64 => Ok(*n as i128),
        _ => Err(Error::runtime("expected an exact integer")),
    }
}

fn number(value: &Value) -> Result<f64> {
    match value {
        Value::Number(n) => Ok(*n),
        Value::Integer(i) => Ok(*i as f64),
        _ => Err(Error::runtime("expected a number")),
    }
}

impl Scalar {
    pub fn parse(value: &Value) -> Result<(Self, Type)> {
        let name = value
            .as_string()
            .ok_or_else(|| Error::runtime("expected an FFI scalar type"))?;
        Ok(match &*name.to_str()? {
            "i8" => (Self::I8, Type::i8()),
            "u8" => (Self::U8, Type::u8()),
            "i16" => (Self::I16, Type::i16()),
            "u16" => (Self::U16, Type::u16()),
            "i32" => (Self::I32, Type::i32()),
            "u32" => (Self::U32, Type::u32()),
            "i64" => (Self::I64, Type::i64()),
            "u64" => (Self::U64, Type::u64()),
            "usize" if usize::BITS == 64 => (Self::U64, Type::u64()),
            "isize" if isize::BITS == 64 => (Self::I64, Type::i64()),
            "usize" => (Self::U32, Type::u32()),
            "isize" => (Self::I32, Type::i32()),
            "f32" => (Self::F32, Type::f32()),
            "f64" => (Self::F64, Type::f64()),
            "bool" => (Self::Bool, Type::u8()),
            other => return Err(Error::runtime(format!("invalid FFI scalar type {other:?}"))),
        })
    }

    // libffi widens small integral results to a register, unlike arguments and fields.
    pub fn return_size(self) -> usize {
        match self {
            Self::F32 => 4,
            Self::F64 | Self::I64 | Self::U64 => 8,
            _ => size_of::<usize>(),
        }
    }

    /// dst must have space for the declared scalar (or its widened result).
    pub unsafe fn write(self, dst: *mut u8, value: &Value, result: bool) -> Result<()> {
        let n = match self {
            Self::F32 => {
                let n = number(value)?;
                if n.is_finite() && !(n as f32).is_finite() {
                    return Err(Error::runtime("f32 out of range"));
                }
                unsafe { dst.cast::<f32>().write_unaligned(n as f32) };
                return Ok(());
            }
            Self::F64 => {
                unsafe { dst.cast::<f64>().write_unaligned(number(value)?) };
                return Ok(());
            }
            Self::Bool => value
                .as_boolean()
                .ok_or_else(|| Error::runtime("expected a boolean"))?
                as i128,
            Self::I64 | Self::U64 if let Value::String(s) = value => s
                .to_str()?
                .parse::<i128>()
                .map_err(|_| Error::runtime("invalid decimal integer"))?,
            _ => integer(value)?,
        };
        macro_rules! put {
            ($t:ty) => {{
                let n = <$t>::try_from(n)
                    .map_err(|_| Error::runtime(format!("integer out of range for {self:?}")))?;
                if result && size_of::<$t>() < size_of::<usize>() {
                    unsafe { dst.cast::<usize>().write_unaligned(n as usize) };
                } else {
                    unsafe { dst.cast::<$t>().write_unaligned(n) };
                }
            }};
        }
        match self {
            Self::I8 => put!(i8),
            Self::Bool | Self::U8 => put!(u8),
            Self::I16 => put!(i16),
            Self::U16 => put!(u16),
            Self::I32 => put!(i32),
            Self::U32 => put!(u32),
            Self::I64 => put!(i64),
            Self::U64 => put!(u64),
            Self::F32 | Self::F64 => unreachable!(),
        }
        Ok(())
    }

    /// src must point to a live scalar of the declared type.
    pub unsafe fn read(self, lua: &Lua, src: *const u8, result: bool) -> Result<Value> {
        macro_rules! get {
            ($t:ty) => {{
                let offset = if result && cfg!(target_endian = "big") {
                    self.return_size() - size_of::<$t>()
                } else {
                    0
                };
                unsafe { src.add(offset).cast::<$t>().read_unaligned() }
            }};
        }
        let n = match self {
            Self::Bool => return Ok(Value::Boolean(get!(u8) != 0)),
            Self::F32 => return Ok(Value::Number(get!(f32) as f64)),
            Self::F64 => return Ok(Value::Number(get!(f64))),
            Self::I8 => get!(i8) as i128,
            Self::U8 => get!(u8) as i128,
            Self::I16 => get!(i16) as i128,
            Self::U16 => get!(u16) as i128,
            Self::I32 => get!(i32) as i128,
            Self::U32 => get!(u32) as i128,
            Self::I64 => get!(i64) as i128,
            Self::U64 => get!(u64) as i128,
        };
        if n.abs() > MAX_EXACT {
            Ok(Value::String(lua.create_string(n.to_string())?))
        } else {
            Ok(Value::Number(n as f64))
        }
    }
}
