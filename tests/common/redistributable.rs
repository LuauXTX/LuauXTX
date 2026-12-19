//! Windows-only shared launcher integration with isolated registry roots.
use super::{Project, discovery, launcher, locator, shared, success};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;
use winreg::{RegKey, enums::*};

struct Sandbox(String);
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&self.0);
    }
}

fn register(root: &RegKey, key: &str, path: &Path) -> RegKey {
    let (k, _) = root
        .create_subkey_with_flags(key, KEY_READ | KEY_WRITE | KEY_WOW64_64KEY)
        .unwrap();
    k.set_value("InstallPath", &path.as_os_str()).unwrap();
    k.set_value("AbiVersion", &launcher::ABI_VERSION).unwrap();
    k.set_value("Architecture", &launcher::architecture())
        .unwrap();
    k.set_value("RuntimeVersion", &launcher::RELEASE).unwrap();
    k
}

// Observe which of the three identical DLLs Windows actually mapped.
fn loaded_path(lib: libloading::Library) -> Result<PathBuf, String> {
    use libloading::os::windows::Library;
    use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
    let raw = Library::from(lib).into_raw();
    let mut buf = vec![0; 32768];
    // SAFETY: retain ownership of the module and give Windows a writable buffer.
    let len = unsafe {
        let _owner = Library::from_raw(raw);
        GetModuleFileNameW(raw as _, buf.as_mut_ptr(), buf.len() as u32)
    } as usize;
    assert!(len > 0 && len < buf.len());
    Ok(PathBuf::from(String::from_utf16(&buf[..len]).unwrap())
        .canonicalize()
        .unwrap())
}

pub(super) fn check(p: &Project, local: &Path) {
    let sandbox = Sandbox(format!(r"Software\XTX-discovery-{}", Uuid::new_v4()));
    let (base, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(&sandbox.0)
        .unwrap();
    let (user, _) = base.create_subkey("user").unwrap();
    let (machine, _) = base.create_subkey("machine").unwrap();
    let key = discovery::registration(launcher::architecture());
    assert_eq!(
        key,
        format!(r"Software\LuauXTX\Runtime\v1\{}", launcher::architecture())
    );
    let missing = p.work.join("luauxtx.dll");
    let select = |path: &Path, elevated| {
        discovery::load_from(path, &user, &machine, &key, elevated, loaded_path)
    };
    let error = || select(&missing, false).unwrap_err();
    let user_dir = p.root.join("v1").join(launcher::architecture());
    fs::create_dir_all(&user_dir).unwrap();
    let user_lib = user_dir.join("luauxtx.dll");
    fs::copy(local, &user_lib).unwrap();
    register(&user, &key.replace(r"\v1\", r"\v2\"), &user_dir);
    register(&machine, &discovery::registration("other"), &p.root);
    assert!(error().contains("LuauXTX Runtime Required"));
    let (u, _) = user.create_subkey(&key).unwrap();
    for bad in [
        "..",
        r"C:foo",
        r"\\remote\share",
        r"C:\dir\..\other",
        r"C:\file:stream",
    ] {
        u.set_value("InstallPath", &bad).unwrap();
        assert!(error().contains("absolute local drive"));
    }
    u.set_value("InstallPath", &user_dir.as_os_str()).unwrap();
    assert_eq!(
        select(&missing, false).unwrap(),
        user_lib.canonicalize().unwrap()
    ); // original v1 registration
    u.set_value("Architecture", &launcher::architecture())
        .unwrap();
    assert!(error().contains("AbiVersion"));
    u.set_value("AbiVersion", &"1").unwrap();
    assert!(error().contains("REG_DWORD"));
    u.set_value("AbiVersion", &2u32).unwrap();
    assert!(error().contains("incompatible registered ABI"));
    u.set_value("AbiVersion", &1u32).unwrap();
    u.set_value("Architecture", &"other").unwrap();
    assert!(error().contains("architecture mismatch"));
    u.set_value("Architecture", &launcher::architecture())
        .unwrap();
    u.set_value("RuntimeVersion", &"0.0.0").unwrap();
    assert!(error().contains("RuntimeVersion"));
    register(&machine, &key, &p.root);
    let machine_lib = p.root.join("luauxtx.dll").canonicalize().unwrap();
    assert_eq!(select(&missing, false).unwrap(), machine_lib);
    register(&user, &key, &p.work);
    assert_eq!(select(&missing, false).unwrap(), machine_lib); // stale path
    fs::write(&missing, b"MZ corrupt").unwrap();
    assert_eq!(select(&missing, false).unwrap(), machine_lib); // corrupt local and user
    register(&user, &key, &user_dir);
    assert_eq!(
        select(&missing, false).unwrap(),
        user_lib.canonicalize().unwrap()
    );
    assert_eq!(select(local, false).unwrap(), local.canonicalize().unwrap());
    let elevated = select(local, true).unwrap_err();
    assert!(!elevated.contains("HKCU") && elevated.contains("Program Files"));
    fs::remove_file(&missing).unwrap();

    // Even a preflight-compatible DLL can reject a particular bundle.
    let image = fs::read(&p.app).unwrap();
    let bundle = payload(&image);
    let mut attempts = 0;
    let runtime = discovery::load_from(local, &user, &machine, &key, false, |lib| {
        attempts += 1;
        shared::Runtime::prepare(lib, if attempts == 1 { b"bad" } else { bundle })
    })
    .unwrap();
    assert_eq!(attempts, 2);
    drop(runtime);
    check_pe(fs::read(local).unwrap());
}

fn payload(image: &[u8]) -> &[u8] {
    let i = locator(image);
    let start = u64::from_le_bytes(image[i + 64..i + 72].try_into().unwrap()) as usize;
    let len = u64::from_le_bytes(image[i + 72..i + 80].try_into().unwrap()) as usize;
    &image[start..start + len]
}

fn check_pe(mut dll: Vec<u8>) {
    use launcher::inspection::inspect;
    assert_eq!(
        inspect(&dll[..]).unwrap().as_deref(),
        Some(launcher::RELEASE)
    );
    let machine = u32::from_le_bytes(dll[60..64].try_into().unwrap()) as usize + 4;
    dll[machine] ^= 1;
    assert!(inspect(&dll[..]).unwrap_err().contains("architecture"));
    dll[machine] ^= 1;
    let positions = memchr::memmem::find_iter(&dll, &launcher::runtime_info()).collect::<Vec<_>>();
    for (field, text) in [
        (16, "ABI"),
        (20, "bundle format"),
        (24, "bytecode"),
        (25, "bytecode"),
    ] {
        for pos in &positions {
            dll[pos + field] ^= 1;
        }
        assert!(inspect(&dll[..]).unwrap_err().contains(text));
        for pos in &positions {
            dll[pos + field] ^= 1;
        }
    }
    for pos in positions {
        dll[pos + 26] = b'9';
    }
    assert!(inspect(&dll[..]).unwrap().unwrap().starts_with('9'));
    for pos in memchr::memmem::find_iter(&dll, b"luauxtx_execute\0").collect::<Vec<_>>() {
        dll[pos] = b'_';
    }
    assert!(inspect(&dll[..]).unwrap_err().contains("luauxtx_execute"));
}

#[test]
fn no_bundle_only_needs_launcher() {
    // Run the real host API in its own process so the runtime's process-
    // lifetime mapping is gone when the parent cleans up the sandbox.
    const CHILD: &str = "XTX_TEST_REDIST_APP";
    if let Some(path) = std::env::var_os(CHILD) {
        let app = PathBuf::from(path);
        let image = fs::read(&app).unwrap();
        let sandbox = Sandbox(format!(r"Software\XTX-discovery-{}", Uuid::new_v4()));
        let (base, _) = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(&sandbox.0)
            .unwrap();
        let user = base.create_subkey("user").unwrap().0;
        let machine = base.create_subkey("machine").unwrap().0;
        let key = discovery::registration(launcher::architecture());
        register(&machine, &key, app.parent().unwrap().parent().unwrap());
        let runtime = discovery::load_from(
            &app.with_file_name("luauxtx.dll"),
            &user,
            &machine,
            &key,
            false,
            |lib| shared::Runtime::prepare(lib, payload(&image)),
        )
        .unwrap();
        runtime.execute(&[]).unwrap();
        return;
    }
    let p = Project::new();
    p.write(
        "app.luau",
        "assert(process.bundle.shared); print('registered app ran')",
    );
    let (cli, name) = super::common::stage_runtime(&p.root);
    let lib = p.root.join(&name);
    let staged = p.root.join("payload.dll");
    fs::rename(&lib, &staged).unwrap();
    success(
        std::process::Command::new(cli)
            .current_dir(&p.src)
            .args(["build", "app.luau", "--shared", "--no-bundle-runtime", "-o"])
            .arg(&p.app)
            .output()
            .unwrap(),
    );
    assert_eq!(fs::read_dir(p.app.parent().unwrap()).unwrap().count(), 1);
    fs::rename(staged, &lib).unwrap();
    let output = success(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "redistributable::no_bundle_only_needs_launcher",
                "--nocapture",
            ])
            .env(CHILD, &p.app)
            .current_dir(&p.work)
            .output()
            .unwrap(),
    );
    assert!(output.contains("registered app ran"), "{output}");
    fs::copy(lib, p.app.with_file_name(name)).unwrap();
    if !super::winhost::elevated().unwrap() {
        assert_eq!(success(p.run(&[])), "registered app ran\n");
    }
}
