#[cfg(windows)]
use luauxtx::package::launcher;
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use uuid::Uuid;
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../src/package/discovery.rs"]
mod discovery;
#[cfg(windows)]
#[path = "../src/winhost.rs"]
mod winhost;

struct Project {
    root: PathBuf,
    src: PathBuf,
    app: PathBuf,
    work: PathBuf,
}

fn success(out: Output) -> String {
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n")
}

fn fails(out: Output, message: &str) {
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(message),
        "expected {message}: {out:?}"
    );
}

impl Project {
    fn new() -> Self {
        let temp = env::temp_dir();
        #[cfg(unix)]
        let temp = temp.canonicalize().unwrap();
        let root = temp.join(format!("xtx app 雪 {}", Uuid::new_v4()));
        let src = root.join("project");
        let work = root.join("elsewhere");
        let app = root
            .join("dist")
            .join(format!("demo{}", env::consts::EXE_SUFFIX));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&work).unwrap();
        Self {
            root,
            src,
            app,
            work,
        }
    }
    fn write(&self, name: &str, body: &str) {
        let path = self.src.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap()
    }
    fn build(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_luauxtx"))
            .current_dir(&self.src)
            .env("PATH", "")
            .arg("build")
            .args(args)
            .arg("-o")
            .arg(&self.app)
            .output()
            .unwrap()
    }
    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.app);
        cmd.current_dir(&self.work)
            .env("PATH", "")
            .env("XTX_EXAMPLE", "yes");
        cmd
    }
    fn run(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }
    fn remove_sources(&self) {
        fs::remove_dir_all(&self.src).unwrap()
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn binary_extraction_and_checksums() {
    let p = Project::new();
    p.write(
        "main.luau",
        r#"
local hash=...
local assets=require("@xtx/assets")
assert(assets==require("@luauxtx/assets"))
assert(assets.exists("runtime/lib.bin") and process.bundle.exists("runtime/lib.bin"))
assert(not assets.exists("../lib.bin") and not assets.exists("main.luau"))
assert(#assets.list()==1 and #assets.read("runtime/lib.bin")==2097152)
local function fails(code,name,path,opts)
    local ok,e=pcall(function() assets.extract(name,path,opts):await() end)
    assert(not ok and type(e)=="table" and e.operation=="extract" and e.code==code,tostring(e))
end
fails("EINVAL","../escape","out.bin")
fails("EINVAL","runtime/lib.bin","../out.bin")
if require("@xtx/system/os").platform()=="windows" then
    for _,path in {"C:out.bin","out.bin:stream","nul.txt","COM1",".. /out.bin"} do
        fails("EINVAL","runtime/lib.bin",path)
    end
end
fails("EINVAL","runtime/lib.bin","..\u{5c}out.bin")
fails("ENOENT","main.luau","out.bin")
fails("ENOENT","runtime/lib.bin","missing/out.bin")
fails("EINVAL","runtime/lib.bin","out.bin",{sha256=string.rep("0",64)})
assert(not fs.exists("out.bin"))
fs.write("out.bin","old"):await()
fails("EEXIST","runtime/lib.bin","out.bin")
fails("EINVAL","runtime/lib.bin","out.bin",{overwrite=true,sha256="bad"})
assert(fs.read("out.bin"):await()=="old")
process.bundle.extract("runtime/lib.bin","out.bin",{overwrite=true,sha256=hash}):await()
if fs.exists("link") then fails("EINVAL","runtime/lib.bin","link/leak.bin") end
"#,
    );
    use sha2::{Digest, Sha256};
    let data = (0..=255u8).cycle().take(2097152).collect::<Vec<_>>();
    p.write("runtime/lib.bin", "");
    fs::write(p.src.join("runtime/lib.bin"), &data).unwrap();
    success(p.build(&["main.luau", "--include", "runtime/**", "--compress"]));
    p.remove_sources();
    #[cfg(windows)]
    junction::create(&p.root, p.work.join("link")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&p.root, p.work.join("link")).unwrap();
    success(p.run(&[&format!("{:x}", Sha256::digest(&data))]));
    assert!(fs::read(p.work.join("out.bin")).unwrap() == data);
    assert!(!p.root.join("leak.bin").exists());
    assert_eq!(fs::read_dir(&p.work).unwrap().count(), 2);
}

#[cfg(windows)]
fn check_windows(image: &[u8], subsystem: u16, level: &str) {
    let p = u32::from_le_bytes(image[60..64].try_into().unwrap()) as usize;
    assert_eq!(&image[p + 92..p + 94], &subsystem.to_le_bytes());
    assert!(
        memchr::memmem::find(
            image,
            format!(r#"<requestedExecutionLevel level="{level}""#).as_bytes()
        )
        .is_some()
    );
}

#[cfg(windows)]
#[test]
fn windows_manifest_and_versions() {
    let p = Project::new();
    p.write("app.luau", "fs.write('gui.txt','ok'):await()");
    p.write(
        "xtpkg.toml",
        r#"
[build]
entrypoint = "app.luau"
[build.windows]
subsystem = "windows"
executionLevel = "highestAvailable"
productName = "XTX test"
fileVersion = "1.2.3.4"
productVersion = "5.6.7"
companyName = "LuauXTX"
description = "Runtime test"
"#,
    );
    success(p.build(&[]));
    let image = fs::read(&p.app).unwrap();
    check_windows(&image, 2, "highestAvailable");
    for s in ["XTX test", "1.2.3.4", "5.6.7", "Runtime test", "LuauXTX"] {
        let bytes = s
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        assert!(memchr::memmem::find(&image, &bytes).is_some());
    }
    success(p.build(&[
        "--subsystem",
        "console",
        "--execution-level",
        "requireAdministrator",
    ]));
    check_windows(&fs::read(&p.app).unwrap(), 3, "requireAdministrator");
    // Only launch asInvoker. No test should display a consent dialog.
    success(p.build(&["--execution-level", "asInvoker"]));
    check_windows(&fs::read(&p.app).unwrap(), 2, "asInvoker");
    success(p.run(&[]));
    assert_eq!(fs::read_to_string(p.work.join("gui.txt")).unwrap(), "ok");
    fails(p.build(&["--execution-level", "other"]), "executionLevel");
    fails(p.build(&["--subsystem", "other"]), "subsystem");
}

#[test]
fn single_file_io_arguments_permissions_and_exit() {
    let p = Project::new();
    p.write(
        "main.luau",
        r#"--!native
local first, second, third = ...
assert(first == process.argv[3] and second == process.argv[4] and third == process.argv[5])
assert(process.argv[2] == "main.luau" and process.getenv("XTX_EXAMPLE") == "yes")
if first == "exit" then process.exit(17) end
if first == "ffi" then
    local ffi=require("@xtx/ffi")
    local bytes=ffi.alloc(3)
    bytes:write(0,"abc")
    print(bytes:read(0,3))
    bytes:free()
    return
end
assert(not pcall(require,"@luauxtx/ffi"))
assert(first=="--allow-ffi" and second=="--" and third=="two words")
local input=assert(process.readLine())
fs.write("result.txt",input,{atomic=true,overwrite=false}):await()
print(fs.read("result.txt"):await())"#,
    );
    success(p.build(&["main.luau", "--target", "host"]));
    p.remove_sources();
    let mut child = p
        .command()
        .args(["--allow-ffi", "--", "two words"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"hello\r\n").unwrap();
    assert_eq!(success(child.wait_with_output().unwrap()), "hello\n");
    assert_eq!(
        fs::read_to_string(p.work.join("result.txt")).unwrap(),
        "hello"
    );
    assert_eq!(p.run(&["exit"]).status.code(), Some(17));
    fails(p.run(&["ffi"]), "--luauxtx-allow-ffi");
    fails(p.run(&["--luauxtx-args", "ffi"]), "--luauxtx-allow-ffi");
    assert_eq!(success(p.run(&["--luauxtx-allow-ffi", "ffi"])), "abc\n");
    assert_eq!(fs::read_dir(p.app.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn project_manifest_dynamic_modules_packages_assets_and_isolation() {
    let p = Project::new();
    p.write(
        "xtpkg.toml",
        r#"
[package]
name = "base"
version = "1.2.3"
entry = "src/main.luau"
[dependencies]
alias = "*"
[build]
mode = "shared"
include = ["assets/**","local/plugin.luau"]
exclude = ["assets/private/**","ignored.lua"]
output = "unwanted"
profile = "release"
compress = true
[build.metadata]
name = "demo"
description = "A packaged app"
"#,
    );
    p.write("src/main.luau",r#"--!native
local bundle = process.bundle
assert(bundle.metadata.name=="demo" and bundle.metadata.version=="1.2.3" and bundle.profile=="release")
assert(not bundle.shared and bundle.jit=="all" and bundle.entrypoint=="src/main.luau")
assert(process.executableDir ~= process.cwd())
assert(bundle.read("assets/item.bin")=="\0\xffX" and #bundle.list()==1)
assert(not pcall(bundle.read,"src/main.luau") and not pcall(bundle.read,"assets/private/token"))
assert(not pcall(bundle.read,"../outside"))
local plugins={one="./sub",two="../local/plugin"}
local lazy=require(plugins[...])
assert(lazy==require("./sub/init") and lazy()==123)
assert(require(plugins.two) == 10)
assert(require("alias")==require("scope/pkg") and require("alias")()==77)
assert(require("dep")==42)
assert(require("system/fs")==false and require("system/fs")==false and visits==1)
assert(require("@xtx/system/fs")==fs)
assert(not pcall(require,"./outside") and not pcall(require,"../../outside"))
local ok,msg=pcall(require,"./cycle")
assert(not ok and tostring(msg):find("circular require",1,true))
print("ok")"#);
    p.write(
        "src/sub/init.luau",
        "return function() return require('../value') end",
    );
    p.write(
        "src/value.lua",
        "@native\nlocal function f() return 123 end\nreturn f()",
    );
    p.write("src/system/fs.luau", "visits=(visits or 0)+1; return false");
    p.write("src/cycle.luau", "return require('./cycle')");
    p.write("local/plugin.luau", "return 10");
    p.write("ignored.lua", "broken !!!!");
    p.write("assets/private/token", "hidden");
    fs::write(p.src.join("assets/item.bin"), [0, 255, b'X']).unwrap();
    p.write("packages/.xtpkg-imports.json",r#"{"alias":{"path":"./scope/pkg","entry":"src/main.luau"},"scope/pkg":{"path":"scope/pkg","entry":"src/main.luau"},"dep":{"path":"dep","entry":"init.lua"}}"#);
    p.write(
        "packages/scope/pkg/src/main.luau",
        "return function() return require('dep') end",
    );
    p.write("packages/dep/init.lua", "return 42");
    p.write(
        "packages/scope/pkg/packages/.xtpkg-imports.json",
        r#"{"dep":{"path":"./nested","entry":"init.luau"}}"#,
    );
    p.write("packages/scope/pkg/packages/nested/init.luau", "return 77");
    success(p.build(&["--standalone", "--native-all"]));
    assert!(!p.src.join("unwanted").exists());
    let bytes = fs::read(&p.app).unwrap();
    success(p.build(&["--standalone", "--native-all"]));
    // Signatures may vary, compare the embedded bundle digest instead.
    assert_eq!(digest(&bytes), digest(&fs::read(&p.app).unwrap()));
    p.remove_sources();
    fs::write(p.work.join("outside.luau"), "return true").unwrap();
    fs::write(p.app.parent().unwrap().join("outside.luau"), "return true").unwrap();
    assert_eq!(success(p.run(&["one"])), "ok\n");
}

fn locator(image: &[u8]) -> usize {
    memchr::memmem::find_iter(image, b"XTX_APP_SLOT_01!")
        .find(|&p| {
            image.get(p + 112..p + 128) == Some(b"XTX_END_SLOT_01!")
                && image[p + 64..p + 72] != [0; 8]
        })
        .unwrap()
}
fn digest(image: &[u8]) -> &[u8] {
    let i = locator(image);
    &image[i + 80..i + 112]
}

#[test]
fn errors_and_bad_inputs() {
    let p = Project::new();
    p.write("app.luau", "return require('./nested')");
    p.write("nested.luau", "error('boom')");
    fs::create_dir_all(p.app.parent().unwrap()).unwrap();
    fs::write(&p.app, "unrelated").unwrap();
    fails(p.build(&["app.luau"]), "refusing to overwrite");
    assert_eq!(fs::read_to_string(&p.app).unwrap(), "unrelated");
    fs::remove_file(&p.app).unwrap();
    fails(
        p.build(&["app.luau", "--target", "no-such-os"]),
        "unsupported target",
    );
    fails(
        p.build(&["app.luau", "--target", "x86_64-unknown-linux-impossible"]),
        "launcher unavailable",
    );
    fails(p.build(&["app.luau", "--exclude", "app.luau"]), "excluded");
    fails(
        p.build(&["app.luau", "--shared", "--standalone"]),
        "conflicting",
    );
    p.write("bad.lua", "unfinished = ");
    fails(p.build(&["app.luau"]), "bad.lua");
    fs::remove_file(p.src.join("bad.lua")).unwrap();
    p.write(
        "packages/.xtpkg-imports.json",
        r#"{"bad":{"path":"../escape","entry":"init.lua"}}"#,
    );
    fails(p.build(&["app.luau"]), "invalid package");
    fs::remove_file(p.src.join("packages/.xtpkg-imports.json")).unwrap();
    success(p.build(&["app.luau", "--debug", "--no-native"]));
    fails(p.run(&[]), "nested.luau:1");
    let mut image = fs::read(&p.app).unwrap();
    let i = locator(&image);
    let start = u64::from_le_bytes(image[i + 64..i + 72].try_into().unwrap()) as usize;
    assert!(!image[start..].windows(13).any(|w| w == b"error('boom')"));
    // Modifying a signed Mach-O invalidates it before the loader can run.
    #[cfg(not(target_os = "macos"))]
    {
        // Windows may keep the previous image mapped briefly after exit.
        // Use a separate executable for each malformed bundle.
        let run_invalid = |name: &str, bytes: &[u8], message: &str| {
            let app = p
                .app
                .with_file_name(format!("{name}{}", env::consts::EXE_SUFFIX));
            fs::write(&app, bytes).unwrap();
            #[cfg(unix)]
            fs::set_permissions(&app, fs::metadata(&p.app).unwrap().permissions()).unwrap();
            fails(
                Command::new(app)
                    .current_dir(&p.work)
                    .env("PATH", "")
                    .output()
                    .unwrap(),
                message,
            );
        };
        image[start + 1] ^= 1;
        run_invalid("checksum", &image, "checksum mismatch");
        image.truncate(start);
        run_invalid("truncated", &image, "truncated");
        image[i + 64..i + 72].fill(255);
        run_invalid("offset", &image, "invalid offset");
    }
}

#[test]
#[cfg(windows)]
fn windows_icon_is_installed_before_packaging() {
    let p = Project::new();
    p.write("main.luau", "print('icon')");
    let mut ico = vec![
        0, 0, 1, 0, 1, 0, 1, 1, 0, 0, 1, 0, 32, 0, 48, 0, 0, 0, 22, 0, 0, 0,
    ];
    for field in [40u32, 1, 2, 0x00200001, 0, 4, 0, 0, 0, 0] {
        ico.extend_from_slice(&field.to_le_bytes());
    }
    ico.extend_from_slice(&[11, 22, 33, 255, 0, 0, 0, 0]);
    fs::write(p.src.join("demo.ico"), &ico).unwrap();
    success(p.build(&["main.luau", "--icon", "demo.ico"]));
    let image = fs::read(&p.app).unwrap();
    assert!(memchr::memmem::find(&image, &ico[22..]).is_some());
    p.write("bad.ico", "invalid");
    fails(p.build(&["main.luau", "--icon", "bad.ico"]), "ICO");
    assert_eq!(success(p.run(&[])), "icon\n");
}

#[test]
fn shared_runtime_compatibility() {
    let p = Project::new();
    p.write(
        "app.luau",
        "assert(process.bundle.shared); print(require('./mod') .. (...))",
    );
    p.write("mod.luau", "return 'shared '");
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
        fs::copy(file, p.root.join(file.file_name().unwrap())).unwrap();
    }
    success(
        Command::new(p.root.join(cli.file_name().unwrap()))
            .current_dir(&p.src)
            .env("PATH", "")
            .args([
                "build",
                "app.luau",
                "--shared",
                "--strip",
                "--release",
                "--compress",
                "-o",
            ])
            .arg(&p.app)
            .output()
            .unwrap(),
    );
    let lib = p.app.with_file_name(libname);
    #[cfg(windows)]
    check_windows(&fs::read(&p.app).unwrap(), 3, "asInvoker");
    #[cfg(windows)]
    {
        use winreg::{RegKey, enums::*};
        let missing = p.work.join("luauxtx.dll");
        let path = format!(r"Software\XTX-discovery-{}", Uuid::new_v4());
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = hkcu
            .create_subkey_with_flags(&path, KEY_WRITE | KEY_WOW64_64KEY)
            .unwrap();
        key.set_value("InstallPath", &"..").unwrap();
        let bad = discovery::load_from(&missing, &path, false);
        key.set_value("InstallPath", &lib.parent().unwrap().as_os_str())
            .unwrap();
        let user = discovery::load_from(&missing, &path, false);
        let elevated = discovery::load_from(&missing, &path, true);
        drop(key);
        hkcu.delete_subkey_with_flags(path, KEY_WOW64_64KEY)
            .unwrap();
        assert!(bad.unwrap_err().contains("absolute local drive"));
        assert!(user.is_ok(), "{user:?}");
        assert!(!elevated.unwrap_err().contains("HKCU"));
        drop(user);
        let remote = p.work.join("registered.exe");
        success(
            Command::new(p.root.join(cli.file_name().unwrap()))
                .current_dir(&p.src)
                .args([
                    "build",
                    "app.luau",
                    "--shared",
                    "--installed-runtime",
                    "--subsystem",
                    "windows",
                    "-o",
                ])
                .arg(&remote)
                .output()
                .unwrap(),
        );
        check_windows(&fs::read(remote).unwrap(), 2, "asInvoker");
        assert!(!missing.exists());
    }
    assert!(fs::metadata(&p.app).unwrap().len() < fs::metadata(&lib).unwrap().len());
    p.remove_sources();
    assert_eq!(success(p.run(&["works"])), "shared works\n");
    fs::remove_file(&lib).unwrap();
    fails(p.run(&[]), "cannot load shared runtime");
    let fixture = p.root.join("old.rs");
    fs::write(
        &fixture,
        r#"#[unsafe(no_mangle)] pub extern "C" fn luauxtx_abi_version()->u32 { 99 }"#,
    )
    .unwrap();
    success(
        Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .arg("--crate-type=cdylib")
            .arg(&fixture)
            .arg("-o")
            .arg(&lib)
            .output()
            .unwrap(),
    );
    fails(p.run(&[]), "incompatible shared runtime ABI 99");
}
