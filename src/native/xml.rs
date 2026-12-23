//! Small XML 1.0 tree codec. DTDs and user-defined entities are never evaluated.
use super::*;
use quick_xml::{
    Reader,
    XmlVersion::Implicit1_0 as XML,
    escape::{escape, unescape},
    events::Event,
};
use std::collections::BTreeMap;
const LIMIT: usize = 16 * 1024 * 1024;
fn error() -> LuaError {
    LuaError::runtime("invalid XML or XML resource limit exceeded")
}
fn valid(s: &str) -> LuaResult<()> {
    if s.chars().any(|c| {
        matches!(c, '\u{fffe}' | '\u{ffff}') || c < ' ' && !matches!(c, '\r' | '\n' | '\t')
    }) {
        return Err(error());
    }
    Ok(())
}
fn name(s: &str) -> LuaResult<&str> {
    if s.is_empty()
        || !s.chars().enumerate().all(|(i, c)| {
            c.is_alphabetic()
                || matches!(c, '_' | ':')
                || i > 0 && (c.is_numeric() || matches!(c, '.' | '-'))
        })
    {
        return Err(error());
    }
    Ok(s)
}
fn decode(lua: &Lua, s: String) -> LuaResult<Table> {
    if s.len() > LIMIT {
        return Err(error());
    }
    valid(&s)?;
    let mut reader = Reader::from_str(&s);
    reader.config_mut().expand_empty_elements = true;
    reader.config_mut().check_comments = true;
    let mut stack: Vec<Table> = vec![];
    let mut root = None;
    for index in 0..200000 {
        let text = match reader.read_event().map_err(LuaError::external)? {
            Event::DocType(_) => {
                return Err(LuaError::runtime("XML DTDs and external entities disabled"));
            }
            Event::Decl(decl)
                if index == 0 && decl.version().map_err(LuaError::external)?.as_ref() == b"1.0" =>
            {
                continue;
            }
            Event::Comment(_) | Event::PI(_) => continue,
            Event::Start(e) => {
                if stack.len() >= 64 {
                    return Err(error());
                }
                let node = lua.create_table()?;
                node.set(
                    "name",
                    name(std::str::from_utf8(e.name().as_ref()).map_err(LuaError::external)?)?,
                )?;
                let attrs = lua.create_table()?;
                for a in e.attributes() {
                    let a = a.map_err(LuaError::external)?;
                    if a.value.contains(&b'<') {
                        return Err(error());
                    }
                    let value = a.normalized_value(XML).map_err(LuaError::external)?;
                    valid(&value)?;
                    attrs.set(
                        name(std::str::from_utf8(a.key.as_ref()).map_err(LuaError::external)?)?,
                        value.as_ref(),
                    )?;
                }
                node.set("attributes", attrs)?;
                let children = lua.create_table()?;
                node.set("children", children.clone())?;
                if let Some(parent) = stack.last() {
                    parent.push(node)?
                } else if root.replace(node).is_some() {
                    return Err(error());
                }
                stack.push(children);
                continue;
            }
            Event::End(_) => {
                stack.pop().ok_or_else(error)?;
                continue;
            }
            Event::Text(t) => {
                let text = t.xml_content(XML).map_err(LuaError::external)?;
                if text.contains("]]>") {
                    return Err(error());
                }
                text.into_owned()
            }
            Event::CData(t) if !stack.is_empty() => {
                t.xml_content(XML).map_err(LuaError::external)?.into_owned()
            }
            Event::GeneralRef(r) if !stack.is_empty() => {
                let text = format!("&{};", r.decode().map_err(LuaError::external)?);
                unescape(&text).map_err(LuaError::external)?.into_owned()
            }
            Event::Eof if stack.is_empty() => return root.ok_or_else(error),
            _ => return Err(error()),
        };
        valid(&text)?;
        if let Some(parent) = stack.last() {
            parent.push(text)?
        } else if !text.trim().is_empty() {
            return Err(error());
        }
    }
    Err(error())
}
fn write(node: &Table, out: &mut String, depth: u8, nodes: &mut usize) -> LuaResult<()> {
    if depth >= 64 || *nodes >= 200000 {
        return Err(error());
    }
    *nodes += 1;
    let tag = node.raw_get::<String>("name")?;
    out.push('<');
    out.push_str(name(&tag)?);
    if let Some(attrs) = node.raw_get::<Option<BTreeMap<String, String>>>("attributes")? {
        for (k, v) in attrs {
            valid(&v)?;
            out.push(' ');
            out.push_str(name(&k)?);
            out.push_str("=\"");
            out.push_str(
                &escape(&v)
                    .replace('\n', "&#10;")
                    .replace('\r', "&#13;")
                    .replace('\t', "&#9;"),
            );
            out.push('"');
            if out.len() > LIMIT {
                return Err(error());
            }
        }
    }
    out.push('>');
    if let Some(children) = node.raw_get::<Option<Table>>("children")? {
        let len = children.raw_len();
        for pair in children.clone().pairs::<Value, Value>() {
            if !matches!(pair?.0,Value::Integer(i) if i>0 && i as usize<=len) {
                return Err(error());
            }
        }
        for i in 1..=len {
            match children.raw_get::<Value>(i)? {
                Value::Table(child) => write(&child, out, depth + 1, nodes)?,
                Value::String(s) => {
                    let text = s.to_str()?;
                    valid(&text)?;
                    out.push_str(&escape(&*text).replace('\r', "&#13;"))
                }
                _ => return Err(error()),
            }
            if out.len() > LIMIT {
                return Err(error());
            }
        }
    }
    out.push_str("</");
    out.push_str(&tag);
    out.push('>');
    if out.len() > LIMIT {
        return Err(error());
    }
    Ok(())
}
pub(super) fn install(lua: &Lua, n: &Table) -> LuaResult<()> {
    let xml = lua.create_table()?;
    xml.set("decode", lua.create_function(decode)?)?;
    xml.set(
        "encode",
        lua.create_function(|_, node: Table| {
            let mut out = String::new();
            write(&node, &mut out, 0, &mut 0)?;
            Ok(out)
        })?,
    )?;
    n.set("xml", xml)
}
