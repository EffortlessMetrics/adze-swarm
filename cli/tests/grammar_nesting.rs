//! Deeply nested grammar source must return an error, not abort the process.
use assert_cmd::Command;
use std::fs;
use tempfile::tempdir;

fn grammar(value: &str, ty: &str, items: &str) -> String {
    format!(
        r#"#[adze::grammar("deep")]
pub mod grammar {{
    #[adze::language]
    pub struct Root {{
        #[adze::leaf(pattern = r"\d+", transform = |v| {value})]
        pub value: {ty},
    }}
    {items}
}}
"#
    )
}

fn check(source: &std::path::Path) -> (Option<i32>, String) {
    let output = Command::new(assert_cmd::cargo::cargo_bin!("adze"))
        .arg("check")
        .arg(source)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    (output.status.code(), stderr)
}

#[test]
fn deep_source_is_checked_or_refused() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("grammar.rs");
    let nest = |open: &str, inner: &str, close: &str, n: usize| {
        format!("{}{inner}{}", open.repeat(n), close.repeat(n))
    };
    // Each used to overflow the stack at 1,000 levels in a debug build.
    for (kind, open, inner, close) in [
        ("value", "(", "1", ")"),
        ("value", "[", "1", "]"),
        ("value", "{", "1", "}"),
        ("value", "a = ", "1", ""),
        ("value", "|x| ", "1", ""),
        ("value", "|a, b| ", "1", ""),
        ("type", "Box<", "i32", ">"),
        ("type", "(", "i32", ",)"),
        ("type", "&'static ", "i32", ""),
        ("item", "mod a {", "", "}"),
    ] {
        let source = |n| {
            let text = nest(open, inner, close, n);
            match kind {
                "value" => grammar(&text, "i32", ""),
                "type" => grammar("v.parse().unwrap()", &text, ""),
                _ => grammar("v.parse().unwrap()", "i32", &text),
            }
        };
        fs::write(&path, source(1_000)).unwrap();
        let (code, stderr) = check(&path);
        assert_eq!(code, Some(0), "{open}: {stderr}");

        fs::write(&path, source(20_000)).unwrap();
        let (code, stderr) = check(&path);
        assert_eq!(code, Some(1), "{open}: {stderr}");
        assert!(stderr.contains("grammar.rs:"), "{open}: {stderr}");
        assert!(stderr.contains("nests too deeply"), "{open}: {stderr}");
    }
}

#[test]
fn nesting_adds_up_across_module_files() {
    let dir = tempdir().unwrap();
    let nested = |child: &str| format!("{}{child}{}", "mod a {".repeat(900), "}".repeat(900));
    for file in 0..2 {
        // Each file alone fits. An absolute path keeps the directories short.
        let next = dir.path().join(format!("m{}.rs", file + 1));
        fs::write(&next, nested("")).unwrap();
        let mut text = nested(&format!("#[path = {next:?}] mod b;"));
        if file == 0 {
            text = grammar("v.parse().unwrap()", "i32", &text);
        }
        fs::write(dir.path().join(format!("m{file}.rs")), text).unwrap();
    }
    let (code, stderr) = check(&dir.path().join("m0.rs"));
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("m1.rs:1:"), "{stderr}");
    assert!(stderr.contains("nests too deeply"), "{stderr}");
}

#[test]
fn parse_checks_imported_files_before_building() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("grammar.rs");
    fs::write(
        &source,
        grammar("v.parse().unwrap()", "i32", "")
            .replace("pub mod grammar {", "pub mod grammar { mod rules;"),
    )
    .unwrap();
    let rules = dir.path().join("grammar/rules.rs");
    fs::create_dir(rules.parent().unwrap()).unwrap();
    let deep = format!(
        "#!/usr/bin/env -S a\\_b\nconst A: u8 = {}1{};",
        "(".repeat(20_000),
        ")".repeat(20_000)
    );
    fs::write(&rules, deep).unwrap();
    let input = dir.path().join("input");
    fs::write(&input, "1").unwrap();
    let output = Command::new(assert_cmd::cargo::cargo_bin!("adze"))
        .arg("parse")
        .args([&source, &input])
        // Building would need Cargo.
        .env("CARGO", dir.path().join("missing"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("rules.rs:2:"), "{stderr}");
    assert!(stderr.contains("nests too deeply"), "{stderr}");
}
