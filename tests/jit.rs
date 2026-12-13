use std::process::Command;

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_luauxtx"))
}

#[test]
fn modes_match_for_entry_modules_and_async_calls() {
    let mut baseline = None;
    for args in [
        &["tests/jit/main.luau"][..],
        &["run", "tests/jit/main.luau"],
        &["run", "tests/jit/main.luau", "--native"],
        &["run", "tests/jit/main.luau", "--native-all"],
        &["run", "tests/jit/main.luau", "--no-native"],
        &["--native-all", "tests/jit/main.luau"],
    ] {
        let output = cli()
            .args(args)
            .args(["--", "--native", "--", "42"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!output.stdout.is_empty());
        assert_eq!(
            baseline.get_or_insert_with(|| output.stdout.clone()),
            &output.stdout
        );
    }
}

#[test]
fn rejects_conflicting_modes_and_preserves_legacy_script_arguments() {
    let bad = cli()
        .args(["run", "tests/jit/main.luau", "--native-all", "--no-native"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("conflicting"));
    let legacy = cli()
        .args(["tests/jit/args.luau", "--native-all"])
        .output()
        .unwrap();
    assert!(legacy.status.success(), "{legacy:?}");
}
