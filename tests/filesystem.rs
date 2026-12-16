use std::{env, fs, path::Path, process::Command};

#[test]
fn native_filesystem_contract() {
    let root = env::temp_dir().join(format!("xtx-fs-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let outside = root.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), b"safe").unwrap();
    let tree = root.join("tree/deep");
    fs::create_dir_all(&tree).unwrap();
    let link = tree.join("alias");
    #[cfg(windows)]
    junction::create(&outside, &link).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_luauxtx"))
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/stdlib/filesystem.luau"))
        .current_dir(&root)
        .output()
        .unwrap();
    #[cfg(windows)]
    junction::delete(&link).unwrap();
    #[cfg(unix)]
    fs::remove_file(&link).unwrap();
    let passed = result.status.success();
    print!("{}", String::from_utf8_lossy(&result.stdout));
    if passed {
        assert_eq!(fs::read(root.join("binary")).unwrap(), [0, 255, 128, 65]);
        assert_eq!(fs::read(root.join("raw")).unwrap(), [255, 0]);
        assert_eq!(fs::read(outside.join("keep")).unwrap(), b"safe");
    }
    fs::remove_dir_all(root).unwrap();
    assert!(
        passed,
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
