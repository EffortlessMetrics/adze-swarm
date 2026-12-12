//! Exercise the CLI on a real shared library without requiring an installed grammar.
#![cfg(target_os = "linux")]

use std::{fs, path::Path, process::Command};
use ts_bridge::{Action, ParseTableData};

#[test]
fn dynamic_grammar_preserves_conflicts_and_rejects_invalid_tables() {
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let library = tmp.join(format!("libconflicts-{}.so", std::process::id()));
    let built = Command::new("cc")
        .args([
            "-std=c11",
            "-shared",
            "-fPIC",
            "-Ici/vendor/tree_sitter/lib/include",
        ])
        .arg("tests/fixtures/conflicts.c")
        .arg("-o")
        .arg(&library)
        .status()
        .expect("compile the test grammar");
    assert!(built.success());

    // Check the shim separately from the Rust implementation in the CLI.
    // SAFETY: We compiled this fixture above. Both named functions return
    // valid ABI-15 tables and the library outlives each borrow.
    unsafe {
        type Entry = unsafe extern "C" fn() -> *const ts_bridge::ffi::TSLanguage;
        let lib = libloading::Library::new(&library).unwrap();
        for (name, start) in [("tree_sitter_conflicts", 3), ("tree_sitter_no_start", 0)] {
            let entry = lib.get::<Entry>(name.as_bytes()).unwrap();
            let lang = ts_bridge::ffi::SafeLang::from_raw(entry()).unwrap();
            assert_eq!(lang.detect_start_symbol(), start);
        }
    }

    let extract = |name: &str| {
        let path = tmp.join(format!("{name}-{}.json", std::process::id()));
        let output = Command::new(env!("CARGO_BIN_EXE_ts-bridge"))
            .arg(&library)
            .arg(&path)
            .arg(format!("tree_sitter_{name}"))
            .output()
            .expect("run bridge");
        (output, path)
    };
    let (output, path) = extract("conflicts");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let data: ParseTableData = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!((data.token_count, data.external_token_count), (2, 1));
    assert_eq!(
        (data.start_symbol, data.eof_symbol, data.symbol_count),
        (3, 5, 6)
    );
    assert_eq!(data.symbols[4].name, "alias");
    assert_eq!(data.gotos.len(), 1);
    let edge = &data.gotos[0];
    assert_eq!((edge.state, edge.symbol, edge.next_state), (1, 3, Some(2)));
    let cell = data
        .actions
        .iter()
        .find(|c| c.state == 1 && c.symbol == 2)
        .unwrap();
    assert_eq!(cell.actions.len(), 35);
    assert!(cell.actions.iter().all(|a| matches!(
        a,
        Action::Shift {
            state: 2,
            extra: false,
            rep: false
        }
    )));

    for (name, message) in [
        ("future", "unsupported Tree-sitter ABI 23"),
        ("oversize", "invalid state count 65537"),
        ("no_start", "no accepting start transition"),
    ] {
        let (output, path) = extract(name);
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && err.contains(message),
            "{name}: {err}"
        );
        assert!(!path.exists(), "invalid output for {name}");
    }
}
