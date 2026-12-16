use std::{env, fs, path::Path, process::Command};

fn run(name: &str) {
    let dir = env::temp_dir().join(format!("xtx stdlib {}", uuid::Uuid::new_v4()));
    fs::create_dir(&dir).unwrap();
    fs::create_dir(dir.join("child")).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/stdlib")
        .join(name);
    let output = Command::new(env!("CARGO_BIN_EXE_luauxtx"))
        .arg(script)
        .current_dir(&dir)
        .output()
        .unwrap();
    fs::remove_dir(dir.join("child")).unwrap();
    fs::remove_dir(dir).unwrap();
    assert!(
        output.status.success(),
        "{name} failed\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn lexical_paths_and_working_directory() {
    run("path.luau");
}

#[test]
fn utf16_buffers() {
    run("utf16.luau");
    assert_eq!(
        luauxtx::run("local u=require('@xtx/serde/utf16'); return u.decode(u.encode('🌳'))")
            .unwrap(),
        "🌳"
    );
}

#[test]
fn serialization() {
    run("serde.luau");
}

#[test]
fn portable_host_needs_no_filesystem_for_lexical_operations() {
    let result = luauxtx::run(
        r#"
        local p = require("@xtx/system/path")
        assert(p.normalize("../a/../b") == "../b")
        assert(p.absolute("C:/a/../b") == "C:/b")
        assert(p.relative("/a", "/b") == "../b")
        assert(not pcall(p.absolute, "a"))
        local json = require("@xtx/serde/json")
        return json.encode(json.decode('[null,{},[]]'))
        "#,
    );
    assert_eq!(result.unwrap(), "[null,{},[]]");
}
