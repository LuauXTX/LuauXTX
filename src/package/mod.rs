mod abi;
mod assets;
use assets::Record;
mod builder;
pub mod launcher;
mod pe;
mod platform;

use crate::{jit::Mode, resolution};
use flate2::read::ZlibDecoder;
use mlua::{Error as LuaError, Lua, Result as LuaResult, Table};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) use builder::build;
pub(crate) use platform::build_runtime;
type Result<T> = std::result::Result<T, String>;
const VERSION: u32 = launcher::BUNDLE_VERSION;
const LUAU: &str = mlua::ffi::luau_version().unwrap();
const _: () = assert!(
    matches!(LUAU.as_bytes(), b"0.736"),
    "review the launcher revision and bytecode header"
);
const MAX_INDEX: usize = 16 * 1024 * 1024;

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
        let budget = launcher::LIMIT.saturating_sub(json.len() + 5);
        if json.len() > MAX_INDEX
            || data.len() > budget
            || self
                .files
                .values()
                .try_fold(budget, |left, r| left.checked_sub(r.length))
                .is_none()
        {
            return Err("application exceeds bundle or index size limit".into());
        }
        let mut out = Vec::with_capacity(data.len() + json.len() + 5);
        out.push(if compress { 2 } else { 0 });
        out.extend_from_slice(&(json.len() as u32).to_le_bytes());
        out.extend_from_slice(&json);
        out.extend_from_slice(data);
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
    legacy_compressed: bool,
    #[cfg(windows)]
    folded: std::collections::HashMap<String, String>,
}

impl Bundle {
    pub(crate) fn decode(bytes: Vec<u8>, shared: bool) -> Result<Self> {
        let legacy_compressed = bytes.first() == Some(&1);
        let blocked = bytes.first() == Some(&2);
        let (bytes, head) = match bytes.first() {
            Some(0 | 2) => (bytes, 1usize),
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
        let mut index: Index =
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
        let mut expanded = start;
        for (name, record) in &mut index.files {
            let stored = record.stored_len();
            if !valid_key(name)
                || cursor != record.offset
                || stored > body.len() - cursor
                || record.length > launcher::LIMIT - expanded
            {
                return Err(format!("invalid bundle name or range: {name}"));
            }
            expanded += record.length;
            record
                .validate(&body[cursor..cursor + stored], blocked)
                .map_err(|e| format!("{name}: {e}"))?;
            // Luau 0.736 emits bytecode v9 with type encoding v3.
            if record.module && (record.length < 3 || record.data(body)[..2] != launcher::BYTECODE)
            {
                return Err(format!("incompatible Luau bytecode in {name}"));
            }
            #[cfg(windows)]
            if folded.insert(name.to_lowercase(), name.clone()).is_some() {
                return Err(format!("ambiguous bundle name {name}"));
            }
            cursor += stored;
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
            legacy_compressed,
            #[cfg(windows)]
            folded,
        })
    }

    pub(crate) fn module(&self, path: &Path) -> LuaResult<&[u8]> {
        let name = key(path);
        let r = self
            .index
            .files
            .get(&name)
            .filter(|r| r.module)
            .ok_or_else(|| LuaError::runtime(format!("missing bundled module {name}")))?;
        Ok(r.data(&self.bytes[self.start..]))
    }
    pub(crate) fn resolve(
        &self,
        base: &Path,
        request: &str,
        legacy: bool,
    ) -> Result<Option<PathBuf>> {
        let spec = request.replace('\\', "/");
        if spec.contains('\0')
            || spec.starts_with('/')
            || (spec.contains(':') && (legacy || !resolution::package_name(request)))
        {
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
                lua.create_string(data.read(0..data.size()).map_err(LuaError::external)?)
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
        let (mut ffi,mut ipc)=(false,false);
        while let Some(first)=args.first(){
            match first.as_str(){
                "--luauxtx-allow-ffi" if !ffi=>ffi=true,
                "--luauxtx-allow-ipc" if !ipc=>ipc=true,
                "--luauxtx-args"=>{args.remove(0);break},
                _=>break,
            }
            args.remove(0);
        }
        let entry = PathBuf::from(&self.index.entry);
        crate::native::execute_app(&entry, &args, ffi, ipc, mode, Some(self)).map_err(|e| e.to_string())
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
                    ..Record::default()
                },
            )]),
            imports: BTreeMap::new(),
        };
        let decode = |i: &Index| Bundle::decode(i.encode(&code, true)?, false);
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
                ..Record::default()
            },
        );
        assert!(decode(&index).is_err());
    }

    #[test]
    fn legacy_and_indexed_asset_corruption() {
        use flate2::{Compression, write::ZlibEncoder};
        use std::io::Write;
        let code = mlua::chunk::Compiler::new().compile("return true").unwrap();
        let mut index = Index {
            version: VERSION,
            luau: LUAU.into(),
            target: launcher::TARGET.into(),
            entry: "a.lua".into(),
            profile: "debug".into(),
            jit: "off".into(),
            shared: false,
            metadata: BTreeMap::new(),
            imports: BTreeMap::new(),
            files: BTreeMap::new(),
        };
        let mut body = Vec::new();
        index.files.insert(
            "a.lua".into(),
            Record::append(&mut body, &code, true, false).unwrap(),
        );
        index.files.insert(
            "b".into(),
            Record::append(&mut body, b"abc", false, false).unwrap(),
        );
        let raw = index.encode(&body, false).unwrap();
        let mut legacy = ZlibEncoder::new(vec![1], Compression::default());
        legacy.write_all(&raw[1..]).unwrap();
        let decoded = Bundle::decode(legacy.finish().unwrap(), false).unwrap();
        let asset = decoded.asset("b").unwrap();
        assert!(asset.compressed() && asset.stored_size().is_none());
        assert_eq!(&*asset.read(1..3).unwrap(), b"bc");

        body.truncate(code.len());
        let original = vec![42; 256 * 1024 + 3];
        let mut file = Record::append(&mut body, &original, false, true).unwrap();
        let first = file.blocks[0];
        file.blocks[0] = 0;
        index.files.insert("b".into(), file);
        assert!(Bundle::decode(index.encode(&body, true).unwrap(), false).is_err());
        index.files.get_mut("b").unwrap().blocks[0] = first;
        assert!(Bundle::decode(index.encode(&body, false).unwrap(), false).is_err());
        // Damage one block without changing the index. Looking up metadata
        // and reading the other block must not inflate this block.
        body[code.len()] ^= 0xff;
        let decoded = Bundle::decode(index.encode(&body, true).unwrap(), false).unwrap();
        let asset = decoded.asset("b").unwrap();
        assert_eq!(asset.stored_size(), Some(body.len() - code.len()));
        assert_eq!(asset.size(), original.len());
        assert_eq!(
            &*asset.read(original.len() - 3..original.len()).unwrap(),
            &[42; 3]
        );
        assert!(asset.read(0..1).is_err());
        assert!(asset.hash("sha256").is_err());
        assert!(asset.read(0..usize::MAX).is_err());
    }
}
