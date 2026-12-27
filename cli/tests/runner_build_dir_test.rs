//! `adze parse` keeps compiled dependencies between runs but never a parser.

use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::*;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Never written: the CLI must keep intermediate files in its own directory.
fn external_build_dir(cache: &Path) -> PathBuf {
    cache.with_file_name("external build")
}

fn parse(grammar: &Path, input: &Path, cache: &Path) -> assert_cmd::assert::Assert {
    let mut command = cargo_bin_cmd!("adze");
    command
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_BUILD_TARGET_DIR")
        .env_remove("ADZE_RUNNER_CACHE")
        .env("ADZE_RUNNER_CACHE_DIR", cache)
        .env("CARGO_BUILD_BUILD_DIR", external_build_dir(cache))
        .arg("parse")
        .arg(grammar)
        .arg(input)
        .assert()
}

/// Replace a file and restore its timestamp, as `cp -p` or an archive would.
fn replace_keeping_mtime(path: &Path, content: &str, modified: SystemTime) {
    std::fs::write(path, content).unwrap();
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
}

fn files_below(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .flat_map(|entry| {
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                files_below(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

fn compiled_runtime(cache: &Path) -> Vec<(PathBuf, SystemTime)> {
    let mut found: Vec<_> = files_below(cache)
        .into_iter()
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy();
            // Cargo has used both names for a library that is also a cdylib.
            name.ends_with(".rlib") && (name == "libadze.rlib" || name.starts_with("libadze-"))
        })
        .map(|path| {
            let modified = path.metadata().unwrap().modified().unwrap();
            (path, modified)
        })
        .collect();
    found.sort();
    found
}

#[cfg(unix)] // Other platforms refuse the directory until its ACL is checked.
#[test]
fn test_repeated_parse_keeps_dependencies_and_follows_every_grammar_edit() {
    let temp = tempfile::tempdir().unwrap();
    let cache = temp.path().join("runner cache ♥");
    cargo_bin_cmd!("adze")
        .args(["init", "calc", "--output"])
        .arg(temp.path())
        .assert()
        .success();
    let grammar = temp.path().join("calc/src/grammar.rs");
    let helper = temp.path().join("calc/src/helper.rs");
    let input = temp.path().join("input.txt");
    std::fs::write(&input, "1 + 2").unwrap();
    std::fs::write(&helper, "pub const VALUE: u8 = 1;\n").unwrap();
    // The runner includes the grammar by path, so name the sibling explicitly.
    let plus = format!(
        "{}\n#[path = {:?}]\nmod helper;\n",
        std::fs::read_to_string(&grammar).unwrap(),
        helper.display().to_string()
    );
    std::fs::write(&grammar, &plus).unwrap();
    let modified = grammar.metadata().unwrap().modified().unwrap();

    let first = parse(&grammar, &input, &cache)
        .success()
        .stdout(predicate::str::contains("Expr_Add"));
    let runtime = compiled_runtime(&cache);
    assert_eq!(runtime.len(), 1, "one compiled runtime: {runtime:?}");

    // Same path, length and timestamp. Only the operator's text differs.
    let minus = plus.replace("text = \"+\"", "text = \"-\"");
    assert_eq!(minus.len(), plus.len());
    assert_ne!(minus, plus);
    replace_keeping_mtime(&grammar, &minus, modified);
    let changed = parse(&grammar, &input, &cache);
    assert_ne!(
        changed.get_output().stdout,
        first.get_output().stdout,
        "the edited grammar has no '+' operator"
    );
    std::fs::write(&input, "1 - 2").unwrap();
    parse(&grammar, &input, &cache)
        .success()
        .stdout(predicate::str::contains("Expr_Add"));

    // An edit to a module the grammar loads counts as a grammar edit.
    let modified = helper.metadata().unwrap().modified().unwrap();
    replace_keeping_mtime(&helper, "pub const VALUE: Absent = 1;", modified);
    parse(&grammar, &input, &cache)
        .failure()
        .stderr(predicate::str::contains("Absent"));

    // Going back to the first grammar gives its original result.
    replace_keeping_mtime(&helper, "pub const VALUE: u8 = 1;\n", modified);
    replace_keeping_mtime(&grammar, &plus, modified);
    std::fs::write(&input, "1 + 2").unwrap();
    let last = parse(&grammar, &input, &cache).success();
    assert_eq!(last.get_output().stdout, first.get_output().stdout);

    assert_eq!(
        compiled_runtime(&cache),
        runtime,
        "every later parse must reuse the first compiled runtime"
    );
    let runners: Vec<_> = files_below(&cache)
        .into_iter()
        .filter(|path| path.to_string_lossy().contains("parse-runner"))
        .chain(
            files_below(&cache)
                .into_iter()
                .filter(|path| path.to_string_lossy().contains("parse_runner")),
        )
        .collect();
    assert!(
        runners.is_empty(),
        "compiled parsers must not be kept: {runners:?}"
    );
    assert!(!external_build_dir(&cache).exists());

    // A target directory set only in the caller's Cargo configuration wins.
    let project = temp.path().join("configured");
    let configured = temp.path().join("configured-target");
    std::fs::create_dir_all(project.join(".cargo")).unwrap();
    std::fs::write(
        project.join(".cargo/config.toml"),
        format!("[build]\ntarget-dir = {configured:?}\n"),
    )
    .unwrap();
    let unused = temp.path().join("unused-cache");
    // The directory is chosen before Cargo starts, so a missing compiler keeps
    // this check from building everything again.
    cargo_bin_cmd!("adze")
        .current_dir(&project)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_BUILD_TARGET_DIR")
        .env_remove("ADZE_RUNNER_CACHE")
        .env("ADZE_RUNNER_CACHE_DIR", &unused)
        .env("RUSTC", temp.path().join("no-compiler"))
        .arg("parse")
        .arg(&grammar)
        .arg(&input)
        .assert()
        .failure();
    assert!(files_below(&unused).is_empty());
}
