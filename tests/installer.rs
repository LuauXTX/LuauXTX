use std::{env, process::Command};
#[test]
fn native_installer_apis() {
    let key = format!(r"Software\LuauXTX-test-{}", uuid::Uuid::new_v4());
    #[cfg(windows)]
    let root = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let output = Command::new(env!("CARGO_BIN_EXE_luauxtx"))
        .arg("tests/installer.luau")
        .arg("--")
        .arg(&key)
        .arg(env::consts::OS)
        .output()
        .unwrap();
    #[cfg(windows)]
    {
        // Cleanup also on script assertion failures. This UUID belongs only to the test.
        let _ = root.delete_subkey_all(&key);
    }
    assert!(output.status.success(), "{output:?}");
}
