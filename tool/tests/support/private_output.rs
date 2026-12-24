// Empty and relative out_dir values are part of the contract. A normal
// cargo test runs in the tool source directory. Leaving generated Rust
// there feeds test artifacts into the next production no-panic scan.
// Re-run only the current case in its own working directory. Changing the
// parent's working directory would also affect concurrent tests.
pub(super) fn in_private_directory(run: impl FnOnce()) {
    const CHILD: &str = "ADZE_BUILD_OPTIONS_TEST_DIRECTORY";
    if let Some(directory) = std::env::var_os(CHILD) {
        assert_eq!(
            std::env::current_dir().unwrap().canonicalize().unwrap(),
            std::fs::canonicalize(directory).unwrap()
        );
        return run();
    }
    let directory = tempfile::tempdir().unwrap();
    let thread = std::thread::current();
    let name = thread.name().expect("libtest case name");
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--format=pretty", "--nocapture"])
        .current_dir(directory.path())
        .env(CHILD, directory.path())
        .output()
        .unwrap();
    assert!(
        output.status.success()
            && String::from_utf8_lossy(&output.stdout)
                .contains("test result: ok. 1 passed; 0 failed; 0 ignored;"),
        "{name}: {output:?}"
    );
}

pub(super) fn assert_artifacts(subdir: &str, name: &str, emit: bool) {
    let path = std::path::Path::new(subdir).join(format!("grammar_{name}"));
    assert!(path.join(format!("parser_{name}.rs")).is_file());
    assert_eq!(path.join("grammar.ir.json").exists(), emit);
    assert_eq!(path.join("NODE_TYPES.json").exists(), emit);
}
