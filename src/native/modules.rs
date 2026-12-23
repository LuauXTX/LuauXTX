//! The importing closure, not the current call stack, owns dependency edges.
use super::*;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};
type Edges = BTreeMap<String, (u64, BTreeSet<String>)>;
#[derive(Clone, Default)]
pub(super) struct Graph(Rc<RefCell<Edges>>, Rc<Cell<u64>>);
impl Graph {
    pub fn begin(&self, name: &str) -> (String, u64) {
        let id = self.1.get() + 1;
        self.1.set(id);
        self.0
            .borrow_mut()
            .insert(name.into(), (id, Default::default()));
        (name.into(), id)
    }
    pub fn remove(&self, name: &str) {
        self.0.borrow_mut().remove(name);
    }
    fn reverse(&self, key: &str) -> Vec<String> {
        self.0
            .borrow()
            .iter()
            .filter(|(_, (_, deps))| deps.contains(key))
            .map(|(n, _)| n.clone())
            .collect()
    }
}
pub(super) fn resolve(loader: &ModuleLoader, base: &Path, spec: &str) -> LuaResult<String> {
    let builtin = crate::builtin_name(spec);
    if let Some(name) = builtin {
        if standard_library_source(name).is_none() {
            return Err(LuaError::runtime(format!(
                "unknown native module {spec:?}; no matching module in lib/"
            )));
        }
        return Ok(format!("@luauxtx/{name}"));
    }
    let legacy = standard_library_source(spec).is_some();
    let path = if let Some(bundle) = &loader.bundle {
        bundle.resolve(base, spec, legacy)
    } else if legacy {
        resolve_file(&base.join(spec))
    } else {
        resolve_module(base, spec).map(Some)
    }
    .map_err(LuaError::runtime)?;
    Ok(path.map_or_else(
        || format!("@luauxtx/{spec}"),
        |p| p.to_string_lossy().into_owned(),
    ))
}
pub(super) fn create_require(
    lua: &Lua,
    base: PathBuf,
    loader: ModuleLoader,
) -> LuaResult<Function> {
    lua.create_function(move |lua, spec: String| {
        let key = resolve(&loader, &base, &spec)?;
        let value = if let Some(name) = key.strip_prefix("@luauxtx/") {
            let mut std = loader.clone();
            std.owner = None;
            execute_standard_module(lua, name, &base, std)?
        } else {
            execute_module(lua, Path::new(&key), loader.clone())?
        };
        if let Some((owner, id)) = &loader.owner
            && let Some((active, deps)) = loader.graph.0.borrow_mut().get_mut(owner)
            && active == id
        {
            deps.insert(key);
        }
        Ok(value)
    })
}
fn loaded(loader: &ModuleLoader) -> LuaResult<Vec<String>> {
    let mut names: Vec<_> = loader.graph.0.borrow().keys().cloned().collect();
    for item in loader.standard_cache.clone().pairs::<String, Value>() {
        names.push(format!("@luauxtx/{}", item?.0));
    }
    names.sort();
    Ok(names)
}
fn update(
    lua: &Lua,
    l: &ModuleLoader,
    key: String,
    recursive: bool,
    reload: bool,
) -> LuaResult<Value> {
    if key.starts_with("@luauxtx/") {
        return Err(LuaError::runtime("cannot invalidate a built-in module"));
    }
    if l.file_loading
        .clone()
        .pairs::<String, Value>()
        .next()
        .is_some()
    {
        return Err(LuaError::runtime(
            "cannot reload during module initialization",
        ));
    }
    let mut affected = vec![key.clone()];
    if recursive {
        let mut i = 0;
        while i < affected.len() {
            for parent in l.graph.reverse(&affected[i]) {
                if !affected.contains(&parent) {
                    affected.push(parent)
                }
            }
            i += 1;
        }
    }
    // Snapshot identities and edges, never copy module objects. Reload is synchronous.
    let graph = l.graph.0.borrow().clone();
    let snapshot = affected
        .iter()
        .map(|k| l.file_cache.raw_get::<Value>(k.as_str()))
        .collect::<LuaResult<Vec<_>>>()?;
    for name in &affected {
        l.graph.remove(name);
        l.file_cache.raw_set(name.as_str(), Value::Nil)?;
        l.file_loaded.raw_set(name.as_str(), Value::Nil)?;
    }
    if !reload {
        return Ok(Value::Integer(
            affected.iter().filter(|k| graph.contains_key(*k)).count() as _,
        ));
    }
    for name in &affected {
        if let Err(e) = execute_module(lua, Path::new(name), l.clone()) {
            let current = l.graph.0.replace(graph.clone());
            for name in current.keys().filter(|k| !graph.contains_key(*k)) {
                l.file_cache.raw_set(name.as_str(), Value::Nil)?;
                l.file_loaded.raw_set(name.as_str(), Value::Nil)?;
            }
            for (name, v) in affected.iter().zip(snapshot) {
                l.file_cache.raw_set(name.as_str(), v)?;
                if graph.contains_key(name) {
                    l.file_loaded.raw_set(name.as_str(), true)?;
                }
            }
            return Err(e);
        }
    }
    l.file_cache.raw_get(key)
}
pub(super) fn install(lua: &Lua, l: ModuleLoader, base: PathBuf) -> LuaResult<()> {
    let api = lua.create_table()?;
    let view = l.clone();
    api.set("loaded", lua.create_function(move |_, ()| loaded(&view))?)?;
    for op in [
        "resolve",
        "isLoaded",
        "dependencies",
        "dependents",
        "reload",
        "invalidate",
    ] {
        let loader = l.clone();
        let root = base.clone();
        api.set(
            op,
            lua.create_function(move |lua, (spec, recursive): (String, Option<bool>)| {
                let key = if loader.graph.0.borrow().contains_key(&spec) || (loader.bundle.is_some() && loader.graph.0.borrow().values().any(|(_,deps)|deps.contains(&spec))) {
                    spec
                } else {
                    resolve(&loader, &root, &spec)?
                };
                match op {
                    "resolve" => Ok(Value::String(lua.create_string(key)?)),
                    "isLoaded" => Ok(Value::Boolean(
                        if let Some(n) = key.strip_prefix("@luauxtx/") {
                            loader.standard_cache.contains_key(n)?
                        } else {
                            loader.file_loaded.contains_key(key)?
                        },
                    )),
                    "dependencies" => Ok(Value::Table(
                        lua.create_sequence_from(
                            loader
                                .graph
                                .0
                                .borrow()
                                .get(&key)
                                .into_iter()
                                .flat_map(|(_, deps)| deps.iter().cloned()),
                        )?,
                    )),
                    "dependents" => Ok(Value::Table(
                        lua.create_sequence_from(loader.graph.reverse(&key))?,
                    )),
                    _ => update(
                        lua,
                        &loader,
                        key,
                        recursive.unwrap_or(false),
                        op == "reload",
                    ),
                }
            })?,
        )?;
    }
    l.native.set("modules", api)
}
