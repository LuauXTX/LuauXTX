use super::{Index, LUAU, Record, Result, VERSION, key, launcher, platform, valid_key};
use crate::resolution::{self, IMPORT_MAP_LIMIT};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

const HELP: &str = "Usage: luauxtx build [entrypoint] [options]
  -o, --output PATH             Output executable (default: application name)
  --standalone | --shared       Embed runtime (default) or use adjacent runtime library
  --debug | --release           Full debug info (default) or optimize with line info
  --strip | --no-strip          Omit or retain bytecode debug information
  --compress | --no-compress    Enable or disable bundle compression
  --include GLOB                Include extra modules or assets (repeatable)
  --exclude GLOB                Exclude project files (repeatable)
  --icon FILE.ico               Set Windows executable icon on Windows
  --subsystem console|windows   Choose Windows console or GUI subsystem
  --execution-level LEVEL       asInvoker (default), highestAvailable or requireAdministrator
  --no-bundle-runtime           Omit adjacent DLL for a shared Windows application
  --installed-runtime           Alias for --no-bundle-runtime
  --target TRIPLE               Use a prebuilt launcher for this target
  --native | --native-all | --no-native    Configure runtime JIT

Reads [build] or [package].entry from xtpkg.toml. Quote glob patterns.
Packaged FFI requires an explicit --luauxtx-allow-ffi at application startup.";

#[derive(Default, Deserialize)]
#[serde(default)]
struct Manifest {
    package: Package,
    build: Options,
    dependencies: BTreeMap<String, toml::Value>,
}
#[derive(Default, Deserialize)]
struct Package {
    entry: Option<String>,
    name: Option<String>,
    version: Option<String>,
    description: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Options {
    windows: platform::Windows,
    installed_runtime: Option<bool>,
    entrypoint: Option<String>,
    output: Option<String>,
    mode: Option<String>,
    profile: Option<String>,
    target: Option<String>,
    jit: Option<String>,
    strip: Option<bool>,
    compress: Option<bool>,
    include: Vec<String>,
    exclude: Vec<String>,
    metadata: BTreeMap<String, String>,
}

fn set(opt: &mut Option<String>, value: &str, what: &str) -> Result<()> {
    if opt.as_ref().is_some_and(|old| old != value) {
        return Err(format!("conflicting {what} options"));
    }
    *opt = Some(value.to_owned());
    Ok(())
}

fn parse() -> Result<Option<Options>> {
    let mut args = env::args_os().skip(2).map(|v| {
        v.into_string()
            .map_err(|_| "build arguments must be UTF-8".to_string())
    });
    let mut opts = Options::default();
    while let Some(arg) = args.next() {
        let arg = arg?;
        let mut value = || {
            args.next()
                .ok_or_else(|| format!("missing value after {arg}"))?
        };
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP}\nHost target: {}", launcher::TARGET);
                return Ok(None);
            }
            "-o" | "--output" => opts.output = Some(value()?),
            "--target" => opts.target = Some(value()?),
            "--subsystem" => opts.windows.subsystem = Some(value()?),
            "--execution-level" => opts.windows.execution_level = Some(value()?),
            "--installed-runtime" | "--no-bundle-runtime" => opts.installed_runtime = Some(true),
            "--icon" => {
                opts.metadata.insert("icon".into(), value()?);
            }
            "--include" => opts.include.push(value()?),
            "--exclude" => opts.exclude.push(value()?),
            "--strip" => opts.strip = Some(true),
            "--no-strip" => opts.strip = Some(false),
            "--compress" => opts.compress = Some(true),
            "--no-compress" => opts.compress = Some(false),
            "--debug" | "--release" => set(&mut opts.profile, &arg[2..], "profile")?,
            "--standalone" | "--shared" => set(&mut opts.mode, &arg[2..], "runtime mode")?,
            "--native" => set(&mut opts.jit, "directives", "JIT")?,
            "--native-all" => set(&mut opts.jit, "all", "JIT")?,
            "--no-native" => set(&mut opts.jit, "off", "JIT")?,
            _ if arg.starts_with('-') => {
                return Err(format!(
                    "unknown build option {arg:?}; see luauxtx build --help"
                ));
            }
            _ if opts.entrypoint.is_none() => opts.entrypoint = Some(arg),
            _ => return Err("expected only one entrypoint".into()),
        }
    }
    Ok(Some(opts))
}

fn patterns(values: &[String]) -> Result<GlobSet> {
    let mut set = GlobSetBuilder::new();
    for pattern in values {
        let pattern = pattern.replace('\\', "/");
        let pattern = pattern
            .strip_prefix("./")
            .unwrap_or(&pattern)
            .trim_end_matches('/');
        if pattern.is_empty()
            || pattern.starts_with('/')
            || pattern.contains(':')
            || pattern.split('/').any(|p| p == "..")
        {
            return Err(format!("expected a project-relative glob: {pattern}"));
        }
        for expr in [pattern.to_string(), format!("{pattern}/**")] {
            set.add(
                GlobBuilder::new(&expr)
                    .literal_separator(true)
                    .build()
                    .map_err(|e| e.to_string())?,
            );
        }
    }
    set.build().map_err(|e| e.to_string())
}

struct Inputs {
    include: GlobSet,
    exclude: GlobSet,
    files: BTreeMap<String, PathBuf>,
    maps: Vec<PathBuf>,
}

fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

impl Inputs {
    fn collect(&mut self, root: &Path, entry: &Path, output: &Path) -> Result<()> {
        let mut stack = vec![(root.to_path_buf(), false)];
        while let Some((dir, hidden)) = stack.pop() {
            for file in fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
                let file = file.map_err(|e| e.to_string())?;
                let path = file.path();
                if path == output {
                    continue;
                }
                let relative = path.strip_prefix(root).unwrap();
                let name = key(relative);
                if self.exclude.is_match(&name) {
                    continue;
                }
                let leaf = file
                    .file_name()
                    .into_string()
                    .map_err(|_| format!("non-UTF-8 filename in {}", dir.display()))?;
                let meta = file.metadata().map_err(|e| e.to_string())?;
                if link(&meta) {
                    if self.include.is_match(&name) {
                        return Err(format!(
                            "cannot include symbolic link or reparse point {name}"
                        ));
                    }
                    continue;
                }
                if meta.is_dir() {
                    if matches!(leaf.as_str(), ".git" | ".hg" | ".svn") {
                        continue;
                    }
                    let skip = hidden
                        || leaf.starts_with('.')
                        || matches!(
                            leaf.as_str(),
                            "target"
                                | "dist"
                                | "node_modules"
                                | "tests"
                                | "local"
                                | "benchmarks"
                                | "examples"
                        );
                    if !skip || entry.starts_with(&path) || !self.include.is_empty() {
                        stack.push((path, skip && !entry.starts_with(dir.join(&leaf))));
                    }
                    continue;
                }
                if !meta.is_file() {
                    continue;
                }
                if leaf == ".xtpkg-imports.json" && dir.ends_with("packages") && !hidden {
                    self.maps.push(path);
                    continue;
                }
                let module = name.ends_with(".lua") || name.ends_with(".luau");
                if path != entry
                    && !self.include.is_match(&name)
                    && (hidden || !module || leaf.starts_with('.') || name.ends_with(".d.luau"))
                {
                    continue;
                }
                if !valid_key(&name) || leaf.contains('\\') {
                    return Err(format!("invalid bundle path {name:?}"));
                }
                if self.files.insert(name.clone(), path).is_some() {
                    return Err(format!("duplicate bundle path {name}"));
                }
            }
        }
        Ok(())
    }

    fn imports(&self, root: &Path) -> Result<BTreeMap<String, BTreeMap<String, String>>> {
        let mut imports = BTreeMap::new();
        for map in &self.maps {
            let dir = map.parent().unwrap().strip_prefix(root).unwrap();
            let owner = dir.parent().unwrap_or(Path::new(""));
            if fs::metadata(map).map_err(|e| e.to_string())?.len() > IMPORT_MAP_LIMIT {
                return Err(format!("import map {} exceeds limit", map.display()));
            }
            let entries: BTreeMap<String, serde_json::Value> =
                serde_json::from_slice(&fs::read(map).map_err(|e| e.to_string())?)
                    .map_err(|e| format!("invalid import map {}: {e}", map.display()))?;
            let mut targets = BTreeMap::new();
            for (name, record) in entries {
                let path = record["path"].as_str().unwrap_or("");
                let path = path.strip_prefix("./").unwrap_or(path);
                let entry = record["entry"].as_str().unwrap_or("");
                if !resolution::package_name(&name)
                    || !resolution::safe_path(path)
                    || !resolution::safe_path(entry)
                    || !(entry.ends_with(".lua") || entry.ends_with(".luau"))
                {
                    return Err(format!(
                        "invalid package record {name:?} in {}",
                        map.display()
                    ));
                }
                let target = key(&dir.join(path).join(entry));
                if !self.files.contains_key(&target) {
                    return Err(format!(
                        "package {name:?} entry {target} is missing or excluded; run xtpkg install and check exclusions"
                    ));
                }
                targets.insert(name, target);
            }
            imports.insert(key(owner), targets);
        }
        Ok(imports)
    }
}

pub(crate) fn build() -> Result<()> {
    let Some(mut cli) = parse()? else {
        return Ok(());
    };
    let cwd = env::current_dir()
        .and_then(fs::canonicalize)
        .map_err(|e| e.to_string())?;
    let explicit = cli
        .entrypoint
        .as_ref()
        .map(|path| fs::canonicalize(path).map_err(|e| format!("entrypoint {path}: {e}")))
        .transpose()?;
    let base = explicit.as_deref().and_then(Path::parent).unwrap_or(&cwd);
    let root = base
        .ancestors()
        .find(|p| p.join("xtpkg.toml").is_file())
        .unwrap_or_else(|| {
            if base.starts_with(&cwd) {
                &cwd
            } else if base.ends_with("src") {
                base.parent().unwrap_or(base)
            } else {
                base
            }
        });
    let manifest = root.join("xtpkg.toml");
    let project: Manifest = if manifest.is_file() {
        toml::from_str(&fs::read_to_string(&manifest).map_err(|e| e.to_string())?)
            .map_err(|e| format!("{}: {e}", manifest.display()))?
    } else {
        Manifest::default()
    };
    let config = project.build;
    let entry = match explicit {
        Some(ref p) => p.clone(),
        None => {
            let p = config.entrypoint.or(project.package.entry).ok_or(
                "supply an entrypoint or set [build].entrypoint or [package].entry in xtpkg.toml",
            )?;
            fs::canonicalize(root.join(&p)).map_err(|e| format!("entrypoint {p}: {e}"))?
        }
    };
    let script = key(entry
        .strip_prefix(root)
        .map_err(|_| "entrypoint outside project root")?);
    if !(script.ends_with(".lua") || script.ends_with(".luau")) || !entry.is_file() {
        return Err("entrypoint must be a .lua or .luau file".into());
    }
    let shared = match cli.mode.or(config.mode).as_deref().unwrap_or("standalone") {
        "standalone" => false,
        "shared" => true,
        _ => return Err("unsupported build mode".into()),
    };
    let profile = cli
        .profile
        .or(config.profile)
        .unwrap_or_else(|| "debug".into());
    let (opt, debug) = match profile.as_str() {
        "debug" => (1, 2),
        "release" => (2, 1),
        _ => return Err("profile must be debug or release".into()),
    };
    let jit = cli
        .jit
        .or(config.jit)
        .unwrap_or_else(|| "directives".into());
    if !matches!(jit.as_str(), "directives" | "all" | "off") {
        return Err("jit must be directives, all or off".into());
    }
    let target = platform::target(cli.target.or(config.target).as_deref())?;
    let mut metadata = config.metadata;
    let pe = platform::suffix(&target) == ".exe";
    let installed = cli
        .installed_runtime
        .or(config.installed_runtime)
        .unwrap_or(false);
    if installed && (!shared || !pe) {
        return Err(
            "--no-bundle-runtime / --installed-runtime requires --shared and a Windows target"
                .into(),
        );
    }
    if !pe && (cli.windows.subsystem.is_some() || cli.windows.execution_level.is_some()) {
        return Err("Windows executable options require a Windows target".into());
    }
    let mut windows = if pe {
        config.windows
    } else {
        platform::Windows::default()
    };
    windows.subsystem = cli.windows.subsystem.or(windows.subsystem);
    windows.execution_level = cli.windows.execution_level.or(windows.execution_level);
    windows.icon = cli
        .metadata
        .remove("icon")
        .map(PathBuf::from)
        .or_else(|| windows.icon.take().map(|p| root.join(p)))
        .or_else(|| metadata.remove("icon").map(|p| root.join(p)));
    metadata.remove("icon");
    for (k, v) in [
        ("name", project.package.name),
        ("version", project.package.version),
        ("description", project.package.description),
    ] {
        if let Some(v) = v {
            metadata.entry(k.into()).or_insert(v);
        }
    }
    let name = metadata
        .entry("name".into())
        .or_insert_with(|| entry.file_stem().unwrap().to_string_lossy().into_owned());
    let output = if let Some(out) = cli.output {
        cwd.join(out)
    } else if let Some(out) = config.output {
        root.join(out)
    } else {
        if name.contains(['/', '\\', ':']) || !valid_key(name) {
            return Err("invalid default application name; specify --output".into());
        }
        root.join(format!("{name}{}", platform::suffix(&target)))
    };
    if output == entry
        || output
            .extension()
            .is_some_and(|s| s == "luau" || s == "lua")
    {
        return Err("output cannot replace a script".into());
    }
    let mut inputs = Inputs {
        include: patterns(if cli.include.is_empty() {
            &config.include
        } else {
            &cli.include
        })?,
        exclude: patterns(if cli.exclude.is_empty() {
            &config.exclude
        } else {
            &cli.exclude
        })?,
        files: BTreeMap::new(),
        maps: Vec::new(),
    };
    inputs.collect(root, &entry, &output)?;
    if platform::suffix(&target) == ".exe" {
        let mut names = std::collections::HashSet::new();
        for name in inputs.files.keys() {
            if !names.insert(name.to_lowercase()) {
                return Err(format!("ambiguous Windows bundle name {name}"));
            }
        }
    }
    if !inputs.files.contains_key(&script) {
        return Err(format!("entrypoint {script} excluded from bundle"));
    }
    let imports = inputs.imports(root)?;
    for dep in project.dependencies.keys() {
        if !imports.get("").is_some_and(|m| m.contains_key(dep)) {
            return Err(format!(
                "missing installed dependency {dep:?}; run xtpkg install first"
            ));
        }
    }
    let compiler = mlua::chunk::Compiler::new()
        .set_optimization_level(opt)
        .set_debug_level(if cli.strip.or(config.strip).unwrap_or(false) {
            0
        } else {
            debug
        });
    let mut files = BTreeMap::new();
    let mut data = Vec::new();
    let compress = cli.compress.or(config.compress).unwrap_or(false);
    let mut expanded = 0;
    for (name, path) in inputs.files {
        if fs::metadata(&path).map_err(|e| e.to_string())?.len() > launcher::LIMIT as u64 {
            return Err(format!("{name}: file exceeds bundle size limit"));
        }
        let raw = fs::read(&path).map_err(|e| format!("{name}: {e}"))?;
        let module = name.ends_with(".luau") || name.ends_with(".lua");
        let bytes = if module {
            let text = std::str::from_utf8(&raw).map_err(|e| format!("{name}: {e}"))?;
            compiler.compile(text).map_err(|e| format!("{name}: {e}"))?
        } else {
            raw
        };
        expanded += bytes.len();
        if expanded > launcher::LIMIT {
            return Err("bundle exceeds 256 MiB".into());
        }
        files.insert(name, Record::append(&mut data, &bytes, module, compress)?);
    }
    let index = Index {
        version: VERSION,
        luau: LUAU.to_string(),
        entry: script,
        target,
        profile,
        jit,
        shared,
        metadata,
        files,
        imports,
    };
    let payload = index.encode(&data, compress)?;
    platform::emit(
        &output,
        &index.target,
        shared,
        installed,
        &windows,
        &payload,
    )?;
    println!(
        "Built {} ({} files, {} bundle bytes)",
        output.display(),
        index.files.len(),
        payload.len()
    );
    Ok(())
}
