//! Exercise the real build-script entry point without changing process-wide
//! environment variables or a contributor's working directory.
#![cfg(feature = "build_parsers")]

use std::{env, fs, path::Path, process::Command};

const CHILD: &str = "ADZE_TEST_BUILD_DEBUG_CHILD";
const GRAMMAR: &str = r#"
    #[adze::grammar("trace_fixture")]
    mod grammar {
        #[adze::language]
        pub struct Root {
            #[adze::leaf(pattern = r"[a-z]+")]
            name: String,
        }
    }
"#;

fn run_case(debug: Option<&str>, rust_log: Option<&str>, expect_logs: bool) {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project λ");
    let tmp = root.path().join("private temp");
    let out = root.path().join("build output");
    for dir in [&project, &tmp, &out] {
        fs::create_dir(dir).unwrap();
    }
    let summary = project.join("adze_debug.txt");
    let details = tmp.join("adze_debug_trace_fixture.log");
    let neighbor = out.join("adze-debug-existing.log");
    for file in [&summary, &details, &neighbor] {
        fs::write(file, "keep").unwrap();
    }
    fs::write(project.join("lib.rs"), GRAMMAR).unwrap();

    let mut command = Command::new(env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "build_debug_files_are_opt_in_and_stay_in_out_dir",
            "--format=pretty",
            "--nocapture",
        ])
        .current_dir(&project)
        .env(CHILD, "build")
        .env("CARGO_FEATURE_PURE_RUST", "1")
        .env("OUT_DIR", &out)
        .env_remove("ADZE_DEBUG_FILE")
        .env_remove("ADZE_EMIT_ARTIFACTS")
        .env_remove("RUST_LOG");
    for key in ["TMPDIR", "TMP", "TEMP"] {
        command.env(key, &tmp);
    }
    if let Some(value) = debug {
        command.env("ADZE_DEBUG_FILE", value);
    }
    if let Some(value) = rust_log {
        command.env("RUST_LOG", value);
    }
    // Exercise the serialization path too when that feature is enabled.
    let emit = debug == Some("true");
    if emit {
        command.env("ADZE_EMIT_ARTIFACTS", "true");
    }
    let mut seen = Vec::new();
    for _ in 0..2 {
        let result = command.output().unwrap();
        assert!(
            result.status.success()
                && String::from_utf8_lossy(&result.stdout)
                    .contains("test result: ok. 1 passed; 0 failed; 0 ignored;"),
            "{result:?}"
        );
        assert!(
            out.join("grammar_trace_fixture/parser_trace_fixture.rs")
                .is_file()
        );
        if rust_log.is_some() {
            assert!(
                String::from_utf8_lossy(&result.stdout)
                    .contains("Built pure-Rust parser for trace_fixture")
            );
        }
        let dir = out.join("grammar_trace_fixture");
        assert_eq!(dir.join("grammar.ir.json").exists(), emit);
        assert_eq!(
            dir.join("trace_fixture.parsetable").exists(),
            emit && cfg!(feature = "serialization")
        );
        for file in [&summary, &details, &neighbor] {
            assert_eq!(fs::read(file).unwrap(), b"keep", "modified {file:?}");
        }
        for (file, contents) in &seen {
            assert_eq!(fs::read(file).unwrap(), *contents, "replaced {file:?}");
        }
        let mut new = Vec::new();
        for entry in fs::read_dir(&out).unwrap() {
            let path = entry.unwrap().path();
            if path != neighbor
                && path.extension().is_some_and(|e| e == "log")
                && !seen.iter().any(|(p, _)| *p == path)
            {
                let bytes = fs::read(&path).unwrap();
                new.push((path, bytes));
            }
        }
        if expect_logs {
            assert_eq!(new.len(), if cfg!(debug_assertions) { 2 } else { 1 });
            let logs: Vec<_> = new
                .iter()
                .map(|(_, data)| std::str::from_utf8(data).unwrap())
                .collect();
            assert!(
                logs.iter()
                    .any(|s| s.contains("build_parsers called for: lib.rs"))
            );
            if cfg!(debug_assertions) {
                assert!(
                    logs.iter().any(
                        |s| s.contains("trace_fixture") && s.contains("Debug: Parse table has")
                    )
                );
            }
        } else {
            assert!(new.is_empty(), "{new:?}");
        }
        seen.extend(new);
    }
}

#[test]
fn build_debug_files_are_opt_in_and_stay_in_out_dir() {
    if env::var_os(CHILD).as_deref() == Some(std::ffi::OsStr::new("build")) {
        let source = Path::new("lib.rs");
        assert_eq!(fs::read_to_string(source).unwrap(), GRAMMAR);
        // Simulate a reused PID in a warm target. The first name is taken.
        let first = Path::new(&env::var_os("OUT_DIR").unwrap())
            .join(format!("adze-debug-{}-0.log", std::process::id()));
        let reserved = fs::File::create_new(&first).unwrap();
        drop(reserved);
        adze_tool::build_parsers(source);
        assert_eq!(fs::metadata(&first).unwrap().len(), 0);
        fs::remove_file(first).unwrap();
        return;
    }
    run_case(None, None, false);
    run_case(None, Some("debug"), false);
    run_case(Some("false"), Some("debug"), false);
    run_case(Some("true"), None, true);
    run_case(Some("1"), None, true);
}
