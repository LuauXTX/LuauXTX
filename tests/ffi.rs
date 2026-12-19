//! Run the real CLI against a freshly built native library on each host.
mod common;
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../src/winhost.rs"]
mod winhost;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?} failed ({})\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_luauxtx"))
}

#[test]
fn ffi_requires_leading_permission() {
    run(cli().arg("tests/ffi/denied.luau"));
    run(cli().args(["tests/ffi/denied.luau", "--", "--allow-ffi"]));
    run(cli().args([
        "run",
        "tests/ffi/denied.luau",
        "--native-all",
        "--allow-ffi",
    ]));
}

#[test]
fn native_library() {
    let dir = TempDir(env::temp_dir().join(format!("luauxtx ffi {}", uuid::Uuid::new_v4())));
    fs::create_dir(&dir.0).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let library = dir.0.join(format!("fixture{}", env::consts::DLL_SUFFIX));
    run(
        Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .current_dir(&dir.0)
            .args(["--edition=2024", "--crate-type=cdylib"])
            .arg(root.join("tests/ffi/library.rs"))
            .arg("-o")
            .arg(&library),
    );
    for script in ["tests/ffi/native.luau", "examples/ffi.luau"] {
        run(cli()
            .arg("--allow-ffi")
            .arg(root.join(script))
            .arg("--")
            .arg(&library)
            .arg(env::consts::ARCH)
            .current_dir(&dir.0));
    }
    for mode in ["--native-all", "--no-native"] {
        run(cli()
            .args(["run", "--allow-ffi", "tests/ffi/native.luau", mode, "--"])
            .arg(&library)
            .arg(env::consts::ARCH));
    }
    #[cfg(windows)]
    run(cli().args(["--allow-ffi", "examples/ffi-windows.luau"]));
    let (host, _) = common::stage_runtime(&dir.0);
    let project = dir.0.join("project");
    fs::create_dir(&project).unwrap();
    fs::copy(
        root.join("tests/ffi/native.luau"),
        project.join("main.luau"),
    )
    .unwrap();
    for mode in ["--standalone", "--shared"] {
        let app = dir
            .0
            .join("dist")
            .join(format!("test{mode}{}", env::consts::EXE_SUFFIX));
        run(Command::new(&host)
            .current_dir(&project)
            .args(["build", "main.luau", mode, "-o"])
            .arg(&app));
        let denied = Command::new(&app).arg(&library).output().unwrap();
        #[cfg(windows)]
        if mode == "--shared"
            && winhost::elevated().unwrap()
            && String::from_utf8_lossy(&denied.stderr).contains("LuauXTX Runtime Required")
        {
            // An elevated runner cannot load the user-writable staging DLL.
            assert!(!denied.status.success());
            assert!(String::from_utf8_lossy(&denied.stderr).contains("Program Files"));
            continue;
        }
        assert!(
            !denied.status.success()
                && String::from_utf8_lossy(&denied.stderr).contains("--luauxtx-allow-ffi"),
            "{denied:?}"
        );
        run(Command::new(&app)
            .arg("--luauxtx-allow-ffi")
            .arg(&library)
            .arg(env::consts::ARCH));
    }
}
