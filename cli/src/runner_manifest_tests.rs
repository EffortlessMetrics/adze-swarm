//! The generated parser's first build should compile only what it uses.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

#[test]
fn test_runner_manifest_omits_the_c_backend_and_shares_one_build_of_each_package() {
    let root = tempfile::tempdir().unwrap();
    let manifest =
        super::parse_runner_cargo_toml("runner-manifest", Path::new("grammar.rs"), None).unwrap();
    std::fs::create_dir(root.path().join("src")).unwrap();
    std::fs::write(root.path().join("Cargo.toml"), manifest).unwrap();
    std::fs::write(root.path().join("src/main.rs"), "fn main() {}\n").unwrap();
    let lock = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Cargo.lock");
    std::fs::copy(lock, root.path().join("Cargo.lock")).unwrap();

    let output = Command::new(env!("CARGO"))
        .args(["tree", "--offline", "--edges", "normal,build"])
        .args(["--prefix", "none", "--format", "{p}|{f}"])
        // CI sets CARGO_TERM_COLOR=always, which puts escapes around `(*)`.
        .args(["--color", "never"])
        .current_dir(root.path())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");

    let mut features: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for line in String::from_utf8(output.stdout).unwrap().lines() {
        let line = line.trim_end_matches(" (*)");
        let (package, enabled) = line.split_once('|').expect("package and features");
        features
            .entry(package.to_owned())
            .or_default()
            .insert(enabled.trim().to_owned());
    }
    let names: BTreeSet<&str> = features
        .keys()
        .filter_map(|package| package.split(' ').next())
        .collect();
    for required in ["adze", "adze-tool", "adze-tablegen", "adze-glr-core"] {
        assert!(names.contains(required), "{required} missing: {names:?}");
    }
    for unused in [
        "tree-sitter",
        "tree-sitter-c2rust",
        "tree-sitter-generate",
        "cc",
        "clap",
    ] {
        assert!(!names.contains(unused), "{unused} is compiled: {names:?}");
    }
    // A package with two feature sets is compiled twice.
    let repeated: Vec<_> = features.iter().filter(|(_, sets)| sets.len() > 1).collect();
    assert!(repeated.is_empty(), "{repeated:?}");
}
