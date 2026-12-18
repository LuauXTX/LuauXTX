mod abi;
mod builder;
pub mod launcher;
mod pe;
mod platform;

use crate::{jit::Mode, resolution};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use mlua::{Error as LuaError, Lua, Result as LuaResult, Table};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) use builder::build;
type Result<T> = std::result::Result<T, String>;
const VERSION: u32 = 1;
const LUAU: &str = mlua::ffi::luau_version().unwrap();
const _: () = assert!(
    matches!(LUAU.as_bytes(), b"0.736"),
    "review the launcher revision and bytecode header"
);
const MAX_INDEX: usize = 16 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
struct Record {
    offset: usize,
    length: usize,
    module: bool,
}

#[derive(Deserialize, Serialize)]
struct Index {
    version: u32,
    luau: String,
    target: String,
    entry: String,
    profile: String,
    jit: String,
    shared: bool,
    metadata: BTreeMap<String, String>,
    files: BTreeMap<String, Record>,
    imports: BTreeMap<String, BTreeMap<String, String>>,
}

impl Index {
    fn encode(&self, data: &[u8], compress: bool) -> Result<Vec<u8>> {
        let json = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if json.len() > MAX_INDEX || data.len() + json.len() + 5 > launcher::LIMIT {
            return Err("application exceeds bundle or index size limit".into());
        }
        let write = |w: &mut dyn Write| -> std::io::Result<()> {
            w.write_all(&(json.len() as u32).to_le_bytes())?;
            w.write_all(&json)?;
            w.write_all(data)
        };
        let mut out = vec![compress as u8];
        if compress {
            let mut encoder = ZlibEncoder::new(out, Compression::default());
            write(&mut encoder).map_err(|e| e.to_string())?;
            out = encoder.finish().map_err(|e| e.to_string())?;
        } else {
            write(&mut out).map_err(|e| e.to_string())?;
        }
        if out.len() > launcher::LIMIT {
            return Err("compressed bundle too large".into());
        }
        Ok(out)
    }
}

fn key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
pub(crate) fn valid_key(path: &str) -> bool {
    !path.contains(['\\', ':', '\0']) && path.split('/').all(|p| !matches!(p, "" | "." | ".."))
}

pub(crate) struct Bundle {
    index: Index,
    bytes: Vec<u8>,
    start: usize,
    #[cfg(windows)]
    folded: std::collections::HashMap<String, String>,
}

impl Bundle {
    pub(crate) fn decode(bytes: Vec<u8>, shared: bool) -> Result<Self> {
        let (bytes, head) = match bytes.first() {
            Some(0) => (bytes, 1usize),
            Some(1) => {
                let mut out = Vec::new();
                let mut decoder = ZlibDecoder::new(&bytes[1..]);
                (&mut decoder)
                    .take(launcher::LIMIT as u64 + 1)
                    .read_to_end(&mut out)
                    .map_err(|e| format!("invalid compressed bundle: {e}"))?;
                if decoder.total_in() != bytes.len() as u64 - 1 {
                    return Err("trailing compressed bundle data".into());
                }
                (out, 0)
            }
            _ => return Err("unknown bundle compression".into()),
        };
        let header = bytes.get(head..head + 4).ok_or("truncated bundle header")?;
        let size = u32::from_le_bytes(header.try_into().unwrap()) as usize;
        if size > MAX_INDEX || bytes.len() > launcher::LIMIT {
            return Err("bundle size limit exceeded".into());
        }
        let start = head + 4 + size;
        let index: Index =
            serde_json::from_slice(bytes.get(head + 4..start).ok_or("truncated bundle index")?)
                .map_err(|e| format!("invalid bundle index: {e}"))?;
        if index.version != VERSION
            || index.luau != LUAU
            || index.target != launcher::TARGET
            || index.shared != shared
        {
            return Err(format!(
                "incompatible bundle (format {}, Luau {}, target {}, shared {})",
                index.version, index.luau, index.target, index.shared
            ));
        }
        let mut cursor = 0;
        let body = &bytes[start..];
        #[cfg(windows)]
        let mut folded = std::collections::HashMap::new();
        for (name, record) in &index.files {
            if !valid_key(name) || cursor != record.offset || record.length > body.len() - cursor {
                return Err(format!("invalid bundle name or range: {name}"));
            }
            // Luau 0.736 emits bytecode v9 with type encoding v3.
            if record.module && (record.length < 3 || body[cursor..cursor + 2] != [9, 3]) {
                return Err(format!("incompatible Luau bytecode in {name}"));
            }
            #[cfg(windows)]
            if folded.insert(name.to_lowercase(), name.clone()).is_some() {
                return Err(format!("ambiguous bundle name {name}"));
            }
            cursor += record.length;
        }
        if cursor != body.len() || !index.files.get(&index.entry).is_some_and(|r| r.module) {
            return Err("invalid bundle length or missing entrypoint".into());
        }
        for (base, map) in &index.imports {
            if !base.is_empty() && !valid_key(base) {
                return Err("invalid import map root".into());
            }
            for (name, dest) in map {
                if !resolution::package_name(name)
                    || !index.files.get(dest).is_some_and(|r| r.module)
                {
                    return Err(format!("invalid bundled package {name:?}"));
                }
            }
        }
        Ok(Self {
            index,
            bytes,
            start,
            #[cfg(windows)]
            folded,
        })
    }

    fn data(&self, r: &Record) -> &[u8] {
        let start = self.start + r.offset;
        &self.bytes[start..start + r.length]
    }
    pub(crate) fn asset(&self, name: &str) -> Option<&[u8]> {
        self.index
            .files
            .get(name)
            .filter(|r| !r.module)
            .map(|r| self.data(r))
    }
    pub(crate) fn module(&self, path: &Path) -> LuaResult<&[u8]> {
        let name = key(path);
        let r = self
            .index
            .files
            .get(&name)
            .filter(|r| r.module)
            .ok_or_else(|| LuaError::runtime(format!("missing bundled module {name}")))?;
        Ok(self.data(r))
    }
    pub(crate) fn resolve(
        &self,
        base: &Path,
        request: &str,
        legacy: bool,
    ) -> Result<Option<PathBuf>> {
        let spec = request.replace('\\', "/");
        if spec.contains([':', '\0']) || spec.starts_with('/') {
            return Err(format!("absolute or invalid bundled import {request:?}"));
        }
        if legacy || spec.starts_with("./") || spec.starts_with("../") {
            let mut path = base.to_owned();
            for part in spec.split('/') {
                match part {
                    "" | "." => (),
                    ".." => {
                        if !path.pop() {
                            return Err(format!("import escapes bundle root: {request:?}"));
                        }
                    }
                    _ => path.push(part),
                }
            }
            for option in resolution::candidates(&path) {
                let name = key(&option);
                #[cfg(windows)]
                let Some(name) = self.folded.get(&name.to_lowercase()).cloned() else {
                    continue;
                };
                if self.index.files.get(&name).is_some_and(|r| r.module) {
                    return Ok(Some(name.into()));
                }
            }
            if legacy {
                return Ok(None);
            }
            return Err(format!(
                "cannot resolve bundled module {request:?} from {}",
                base.display()
            ));
        }
        if !resolution::package_name(request) {
            return Err(format!("invalid package name {request:?}"));
        }
        for ancestor in base.ancestors() {
            if let Some(target) = self
                .index
                .imports
                .get(&key(ancestor))
                .and_then(|m| m.get(request))
            {
                return Ok(Some(target.into()));
            }
        }
        Err(format!(
            "package {request:?} is not installed in this bundle"
        ))
    }

    pub(crate) fn expose(self: &Arc<Self>, lua: &Lua, process: &Table) -> LuaResult<()> {
        let info = lua.create_table()?;
        info.set("entrypoint", self.index.entry.as_str())?;
        let metadata = lua.create_table()?;
        for (key, value) in &self.index.metadata {
            metadata.set(key.as_str(), value.as_str())?;
        }
        metadata.set_readonly(true);
        info.set("metadata", metadata)?;
        info.set("profile", self.index.profile.as_str())?;
        info.set("jit", self.index.jit.as_str())?;
        info.set("shared", self.index.shared)?;
        let bundle = self.clone();
        info.set(
            "read",
            lua.create_function(move |lua, name: String| {
                let data = bundle
                    .asset(&name)
                    .ok_or_else(|| LuaError::runtime(format!("unknown embedded asset {name:?}")))?;
                lua.create_string(data)
            })?,
        )?;
        let bundle = self.clone();
        info.set(
            "list",
            lua.create_function(move |lua, ()| {
                lua.create_sequence_from(
                    bundle
                        .index
                        .files
                        .iter()
                        .filter(|(_, r)| !r.module)
                        .map(|(k, _)| k.as_str()),
                )
            })?,
        )?;
        info.set_readonly(true);
        process.set("bundle", info)
    }

    pub(crate) fn execute(self: Arc<Self>, mut args: Vec<String>) -> Result<()> {
        let mode = match self.index.jit.as_str() {
            "directives" => Mode::Directives,
            "all" => Mode::All,
            "off" => Mode::Disabled,
            _ => return Err("invalid bundle JIT setting".into()),
        };
        let ffi = args.first().is_some_and(|a| a == "--luauxtx-allow-ffi");
        if ffi || args.first().is_some_and(|a| a == "--luauxtx-args") {
            args.remove(0);
        }
        let entry = PathBuf::from(&self.index.entry);
        crate::native::execute_app(&entry, &args, ffi, mode, Some(self)).map_err(|e| e.to_string())
    }
}

pub fn launch(slot: &launcher::Slot) -> Result<bool> {
    let Some(data) = launcher::read(slot, false)? else {
        return Ok(false);
    };
    let args = env::args_os()
        .skip(1)
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    Arc::new(Bundle::decode(data, false)?).execute(args)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_index_before_loading_modules() {
        let code = mlua::chunk::Compiler::new().compile("return true").unwrap();
        let mut index = Index {
            version: VERSION,
            luau: LUAU.into(),
            target: launcher::TARGET.into(),
            entry: "app.lua".into(),
            profile: "debug".into(),
            jit: "off".into(),
            shared: false,
            metadata: BTreeMap::new(),
            files: BTreeMap::from([(
                "app.lua".into(),
                Record {
                    offset: 0,
                    length: code.len(),
                    module: true,
                },
            )]),
            imports: BTreeMap::new(),
        };
        let decode = |i: &Index| Bundle::decode(i.encode(&code, true).unwrap(), false);
        assert!(decode(&index).is_ok());
        assert!(Bundle::decode(index.encode(&code, false).unwrap(), true).is_err());
        let mut bad = code.clone();
        bad[0] ^= 1;
        assert!(Bundle::decode(index.encode(&bad, true).unwrap(), false).is_err());
        for data in [
            vec![],
            vec![0, 255, 255, 255, 255],
            vec![0, 3, 0, 0, 0],
            vec![1, 2],
            vec![2],
        ] {
            assert!(Bundle::decode(data, false).is_err());
        }
        index.version += 1;
        assert!(decode(&index).is_err());
        index.version = VERSION;
        index.luau = "old".into();
        assert!(decode(&index).is_err());
        index.luau = LUAU.into();
        index.imports.insert(
            "".into(),
            BTreeMap::from([("pkg".into(), "../outside".into())]),
        );
        assert!(decode(&index).is_err());
        index.imports.clear();
        index.files.get_mut("app.lua").unwrap().offset = usize::MAX;
        assert!(decode(&index).is_err());
        index.files.insert(
            "app.lua".into(),
            Record {
                offset: 0,
                length: usize::MAX,
                module: true,
            },
        );
        assert!(decode(&index).is_err());
    }
}
