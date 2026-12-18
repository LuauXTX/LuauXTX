use std::{
    env, fs,
    path::{Path, PathBuf},
};

pub fn stage_runtime(dest: &Path) -> (PathBuf, String) {
    // Cargo test leaves cdylibs in the dependency output directory instead
    // of staging them beside the tools as a normal cargo build does.
    let cli = Path::new(env!("CARGO_BIN_EXE_luauxtx"));
    let dir = cli.parent().unwrap();
    let libname = format!(
        "{}luauxtx{}",
        env::consts::DLL_PREFIX,
        env::consts::DLL_SUFFIX
    );
    let mut candidates = vec![dir.join("deps").join(&libname), dir.join(&libname)];
    if let Ok(entries) = fs::read_dir(dir.join("build/luauxtx")) {
        for entry in entries.flatten() {
            candidates.push(entry.path().join("out").join(&libname));
        }
    }
    let runtime = candidates
        .iter()
        .filter(|path| path.is_file())
        .max_by_key(|path| fs::metadata(path).unwrap().modified().unwrap())
        .expect("built runtime library");
    for file in [
        cli,
        Path::new(env!("CARGO_BIN_EXE_luauxtx-shared")),
        runtime,
    ] {
        fs::copy(file, dest.join(file.file_name().unwrap())).unwrap();
    }
    (dest.join(cli.file_name().unwrap()), libname)
}
