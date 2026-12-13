//! Parse the shorthand into the same descriptor tables used by lib:bind.
//! Keep type names, ABI availability and layout validation in signature.rs.
use mlua::{Error, Lua, Result, Table, Value};

use super::signature::{MAX_ARGS, MAX_FIELDS};

pub fn parse(lua: &Lua, source: &str) -> Result<Table> {
    let mut parser = Parser {
        lua,
        source,
        pos: 0,
    };
    let descriptor = parser.signature(None, false)?;
    if !parser.rest().is_empty() {
        return Err(parser.expected("end of signature"));
    }
    Ok(descriptor)
}

struct Parser<'a> {
    lua: &'a Lua,
    source: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn rest(&mut self) -> &'a str {
        let rest = self.source[self.pos..].trim_start();
        self.pos = self.source.len() - rest.len();
        rest
    }

    fn consume(&mut self, token: &str) -> bool {
        if self.rest().starts_with(token) {
            self.pos += token.len();
            return true;
        }
        false
    }

    fn expected(&self, token: &str) -> Error {
        let found = self.source[self.pos..]
            .chars()
            .next()
            .map_or_else(|| "end of input".into(), |ch| format!("{ch:?}"));
        Error::runtime(format!(
            "FFI signature at byte {}: expected {token}, found {found}",
            self.pos + 1
        ))
    }

    fn ident(&mut self) -> Result<&'a str> {
        let rest = self.rest();
        let len = rest
            .bytes()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == b'_')
            .count();
        if len == 0 {
            return Err(self.expected("a type name"));
        }
        self.pos += len;
        Ok(&rest[..len])
    }

    // signature = [abi] "(" [type ("," type)*] ")" "->" type
    fn signature(&mut self, abi: Option<&str>, callback: bool) -> Result<Table> {
        let table = self.lua.create_table()?;
        let abi = if abi.is_none() && !self.rest().starts_with('(') {
            Some(self.ident()?)
        } else {
            abi
        };
        if !self.consume("(") {
            return Err(self.expected("'('"));
        }
        table.raw_set("abi", abi)?;
        let args = self.lua.create_table()?;
        if !self.consume(")") {
            loop {
                if args.raw_len() >= MAX_ARGS {
                    return Err(Error::runtime(format!(
                        "FFI signature exceeds {MAX_ARGS} arguments"
                    )));
                }
                args.raw_push(self.ty(!callback)?)?;
                if self.consume(")") {
                    break;
                }
                if !self.consume(",") {
                    return Err(self.expected("',' or ')'"));
                }
            }
        }
        if !self.consume("->") {
            return Err(self.expected("'->'"));
        }
        table.raw_set("args", args)?;
        table.raw_set("returns", self.ty(false)?)?;
        Ok(table)
    }

    fn ty(&mut self, allow_callback: bool) -> Result<Value> {
        let name = if self.rest().starts_with('(') {
            None
        } else {
            Some(self.ident()?)
        };
        if name == Some("struct") {
            if !self.consume("{") {
                return Err(self.expected("'{' after struct"));
            }
            let fields = self.lua.create_table()?;
            loop {
                if fields.raw_len() >= MAX_FIELDS {
                    return Err(Error::runtime(format!(
                        "FFI struct exceeds {MAX_FIELDS} fields"
                    )));
                }
                fields.raw_push(self.ident()?)?;
                if self.consume("}") {
                    break;
                }
                if !self.consume(",") {
                    return Err(self.expected("',' or '}'"));
                }
            }
            let desc = self.lua.create_table()?;
            desc.raw_set("struct", fields)?;
            return Ok(Value::Table(desc));
        }
        if let Some(name) = name
            && !self.rest().starts_with('(')
        {
            return Ok(Value::String(self.lua.create_string(name)?));
        }
        // A callback cannot return or accept another callback. This bounds recursion.
        if !allow_callback {
            return Err(self.expected("a non-callback type"));
        }
        let desc = self.lua.create_table()?;
        desc.raw_set("callback", self.signature(name, true)?)?;
        Ok(Value::Table(desc))
    }
}
